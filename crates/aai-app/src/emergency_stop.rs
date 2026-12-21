//! The global emergency stop.
//!
//! Stopping never waits for the database: the flag is set and running work is
//! cancelled first, then the stop is saved so that it survives a restart. If
//! saving fails the stop holds all the same, the caller learns that it is not
//! saved yet, and saving is tried again until it works or the stop is
//! released. Releasing goes the other way round: saved first, then released.

use crate::AppCore;
use crate::chat::CancelReason;
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_security::Session;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

pub(crate) const SETTING_EMERGENCY_STOP: &str = "emergency_stop";

/// How long the caller of a stop waits for one attempt to save it. The stop
/// is in force before that.
const SAVE_WAIT: Duration = Duration::from_secs(10);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

/// What a stop did. It is always in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "tell the owner when the stop is not saved"]
pub struct StopEngaged {
    /// False: it holds now but would be lost in a restart. The app keeps
    /// trying to save it (see [`AppCore::is_stop_saved`]).
    pub saved: bool,
}

#[derive(Default)]
pub(crate) struct StopState {
    /// Counts the stops. Held while the flag changes, so that a release never
    /// undoes a stop that came after it, and events go out in order.
    engaged: Mutex<u64>,
    /// One write of the setting at a time: a late save of a stop must not
    /// land after the release.
    write: tokio::sync::Mutex<()>,
    unsaved: AtomicBool,
    /// Waiting messages could not be put on hold yet.
    unheld: AtomicBool,
    retrying: AtomicBool,
}

impl StopState {
    fn engaged(&self) -> MutexGuard<'_, u64> {
        self.engaged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn incomplete(&self) -> bool {
        self.unsaved.load(Ordering::SeqCst) || self.unheld.load(Ordering::SeqCst)
    }
}

impl AppCore {
    pub fn is_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    /// False while an engaged stop could not be saved: it would not survive a
    /// restart.
    pub fn is_stop_saved(&self) -> bool {
        !self.stop.unsaved.load(Ordering::SeqCst)
    }

    /// Engage or release. See [`Self::engage_emergency_stop`] (which also
    /// says whether the stop was saved) and [`Self::release_emergency_stop`].
    pub async fn set_emergency_stop(&self, stop: bool) -> CoreResult<()> {
        if stop {
            if !self.engage_emergency_stop().await.saved {
                tracing::error!("the emergency stop is in force but not saved");
            }
            Ok(())
        } else {
            self.release_emergency_stop().await
        }
    }

    /// Stop everything, whatever state the database is in.
    ///
    /// While engaged: chat turns in flight are cancelled and new ones refused;
    /// task work cannot start; the model requests and tool calls of employee
    /// runs in flight are cut off and the runs pause; and the tool gatekeeper
    /// denies every call.
    pub async fn engage_emergency_stop(&self) -> StopEngaged {
        self.halt_everything();
        // On its own task: a caller that goes away must not cancel the save.
        let core = self.clone();
        let saving = tokio::spawn(async move {
            core.save_stop().await;
            core.void_remote_approvals().await;
            if core.stop.incomplete() {
                // The windows read the state again and say so.
                core.stop_changed("The emergency stop is in force but could not be saved yet");
                core.retry_stop();
            }
        });
        if let Err(e) = saving.await {
            tracing::error!(error = %e, "saving the emergency stop ended early");
            self.stop.unsaved.store(true, Ordering::SeqCst);
            self.retry_stop();
        }
        StopEngaged {
            saved: self.is_stop_saved(),
        }
    }

    /// Every approval button (Telegram) and code (Discord) dies with the stop,
    /// whoever engaged it, so none works again after the stop is released.
    /// The app refuses approvals while the stop holds in any case.
    async fn void_remote_approvals(&self) {
        let store = aai_ownerlink::store::Store::new(self.db.pool().clone());
        if let Err(e) = store.void_every_channel(chrono::Utc::now()).await {
            tracing::error!(error = %e, "the approval buttons and codes off the desk could not be voided");
        }
    }

    /// The stop itself: memory only, nothing here can wait or fail.
    fn halt_everything(&self) {
        let mut engaged = self.stop.engaged();
        *engaged += 1;
        self.emergency_stop.store(true, Ordering::SeqCst);
        // Model requests and tool calls already running are cut off too (the
        // process trees are killed), not left to run to their time limit.
        self.cancellation.stop_all();
        // External agent CLIs and their visible windows are killed too.
        self.ext_agents.stop_all();
        self.helper_apps.stop_all();
        // The microphone, what is being written down, and speech downloads.
        self.voice.stop_all();
        // Approved repository actions that are running (see `repo_actions`).
        self.repo_action_runs.stop_all();
        // The port and the connections of the Bridge Network.
        self.bridge_stop_now();
        let halted = self.turns.cancel_all(CancelReason::EmergencyStop);
        if halted > 0 {
            tracing::warn!(halted, "emergency stop halted running chat turns");
        }
        // Held tasks do not start by themselves after a stop.
        self.work.review.hold_for_owner();
        self.bus.publish(Event::new(
            EventKind::EmergencyStop,
            "Emergency stop engaged: all agent activity halted",
            serde_json::Value::Null,
        ));
    }

    /// One attempt to save the stop and to put waiting messages on hold.
    async fn save_stop(&self) {
        let _writing = self.stop.write.lock().await;
        if !self.is_stopped() {
            return; // released meanwhile
        }
        let settings = self.db.settings();
        let saved = match tokio::time::timeout(
            SAVE_WAIT,
            settings.set(SETTING_EMERGENCY_STOP, &true),
        )
        .await
        {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                tracing::error!(error = %e, "the emergency stop is in force but could not be saved");
                false
            }
            Err(_) => {
                tracing::error!("the emergency stop is in force but saving it took too long");
                false
            }
        };
        self.stop.unsaved.store(!saved, Ordering::SeqCst);
        let held = saved
            && tokio::time::timeout(SAVE_WAIT, self.chat_hold_everything())
                .await
                .unwrap_or(false);
        self.stop.unheld.store(!held, Ordering::SeqCst);
    }

    /// Try again in the background until the stop is saved or released.
    fn retry_stop(&self) {
        if self.stop.retrying.swap(true, Ordering::SeqCst) {
            return;
        }
        let core = self.clone();
        tokio::spawn(async move {
            let mut wait = FIRST_RETRY;
            while core.is_stopped() && core.stop.incomplete() {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(LONGEST_RETRY);
                let was_saved = core.is_stop_saved();
                core.save_stop().await;
                if !was_saved && core.is_stop_saved() && core.is_stopped() {
                    tracing::info!("the emergency stop is saved now");
                    core.stop_changed("The emergency stop is saved");
                }
            }
            core.stop.retrying.store(false, Ordering::SeqCst);
            // A stop that failed to save just before the line above found
            // this task still running.
            if core.is_stopped() && core.stop.incomplete() {
                core.retry_stop();
            }
        });
    }

    fn stop_changed(&self, summary: &str) {
        self.bus.publish(Event::new(
            EventKind::SettingsChanged,
            summary,
            serde_json::json!({ "setting": SETTING_EMERGENCY_STOP }),
        ));
    }

    /// Release the stop. Saved first: if that fails everything stays stopped.
    /// A stop engaged while this is under way wins.
    pub async fn release_emergency_stop(&self) -> CoreResult<()> {
        let seen = *self.stop.engaged();
        let _writing = self.stop.write.lock().await;
        // Messages that waited when the stop came stay on hold until the
        // owner sends them, so that has to be on record before the release.
        if self.stop.unheld.load(Ordering::SeqCst) {
            if !self.chat_hold_everything().await {
                return Err(CoreError::Storage(
                    "waiting messages could not be put on hold; everything stays stopped".into(),
                ));
            }
            self.stop.unheld.store(false, Ordering::SeqCst);
        }
        // Tasks held behind another one wait for the owner from here on.
        self.overlap_waits_for_owner().await?;
        self.db
            .settings()
            .set(SETTING_EMERGENCY_STOP, &false)
            .await?;
        let engaged = self.stop.engaged();
        if *engaged != seen {
            // Its own save is waiting for `write` and follows this one.
            return Err(CoreError::Conflict(
                "the emergency stop was engaged again and stays on".into(),
            ));
        }
        self.stop.unsaved.store(false, Ordering::SeqCst);
        // The fresh token is in place, and held tasks are marked, before work
        // can start again.
        self.cancellation.release();
        self.work.review.hold_for_owner();
        self.emergency_stop.store(false, Ordering::SeqCst);
        self.bus.publish(Event::new(
            EventKind::EmergencyResume,
            "Emergency stop released",
            serde_json::Value::Null,
        ));
        Ok(())
    }

    /// Put an engaged stop on the audit trail, with `how` it was engaged. If
    /// the trail cannot be written now this is tried again in the background.
    /// Returns whether it is on record already.
    pub async fn record_emergency_stop(&self, session: Option<Session>, how: String) -> bool {
        let Some(error) = self
            .security
            .record_emergency_stop(session.as_ref(), &how)
            .await
            .audit_error
        else {
            return true;
        };
        tracing::error!(%error, "the emergency stop is engaged but not on record yet");
        let security = self.security.clone();
        let late = format!("{how}; recorded late, engaged at {}", aai_core::now());
        tokio::spawn(async move {
            let mut wait = FIRST_RETRY;
            loop {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(LONGEST_RETRY);
                let receipt = security
                    .record_emergency_stop(session.as_ref(), &late)
                    .await;
                if receipt.audit_error.is_none() {
                    return;
                }
            }
        });
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn running_tools_are_cancelled_even_when_nothing_can_be_saved() {
        let core = AppCore::open_in_memory().await.unwrap();
        let running = core.cancellation.begin_run(aai_core::id::RunId::new());
        // Takes the only connection: every access to the database waits.
        let held = core.db.pool().acquire().await.unwrap();
        let engaging = tokio::spawn({
            let core = core.clone();
            async move { core.engage_emergency_stop().await }
        });
        tokio::time::timeout(Duration::from_secs(2), running.cancelled())
            .await
            .expect("the tool is cancelled before anything is saved");
        assert!(core.is_stopped());
        assert!(!engaging.is_finished());
        drop(held);
        assert!(engaging.await.unwrap().saved);
    }
}
