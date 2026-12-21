//! Discord Rich Presence (aai-presence, WIRING.md). The service is held by
//! `AppState`; these commands read and change the owner's sharing choices.
//! Presence can always be turned off (`enabled: false`): the service then
//! clears what Discord shows and stops talking to it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_core::{CoreError, Event, EventKind};
use aai_presence::{Activity, Focus, PresenceSettings, PresenceState, PresenceStatus};
use aai_security::Action;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use tauri::{AppHandle, Manager, State};

fn storage(e: aai_presence::PresenceError) -> CoreError {
    CoreError::Internal(format!("Discord presence settings: {e}"))
}

#[tauri::command]
pub async fn presence_settings_get(state: State<'_, AppState>) -> ApiResult<PresenceSettings> {
    aai_presence::load_settings(&state.signed_in().await?.db)
        .await
        .map_err(|e| storage(e).into())
}

/// Save and apply at once. Turning presence off clears it on Discord.
#[tauri::command]
pub async fn presence_settings_set(
    state: State<'_, AppState>,
    settings: PresenceSettings,
) -> ApiResult<PresenceSettings> {
    aai_presence::save_settings(
        &state.app_action(Action::SettingsChange).await?.db,
        &settings,
    )
    .await
    .map_err(storage)?;
    state.presence.set_settings(settings.clone());
    state.core.bus.publish(Event::new(
        EventKind::SettingsChanged,
        "Discord presence settings updated",
        json!({ "subsystem": "presence", "enabled": settings.enabled }),
    ));
    Ok(settings)
}

#[tauri::command]
pub async fn presence_status(state: State<'_, AppState>) -> ApiResult<PresenceStatus> {
    state.signed_in().await?;
    Ok(state.presence.status())
}

/// What Discord would show with these settings now; `None`: nothing.
#[tauri::command]
pub async fn presence_preview(
    state: State<'_, AppState>,
    settings: PresenceSettings,
) -> ApiResult<Option<Activity>> {
    state.signed_in().await?;
    Ok(state.presence.preview(&settings))
}

/// Build the service from the stored settings and start it. A stored value
/// that does not parse turns presence off (and says so in the log) rather
/// than sharing with defaults the owner never chose.
pub fn start(core: &aai_app::AppCore, locked: bool) -> aai_presence::PresenceHandle {
    let settings = match tauri::async_runtime::block_on(aai_presence::load_settings(&core.db)) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "Discord presence settings could not be read; presence is off");
            PresenceSettings {
                enabled: false,
                ..Default::default()
            }
        }
    };
    let initial = PresenceState {
        locked,
        stopped: core.is_stopped(),
        session_started: Some(chrono::Utc::now().timestamp()),
        ..Default::default()
    };
    let (handle, task) = aai_presence::service(
        aai_presence::IpcConnector,
        aai_presence::ServiceConfig::default(),
        settings,
        initial,
    );
    tauri::async_runtime::spawn(task);
    handle
}

/// Keeps the presence state current: every 10 s and on every app event.
/// Only counts, the company name and a task category reach the service;
/// never task text, prompts or paths.
pub fn spawn_presence_feed(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        let mut bus = state.core.bus.subscribe();
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                r = bus.recv() => {
                    if matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        break;
                    }
                }
            }
            let snapshot = presence_state(&state).await;
            state.presence.set_state(snapshot);
        }
    });
}

async fn presence_state(state: &AppState) -> PresenceState {
    let core = &state.core;
    let running = core.work_running();
    let mut snapshot = PresenceState {
        locked: state.owner.is_locked(),
        stopped: core.is_stopped(),
        working_employees: running
            .iter()
            .filter_map(|w| w.employee_id)
            .collect::<HashSet<_>>()
            .len() as u32,
        session_started: state.presence.state().session_started,
        ..Default::default()
    };
    if snapshot.locked {
        return snapshot; // nothing else is read while locked
    }
    let mut per_company: HashMap<_, usize> = HashMap::new();
    for w in &running {
        *per_company.entry(w.company_id).or_default() += 1;
    }
    if let Some((&company_id, _)) = per_company.iter().max_by_key(|(_, n)| **n) {
        snapshot.company = core.org.get_company(company_id).await.ok().map(|c| c.name);
        if let Some(w) = running.iter().rev().find(|w| w.company_id == company_id)
            && let Ok(task) = core.tasks.get_task(w.task_id).await
        {
            // TaskCategory serialises snake_case; the title is never passed.
            snapshot.focus = serde_json::to_value(task.category)
                .ok()
                .and_then(|v| v.as_str().map(Focus::from_task_category));
        }
    } else if let Ok(companies) = core.org.list_companies().await {
        snapshot.company = companies.into_iter().next().map(|c| c.name);
    }
    snapshot
}
