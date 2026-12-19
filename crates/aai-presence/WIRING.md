# Wiring aai-presence into the desktop app

**Status (v0.1.1): wired.** `AppState.presence` is built in `setup`
(`commands::presence::start`), fed by `commands::presence::spawn_presence_feed`,
updated at once on lock (`OwnerSession::set_locked`) and emergency stop
(`commands/system.rs`), and shut down on Exit. The four commands below are in
`commands/presence.rs`; the section is mounted in Settings, and the first-run
choice saves `enabled` through `presence_settings_set`. Not done: the
repository name in Detailed mode (`repository` stays `None`).

The steps, as they were planned: The settings screen part is in
`apps/desktop/src/features/discord-presence/README.md`.

Storage: the settings live in the existing `settings` table under
`presence.discord` (`aai_presence::SETTINGS_KEY`). **No migration.**

## 1. Dependency

`crates/aai-app/Cargo.toml` (or `apps/desktop/src-tauri/Cargo.toml` if the
service is held by `AppState` only):

```toml
aai-presence.workspace = true          # in aai-app
aai-presence = { path = "../../../crates/aai-presence" }   # in src-tauri
```

## 2. The service: held by `AppState`, started in `setup`

The lock state lives in the command layer (`OwnerSession`), so the handle
belongs in `apps/desktop/src-tauri/src/state.rs`:

```rust
pub struct AppState {
    // ...
    /// Discord Rich Presence. Cleared and closed on Exit.
    pub presence: aai_presence::PresenceHandle,
}
```

Build it where `AppState` is built in `src-tauri/src/lib.rs`, inside the
existing `tauri::async_runtime::block_on` (it needs the database):

```rust
let presence_settings = match aai_presence::load_settings(&core.db).await {
    Ok(s) => s,
    Err(e) => {
        // A stored value that does not parse: say so, show nothing.
        tracing::warn!(error = %e, "Discord presence settings could not be read; presence is off");
        aai_presence::PresenceSettings { enabled: false, ..Default::default() }
    }
};
let initial = aai_presence::PresenceState {
    locked: owner.is_locked(),
    stopped: core.is_stopped(),
    session_started: Some(chrono::Utc::now().timestamp()),
    ..Default::default()
};
let (presence, presence_task) = aai_presence::service(
    aai_presence::IpcConnector,
    aai_presence::ServiceConfig::default(),   // application id 1577250438200434739
    presence_settings,
    initial,
);
tauri::async_runtime::spawn(presence_task);
```

## 3. Background task: keep the state current

Spawn once in `setup`, after `AppState` is managed (it needs `AppHandle` for
the lock state):

```rust
fn spawn_presence_feed(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut bus = app.state::<AppState>().core.bus.subscribe();
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                r = bus.recv() => if matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed)) { break },
            }
            let Some(state) = app.try_state::<AppState>() else { break };
            let snapshot = presence_state(&state).await;
            state.presence.set_state(snapshot);
        }
    });
}

async fn presence_state(state: &AppState) -> aai_presence::PresenceState {
    let core = &state.core;
    let running = core.work_running();
    let mut snapshot = aai_presence::PresenceState {
        locked: state.owner.is_locked(),
        stopped: core.is_stopped(),
        working_employees: running.iter().filter_map(|w| w.employee_id).collect::<std::collections::HashSet<_>>().len() as u32,
        session_started: state.presence.state().session_started,
        ..Default::default()
    };
    if snapshot.locked {
        return snapshot; // nothing else is read while locked
    }
    // The company with the most work running, and that work's newest task.
    if let Some(company_id) = busiest_company(&running) {
        snapshot.company = core.org.company(company_id).await.ok().map(|c| c.name);
        if let Some(w) = running.iter().rev().find(|w| w.company_id == company_id) {
            if let Ok(task) = core.tasks.get(w.task_id).await {
                // TaskCategory serialises snake_case; never pass the title or description.
                let category = serde_json::to_value(task.category).ok().and_then(|v| v.as_str().map(str::to_owned));
                snapshot.focus = category.map(|c| aai_presence::Focus::from_task_category(&c));
                // A review or CI-fix job can set Focus::ReviewingPullRequest / Focus::FixingCi instead.
                // Repository: the git repository's *name* (e.g. "AmericasM" or "Vonsek/AmericasM"),
                // never its local path. The builder drops anything that is not a plain name.
                snapshot.repository = repository_name_for(core, &task).await;
            }
        }
    } else if let Some(c) = core.org.list_companies().await.ok().and_then(|cs| cs.into_iter().next()) {
        snapshot.company = Some(c.name);
    }
    snapshot
}
```

`busiest_company` counts `ActiveWork::company_id`; `repository_name_for`
looks up the task's project repository in `aai-git` / `aai-reposync` and
returns its `owner/name`. Use whatever the real method names are at wiring
time; only the shape above matters. Only these values may be passed in:
counts, the company name, a `Focus`, a repository name and the session start.

Also call `refresh` right away (not only on the 10 s tick) when:

- the app locks: in `OwnerSession::set_locked(true)` (or where
  `SESSION_LOCKED_EVENT` is emitted) call
  `state.presence.update_state(|s| { s.locked = true; s.company = None; s.repository = None; s.focus = None; })`.
  The service sends a lock change at once, bypassing the 15 s throttle;
- `set_emergency_stop` changes: `state.presence.update_state(|s| s.stopped = stop)`.

## 4. Shutdown

In the `tauri::RunEvent::Exit` handler in `src-tauri/src/lib.rs`, next to
`stop_automation`:

```rust
state.presence.shutdown().await;   // clears the presence, closes the pipe (at most 3 s)
```

## 5. Commands

New file `src-tauri/src/commands/presence.rs`. Register the four commands in
the handler list in `lib.rs`, add them to `commands.list` and to
`capabilities/default.json` (`allow-presence-...`), as for the other commands.
None of them is needed on the lock screen, so `gate.rs` stays as it is.

| Command | Args | Returns | Does |
|---|---|---|---|
| `presence_settings_get` | – | `PresenceSettings` | `aai_presence::load_settings(&core.db)` |
| `presence_settings_set` | `settings: PresenceSettings` | `()` | `save_settings(&core.db, &settings)` then `state.presence.set_settings(settings)`; publish the existing `SettingsChanged` event with `payload.subsystem = "presence"` |
| `presence_status` | – | `PresenceStatus` | `state.presence.status()` |
| `presence_preview` | `settings: PresenceSettings` | `Option<Activity>` | `state.presence.preview(&settings)` |

```rust
#[tauri::command]
pub async fn presence_settings_set(state: State<'_, AppState>, settings: aai_presence::PresenceSettings) -> ApiResult<()> {
    aai_presence::save_settings(&state.core.db, &settings).await.map_err(|e| CoreError::Internal(e.to_string()))?;
    state.presence.set_settings(settings);
    Ok(())
}
```

## 6. Front end

1. Add `lib/api-presence.ts` with a module-level adapter:

   ```ts
   import type { DiscordPresenceApi } from "@/features/discord-presence/types";
   export const presenceApi: DiscordPresenceApi = {
     getSettings: () => call("presence_settings_get"),
     saveSettings: (settings) => call("presence_settings_set", { settings }),
     status: () => call("presence_status"),
     preview: (settings) => call("presence_preview", { settings }),
   };
   ```

2. In `features/settings/SettingsPage.tsx`, after `<AppLockPanel />`, add the
   one line:

   ```tsx
   <DiscordPresenceSettings api={presenceApi} />
   ```

   with `import { DiscordPresenceSettings } from "@/features/discord-presence/DiscordPresenceSettings";`
   and `import { presenceApi } from "@/lib/api-presence";`.

3. Add the search keywords "discord rich presence status activity" to the
   `settings` entry in `app/nav.ts`.

## 7. Developer Portal (owner, once)

Upload `docs/assets/discord/americanai_logo.png`, `working.png` and `idle.png`
under Rich Presence > Art Assets with the keys `americanai_logo`, `working`
and `idle`. See `docs/integrations/DISCORD_PRESENCE.md`.
