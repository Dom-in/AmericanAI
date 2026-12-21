//! Desktop toasts (aai-notify, see its WIRING.md).
//!
//! [`DesktopNotifier`] holds the owner's [`NotifyPolicy`] and what the window
//! shows ([`FocusState`]); the host gives it a [`NotificationSink`] (the
//! desktop app: tauri-plugin-notification). [`AppCore::spawn_desktop_notifier`]
//! feeds it: comms deliveries, the emergency stop, and the digest's
//! "needs attention" list on a timer, which also flushes held toasts and the
//! focus-mode digest, reminds the owner of decisions that have waited long
//! (never deciding them), and updates the taskbar badge suggestion.

use crate::AppCore;
use aai_budget::SpendWarning;
use aai_comms::Delivery;
use aai_core::{Event, EventKind};
use aai_digest::{AttentionItem, AttentionOptions, BadgeOptions};
use aai_notify::{
    BadgeSuggestion, Candidate, Decision, DeepLink, DigestStatus, FocusState, Moment,
    NotificationSink, NotifyError, NotifyKind, NotifyPolicy, NotifyPrefs, NotifyResult, Screen,
    SoundGate, Toast, Waiting, badge_suggestion, deliver_all, format, load_prefs, save_prefs,
};
use aai_storage::Db;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// Kinds the digest poll reports; comms deliveries of these are skipped so
/// one held tool call does not toast twice.
const FROM_DIGEST: [NotifyKind; 3] = [
    NotifyKind::ToolApproval,
    NotifyKind::RunFailed,
    NotifyKind::RunBlocked,
];
const ESTOP_SUBJECT: &str = "estop";

struct State {
    policy: NotifyPolicy,
    focus: FocusState,
    /// Digest items offered already, as `(kind, subject)`.
    seen: BTreeSet<(NotifyKind, String)>,
    badge: Option<BadgeSuggestion>,
    sound: SoundGate,
}

/// The owner's toast policy and focus, over a sink. Cheap to clone.
#[derive(Clone)]
pub struct DesktopNotifier {
    db: Db,
    sink: Arc<dyn NotificationSink>,
    state: Arc<Mutex<State>>,
}

impl DesktopNotifier {
    /// Load the stored preferences. Stored preferences that do not parse or
    /// validate are not replaced by defaults: toasts stay off and
    /// [`Self::prefs`] reports the error until the owner saves or resets.
    pub async fn open(db: Db, sink: Arc<dyn NotificationSink>) -> Self {
        let prefs = match load_prefs(&db).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "notification preferences unreadable; toasts are off until they are saved again");
                NotifyPrefs {
                    enabled: false,
                    ..NotifyPrefs::default()
                }
            }
        };
        let policy = match NotifyPolicy::new(prefs) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "notification preferences invalid; using the defaults with toasts off");
                NotifyPolicy::new(NotifyPrefs {
                    enabled: false,
                    ..NotifyPrefs::default()
                })
                .expect("the default preferences are valid")
            }
        };
        Self {
            db,
            sink,
            state: Arc::new(Mutex::new(State {
                policy,
                focus: FocusState::background(),
                seen: BTreeSet::new(),
                badge: None,
                sound: SoundGate::default(),
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The stored preferences (defaults when none were saved), or why they
    /// cannot be read.
    pub async fn prefs(&self) -> NotifyResult<NotifyPrefs> {
        load_prefs(&self.db).await
    }

    /// Validate, save and apply. `None` resets to the defaults.
    pub async fn set_prefs(&self, prefs: Option<NotifyPrefs>) -> NotifyResult<NotifyPrefs> {
        let prefs = prefs.unwrap_or_default();
        save_prefs(&self.db, &prefs).await?;
        self.lock().policy.set_prefs(prefs.clone())?;
        Ok(prefs)
    }

    /// The main window gained or lost focus.
    pub fn set_window_focused(&self, focused: bool) {
        self.lock().focus.window_focused = focused;
    }

    /// The screen the window shows now (the frontend reports route changes).
    pub fn set_open(&self, link: Option<DeepLink>) {
        self.lock().focus.open = link;
    }

    pub fn focus(&self) -> FocusState {
        self.lock().focus.clone()
    }

    /// The badge last suggested by [`Self::refresh`], if any.
    pub fn badge(&self) -> Option<BadgeSuggestion> {
        self.lock().badge.clone()
    }

    /// Offer one item; a toast that is due now is shown at once.
    pub fn offer(&self, c: Candidate) -> Decision {
        let decision = {
            let mut s = self.lock();
            let focus = s.focus.clone();
            s.policy.offer(c, Moment::now(), &focus)
        };
        if let Decision::Show(toast) = &decision {
            self.deliver(std::slice::from_ref(toast));
        }
        decision
    }

    /// The item was resolved before it was toasted.
    pub fn retract(&self, kind: NotifyKind, subject_id: &str) -> bool {
        self.lock().policy.retract(kind, subject_id)
    }

    /// Show held toasts that are due. Returns how many were shown.
    pub fn flush(&self) -> usize {
        let toasts = {
            let mut s = self.lock();
            let focus = s.focus.clone();
            s.policy.flush(Moment::now(), &focus)
        };
        self.deliver(&toasts);
        toasts.len()
    }

    /// What the next focus-mode digest holds.
    pub fn digest_status(&self) -> DigestStatus {
        self.lock().policy.digest_status()
    }

    /// Send the digest now (the owner asked). Returns whether one went out.
    pub fn digest_now(&self) -> bool {
        let toast = self.lock().policy.digest_now(Moment::now());
        match toast {
            Some(t) => {
                self.deliver(std::slice::from_ref(&t));
                true
            }
            None => false,
        }
    }

    /// Remind the owner of decisions in `waiting` that have waited long.
    /// Only a toast: nothing is approved, denied or answered.
    pub fn remind(&self, waiting: &[Waiting]) -> bool {
        let toast = {
            let mut s = self.lock();
            let focus = s.focus.clone();
            s.policy.remind(waiting, Moment::now(), &focus)
        };
        match toast {
            Some(t) => {
                self.deliver(std::slice::from_ref(&t));
                true
            }
            None => false,
        }
    }

    /// Show the owner a test toast the way every other one is shown. Returns
    /// whether it was sent with a sound; fails when it could not be shown.
    pub fn test(&self, title: &str, body: &str) -> NotifyResult<bool> {
        {
            let mut s = self.lock();
            if !s.policy.prefs().enabled {
                return Err(NotifyError::InvalidPrefs(
                    "desktop notifications are switched off".into(),
                ));
            }
            // Asked for by hand: it sounds however recent the last one is.
            s.sound.reset();
        }
        let toast = self.with_sound(&format::test(title, body));
        self.sink.show(&toast)?;
        Ok(toast.sound)
    }

    /// `toast` with its sound decided for this moment.
    fn with_sound(&self, toast: &Toast) -> Toast {
        let mut s = self.lock();
        let prefs = s.policy.prefs().clone();
        let sound = s.sound.admit(toast, &prefs, Moment::now());
        Toast {
            sound,
            ..toast.clone()
        }
    }

    fn deliver(&self, toasts: &[Toast]) {
        let toasts: Vec<Toast> = toasts.iter().map(|t| self.with_sound(t)).collect();
        for (toast, e) in deliver_all(self.sink.as_ref(), &toasts) {
            tracing::warn!(error = %e, kind = ?toast.kind, "a desktop notification could not be shown");
        }
    }

    /// Offer digest items that are new since the last call, retract the
    /// ones that went away, flush, and suggest the taskbar badge.
    pub async fn refresh(&self, core: &AppCore) {
        match core
            .digest
            .needs_attention(
                aai_digest::OWNER,
                aai_core::now(),
                &AttentionOptions::default(),
            )
            .await
        {
            Ok(items) => {
                // Remind first: an old item seen for the first time (after
                // a restart) then raises one "still waiting" toast, not two.
                self.remind(&waiting_from_attention(&items));
                self.sync_attention(&items);
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not read the needs-attention list for notifications")
            }
        }
        self.offer_spend_warnings(core).await;
        self.flush();
        match core
            .digest
            .badges(aai_digest::OWNER, &BadgeOptions::default())
            .await
        {
            Ok(b) => {
                let badge = badge_suggestion(
                    b.waiting_on_you.count,
                    b.waiting_on_you.capped,
                    core.is_stopped(),
                );
                let changed = self.lock().badge.as_ref() != Some(&badge);
                if changed {
                    if let Err(e) = self.sink.set_badge(&badge) {
                        tracing::warn!(error = %e, "the taskbar badge could not be set");
                    }
                    self.lock().badge = Some(badge);
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not count waiting items for the badge"),
        }
    }

    /// Spend warnings (70% and 85% of a money cap) not told yet. Each is
    /// marked as told when read, so it is offered once per threshold and period.
    async fn offer_spend_warnings(&self, core: &AppCore) {
        match core.budget.spend_warnings_to_notify().await {
            Ok(warnings) => {
                for w in &warnings {
                    self.offer(spend_warning_candidate(w));
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not read spend warnings for notifications"),
        }
    }

    fn sync_attention(&self, items: &[AttentionItem]) {
        let now: BTreeSet<(NotifyKind, String, String)> = items
            .iter()
            .filter_map(|i| {
                let c = candidate_from_attention(i)?;
                Some((c.kind, c.subject_id, c.title))
            })
            .collect();
        let (fresh, gone) = {
            let mut s = self.lock();
            let keys: BTreeSet<(NotifyKind, String)> =
                now.iter().map(|(k, id, _)| (*k, id.clone())).collect();
            let gone: Vec<(NotifyKind, String)> = s.seen.difference(&keys).cloned().collect();
            let fresh: Vec<Candidate> = now
                .iter()
                .filter(|(k, id, _)| !s.seen.contains(&(*k, id.clone())))
                .filter(|(k, id, _)| !s.policy.was_told(*k, id))
                .map(|(k, id, title)| Candidate::new(*k, id.clone(), title.clone()))
                .collect();
            s.seen = keys;
            (fresh, gone)
        };
        for (kind, id) in gone {
            self.retract(kind, &id);
        }
        for c in fresh {
            self.offer(c);
        }
    }
}

/// A comms delivery as a toast candidate. Kinds the digest poll covers are skipped.
pub fn candidate_from_delivery(d: &Delivery) -> Option<Candidate> {
    let n = &d.notification;
    let kind = NotifyKind::from_comms_kind(n.kind.as_str())?;
    if FROM_DIGEST.contains(&kind) {
        return None;
    }
    let e = &n.entities;
    let subject = e
        .task
        .map(|t| t.to_string())
        .or_else(|| e.project.map(|p| p.to_string()))
        .or_else(|| e.employee.map(|p| p.to_string()))
        .unwrap_or_else(|| n.id.to_string());
    Some(Candidate::new(kind, subject, n.title.clone()))
}

/// A reminder that an automation still waits for the owner. `None` for the
/// first ask: the digest poll reports that one.
pub fn reminder_candidate(e: &Event) -> Option<Candidate> {
    let text = |key: &str| e.payload.get(key).and_then(|v| v.as_str());
    if e.payload.get("reminders").and_then(|v| v.as_u64())? == 0 {
        return None;
    }
    Some(Candidate::new(
        NotifyKind::AutomationApproval,
        text("workflow_run_id")?,
        text("workflow_name").unwrap_or_default(),
    ))
}

/// A spend warning as a toast candidate, one subject per cap, period and threshold.
pub fn spend_warning_candidate(w: &SpendWarning) -> Candidate {
    Candidate::new(
        NotifyKind::BudgetIncident,
        format!(
            "spend-warning:{}:{}:{}",
            w.cap.id,
            w.span.start.timestamp(),
            w.threshold
        ),
        w.message(),
    )
}

/// A digest "needs attention" item as a toast candidate.
pub fn candidate_from_attention(item: &AttentionItem) -> Option<Candidate> {
    let kind = serde_json::to_value(item.kind).ok()?;
    let kind = NotifyKind::from_attention_kind(kind.as_str()?)?;
    Some(Candidate::new(
        kind,
        item.link.id.clone(),
        item.title.clone(),
    ))
}

/// The digest's attention items as what still waits, with since when.
pub fn waiting_from_attention(items: &[AttentionItem]) -> Vec<Waiting> {
    items
        .iter()
        .filter_map(|i| Some(Waiting::new(candidate_from_attention(i)?, i.since)))
        .collect()
}

/// The screen named by the frontend's `notify_focus(screen, id)`.
pub fn focus_link(screen: &str, id: Option<&str>) -> Option<DeepLink> {
    let screen: Screen = serde_json::from_value(serde_json::Value::String(screen.into())).ok()?;
    Some(DeepLink::new(screen, id))
}

impl AppCore {
    /// Feed `notifier` until the bus closes: comms deliveries and the
    /// emergency stop at once, the digest and held toasts every `every`.
    pub fn spawn_desktop_notifier(
        &self,
        notifier: DesktopNotifier,
        every: Duration,
    ) -> tokio::task::JoinHandle<()> {
        let core = self.clone();
        let mut deliveries = self.notifications.subscribe();
        let mut bus = self.bus.subscribe();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every.max(Duration::from_secs(1)));
            loop {
                tokio::select! {
                    d = deliveries.recv() => match d {
                        Ok(d) => {
                            if let Some(c) = candidate_from_delivery(&d) {
                                notifier.offer(c);
                            }
                        }
                        Err(RecvError::Lagged(n)) => tracing::warn!(missed = n, "desktop notifications missed deliveries"),
                        Err(RecvError::Closed) => break,
                    },
                    e = bus.recv() => match e {
                        Ok(e) if e.kind == EventKind::EmergencyStop => {
                            notifier.offer(Candidate::new(NotifyKind::EmergencyStop, ESTOP_SUBJECT, "Emergency stop engaged"));
                        }
                        Ok(e) if e.kind == EventKind::WorkflowNeedsApproval => {
                            if let Some(c) = reminder_candidate(&e) {
                                notifier.offer(c);
                            }
                        }
                        Ok(e) if e.kind == EventKind::EmergencyResume => {
                            notifier.retract(NotifyKind::EmergencyStop, ESTOP_SUBJECT);
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(n)) => tracing::warn!(missed = n, "desktop notifications missed events"),
                        Err(RecvError::Closed) => break,
                    },
                    _ = tick.tick() => notifier.refresh(&core).await,
                }
            }
        })
    }
}
