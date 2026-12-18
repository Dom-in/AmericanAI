//! What the application plugs into the Bridge.
//!
//! The Bridge never runs arbitrary commands sent by a peer. The only ways a
//! peer can cause work on this machine are the typed requests below, each
//! behind a grant, each handled by code the local application supplied:
//!
//! * [`TaskExecutor`] - runs a task this node accepted a lease for.
//! * [`InferenceBackend`] - answers a model request with local models.
//! * [`LogSource`] - provides the log tail the hub may read.

use crate::protocol::{LeaseId, LeaseOffer, Requirements, TaskOutcome, TaskUpdate};
use aai_core::id::{DeviceId, TaskId};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::watch;
use uuid::Uuid;

/// Cooperative cancellation. Cloneable; all clones observe the same signal.
#[derive(Debug, Clone)]
pub struct CancelSignal(watch::Receiver<bool>);

impl CancelSignal {
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolves once cancellation is requested; never resolves otherwise.
    pub async fn cancelled(&mut self) {
        loop {
            if *self.0.borrow() {
                return;
            }
            if self.0.changed().await.is_err() {
                // The owner went away without cancelling: nothing will ever cancel this.
                std::future::pending::<()>().await;
            }
        }
    }

    /// A signal that never fires.
    pub fn never() -> Self {
        // With the sender gone `changed()` errors and `cancelled()` parks forever.
        Self(watch::channel(false).1)
    }
}

/// The requesting side of a [`CancelSignal`].
#[derive(Debug)]
pub struct CancelHandle(watch::Sender<bool>);

impl CancelHandle {
    pub fn new() -> (Self, CancelSignal) {
        let (tx, rx) = watch::channel(false);
        (Self(tx), CancelSignal(rx))
    }

    pub fn cancel(&self) {
        // No receiver left means the work already ended; nothing to cancel.
        self.0.send_replace(true);
    }
}

/// A task this node holds a lease for.
#[derive(Debug, Clone, PartialEq)]
pub struct LeasedTask {
    pub lease_id: LeaseId,
    pub task_id: TaskId,
    pub fencing_token: u64,
    pub requirements: Requirements,
    /// Opaque description from the hub application.
    pub payload: Value,
    /// True when the node restarted while holding the lease: the executor is
    /// being started a second time for the same lease and must continue or
    /// redo the work idempotently.
    pub resumed: bool,
}

/// Where task updates go. Implemented by the node; a trait so executors can be
/// unit-tested without a Bridge.
#[async_trait]
pub trait TaskUpdateSink: Send + Sync {
    async fn emit(&self, lease_id: LeaseId, fencing_token: u64, seq: u64, update: TaskUpdate);
}

/// Handed to [`TaskExecutor::execute`]: progress reporting and cancellation.
#[derive(Clone)]
pub struct TaskContext {
    lease_id: LeaseId,
    fencing_token: u64,
    seq: Arc<AtomicU64>,
    sink: Arc<dyn TaskUpdateSink>,
    cancel: CancelSignal,
}

impl TaskContext {
    pub fn new(
        lease_id: LeaseId,
        fencing_token: u64,
        sink: Arc<dyn TaskUpdateSink>,
        cancel: CancelSignal,
    ) -> Self {
        Self {
            lease_id,
            fencing_token,
            seq: Arc::new(AtomicU64::new(0)),
            sink,
            cancel,
        }
    }

    async fn emit(&self, update: TaskUpdate) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        self.sink
            .emit(self.lease_id, self.fencing_token, seq, update)
            .await;
    }

    /// Report a state such as `WORKING` or `INPUT_REQUIRED`. Updates are
    /// best-effort: while the node is offline they are dropped, the final
    /// result is not.
    pub async fn status(&self, state: impl Into<String>) {
        self.emit(TaskUpdate::Status {
            state: state.into(),
        })
        .await;
    }

    pub async fn progress(&self, fraction: f32, message: Option<String>) {
        self.emit(TaskUpdate::Progress {
            fraction: fraction.clamp(0.0, 1.0),
            message,
        })
        .await;
    }

    pub async fn log(&self, level: impl Into<String>, line: impl Into<String>) {
        self.emit(TaskUpdate::Log {
            level: level.into(),
            line: line.into(),
        })
        .await;
    }

    /// Fires when the hub cancels or revokes the lease, or the lease expires
    /// locally. The executor must stop promptly; whatever it returns after
    /// that is discarded.
    pub fn cancel_signal(&self) -> CancelSignal {
        self.cancel.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// Runs leased tasks on a node. Supplied by the application; the Bridge only
/// decides *whether* a task may run here and *whether its result counts*.
#[async_trait]
pub trait TaskExecutor: Send + Sync {
    /// Whether this machine has the environment the offer declares. Return
    /// `Err(reason)` to decline; the hub then offers the task elsewhere.
    async fn can_accept(&self, offer: &LeaseOffer) -> Result<(), String>;

    /// Do the work. Must honour [`TaskContext::cancel_signal`]. A panic is
    /// reported to the hub as a failed task.
    async fn execute(&self, task: LeasedTask, ctx: TaskContext) -> TaskOutcome;
}

/// One inference request as received from a peer.
#[derive(Debug, Clone, PartialEq)]
pub struct InferenceRequest {
    pub request_id: Uuid,
    pub requester: DeviceId,
    pub model: String,
    /// The application's provider-neutral chat request, untouched.
    pub payload: Value,
}

/// Final answer of an inference request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InferenceOutcome {
    /// The complete response (may be `None` when everything was streamed).
    pub response: Option<Value>,
    /// Token counts etc., so the hub can account for usage centrally.
    pub usage: Option<Value>,
}

/// Sends streamed chunks back to the requester.
#[async_trait]
pub trait ChunkSink: Send + Sync {
    /// Returns false once the requester is gone or cancelled; stop generating.
    async fn send(&self, chunk: Value) -> bool;
}

/// Serves model requests arriving over the Bridge. On a node this fronts the
/// local model runtime; on the hub it lets nodes use the hub's gateway.
#[async_trait]
pub trait InferenceBackend: Send + Sync {
    /// Opaque descriptors of the models currently served. A descriptor is
    /// either a string id or an object with an `id` field.
    async fn models(&self) -> Vec<Value>;

    async fn infer(
        &self,
        request: InferenceRequest,
        chunks: Arc<dyn ChunkSink>,
        cancel: CancelSignal,
    ) -> Result<InferenceOutcome, String>;
}

/// The log tail a peer with the `view_logs` grant may read.
#[async_trait]
pub trait LogSource: Send + Sync {
    /// Up to `max_lines` most recent lines, oldest first. Implementations
    /// must not include secrets.
    async fn tail(&self, max_lines: u32) -> Vec<String>;
}
