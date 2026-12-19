//! Cancelling running tool calls: all of them (emergency stop) or one run's (Stop).

use aai_core::id::RunId;
use aai_tools::CancellationToken;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Cancels tool calls that are already running: the whole application's at
/// once (the emergency stop) or one run's (Stop).
///
/// One app-wide token, and under it one child token per run. Every tool call
/// of a run is given its run's token ([`ToolContext::with_cancel`]); the
/// registry aborts a call whose token is cancelled, which drops the call and
/// with it any process tree it started. While the emergency stop is engaged
/// the app-wide token stays cancelled, so a token handed out then is born
/// cancelled; [`Self::release`] puts a fresh one in place.
#[derive(Clone, Default)]
pub struct RunCancellation {
    inner: Arc<Mutex<CancelState>>,
}

#[derive(Default)]
struct CancelState {
    app: CancellationToken,
    runs: HashMap<RunId, CancellationToken>,
}

impl RunCancellation {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, CancelState> {
        // A poisoned lock still holds valid tokens; stopping must keep working.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Emergency stop: cancel every running tool call of every run, and any
    /// call started before [`Self::release`].
    pub fn stop_all(&self) {
        self.state().app.cancel();
    }

    /// The emergency stop was released: calls started from now on can run.
    pub fn release(&self) {
        let mut s = self.state();
        if s.app.is_cancelled() {
            s.app = CancellationToken::new();
            // Tokens of the old generation are cancelled; drop them so the
            // next activation of each run gets a live one.
            s.runs.clear();
        }
    }

    /// Whether the emergency stop is cancelling calls right now.
    pub fn is_stopped(&self) -> bool {
        self.state().app.is_cancelled()
    }

    /// A token for a call made outside any run (for example a person's
    /// approved call): cancelled by the emergency stop.
    pub fn app_token(&self) -> CancellationToken {
        self.state().app.child_token()
    }

    /// Start a fresh token for a run's activation, replacing any earlier one.
    pub fn begin_run(&self, run: RunId) -> CancellationToken {
        let mut s = self.state();
        let token = s.app.child_token();
        s.runs.insert(run, token.clone());
        token
    }

    /// The token a run's tool calls are given.
    pub fn run_token(&self, run: RunId) -> CancellationToken {
        let mut s = self.state();
        let app = s.app.clone();
        s.runs
            .entry(run)
            .or_insert_with(|| app.child_token())
            .clone()
    }

    /// Stop: cancel the run's tool calls that are running now. Returns
    /// whether the run had a token (that is, had been prepared).
    pub fn cancel_run(&self, run: RunId) -> bool {
        match self.state().runs.get(&run) {
            Some(t) => {
                t.cancel();
                true
            }
            None => false,
        }
    }

    /// The run's activation ended.
    pub fn end_run(&self, run: RunId) {
        self.state().runs.remove(&run);
    }
}
