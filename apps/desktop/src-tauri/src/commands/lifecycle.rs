//! Closing the window, the background and keeping the computer awake. Thin
//! wrappers over [`crate::lifecycle`].
//!
//! `lifecycle_status`, `lifecycle_close` and `lifecycle_texts_set` also work
//! on the lock screen (gate.rs): closing the app must stay possible there.
//! While locked no names are given and no choice is remembered.

use crate::error::ApiResult;
use crate::lifecycle::awake::AwakeState;
use crate::lifecycle::close::OnClose;
use crate::lifecycle::tray::TrayTexts;
use crate::lifecycle::{self, Lifecycle, LifecyclePrefs};
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_app::quit::WorkingNow;
use aai_core::{CoreError, Event, EventKind};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, State};

#[derive(Debug, Clone, Serialize)]
pub struct LifecycleStatus {
    pub prefs: LifecyclePrefs,
    /// Who is working on what. Empty while the app is locked; see `working_count`.
    pub working: Vec<WorkingNow>,
    pub working_count: usize,
    /// Chat replies being written.
    pub generating: usize,
    pub awake: AwakeState,
    pub background: bool,
    pub locked: bool,
}

#[tauri::command]
pub async fn lifecycle_status(
    state: State<'_, AppState>,
    lifecycle: State<'_, Lifecycle>,
) -> ApiResult<LifecycleStatus> {
    Ok(status(&state, &lifecycle).await)
}

async fn status(state: &AppState, lifecycle: &Lifecycle) -> LifecycleStatus {
    let locked = state.owner.is_locked();
    let snapshot = lifecycle.snapshot();
    LifecycleStatus {
        prefs: lifecycle.prefs(),
        working: if locked {
            Vec::new()
        } else {
            state.core.working_now().await
        },
        working_count: state.core.work_running().len(),
        generating: state.core.active_turns(),
        awake: snapshot.awake,
        background: snapshot.background,
        locked,
    }
}

#[tauri::command]
pub async fn lifecycle_prefs_set(
    state: State<'_, AppState>,
    lifecycle: State<'_, Lifecycle>,
    prefs: LifecyclePrefs,
) -> ApiResult<LifecycleStatus> {
    set_prefs(&state, &lifecycle, prefs).await?;
    Ok(status(&state, &lifecycle).await)
}

/// Changing a setting needs the signed-in owner and is audited.
async fn set_prefs(
    state: &AppState,
    lifecycle: &Lifecycle,
    prefs: LifecyclePrefs,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    let before = lifecycle.prefs();
    if before == prefs {
        return Ok(());
    }
    lifecycle::save_prefs(&state.core, lifecycle, prefs).await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("app.lifecycle.set", "app")
                .details(json!({ "before": before, "after": prefs })),
        )
        .await;
    state.core.bus.publish(Event::new(
        EventKind::SettingsChanged,
        "Closing and keep-awake settings updated",
        json!({ "subsystem": "lifecycle" }),
    ));
    Ok(())
}

/// The owner's answer to the close question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseChoice {
    /// Not an answer yet: the question is on the screen.
    Seen,
    /// Stay in the app.
    Cancel,
    Background,
    StopAndQuit,
    /// Quit although a step is still under way. The next start continues
    /// from the last finished step, as after a crash.
    QuitNow,
}

impl CloseChoice {
    /// What ticking "remember" with this answer keeps, if anything.
    fn remembered(self) -> Option<OnClose> {
        match self {
            Self::Background => Some(OnClose::Background),
            Self::StopAndQuit => Some(OnClose::StopAndQuit),
            Self::Seen | Self::Cancel | Self::QuitNow => None,
        }
    }
}

#[tauri::command]
pub async fn lifecycle_close(
    app: AppHandle,
    state: State<'_, AppState>,
    lifecycle: State<'_, Lifecycle>,
    choice: CloseChoice,
    remember: bool,
) -> ApiResult<()> {
    if remember && let Some(on_close) = choice.remembered() {
        let prefs = LifecyclePrefs {
            on_close,
            ..lifecycle.prefs()
        };
        set_prefs(&state, &lifecycle, prefs).await?;
    }
    match choice {
        CloseChoice::Seen => lifecycle.question_seen(),
        CloseChoice::Cancel => lifecycle.cancel_close(),
        CloseChoice::Background => lifecycle::go_background(&app).await?,
        CloseChoice::StopAndQuit => lifecycle::stop_and_quit(&app),
        CloseChoice::QuitNow => {
            tracing::warn!("quitting on the owner's word while a step was still under way");
            app.exit(0);
        }
    }
    Ok(())
}

/// The tray menu in the language of the window.
#[tauri::command]
pub fn lifecycle_texts_set(lifecycle: State<'_, Lifecycle>, texts: TrayTexts) -> ApiResult<()> {
    if !texts.valid() {
        return Err(
            CoreError::Invalid("a tray menu text is empty, too long or incomplete".into()).into(),
        );
    }
    lifecycle.set_texts(texts);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_background_and_stop_can_be_remembered() {
        assert_eq!(
            CloseChoice::Background.remembered(),
            Some(OnClose::Background)
        );
        assert_eq!(
            CloseChoice::StopAndQuit.remembered(),
            Some(OnClose::StopAndQuit)
        );
        for c in [CloseChoice::Seen, CloseChoice::Cancel, CloseChoice::QuitNow] {
            assert_eq!(c.remembered(), None, "{c:?}");
        }
    }
}
