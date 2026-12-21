//! The background work: the connection, the commands in order, and the
//! outbox. Three tasks, so a slow command never holds up a heartbeat or the
//! emergency stop, which the connection itself engages.

use super::gateway::Gateway;
use super::inbound::Admitted;
use super::link::DiscordLink;
use crate::runner::Backoff;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

const IDLE_RECHECK: Duration = Duration::from_secs(30);
/// Commands that may wait behind a slow one.
const MAX_WAITING: usize = 32;

pub struct DiscordHandle {
    stop: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl DiscordHandle {
    /// Stop and wait for all three.
    pub async fn shutdown(self) {
        // Nobody listening means they have ended already.
        let _ = self.stop.send(true);
        for t in self.tasks {
            if let Err(e) = t.await {
                tracing::error!(error = %e, "a Discord task did not end cleanly");
            }
        }
    }
}

/// Start the bot's tasks. Call once at app start: there is no traffic until
/// the owner has set it up and pairs somebody.
pub fn spawn(link: Arc<DiscordLink>) -> DiscordHandle {
    let (stop, stopped) = watch::channel(false);
    let (commands, waiting) = mpsc::channel(MAX_WAITING);
    let tasks = vec![
        tokio::spawn(connected(link.clone(), commands, stopped.clone())),
        tokio::spawn(carried_out(link.clone(), waiting, stopped.clone())),
        tokio::spawn(sent(link, stopped)),
    ];
    DiscordHandle { stop, tasks }
}

async fn connected(
    link: Arc<DiscordLink>,
    commands: mpsc::Sender<Admitted>,
    mut stopped: watch::Receiver<bool>,
) {
    let mut gateway = Gateway::new(link.clone(), commands, stopped.clone());
    let mut backoff = Backoff::default();
    while !*stopped.borrow() {
        let mut changes = link.changes();
        let active = match link.should_run().await {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(error = %e, "the Discord bot's state could not be read");
                false
            }
        };
        let wait = if active {
            let result = gateway.run_once().await;
            if gateway.worked() {
                backoff.reset();
            }
            match result {
                Ok(true) => Duration::from_secs(1),
                Ok(false) => backoff.pause(),
                Err(e) => {
                    tracing::warn!(error = %e, "the Discord connection failed");
                    backoff.after(&e)
                }
            }
        } else {
            IDLE_RECHECK
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            // A change at the desk ends the idle wait, not a back-off.
            _ = changes.changed(), if !active => {}
            _ = stopped.changed() => {}
        }
    }
}

async fn carried_out(
    link: Arc<DiscordLink>,
    mut waiting: mpsc::Receiver<Admitted>,
    mut stopped: watch::Receiver<bool>,
) {
    loop {
        let next = tokio::select! {
            next = waiting.recv() => next,
            _ = stopped.changed() => None,
        };
        let Some(a) = next else { break };
        if let Err(e) = link.execute(a).await {
            tracing::warn!(error = %e, "a Discord command failed");
        }
    }
}

async fn sent(link: Arc<DiscordLink>, mut stopped: watch::Receiver<bool>) {
    let mut backoff = Backoff::default();
    while !*stopped.borrow() {
        let wait = match link.flush().await {
            Ok(_) => {
                backoff.reset();
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, "a Discord message was not sent yet");
                Some(backoff.after(&e))
            }
        };
        tokio::select! {
            () = tokio::time::sleep(wait.unwrap_or(IDLE_RECHECK)) => {}
            () = link.outbox.notified(), if wait.is_none() => {}
            // A held action queued on the owner link under the bot.
            () = link.base.woken(), if wait.is_none() => {}
            _ = stopped.changed() => {}
        }
    }
}
