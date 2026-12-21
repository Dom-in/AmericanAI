//! Closing the window, working in the background and keeping the computer
//! awake (v0.1.2).
//!
//! * The close button with nothing running closes the app, as before. While
//!   employees work (or a chat reply is being written) it asks: keep working
//!   behind the tray icon, stop the work and quit, or stay. See [`close`].
//! * In the background the window is hidden and a tray icon is shown with the
//!   number working, pause, emergency stop and quit. The window is never
//!   hidden without the icon. See [`tray`].
//! * With "keep this computer awake" on, Windows is asked not to sleep while
//!   work runs on mains power. See [`awake`] and [`power`].
//! * A second start shows the running app's window. See [`instance`].
//!
//! Every tray and window call runs on the main thread ([`on_main`]): they
//! wait for it anyway, so holding [`Lifecycle::tray`] elsewhere could lock up.

pub mod awake;
pub mod close;
pub mod instance;
pub mod power;
pub mod tray;

use crate::commands::{pauses, system};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::AppCore;
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_org::PauseScope;
use awake::{AwakeState, KeepAwake};
use close::{Asked, CloseStep, OnClose};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tray::{Tray, TrayFacts, TrayTexts};

/// Webview event: show the close question, or how stopping is going
/// (payload: [`ClosePhase`]).
pub const CLOSE_EVENT: &str = "aai://close";
/// Webview event: the status changed; read `lifecycle_status` again.
pub const STATUS_EVENT: &str = "aai://lifecycle";
/// Webview event: something chosen from the tray failed (payload: [`ApiError`]).
pub const PROBLEM_EVENT: &str = "aai://lifecycle-problem";

/// How long stopping may take before the owner is asked again.
const STOP_WAIT: Duration = Duration::from_secs(30);
/// How often mains power and the work are looked at between app events.
const CHECK_EVERY: Duration = Duration::from_secs(5);
const PREFS_KEY: &str = "app.lifecycle";

/// Settings: what closing does, and keeping the computer awake. Kept in the
/// settings table as JSON; nothing is remembered unless the owner chose it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LifecyclePrefs {
    pub on_close: OnClose,
    pub keep_awake: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosePhase {
    Ask,
    Stopping,
    /// [`STOP_WAIT`] is over and a step is still under way.
    StillWorking,
    StopFailed,
}

/// The state worth telling the window about. Counts only, never names: it
/// is also compared while the app is locked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub working: usize,
    pub generating: usize,
    pub awake: AwakeState,
    pub background: bool,
    pub paused_from_tray: bool,
}

#[derive(Default)]
struct Closing {
    asked_at: Option<Instant>,
    seen: bool,
}

pub struct Lifecycle {
    prefs: Mutex<LifecyclePrefs>,
    closing: Mutex<Closing>,
    /// [`AppCore::stop_all_work`] is under way for quitting.
    stopping: AtomicBool,
    /// Quit once that has finished (cleared by Cancel).
    quit_when_stopped: AtomicBool,
    /// Quit then even if a step is still under way.
    quit_regardless: AtomicBool,
    background: AtomicBool,
    texts: Mutex<TrayTexts>,
    /// Main thread only.
    tray: Mutex<Option<Tray>>,
    awake: Mutex<KeepAwake<power::SystemPower>>,
    /// Companies paused from the tray menu, which "Continue" resumes.
    paused_here: Mutex<Vec<CompanyId>>,
    last: Mutex<Snapshot>,
    changed: tokio::sync::Notify,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing a panicking holder could break.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Lifecycle {
    fn new(prefs: LifecyclePrefs) -> Self {
        Self {
            prefs: Mutex::new(prefs),
            closing: Mutex::default(),
            stopping: AtomicBool::new(false),
            quit_when_stopped: AtomicBool::new(false),
            quit_regardless: AtomicBool::new(false),
            background: AtomicBool::new(false),
            texts: Mutex::default(),
            tray: Mutex::default(),
            awake: Mutex::new(KeepAwake::new(power::SystemPower::default())),
            paused_here: Mutex::default(),
            last: Mutex::default(),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub fn prefs(&self) -> LifecyclePrefs {
        *lock(&self.prefs)
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.last).clone()
    }

    /// The window shows the question.
    pub fn question_seen(&self) {
        lock(&self.closing).seen = true;
    }

    /// The owner stays: forget the question, and do not quit when the work
    /// that was already asked to stop has ended.
    pub fn cancel_close(&self) {
        *lock(&self.closing) = Closing::default();
        self.quit_when_stopped.store(false, Ordering::SeqCst);
        self.quit_regardless.store(false, Ordering::SeqCst);
    }

    pub fn set_texts(&self, texts: TrayTexts) {
        *lock(&self.texts) = texts;
        self.changed.notify_one();
    }

    fn asked(&self) -> Option<Asked> {
        let c = lock(&self.closing);
        c.asked_at.map(|at| Asked {
            ago: at.elapsed(),
            seen: c.seen,
        })
    }
}

/// The stored preferences. Unreadable ones are logged and read as the
/// defaults: ask on close, and let the computer sleep.
pub async fn load_prefs(core: &AppCore) -> LifecyclePrefs {
    match core.db.settings().get(PREFS_KEY).await {
        Ok(p) => p.unwrap_or_default(),
        Err(e) => {
            tracing::warn!(error = %e, "the close and keep-awake settings could not be read; using the defaults");
            LifecyclePrefs::default()
        }
    }
}

pub async fn save_prefs(
    core: &AppCore,
    lifecycle: &Lifecycle,
    prefs: LifecyclePrefs,
) -> ApiResult<()> {
    core.db
        .settings()
        .set(PREFS_KEY, &prefs)
        .await
        .map_err(CoreError::from)?;
    *lock(&lifecycle.prefs) = prefs;
    lifecycle.changed.notify_one();
    Ok(())
}

/// Read the settings and start following the work. After `AppState` is managed.
pub fn start(app: &AppHandle) {
    let prefs = {
        let state = app.state::<AppState>();
        tauri::async_runtime::block_on(load_prefs(&state.core))
    };
    app.manage(Lifecycle::new(prefs));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut bus = app.state::<AppState>().core.bus.subscribe();
        let mut tick = tokio::time::interval(CHECK_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let lifecycle = app.state::<Lifecycle>();
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                _ = lifecycle.changed.notified() => {}
                r = bus.recv() => {
                    if matches!(r, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        break;
                    }
                }
            }
            refresh(&app).await;
        }
    });
}

/// Bring the power request, the tray and the window's status in line.
async fn refresh(app: &AppHandle) {
    let state = app.state::<AppState>();
    let lifecycle = app.state::<Lifecycle>();
    let core = &state.core;
    let generating = core.active_turns();
    let moving = generating > 0 || !core.work_advancing().is_empty();
    let awake = lock(&lifecycle.awake).update(lifecycle.prefs().keep_awake, moving);
    let now = Snapshot {
        working: core.work_running().len(),
        generating,
        awake,
        background: lifecycle.background.load(Ordering::SeqCst),
        paused_from_tray: still_paused(core, &lifecycle).await,
    };
    let changed = {
        let mut last = lock(&lifecycle.last);
        let changed = *last != now;
        if changed {
            if let AwakeState::Failed { reason } = &now.awake
                && last.awake != now.awake
            {
                tracing::warn!(%reason, "Windows refused to keep the computer awake");
            }
            *last = now.clone();
        }
        changed
    };
    if changed && let Err(e) = app.emit(STATUS_EVENT, ()) {
        tracing::warn!(error = %e, "could not tell the window about the background state");
    }
    if now.background {
        let handle = app.clone();
        on_main(app, move || {
            if let Err(e) = update_tray(&handle) {
                tracing::warn!(error = %e, "could not update the tray menu");
            }
        });
    }
}

/// Whether a pause made from the tray is still in force (it may have been
/// lifted in the app).
async fn still_paused(core: &AppCore, lifecycle: &Lifecycle) -> bool {
    let companies = lock(&lifecycle.paused_here).clone();
    if companies.is_empty() {
        return false;
    }
    let mut lifted = Vec::new();
    for c in companies {
        match core.org.active_pauses(c).await {
            Ok(pauses) if !pauses.iter().any(|p| p.scope == PauseScope::Company(c)) => {
                lifted.push(c)
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(company = %c, error = %e, "could not read whether the company is still paused")
            }
        }
    }
    let mut held = lock(&lifecycle.paused_here);
    held.retain(|c| !lifted.contains(c));
    !held.is_empty()
}

/// Run `f` on the main thread (at once when already there).
fn on_main(app: &AppHandle, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = app.run_on_main_thread(f) {
        tracing::error!(error = %e, "the main thread did not take the window change");
    }
}

// ---- closing -----------------------------------------------------------

/// The window's close button (also Alt+F4 and the taskbar's Close).
pub fn close_requested(window: &tauri::Window, api: &tauri::CloseRequestApi) {
    let app = window.app_handle();
    let (Some(state), Some(lifecycle)) =
        (app.try_state::<AppState>(), app.try_state::<Lifecycle>())
    else {
        return; // not started yet: nothing can be running
    };
    let busy = !state.core.work_running().is_empty() || state.core.active_turns() > 0;
    let stopping = lifecycle.stopping.load(Ordering::SeqCst)
        && lifecycle.quit_when_stopped.load(Ordering::SeqCst);
    let step = close::on_close_request(
        busy,
        stopping,
        lifecycle.prefs().on_close,
        lifecycle.asked(),
    );
    tracing::info!(?step, "the window was asked to close");
    if step == CloseStep::CloseNow {
        return;
    }
    api.prevent_close();
    match step {
        CloseStep::CloseNow => {}
        CloseStep::Ask => ask(app, ClosePhase::Ask),
        CloseStep::ShowStopping => ask(app, ClosePhase::Stopping),
        CloseStep::StopAndQuit => stop_and_quit(app),
        CloseStep::StopAndQuitUnanswered => {
            tracing::warn!(
                "the window did not show the close question; stopping the work and quitting"
            );
            lifecycle.quit_regardless.store(true, Ordering::SeqCst);
            stop_and_quit(app);
        }
        CloseStep::Background => {
            if let Err(e) = enter_background(app) {
                tracing::error!(error = %e, "could not move to the background; asking instead");
                ask(app, ClosePhase::Ask);
            }
        }
    }
}

fn ask(app: &AppHandle, phase: ClosePhase) {
    let lifecycle = app.state::<Lifecycle>();
    {
        let mut c = lock(&lifecycle.closing);
        if c.asked_at.is_none() {
            c.asked_at = Some(Instant::now());
        }
    }
    if let Err(e) = app.emit(CLOSE_EVENT, phase) {
        tracing::error!(error = %e, "could not show the close question");
    }
}

/// Stop the work after its current step, then quit. When a step takes too
/// long the window comes back and says so; nothing is cut off by itself.
pub fn stop_and_quit(app: &AppHandle) {
    let lifecycle = app.state::<Lifecycle>();
    lifecycle.quit_when_stopped.store(true, Ordering::SeqCst);
    // Whoever quits has stopped talking to the app.
    if let Some(state) = app.try_state::<AppState>() {
        state.core.voice.close_microphone();
    }
    ask(app, ClosePhase::Stopping);
    if lifecycle.stopping.swap(true, Ordering::SeqCst) {
        return; // already stopping; it quits when done
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let lifecycle = app.state::<Lifecycle>();
        let result = {
            let state = app.state::<AppState>();
            state.core.stop_all_work(STOP_WAIT).await
        };
        lifecycle.stopping.store(false, Ordering::SeqCst);
        lifecycle.changed.notify_one();
        if !lifecycle.quit_when_stopped.swap(false, Ordering::SeqCst) {
            return; // the owner chose to stay
        }
        let regardless = lifecycle.quit_regardless.load(Ordering::SeqCst);
        let phase = match result {
            Ok(r) if r.finished() => return app.exit(0),
            Ok(r) => {
                tracing::warn!(
                    working = r.still_working.len(),
                    replying = r.still_replying,
                    "work had not stopped in time"
                );
                ClosePhase::StillWorking
            }
            Err(e) => {
                tracing::error!(error = %e, "the work could not be stopped");
                ClosePhase::StopFailed
            }
        };
        if regardless {
            return app.exit(0);
        }
        show_window(&app);
        ask(&app, phase);
    });
}

// ---- the background ----------------------------------------------------

/// Hide the window behind the tray icon.
pub async fn go_background(app: &AppHandle) -> ApiResult<()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    on_main(app, move || {
        // The receiver only goes away when the command was dropped.
        let _ = tx.send(enter_background(&handle).map_err(|e| e.to_string()));
    });
    match rx.await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(internal(format!("The tray icon could not be shown: {e}"))),
        Err(_) => Err(internal("The window did not answer.".into())),
    }
}

/// Main thread. Icon first, then the window: work never goes on unseen.
fn enter_background(app: &AppHandle) -> tauri::Result<()> {
    let lifecycle = app.state::<Lifecycle>();
    let window = app
        .get_webview_window("main")
        .ok_or(tauri::Error::WindowNotFound)?;
    {
        let mut slot = lock(&lifecycle.tray);
        if slot.is_none() {
            *slot = Some(Tray::create(app)?);
        }
    }
    update_tray(app)?;
    set_tray_visible(&lifecycle, true)?;
    if let Err(e) = window.hide() {
        if let Err(e) = set_tray_visible(&lifecycle, false) {
            tracing::warn!(error = %e, "the tray icon could not be hidden again");
        }
        return Err(e);
    }
    lifecycle.cancel_close();
    lifecycle.background.store(true, Ordering::SeqCst);
    in_sight(app, false);
    lifecycle.changed.notify_one();
    tracing::info!("working in the background; the tray icon is shown");
    Ok(())
}

/// The microphone is open only while the owner can see the window, which says so.
fn in_sight(app: &AppHandle, in_sight: bool) {
    if let Some(state) = app.try_state::<AppState>() {
        voice_in_sight(&state.core, in_sight);
    }
}

fn voice_in_sight(core: &AppCore, in_sight: bool) {
    core.voice.set_in_sight(in_sight);
}

/// Minimised or brought back. The other way out of sight is [`enter_background`].
pub fn window_resized(window: &tauri::Window) {
    let minimized = window.is_minimized().unwrap_or(false);
    if minimized || window.is_visible().unwrap_or(false) {
        in_sight(window.app_handle(), !minimized);
    }
}

fn set_tray_visible(lifecycle: &Lifecycle, visible: bool) -> tauri::Result<()> {
    match lock(&lifecycle.tray).as_ref() {
        Some(tray) => tray.set_visible(visible),
        None => Ok(()),
    }
}

/// Main thread.
fn update_tray(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    let lifecycle = app.state::<Lifecycle>();
    let facts = TrayFacts {
        working: state.core.work_running().len() + state.core.active_turns(),
        stopped: state.core.is_stopped(),
        paused: !lock(&lifecycle.paused_here).is_empty(),
        locked: state.owner.is_locked(),
    };
    let texts = lock(&lifecycle.texts).clone();
    match lock(&lifecycle.tray).as_mut() {
        Some(tray) => tray.update(facts, &texts),
        None => Ok(()),
    }
}

/// Bring the window back and put the tray icon away. With the app lock on
/// the window shows the lock screen.
pub fn show_window(app: &AppHandle) {
    let handle = app.clone();
    on_main(app, move || {
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        let shown = window
            .show()
            .and_then(|()| window.unminimize())
            .and_then(|()| window.set_focus());
        if let Err(e) = shown {
            tracing::error!(error = %e, "the window could not be brought to the front");
        }
        // Keep the icon if the window did not come back.
        if !window.is_visible().unwrap_or(false) {
            return;
        }
        let Some(lifecycle) = handle.try_state::<Lifecycle>() else {
            return;
        };
        if let Err(e) = set_tray_visible(&lifecycle, false) {
            tracing::warn!(error = %e, "the tray icon could not be hidden");
        }
        lifecycle.background.store(false, Ordering::SeqCst);
        in_sight(&handle, true);
        lifecycle.changed.notify_one();
    });
}

/// Tray: Quit. With work running this is "Stop the work and quit".
pub fn quit_from_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.core.work_running().is_empty() && state.core.active_turns() == 0 {
        app.exit(0);
    } else {
        stop_and_quit(app);
    }
}

/// Tray: Emergency stop. At once and also while locked, as in the window.
pub fn emergency_stop(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = {
            let state = app.state::<AppState>();
            system::engage_stop(&state, "engaged from the tray menu").await
        };
        // The window says that the stop is not saved yet (it reads the state).
        if !result.saved {
            show_window(&app);
        }
        app.state::<Lifecycle>().changed.notify_one();
    });
}

/// Tray: pause every company, or continue the ones paused here. A company
/// the owner had already paused stays as it is.
pub fn toggle_pause(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = pause_or_continue(&app).await {
            report(&app, e);
        }
        app.state::<Lifecycle>().changed.notify_one();
    });
}

async fn pause_or_continue(app: &AppHandle) -> ApiResult<()> {
    let state = app.state::<AppState>();
    let lifecycle = app.state::<Lifecycle>();
    let reason = lock(&lifecycle.texts).pause_reason.clone();
    let paused = lock(&lifecycle.paused_here).clone();
    let resuming = !paused.is_empty();
    let companies = if resuming {
        paused
    } else {
        let all = state.core.org.list_companies().await;
        all.map_err(CoreError::from)?.iter().map(|c| c.id).collect()
    };
    let mut failed = None;
    for c in companies {
        let scope = PauseScope::Company(c);
        let result = if resuming {
            pauses::resume_scope(&state, scope, &reason).await.map(drop)
        } else {
            pauses::pause_scope(&state, scope, &reason).await.map(drop)
        };
        match result {
            Ok(()) if resuming => lock(&lifecycle.paused_here).retain(|p| *p != c),
            Ok(()) => lock(&lifecycle.paused_here).push(c),
            // Already the way it should be.
            Err(e) if e.code == "conflict" => {
                tracing::info!(company = %c, reason = %e.message, "the pause was left as it is")
            }
            Err(e) => failed = Some(e),
        }
    }
    failed.map_or(Ok(()), Err)
}

/// A tray action failed: show the window with the reason.
fn report(app: &AppHandle, error: ApiError) {
    tracing::error!(code = error.code, message = %error.message, "a tray action failed");
    show_window(app);
    if let Err(e) = app.emit(PROBLEM_EVENT, error) {
        tracing::error!(error = %e, "could not show why the tray action failed");
    }
}

fn internal(message: String) -> ApiError {
    CoreError::Internal(message).into()
}

/// The app is closing: take back the power request and the tray icon.
pub fn before_exit(app: &AppHandle) {
    let Some(lifecycle) = app.try_state::<Lifecycle>() else {
        return;
    };
    lock(&lifecycle.awake).finish();
    if let Err(e) = set_tray_visible(&lifecycle, false) {
        tracing::warn!(error = %e, "the tray icon could not be hidden");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_choices_are_kept_and_nothing_is_on_by_default() {
        let core = AppCore::open_in_memory().await.unwrap();
        let first = load_prefs(&core).await;
        assert_eq!(first.on_close, OnClose::Ask);
        assert!(!first.keep_awake);

        let lifecycle = Lifecycle::new(first);
        let chosen = LifecyclePrefs {
            on_close: OnClose::Background,
            keep_awake: true,
        };
        save_prefs(&core, &lifecycle, chosen).await.unwrap();
        assert_eq!(lifecycle.prefs(), chosen);
        assert_eq!(load_prefs(&core).await, chosen);
        // A document from a build without one of the fields.
        let old: LifecyclePrefs = serde_json::from_str(r#"{"keep_awake":true}"#).unwrap();
        assert_eq!(old.on_close, OnClose::Ask);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_microphone_does_not_open_behind_the_tray_icon() {
        use aai_app::voice::VoiceProblem;
        let core = AppCore::open_in_memory().await.unwrap();
        voice_in_sight(&core, false);
        assert_eq!(core.voice.hands_free().await, Err(VoiceProblem::Stopped));
        // In sight again it would open, if it had been downloaded.
        voice_in_sight(&core, true);
        let refused = core.voice.hands_free().await;
        assert_eq!(refused, Err(VoiceProblem::NotInstalled));
    }

    #[test]
    fn staying_forgets_the_question_and_the_quit() {
        let l = Lifecycle::new(LifecyclePrefs::default());
        lock(&l.closing).asked_at = Some(Instant::now());
        l.question_seen();
        assert!(l.asked().is_some_and(|a| a.seen));
        l.quit_when_stopped.store(true, Ordering::SeqCst);
        l.quit_regardless.store(true, Ordering::SeqCst);
        l.cancel_close();
        assert!(l.asked().is_none());
        assert!(!l.quit_when_stopped.load(Ordering::SeqCst));
        assert!(!l.quit_regardless.load(Ordering::SeqCst));
    }
}
