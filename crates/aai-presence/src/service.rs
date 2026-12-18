//! The background presence service.
//!
//! One task owns the connection. It reads the latest settings and state from
//! two watch channels, so updates coalesce (latest wins), and:
//!
//! - connects when enabled, retrying with back-off (doubling, capped at
//!   [`ServiceConfig::max_backoff`], 30 s by default) while Discord is not
//!   running, logging only when the status changes;
//! - sends at most one `SET_ACTIVITY` per [`ServiceConfig::min_update_interval`]
//!   (15 s by default; Discord allows 5 per 20 s), except that locking the app
//!   is sent at once so nothing about the work stays visible;
//! - answers pings, notices when Discord closes the connection;
//! - clears the presence and closes when turned off or shut down.

use crate::activity::{Activity, build_activity};
use crate::error::{PresenceError, PresenceResult};
use crate::protocol::{self, Incoming, Opcode};
use crate::settings::PresenceSettings;
use crate::state::PresenceState;
use crate::transport::Connector;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{ReadHalf, WriteHalf, split};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until, timeout};

/// The connection as the settings screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PresenceStatus {
    /// Turned off in settings (or the service has shut down).
    Off,
    /// Trying to reach Discord for the first time since it was turned on.
    Connecting,
    /// Connected; the presence is shown.
    Connected,
    /// Discord is not running (or not reachable); retrying in the background.
    NotRunning,
    /// Discord answered but refused (for example an unknown application id).
    Refused { message: String },
}

/// Tunables. The defaults follow Discord's limits.
#[derive(Debug, Clone)]
pub struct ServiceConfig {
    /// The Discord application id.
    pub client_id: String,
    /// This process's id, sent with every `SET_ACTIVITY`.
    pub pid: u32,
    /// Least time between two presence updates.
    pub min_update_interval: Duration,
    /// First retry delay after Discord could not be reached.
    pub initial_backoff: Duration,
    /// Longest retry delay.
    pub max_backoff: Duration,
    /// How long to wait for Discord's READY after the handshake.
    pub handshake_timeout: Duration,
    /// How long a single write may take before the connection is dropped.
    pub write_timeout: Duration,
}

impl Default for ServiceConfig {
    fn default() -> Self {
        Self {
            client_id: crate::DISCORD_APPLICATION_ID.to_owned(),
            pid: std::process::id(),
            min_update_interval: Duration::from_secs(15),
            initial_backoff: Duration::from_secs(2),
            max_backoff: Duration::from_secs(30),
            handshake_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(5),
        }
    }
}

/// Control of a running service. Cheap to share behind an `Arc`.
pub struct PresenceHandle {
    settings: watch::Sender<PresenceSettings>,
    state: watch::Sender<PresenceState>,
    status: watch::Receiver<PresenceStatus>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    done: Mutex<Option<oneshot::Receiver<()>>>,
}

impl PresenceHandle {
    /// Apply new settings (already saved by the caller).
    pub fn set_settings(&self, new: PresenceSettings) {
        self.settings
            .send_if_modified(|cur| replace_if_changed(cur, new));
    }

    pub fn settings(&self) -> PresenceSettings {
        self.settings.borrow().clone()
    }

    /// Replace the state. Unchanged states wake nothing.
    pub fn set_state(&self, new: PresenceState) {
        self.state
            .send_if_modified(|cur| replace_if_changed(cur, new));
    }

    /// Change part of the state, e.g. `|s| s.locked = true`.
    pub fn update_state(&self, change: impl FnOnce(&mut PresenceState)) {
        let mut next = self.state.borrow().clone();
        change(&mut next);
        self.set_state(next);
    }

    pub fn state(&self) -> PresenceState {
        self.state.borrow().clone()
    }

    pub fn status(&self) -> PresenceStatus {
        self.status.borrow().clone()
    }

    pub fn subscribe_status(&self) -> watch::Receiver<PresenceStatus> {
        self.status.clone()
    }

    /// What Discord would show with these settings and the current state,
    /// for the settings screen's preview. `None` means nothing is shown.
    pub fn preview(&self, settings: &PresenceSettings) -> Option<Activity> {
        build_activity(&self.state.borrow(), settings)
    }

    /// Clear the presence, close the connection and wait (at most 3 s) for the
    /// service to finish. Safe to call more than once.
    pub async fn shutdown(&self) {
        let stop = self.shutdown.lock().map(|mut s| s.take()).unwrap_or(None);
        if let Some(stop) = stop {
            let _ = stop.send(());
        }
        let done = self.done.lock().map(|mut d| d.take()).unwrap_or(None);
        if let Some(done) = done
            && timeout(Duration::from_secs(3), done).await.is_err()
        {
            tracing::warn!("Discord presence did not shut down within 3 s");
        }
    }
}

fn replace_if_changed<T: PartialEq>(cur: &mut T, new: T) -> bool {
    if *cur == new {
        false
    } else {
        *cur = new;
        true
    }
}

/// Build the service without starting it: the handle and the future to run
/// on any tokio runtime (`tauri::async_runtime::spawn` in the app).
pub fn service<C: Connector>(
    connector: C,
    config: ServiceConfig,
    settings: PresenceSettings,
    state: PresenceState,
) -> (PresenceHandle, impl Future<Output = ()> + Send + 'static) {
    let (settings_tx, settings_rx) = watch::channel(settings);
    let (state_tx, state_rx) = watch::channel(state);
    let (status_tx, status_rx) = watch::channel(PresenceStatus::Off);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let (done_tx, done_rx) = oneshot::channel();
    let worker = Worker {
        connector,
        config,
        settings: settings_rx,
        state: state_rx,
        status: status_tx,
        shutdown: shutdown_rx,
        last_refusal: None,
    };
    let handle = PresenceHandle {
        settings: settings_tx,
        state: state_tx,
        status: status_rx,
        shutdown: Mutex::new(Some(shutdown_tx)),
        done: Mutex::new(Some(done_rx)),
    };
    let fut = async move {
        worker.run().await;
        let _ = done_tx.send(());
    };
    (handle, fut)
}

/// Build the service and start it with `tokio::spawn` (needs a runtime).
pub fn spawn<C: Connector>(
    connector: C,
    config: ServiceConfig,
    settings: PresenceSettings,
    state: PresenceState,
) -> PresenceHandle {
    let (handle, fut) = service(connector, config, settings, state);
    tokio::spawn(fut);
    handle
}

struct Connection<S> {
    writer: WriteHalf<S>,
    frames: mpsc::Receiver<(u32, Value)>,
    reader: JoinHandle<()>,
    /// What Discord was last told: `Some(None)` = cleared.
    sent: Option<Option<Activity>>,
    sent_at: Option<Instant>,
    nonce: u64,
}

impl<S> Drop for Connection<S> {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

enum Wake {
    Shutdown,
    Changed,
    Timer,
    Frame(Option<(u32, Value)>),
}

struct Worker<C: Connector> {
    connector: C,
    config: ServiceConfig,
    settings: watch::Receiver<PresenceSettings>,
    state: watch::Receiver<PresenceState>,
    status: watch::Sender<PresenceStatus>,
    shutdown: oneshot::Receiver<()>,
    /// Last error code Discord answered an update with, so a repeated refusal
    /// is logged once.
    last_refusal: Option<i64>,
}

impl<C: Connector> Worker<C> {
    fn set_status(&self, new: PresenceStatus) {
        self.status
            .send_if_modified(|cur| replace_if_changed(cur, new));
    }

    /// Wait for shutdown, a change of settings or state, or `until`.
    async fn wait(&mut self, until: Option<Instant>) -> Wake {
        let far = Instant::now() + Duration::from_secs(86_400);
        tokio::select! {
            _ = &mut self.shutdown => Wake::Shutdown,
            r = self.settings.changed() => if r.is_err() { Wake::Shutdown } else { Wake::Changed },
            r = self.state.changed() => if r.is_err() { Wake::Shutdown } else { Wake::Changed },
            _ = sleep_until(until.unwrap_or(far)), if until.is_some() => Wake::Timer,
        }
    }

    /// As [`Self::wait`], also waking for frames from Discord.
    async fn wait_connected(
        &mut self,
        conn: &mut Connection<C::Stream>,
        until: Option<Instant>,
    ) -> Wake {
        let far = Instant::now() + Duration::from_secs(86_400);
        tokio::select! {
            _ = &mut self.shutdown => Wake::Shutdown,
            r = self.settings.changed() => if r.is_err() { Wake::Shutdown } else { Wake::Changed },
            r = self.state.changed() => if r.is_err() { Wake::Shutdown } else { Wake::Changed },
            f = conn.frames.recv() => Wake::Frame(f),
            _ = sleep_until(until.unwrap_or(far)), if until.is_some() => Wake::Timer,
        }
    }

    async fn run(mut self) {
        let mut conn: Option<Connection<C::Stream>> = None;
        let mut backoff = self.config.initial_backoff;
        let mut next_attempt = Instant::now();

        loop {
            let settings = self.settings.borrow_and_update().clone();
            let state = self.state.borrow_and_update().clone();

            if !settings.enabled {
                if let Some(c) = conn.take() {
                    self.close(c).await;
                    tracing::info!("Discord presence turned off; cleared");
                }
                self.set_status(PresenceStatus::Off);
                backoff = self.config.initial_backoff;
                next_attempt = Instant::now();
                match self.wait(None).await {
                    Wake::Shutdown => break,
                    _ => continue,
                }
            }

            let desired = build_activity(&state, &settings);

            let Some(c) = conn.as_mut() else {
                let now = Instant::now();
                if now < next_attempt {
                    match self.wait(Some(next_attempt)).await {
                        Wake::Shutdown => break,
                        _ => continue,
                    }
                }
                if *self.status.borrow() == PresenceStatus::Off {
                    self.set_status(PresenceStatus::Connecting);
                }
                match self.open().await {
                    Ok(c) => {
                        conn = Some(c);
                        backoff = self.config.initial_backoff;
                        self.last_refusal = None;
                        tracing::info!("Discord presence connected");
                        self.set_status(PresenceStatus::Connected);
                    }
                    Err(e) => {
                        let status = match &e {
                            PresenceError::Refused { message, .. } => PresenceStatus::Refused {
                                message: message.clone(),
                            },
                            _ => PresenceStatus::NotRunning,
                        };
                        // Log once per change, not on every retry.
                        if *self.status.borrow() != status {
                            match &status {
                                PresenceStatus::Refused { .. } => {
                                    tracing::warn!(error = %e, "Discord refused the presence connection")
                                }
                                _ => {
                                    tracing::debug!(error = %e, "Discord is not reachable; will retry")
                                }
                            }
                        }
                        self.set_status(status);
                        next_attempt = Instant::now() + backoff;
                        backoff = (backoff * 2).min(self.config.max_backoff);
                    }
                }
                continue;
            };

            // Connected: send the presence if it changed and is due.
            let mut until = None;
            if c.sent.as_ref() != Some(&desired) {
                let now = Instant::now();
                let due = c
                    .sent_at
                    .map_or(now, |t| t + self.config.min_update_interval);
                // Locking is a privacy change: sent at once.
                if state.locked || now >= due {
                    match Self::send(c, &self.config, desired.as_ref()).await {
                        Ok(()) => {
                            c.sent = Some(desired);
                            c.sent_at = Some(now);
                        }
                        Err(e) => {
                            tracing::info!(error = %e, "Discord presence connection lost");
                            conn = None;
                            self.lost(&mut next_attempt, &mut backoff);
                        }
                    }
                    continue;
                }
                until = Some(due);
            }

            match self.wait_connected(c, until).await {
                Wake::Shutdown => break,
                Wake::Changed | Wake::Timer => {}
                Wake::Frame(frame) => {
                    if !self.handle_frame(c, frame).await {
                        conn = None;
                        self.lost(&mut next_attempt, &mut backoff);
                    }
                }
            }
        }

        if let Some(c) = conn.take() {
            self.close(c).await;
        }
        self.set_status(PresenceStatus::Off);
    }

    fn lost(&self, next_attempt: &mut Instant, backoff: &mut Duration) {
        self.set_status(PresenceStatus::NotRunning);
        *backoff = self.config.initial_backoff;
        *next_attempt = Instant::now() + self.config.initial_backoff;
    }

    /// Handle one frame from Discord. `false` when the connection is gone.
    async fn handle_frame(
        &mut self,
        c: &mut Connection<C::Stream>,
        frame: Option<(u32, Value)>,
    ) -> bool {
        let Some((op, payload)) = frame else {
            tracing::info!("Discord closed the presence connection");
            return false;
        };
        match Opcode::from_u32(op) {
            Some(Opcode::Ping) => {
                let pong = timeout(
                    self.config.write_timeout,
                    protocol::write_frame(&mut c.writer, Opcode::Pong, &payload),
                )
                .await;
                matches!(pong, Ok(Ok(())))
            }
            Some(Opcode::Close) => {
                let (code, message) = protocol::close_reason(&payload);
                tracing::info!(code, %message, "Discord closed the presence connection");
                false
            }
            Some(Opcode::Frame) => {
                if let Incoming::Error { code, message, .. } = protocol::classify(&payload)
                    && self.last_refusal != Some(code)
                {
                    tracing::warn!(code, %message, "Discord refused a presence update");
                    self.last_refusal = Some(code);
                }
                true
            }
            _ => true,
        }
    }

    async fn send(
        c: &mut Connection<C::Stream>,
        config: &ServiceConfig,
        activity: Option<&Activity>,
    ) -> PresenceResult<()> {
        c.nonce += 1;
        let nonce = format!("aai-{}-{}", config.pid, c.nonce);
        let frame = protocol::set_activity(config.pid, activity, &nonce);
        timeout(
            config.write_timeout,
            protocol::write_frame(&mut c.writer, Opcode::Frame, &frame),
        )
        .await
        .map_err(|_| PresenceError::Timeout)?
    }

    /// Clear the presence and close the connection. Best effort, at most 2 s.
    async fn close(&self, mut c: Connection<C::Stream>) {
        let config = self.config.clone();
        let result = timeout(Duration::from_secs(2), async {
            Self::send(&mut c, &config, None).await?;
            protocol::write_frame(&mut c.writer, Opcode::Close, &json!({})).await?;
            use tokio::io::AsyncWriteExt;
            c.writer.shutdown().await?;
            Ok::<_, PresenceError>(())
        })
        .await;
        if !matches!(result, Ok(Ok(()))) {
            tracing::debug!("Discord presence could not be cleared before closing");
        }
    }

    /// Connect, handshake, wait for READY, then start the reader task.
    async fn open(&self) -> PresenceResult<Connection<C::Stream>> {
        let stream = self.connector.connect().await?;
        let (mut reader, mut writer) = split(stream);
        protocol::write_frame(
            &mut writer,
            Opcode::Handshake,
            &protocol::handshake(&self.config.client_id),
        )
        .await?;
        timeout(
            self.config.handshake_timeout,
            Self::await_ready(&mut reader, &mut writer),
        )
        .await
        .map_err(|_| PresenceError::Timeout)??;

        let (tx, frames) = mpsc::channel(16);
        let reader = tokio::spawn(async move {
            while let Ok(frame) = protocol::read_frame(&mut reader).await {
                if tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        Ok(Connection {
            writer,
            frames,
            reader,
            sent: None,
            sent_at: None,
            nonce: 0,
        })
    }

    async fn await_ready(
        reader: &mut ReadHalf<C::Stream>,
        writer: &mut WriteHalf<C::Stream>,
    ) -> PresenceResult<()> {
        loop {
            let (op, payload) = protocol::read_frame(reader).await?;
            match Opcode::from_u32(op) {
                Some(Opcode::Frame) => match protocol::classify(&payload) {
                    Incoming::Ready => return Ok(()),
                    Incoming::Error { code, message, .. } => {
                        return Err(PresenceError::Refused { code, message });
                    }
                    _ => {}
                },
                Some(Opcode::Close) => {
                    let (code, message) = protocol::close_reason(&payload);
                    return Err(PresenceError::Refused { code, message });
                }
                Some(Opcode::Ping) => {
                    protocol::write_frame(writer, Opcode::Pong, &payload).await?;
                }
                _ => {}
            }
        }
    }
}
