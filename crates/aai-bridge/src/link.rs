//! One established session, and the request types both roles share.
//!
//! A [`Link`] owns the two halves of a connection after the handshake: a
//! writer task draining a bounded queue (the source of backpressure) and a
//! reader task that decodes frames and hands them to the role's handler one at
//! a time, so messages of a session are processed in order.
//!
//! [`Services`] implements what hub and node do identically: serving and
//! calling inference, sending and receiving files, and log requests. Every
//! incoming request is checked against the local grant set for the sending
//! peer - read from the database at that moment, so a grant change takes
//! effect on the very next request - and a refusal is audited.

use crate::app::{CancelHandle, ChunkSink, InferenceBackend, InferenceRequest, LogSource};
use crate::audit::{AuditLog, AuditOutcome};
use crate::clock::Clock;
use crate::error::{BridgeError, BridgeResult};
use crate::files::{FileReceipt, IncomingFile, hash_file};
use crate::grants::{Capability, GrantSet};
use crate::peers::PeerRepo;
use crate::protocol::{
    CloseReason, FILE_CHUNK_BYTES, HALT_ACK_VERSION, LeaseId, Message, RevokeReason,
};
use crate::transport::{FrameSink, FrameSource};
use aai_core::id::DeviceId;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use uuid::Uuid;

/// Outbound messages buffered per session before senders wait.
const OUTBOUND_QUEUE: usize = 256;
/// Inference events buffered for a slow consumer before the call is dropped.
const INFERENCE_BUFFER: usize = 256;
const MAX_SERVING_INFERENCE: usize = 8;
/// Task offers being written at once per session. Each holds room in the
/// outbound queue while it waits for the database; together they must never
/// fill it, or a healthy session would look like one that is not reading.
const MAX_OFFERS_UNDER_WAY: usize = 16;
/// After a failed write, how long the reader keeps taking what the peer had
/// already sent. A peer that closes right after its last words (a revocation,
/// a goodbye) must still be heard even if we were mid-send at that moment.
const DRAIN_GRACE: Duration = Duration::from_secs(2);
/// How long a cancelled inference backend may take to stop on its own before
/// its work is dropped.
const CANCEL_GRACE: Duration = Duration::from_secs(1);
/// How long a session cut by [`Link::cut`] may take to say why.
const CUT_GRACE: Duration = Duration::from_secs(1);
const MAX_INCOMING_FILES: usize = 4;
const MAX_LOG_LINES: u32 = 1000;
const MAX_LOG_LINE_CHARS: usize = 4096;
const MAX_LOG_BYTES: usize = 512 * 1024;

enum Outbound {
    Message(Box<Message>),
    Close,
}

/// Room for one message in a session's outbound queue.
pub(crate) struct SendSlot<'a>(mpsc::Permit<'a, Outbound>);

impl SendSlot<'_> {
    pub(crate) fn send(self, message: Message) {
        self.0.send(Outbound::Message(Box::new(message)));
    }
}

/// What a role does with the messages of one session.
#[async_trait]
pub(crate) trait LinkHandler: Send + Sync {
    /// An error ends the session (the peer violated the protocol, or local
    /// state could not be updated and continuing would desynchronise).
    async fn on_message(&self, link: &Arc<Link>, message: Message) -> BridgeResult<()>;
    /// Called exactly once, after the reader stopped.
    async fn on_closed(&self, link: &Arc<Link>);
}

enum FileSignal {
    Accept(u64),
    Done { ok: bool, error: Option<String> },
}

struct InferenceCall {
    model: String,
    events: mpsc::Sender<InferenceEvent>,
}

/// What became of a [`Message::Halt`] within its time limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HaltAnswer {
    Confirmed,
    /// Sent; the peer's version has no way to confirm.
    Sent,
    /// Sent, no answer in time.
    NoAnswer,
    /// Not even sent in time: the session ended or the peer is not reading.
    NotSent,
}

pub(crate) struct Link {
    pub(crate) peer: DeviceId,
    pub(crate) peer_name: String,
    pub(crate) session_id: Uuid,
    /// Protocol version negotiated for this session.
    pub(crate) version: u16,
    clock: Arc<dyn Clock>,
    out: mpsc::Sender<Outbound>,
    closed: watch::Sender<bool>,
    /// Set when this side ended the session; then nothing more is read.
    closed_locally: AtomicBool,
    /// Set by [`Link::cut`]: the writer drops what is queued and ends.
    cut: watch::Sender<Option<CloseReason>>,
    last_seen: Mutex<DateTime<Utc>>,
    send_timeout: Duration,
    inference_calls: Mutex<HashMap<Uuid, InferenceCall>>,
    inference_serving: Mutex<HashMap<Uuid, CancelHandle>>,
    file_waiters: Mutex<HashMap<Uuid, mpsc::UnboundedSender<FileSignal>>>,
    incoming_files: tokio::sync::Mutex<HashMap<Uuid, IncomingFile>>,
    log_waiters: Mutex<HashMap<Uuid, LogWaiter>>,
    /// Limits offers under way, see [`MAX_OFFERS_UNDER_WAY`].
    pub(crate) offers: Semaphore,
    /// Halts sent and answered. The peer answers each in order.
    halts_sent: Mutex<u64>,
    halts_answered: watch::Sender<u64>,
}

/// Resolves one pending log request: the lines, or the peer's error text.
type LogWaiter = oneshot::Sender<Result<Vec<String>, String>>;

pub(crate) struct LinkParams {
    pub(crate) peer: DeviceId,
    pub(crate) peer_name: String,
    pub(crate) session_id: Uuid,
    pub(crate) version: u16,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) send_timeout: Duration,
}

impl Link {
    /// Take over an authenticated connection and start its reader and writer.
    pub(crate) fn start(
        params: LinkParams,
        mut sink: Box<dyn FrameSink>,
        mut source: Box<dyn FrameSource>,
        handler: Arc<dyn LinkHandler>,
    ) -> Arc<Self> {
        let (out, mut out_rx) = mpsc::channel(OUTBOUND_QUEUE);
        let (closed, _) = watch::channel(false);
        let now = params.clock.now();
        let link = Arc::new(Self {
            peer: params.peer,
            peer_name: params.peer_name,
            session_id: params.session_id,
            version: params.version,
            clock: params.clock,
            out,
            closed,
            closed_locally: AtomicBool::new(false),
            cut: watch::channel(None).0,
            last_seen: Mutex::new(now),
            send_timeout: params.send_timeout,
            inference_calls: Mutex::new(HashMap::new()),
            inference_serving: Mutex::new(HashMap::new()),
            file_waiters: Mutex::new(HashMap::new()),
            incoming_files: tokio::sync::Mutex::new(HashMap::new()),
            log_waiters: Mutex::new(HashMap::new()),
            offers: Semaphore::new(MAX_OFFERS_UNDER_WAY),
            halts_sent: Mutex::new(0),
            halts_answered: watch::channel(0).0,
        });

        let writer_link = link.clone();
        let mut cut = link.cut.subscribe();
        tokio::spawn(async move {
            loop {
                let item = tokio::select! {
                    biased;
                    reason = cut_reason(&mut cut) => {
                        say_goodbye(&mut sink, reason).await;
                        break;
                    }
                    item = out_rx.recv() => item,
                };
                let Some(Outbound::Message(message)) = item else {
                    break;
                };
                let result = match encode_or_explain(&message) {
                    // Half a frame may be out when a cut comes: then there is
                    // no way left to say goodbye, the connection just ends.
                    Ok(frame) => tokio::select! {
                        biased;
                        _ = cut_reason(&mut cut) => break,
                        sent = sink.send(&frame) => sent,
                    },
                    Err(e) => Err(e),
                };
                if let Err(e) = result {
                    tracing::debug!(peer = %writer_link.peer, message = message.name(), error = %e, "bridge send failed");
                    break;
                }
            }
            sink.close().await;
            writer_link.mark_closed();
        });

        let reader_link = link.clone();
        tokio::spawn(async move {
            let mut closed = reader_link.closed.subscribe();
            let mut drain_until: Option<tokio::time::Instant> = None;
            loop {
                let frame = match drain_until {
                    Some(deadline) => {
                        match tokio::time::timeout_at(deadline, source.recv()).await {
                            Ok(frame) => frame,
                            Err(_) => break,
                        }
                    }
                    None => tokio::select! {
                        _ = closed.wait_for(|c| *c) => {
                            if reader_link.closed_locally.load(Ordering::SeqCst) {
                                break;
                            }
                            // The writer failed: the peer is gone or going.
                            // Hear out what it sent before that.
                            drain_until = Some(tokio::time::Instant::now() + DRAIN_GRACE);
                            continue;
                        }
                        frame = source.recv() => frame,
                    },
                };
                let message = match frame {
                    Ok(Some(frame)) => match Message::decode(&frame) {
                        Ok(message) => message,
                        Err(e) => {
                            tracing::warn!(peer = %reader_link.peer, error = %e, "undecodable bridge frame; closing session");
                            reader_link.close(Some(CloseReason::ProtocolError)).await;
                            break;
                        }
                    },
                    Ok(None) => break,
                    Err(e) => {
                        tracing::debug!(peer = %reader_link.peer, error = %e, "bridge receive failed");
                        break;
                    }
                };
                reader_link.touch();
                let name = message.name();
                if let Err(e) = handler.on_message(&reader_link, message).await {
                    tracing::warn!(peer = %reader_link.peer, message = name, error = %e, "bridge message failed; closing session");
                    reader_link.close(Some(CloseReason::ProtocolError)).await;
                    break;
                }
            }
            reader_link.mark_closed();
            // Wake the writer so it closes the transport even if nothing is queued.
            if reader_link.out.try_send(Outbound::Close).is_err() {
                tracing::trace!(peer = %reader_link.peer, "writer already stopping");
            }
            reader_link.fail_pending().await;
            handler.on_closed(&reader_link).await;
        });
        link
    }

    fn mark_closed(&self) {
        self.closed.send_replace(true);
    }

    fn touch(&self) {
        *self.last_seen.lock() = self.clock.now();
    }

    /// When the last frame from the peer arrived.
    pub(crate) fn last_seen(&self) -> DateTime<Utc> {
        *self.last_seen.lock()
    }

    pub(crate) fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Resolves when the session has ended.
    pub(crate) async fn closed(&self) {
        let mut rx = self.closed.subscribe();
        // An error means the link itself was dropped, which is also "closed".
        if rx.wait_for(|c| *c).await.is_err() {
            tracing::trace!("link dropped while waiting for close");
        }
    }

    /// Queue a message. Waits while the queue is full; a peer that stays
    /// unresponsive for `send_timeout` loses the session.
    pub(crate) async fn send(&self, message: Message) -> BridgeResult<()> {
        self.reserve().await?.send(message);
        Ok(())
    }

    /// Wait for room in the queue, like [`Self::send`], without sending yet.
    /// Sending into the slot then never waits for the peer, so it can be done
    /// while holding a lock the emergency stop needs.
    pub(crate) async fn reserve(&self) -> BridgeResult<SendSlot<'_>> {
        if self.is_closed() {
            return Err(BridgeError::Closed);
        }
        match tokio::time::timeout(self.send_timeout, self.out.reserve()).await {
            Ok(Ok(permit)) => Ok(SendSlot(permit)),
            Ok(Err(_)) => Err(BridgeError::Closed),
            Err(_) => {
                self.closed_locally.store(true, Ordering::SeqCst);
                self.mark_closed();
                Err(BridgeError::Timeout("peer is not reading"))
            }
        }
    }

    /// End the session, telling the peer why when a reason is given.
    pub(crate) async fn close(&self, reason: Option<CloseReason>) {
        if self.is_closed() {
            return;
        }
        if let Some(reason) = reason
            && let Err(e) = self.send(Message::Goodbye { reason }).await
        {
            tracing::debug!(peer = %self.peer, error = %e, "could not send goodbye");
        }
        // The writer flushes what is queued (including the goodbye), then closes.
        if self
            .out
            .send_timeout(Outbound::Close, self.send_timeout)
            .await
            .is_err()
        {
            tracing::debug!(peer = %self.peer, "writer gone before close");
        }
        self.closed_locally.store(true, Ordering::SeqCst);
        self.mark_closed();
    }

    /// End the session now, whatever the peer or the queue is doing: nothing
    /// queued is sent any more, nothing further is read, and inference stops
    /// in both directions. The peer is told why if it is reading. Never waits.
    pub(crate) fn cut(&self, reason: CloseReason) {
        self.closed_locally.store(true, Ordering::SeqCst);
        self.cut.send_if_modified(|cut| {
            let first = cut.is_none();
            if first {
                *cut = Some(reason);
            }
            first
        });
        self.mark_closed();
        // Also on a session that was closed already: a request could have been
        // registered in between.
        self.stop_inference("disconnected");
    }

    /// Send the emergency stop; returns its number on this session.
    pub(crate) async fn send_halt(&self, reason: String) -> BridgeResult<u64> {
        let slot = self.reserve().await?;
        let mut sent = self.halts_sent.lock();
        *sent += 1;
        slot.send(Message::Halt { reason });
        Ok(*sent)
    }

    /// Revoke leases for the emergency stop, for at most `limit`.
    pub(crate) async fn revoke(self: Arc<Self>, leases: Vec<LeaseId>, limit: Duration) {
        let sending = tokio::spawn(async move {
            for lease_id in leases {
                let reason = RevokeReason::Cancelled;
                if let Err(e) = self.send(Message::LeaseRevoke { lease_id, reason }).await {
                    tracing::debug!(peer = %self.peer, error = %e, "lease revocation not delivered");
                    return;
                }
            }
        });
        // Past the limit it goes on by itself.
        if tokio::time::timeout(limit, sending).await.is_err() {
            tracing::debug!("a device is slow to take its lease revocations");
        }
    }

    /// Count the peer's answer to a halt. An answer to a halt that was never
    /// sent is not counted (returns false): sent in advance, it would make
    /// a later halt look confirmed.
    pub(crate) fn halt_answered(&self) -> bool {
        let sent = *self.halts_sent.lock();
        self.halts_answered.send_if_modified(|answered| {
            let expected = *answered < sent;
            if expected {
                *answered += 1;
            }
            expected
        })
    }

    /// Send the emergency stop and wait up to `limit` for the answer. When
    /// the peer is slow to read, sending goes on after the limit.
    pub(crate) async fn halt(self: Arc<Self>, reason: String, limit: Duration) -> HaltAnswer {
        let deadline = tokio::time::Instant::now() + limit;
        let link = self.clone();
        let sending = tokio::spawn(async move { link.send_halt(reason).await });
        let number = match tokio::time::timeout_at(deadline, sending).await {
            Ok(Ok(Ok(number))) => number,
            _ => return HaltAnswer::NotSent,
        };
        if self.version < HALT_ACK_VERSION {
            return HaltAnswer::Sent;
        }
        let mut answered = self.halts_answered.subscribe();
        let confirmed = tokio::select! {
            biased;
            answer = answered.wait_for(|n| *n >= number) => answer.is_ok(),
            () = self.closed() => false,
            () = tokio::time::sleep_until(deadline) => false,
        };
        if confirmed {
            HaltAnswer::Confirmed
        } else {
            HaltAnswer::NoAnswer
        }
    }

    /// Stop all inference on this session, in both directions: calls this
    /// side made are cancelled at the peer and end with `Failed(reason)` for
    /// their consumer; requests this side was serving are cancelled locally.
    /// Returns how many were stopped. Used by the emergency stop.
    pub(crate) fn stop_inference(&self, reason: &str) -> usize {
        self.stop_calls(reason) + self.stop_serving()
    }

    /// The half of [`Self::stop_inference`] this side asked for.
    pub(crate) fn stop_calls(&self, reason: &str) -> usize {
        let calls: Vec<(Uuid, InferenceCall)> = self.inference_calls.lock().drain().collect();
        let stopped = calls.len();
        for (request_id, call) in calls {
            let cancel = Outbound::Message(Box::new(Message::InferenceCancel { request_id }));
            if self.out.try_send(cancel).is_err() {
                tracing::debug!(%request_id, "could not queue inference cancel");
            }
            if call
                .events
                .try_send(InferenceEvent::Failed(reason.to_string()))
                .is_err()
            {
                tracing::trace!(%request_id, "inference consumer gone");
            }
        }
        stopped
    }

    /// The half of [`Self::stop_inference`] the peer asked for.
    pub(crate) fn stop_serving(&self) -> usize {
        let serving: Vec<CancelHandle> = self
            .inference_serving
            .lock()
            .drain()
            .map(|(_, c)| c)
            .collect();
        for cancel in &serving {
            cancel.cancel();
        }
        serving.len()
    }

    /// Cancel one request this side is serving. False if it is not running.
    pub(crate) fn cancel_serving(&self, request_id: Uuid) -> bool {
        let Some(cancel) = self.inference_serving.lock().remove(&request_id) else {
            return false;
        };
        cancel.cancel();
        true
    }

    /// Fail everything that was waiting for the peer.
    async fn fail_pending(&self) {
        let calls: Vec<InferenceCall> = self
            .inference_calls
            .lock()
            .drain()
            .map(|(_, c)| c)
            .collect();
        for call in calls {
            // The consumer may have stopped listening; that is fine.
            if call
                .events
                .try_send(InferenceEvent::Failed("disconnected".into()))
                .is_err()
            {
                tracing::trace!("inference consumer gone");
            }
        }
        for (_, cancel) in self.inference_serving.lock().drain() {
            cancel.cancel();
        }
        self.file_waiters.lock().clear();
        self.log_waiters.lock().clear();
        // Dropping the handles keeps the partial files for a later resume.
        self.incoming_files.lock().await.clear();
    }
}

/// Resolves once the session was cut.
async fn cut_reason(cut: &mut watch::Receiver<Option<CloseReason>>) -> CloseReason {
    let reason = cut.wait_for(Option::is_some).await.ok().and_then(|r| *r);
    match reason {
        Some(reason) => reason,
        // The link went away without a cut.
        None => std::future::pending().await,
    }
}

async fn say_goodbye(sink: &mut Box<dyn FrameSink>, reason: CloseReason) {
    let Ok(frame) = (Message::Goodbye { reason }).encode() else {
        return;
    };
    match tokio::time::timeout(CUT_GRACE, sink.send(&frame)).await {
        Ok(Ok(())) => {}
        _ => tracing::debug!("a cut bridge session did not take the goodbye"),
    }
}

/// Encode a message. An answer that is too large for one frame is replaced by
/// an error the requester sees; only for other messages does it end the session.
fn encode_or_explain(message: &Message) -> BridgeResult<Vec<u8>> {
    let encoded = message.encode();
    match (&encoded, message) {
        (
            Err(BridgeError::FrameTooLarge { .. }),
            Message::InferenceEnd { request_id, .. } | Message::InferenceChunk { request_id, .. },
        ) => Message::InferenceEnd {
            request_id: *request_id,
            response: None,
            usage: None,
            error: Some("the answer is too large to send to another device".into()),
        }
        .encode(),
        _ => encoded,
    }
}

/// One event of a streamed inference call.
#[derive(Debug, Clone, PartialEq)]
pub enum InferenceEvent {
    Chunk(Value),
    Done {
        response: Option<Value>,
        usage: Option<Value>,
    },
    Failed(String),
}

/// The caller's end of a remote inference request.
pub struct InferenceStream {
    request_id: Uuid,
    events: mpsc::Receiver<InferenceEvent>,
    link: Arc<Link>,
    finished: bool,
}

impl InferenceStream {
    pub fn request_id(&self) -> Uuid {
        self.request_id
    }

    /// Next event; `None` after `Done` or `Failed` was delivered.
    pub async fn next(&mut self) -> Option<InferenceEvent> {
        if self.finished {
            return None;
        }
        let event = self
            .events
            .recv()
            .await
            .unwrap_or_else(|| InferenceEvent::Failed("disconnected".into()));
        if !matches!(event, InferenceEvent::Chunk(_)) {
            self.finished = true;
        }
        Some(event)
    }

    /// Ask the serving side to stop. The stream then ends with `Failed`.
    pub async fn cancel(&mut self) -> BridgeResult<()> {
        if self.finished {
            return Ok(());
        }
        self.link
            .send(Message::InferenceCancel {
                request_id: self.request_id,
            })
            .await
    }

    /// Drain the stream: all chunks, then the final response and usage.
    pub async fn collect(mut self) -> BridgeResult<(Vec<Value>, Option<Value>, Option<Value>)> {
        let mut chunks = Vec::new();
        while let Some(event) = self.next().await {
            match event {
                InferenceEvent::Chunk(c) => chunks.push(c),
                InferenceEvent::Done { response, usage } => return Ok((chunks, response, usage)),
                InferenceEvent::Failed(e) if e.starts_with("refused:") => {
                    return Err(BridgeError::Refused(e));
                }
                InferenceEvent::Failed(e) => {
                    return Err(BridgeError::Transport(format!("inference failed: {e}")));
                }
            }
        }
        Err(BridgeError::Closed)
    }
}

impl Drop for InferenceStream {
    fn drop(&mut self) {
        if !self.finished
            && self
                .link
                .inference_calls
                .lock()
                .remove(&self.request_id)
                .is_some()
        {
            // Best effort: do not leave the remote model generating for nobody.
            let cancel = Outbound::Message(Box::new(Message::InferenceCancel {
                request_id: self.request_id,
            }));
            if self.link.out.try_send(cancel).is_err() {
                tracing::debug!(request = %self.request_id, "could not queue inference cancel");
            }
        }
    }
}

struct LinkChunkSink {
    link: Arc<Link>,
    request_id: Uuid,
    seq: AtomicU64,
}

#[async_trait]
impl ChunkSink for LinkChunkSink {
    async fn send(&self, chunk: Value) -> bool {
        if !self
            .link
            .inference_serving
            .lock()
            .contains_key(&self.request_id)
        {
            return false;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        self.link
            .send(Message::InferenceChunk {
                request_id: self.request_id,
                seq,
                payload: chunk,
            })
            .await
            .is_ok()
    }
}

/// Something the role-specific code may want to announce.
pub(crate) enum CommonOutcome {
    Handled,
    /// Not one of the shared message types; the role handles it.
    NotCommon(Message),
    Refused {
        capability: Capability,
        what: &'static str,
    },
    FileReceived {
        path: PathBuf,
        size: u64,
    },
    InferenceCompleted {
        model: String,
        usage: Option<Value>,
        error: Option<String>,
    },
    Goodbye(CloseReason),
}

/// Shared collaborators of hub and node.
pub(crate) struct Services {
    pub(crate) audit: AuditLog,
    pub(crate) peers: PeerRepo,
    pub(crate) inference: Option<Arc<dyn InferenceBackend>>,
    pub(crate) logs: Option<Arc<dyn LogSource>>,
    /// The grant a peer needs for its inference requests to be served here
    /// (`request_inference` on the hub, `serve_inference` on a node).
    pub(crate) inference_capability: Capability,
    pub(crate) request_timeout: Duration,
}

impl Services {
    /// What this installation currently allows `peer`. A revoked, unknown or
    /// not yet confirmed peer is allowed nothing.
    pub(crate) async fn grants(&self, peer: DeviceId) -> BridgeResult<GrantSet> {
        Ok(match self.peers.get(peer).await? {
            Some(record) if record.is_trusted() => record.grants,
            _ => GrantSet::none(),
        })
    }

    /// Check a grant; audit and report a refusal.
    pub(crate) async fn check(
        &self,
        link: &Link,
        capability: Capability,
        what: &'static str,
    ) -> BridgeResult<bool> {
        if self.grants(link.peer).await?.allows(capability) {
            return Ok(true);
        }
        self.audit
            .record(
                Some(link.peer),
                "request_refused",
                AuditOutcome::Denied,
                json!({ "capability": capability, "request": what }),
            )
            .await?;
        Ok(false)
    }

    fn not_granted(capability: Capability) -> String {
        format!("refused: capability {capability} is not granted")
    }

    /// Handle the message if it is one both roles treat the same way.
    pub(crate) async fn handle_common(
        &self,
        link: &Arc<Link>,
        message: Message,
    ) -> BridgeResult<CommonOutcome> {
        match message {
            Message::Goodbye { reason } => {
                link.close(None).await;
                Ok(CommonOutcome::Goodbye(reason))
            }
            Message::Refused { what, capability } => {
                self.audit
                    .record(
                        Some(link.peer),
                        "refused_by_peer",
                        AuditOutcome::Info,
                        json!({ "capability": capability, "request": what }),
                    )
                    .await?;
                Ok(CommonOutcome::Handled)
            }
            Message::InferenceRequest {
                request_id,
                model,
                payload,
            } => self.serve_inference(link, request_id, model, payload).await,
            Message::InferenceCancel { request_id } => {
                if !link.cancel_serving(request_id) {
                    tracing::trace!(%request_id, "cancel for a request that already ended");
                }
                Ok(CommonOutcome::Handled)
            }
            Message::InferenceChunk {
                request_id,
                payload,
                ..
            } => {
                let events = link
                    .inference_calls
                    .lock()
                    .get(&request_id)
                    .map(|c| c.events.clone());
                if let Some(events) = events
                    && events
                        .send_timeout(InferenceEvent::Chunk(payload), self.request_timeout)
                        .await
                        .is_err()
                {
                    // Consumer stalled or gone: stop the remote side instead of blocking the session.
                    link.inference_calls.lock().remove(&request_id);
                    link.send(Message::InferenceCancel { request_id }).await?;
                }
                Ok(CommonOutcome::Handled)
            }
            Message::InferenceEnd {
                request_id,
                response,
                usage,
                error,
            } => {
                let Some(call) = link.inference_calls.lock().remove(&request_id) else {
                    return Ok(CommonOutcome::Handled);
                };
                let event = match &error {
                    Some(e) => InferenceEvent::Failed(e.clone()),
                    None => InferenceEvent::Done {
                        response,
                        usage: usage.clone(),
                    },
                };
                if call
                    .events
                    .send_timeout(event, self.request_timeout)
                    .await
                    .is_err()
                {
                    tracing::debug!(%request_id, "inference consumer gone before the final event");
                }
                Ok(CommonOutcome::InferenceCompleted {
                    model: call.model,
                    usage,
                    error,
                })
            }
            Message::LogRequest {
                request_id,
                max_lines,
            } => {
                let (lines, error) = if !self
                    .check(link, Capability::ViewLogs, "log_request")
                    .await?
                {
                    (Vec::new(), Some(Self::not_granted(Capability::ViewLogs)))
                } else if let Some(source) = &self.logs {
                    (
                        clamp_log_lines(source.tail(max_lines.min(MAX_LOG_LINES)).await),
                        None,
                    )
                } else {
                    (Vec::new(), Some("no log source on this device".to_string()))
                };
                let refused = error.as_deref().is_some_and(|e| e.starts_with("refused:"));
                link.send(Message::LogResponse {
                    request_id,
                    lines,
                    error,
                })
                .await?;
                Ok(if refused {
                    CommonOutcome::Refused {
                        capability: Capability::ViewLogs,
                        what: "log_request",
                    }
                } else {
                    CommonOutcome::Handled
                })
            }
            Message::LogResponse {
                request_id,
                lines,
                error,
            } => {
                if let Some(waiter) = link.log_waiters.lock().remove(&request_id) {
                    // The requester may have timed out already.
                    if waiter.send(error.map_or(Ok(lines), Err)).is_err() {
                        tracing::debug!(%request_id, "log requester gone");
                    }
                }
                Ok(CommonOutcome::Handled)
            }
            Message::FileOffer {
                transfer_id,
                path,
                size,
                sha256,
                overwrite,
            } => {
                self.receive_offer(link, transfer_id, path, size, sha256, overwrite)
                    .await
            }
            Message::FileChunk {
                transfer_id,
                offset,
                data,
            } => {
                let mut incoming = link.incoming_files.lock().await;
                // Chunks of a transfer that already failed are still in flight; ignore them.
                let failure = match incoming.get_mut(&transfer_id) {
                    Some(file) => file.write(offset, &data).await.err(),
                    None => None,
                };
                if let Some(e) = failure {
                    incoming.remove(&transfer_id);
                    drop(incoming);
                    self.file_failed(link, transfer_id, &e).await?;
                }
                Ok(CommonOutcome::Handled)
            }
            Message::FileEnd { transfer_id } => {
                let Some(file) = link.incoming_files.lock().await.remove(&transfer_id) else {
                    return Ok(CommonOutcome::Handled);
                };
                let size = file.received();
                match file.finish().await {
                    Ok(path) => {
                        self.audit
                            .record(
                                Some(link.peer),
                                "file_received",
                                AuditOutcome::Allowed,
                                json!({ "transfer_id": transfer_id, "path": path.display().to_string(), "size": size }),
                            )
                            .await?;
                        link.send(Message::FileDone {
                            transfer_id,
                            ok: true,
                            error: None,
                        })
                        .await?;
                        Ok(CommonOutcome::FileReceived { path, size })
                    }
                    Err(e) => {
                        self.file_failed(link, transfer_id, &e).await?;
                        Ok(CommonOutcome::Handled)
                    }
                }
            }
            Message::FileAccept {
                transfer_id,
                resume_offset,
            } => {
                self.signal_file(link, transfer_id, FileSignal::Accept(resume_offset));
                Ok(CommonOutcome::Handled)
            }
            Message::FileDone {
                transfer_id,
                ok,
                error,
            } => {
                self.signal_file(link, transfer_id, FileSignal::Done { ok, error });
                Ok(CommonOutcome::Handled)
            }
            other => Ok(CommonOutcome::NotCommon(other)),
        }
    }

    fn signal_file(&self, link: &Link, transfer_id: Uuid, signal: FileSignal) {
        if let Some(waiter) = link.file_waiters.lock().get(&transfer_id)
            && waiter.send(signal).is_err()
        {
            tracing::debug!(%transfer_id, "file sender gone");
        }
    }

    async fn file_failed(
        &self,
        link: &Link,
        transfer_id: Uuid,
        error: &BridgeError,
    ) -> BridgeResult<()> {
        self.audit
            .record(
                Some(link.peer),
                "file_transfer_failed",
                AuditOutcome::Denied,
                json!({ "transfer_id": transfer_id, "reason": error.to_string() }),
            )
            .await?;
        link.send(Message::FileDone {
            transfer_id,
            ok: false,
            error: Some(error.to_string()),
        })
        .await
    }

    async fn receive_offer(
        &self,
        link: &Arc<Link>,
        transfer_id: Uuid,
        path: String,
        size: u64,
        sha256: String,
        overwrite: bool,
    ) -> BridgeResult<CommonOutcome> {
        let Some(grant) = self.grants(link.peer).await?.file_transfer else {
            self.audit
                .record(
                    Some(link.peer),
                    "request_refused",
                    AuditOutcome::Denied,
                    json!({ "capability": Capability::FileTransfer, "request": "file_offer", "path": path }),
                )
                .await?;
            let error = Some(Self::not_granted(Capability::FileTransfer));
            link.send(Message::FileDone {
                transfer_id,
                ok: false,
                error,
            })
            .await?;
            return Ok(CommonOutcome::Refused {
                capability: Capability::FileTransfer,
                what: "file_offer",
            });
        };
        let mut incoming = link.incoming_files.lock().await;
        let started = if incoming.len() >= MAX_INCOMING_FILES || incoming.contains_key(&transfer_id)
        {
            Err(BridgeError::Transfer(
                "too many concurrent transfers".into(),
            ))
        } else {
            match IncomingFile::begin(&grant, &path, size, &sha256, overwrite).await {
                Ok((file, _)) if incoming.values().any(|f| f.part_path == file.part_path) => Err(
                    BridgeError::Transfer("the same content is already being transferred".into()),
                ),
                other => other,
            }
        };
        match started {
            Ok((file, resume_offset)) => {
                incoming.insert(transfer_id, file);
                drop(incoming);
                self.audit
                    .record(
                        Some(link.peer),
                        "file_transfer_started",
                        AuditOutcome::Allowed,
                        json!({ "transfer_id": transfer_id, "path": path, "size": size, "sha256": sha256, "resume_offset": resume_offset }),
                    )
                    .await?;
                link.send(Message::FileAccept {
                    transfer_id,
                    resume_offset,
                })
                .await?;
            }
            Err(e) => {
                drop(incoming);
                self.audit
                    .record(
                        Some(link.peer),
                        "file_transfer_rejected",
                        AuditOutcome::Denied,
                        json!({ "transfer_id": transfer_id, "path": path, "size": size, "reason": e.to_string() }),
                    )
                    .await?;
                link.send(Message::FileDone {
                    transfer_id,
                    ok: false,
                    error: Some(e.to_string()),
                })
                .await?;
            }
        }
        Ok(CommonOutcome::Handled)
    }

    async fn serve_inference(
        &self,
        link: &Arc<Link>,
        request_id: Uuid,
        model: String,
        payload: Value,
    ) -> BridgeResult<CommonOutcome> {
        let end = |error: String| Message::InferenceEnd {
            request_id,
            response: None,
            usage: None,
            error: Some(error),
        };
        // Registered before the grant is read: a grant removed from here on
        // finds the request and cancels it.
        let (cancel, signal) = CancelHandle::new();
        let reserved = {
            let mut serving = link.inference_serving.lock();
            if serving.len() >= MAX_SERVING_INFERENCE || serving.contains_key(&request_id) {
                false
            } else {
                serving.insert(request_id, cancel);
                true
            }
        };
        if !reserved {
            link.send(end("busy: too many concurrent inference requests".into()))
                .await?;
            return Ok(CommonOutcome::Handled);
        }
        if !self
            .check(link, self.inference_capability, "inference_request")
            .await?
        {
            link.cancel_serving(request_id);
            link.send(end(Self::not_granted(self.inference_capability)))
                .await?;
            return Ok(CommonOutcome::Refused {
                capability: self.inference_capability,
                what: "inference_request",
            });
        }
        let Some(backend) = self.inference.clone() else {
            link.cancel_serving(request_id);
            link.send(end("no inference backend on this device".into()))
                .await?;
            return Ok(CommonOutcome::Handled);
        };
        let link = link.clone();
        tokio::spawn(async move {
            let request = InferenceRequest {
                request_id,
                requester: link.peer,
                model,
                payload,
            };
            let sink = Arc::new(LinkChunkSink {
                link: link.clone(),
                request_id,
                seq: AtomicU64::new(0),
            });
            let mut cancelled = signal.clone();
            let infer = backend.infer(request, sink, signal);
            tokio::pin!(infer);
            // The backend is polled first so a cooperative backend always
            // sees its own cancel signal; one that ignores it is given a
            // short grace period and then dropped.
            let result = tokio::select! {
                biased;
                result = &mut infer => result,
                _ = cancelled.cancelled() => {
                    tokio::time::timeout(CANCEL_GRACE, &mut infer)
                        .await
                        .unwrap_or_else(|_| Err("cancelled".to_string()))
                }
            };
            link.inference_serving.lock().remove(&request_id);
            let message = match result {
                Ok(outcome) => Message::InferenceEnd {
                    request_id,
                    response: outcome.response,
                    usage: outcome.usage,
                    error: None,
                },
                Err(error) => Message::InferenceEnd {
                    request_id,
                    response: None,
                    usage: None,
                    error: Some(error),
                },
            };
            if let Err(e) = link.send(message).await {
                tracing::debug!(%request_id, error = %e, "could not deliver inference result");
            }
        });
        Ok(CommonOutcome::Handled)
    }

    /// Send an inference request to the peer of `link`.
    pub(crate) async fn infer(
        &self,
        link: &Arc<Link>,
        model: &str,
        payload: Value,
    ) -> BridgeResult<InferenceStream> {
        let slot = link.reserve().await?;
        Self::start_inference(link, slot, model, payload)
    }

    /// Register an inference call and send its request into `slot`. Does not
    /// wait: the call is visible to [`Link::stop_inference`] before it is sent.
    pub(crate) fn start_inference(
        link: &Arc<Link>,
        slot: SendSlot<'_>,
        model: &str,
        payload: Value,
    ) -> BridgeResult<InferenceStream> {
        let request_id = Uuid::now_v7();
        let request = Message::InferenceRequest {
            request_id,
            model: model.to_string(),
            payload,
        };
        // Found here it is this call's error; found by the writer it would
        // end the session.
        request.encode()?;
        let (events, rx) = mpsc::channel(INFERENCE_BUFFER);
        link.inference_calls.lock().insert(
            request_id,
            InferenceCall {
                model: model.to_string(),
                events,
            },
        );
        let stream = InferenceStream {
            request_id,
            events: rx,
            link: link.clone(),
            finished: false,
        };
        // Checked after registering: a session that closed while the caller
        // held the slot may already have failed its pending calls, and nobody
        // would end this one. The stream's Drop removes the registration.
        if link.is_closed() {
            return Err(BridgeError::Closed);
        }
        slot.send(request);
        Ok(stream)
    }

    /// Ask the peer for its log tail.
    pub(crate) async fn fetch_logs(
        &self,
        link: &Arc<Link>,
        max_lines: u32,
    ) -> BridgeResult<Vec<String>> {
        let request_id = Uuid::now_v7();
        let (tx, rx) = oneshot::channel();
        link.log_waiters.lock().insert(request_id, tx);
        let result = async {
            link.send(Message::LogRequest {
                request_id,
                max_lines,
            })
            .await?;
            match tokio::time::timeout(self.request_timeout, rx).await {
                Ok(Ok(Ok(lines))) => Ok(lines),
                Ok(Ok(Err(e))) if e.starts_with("refused:") => Err(BridgeError::Refused(e)),
                Ok(Ok(Err(e))) => Err(BridgeError::Transport(e)),
                Ok(Err(_)) => Err(BridgeError::Closed),
                Err(_) => Err(BridgeError::Timeout("log response")),
            }
        }
        .await;
        link.log_waiters.lock().remove(&request_id);
        result
    }

    /// Push a local file to the peer of `link`, resuming if the peer already
    /// has a prefix of the same content.
    pub(crate) async fn send_file(
        &self,
        link: &Arc<Link>,
        local: &Path,
        remote_path: &str,
        overwrite: bool,
    ) -> BridgeResult<FileReceipt> {
        crate::files::validate_relative_path(remote_path)?;
        let (size, sha256) = hash_file(local).await?;
        let transfer_id = Uuid::now_v7();
        let (tx, mut signals) = mpsc::unbounded_channel();
        link.file_waiters.lock().insert(transfer_id, tx);
        let result = self
            .send_file_inner(
                link,
                local,
                remote_path,
                overwrite,
                transfer_id,
                size,
                &sha256,
                &mut signals,
            )
            .await;
        link.file_waiters.lock().remove(&transfer_id);
        let outcome = if result.is_ok() {
            AuditOutcome::Allowed
        } else {
            AuditOutcome::Denied
        };
        let detail = json!({
            "transfer_id": transfer_id,
            "path": remote_path,
            "size": size,
            "sha256": sha256,
            "error": result.as_ref().err().map(ToString::to_string),
        });
        self.audit
            .record(Some(link.peer), "file_sent", outcome, detail)
            .await?;
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_file_inner(
        &self,
        link: &Arc<Link>,
        local: &Path,
        remote_path: &str,
        overwrite: bool,
        transfer_id: Uuid,
        size: u64,
        sha256: &str,
        signals: &mut mpsc::UnboundedReceiver<FileSignal>,
    ) -> BridgeResult<FileReceipt> {
        fn failed(error: Option<String>) -> BridgeError {
            let error = error.unwrap_or_else(|| "transfer failed".into());
            if error.starts_with("refused:") {
                BridgeError::Refused(error)
            } else {
                BridgeError::Transfer(error)
            }
        }
        link.send(Message::FileOffer {
            transfer_id,
            path: remote_path.to_string(),
            size,
            sha256: sha256.to_string(),
            overwrite,
        })
        .await?;
        let resumed_from = match next_file_signal(signals, self.request_timeout).await? {
            FileSignal::Accept(offset) if offset <= size => offset,
            FileSignal::Accept(offset) => {
                return Err(BridgeError::Protocol(format!(
                    "resume offset {offset} beyond file size {size}"
                )));
            }
            FileSignal::Done { error, .. } => return Err(failed(error)),
        };

        let mut file = tokio::fs::File::open(local).await?;
        file.seek(std::io::SeekFrom::Start(resumed_from)).await?;
        let mut offset = resumed_from;
        let mut buffer = vec![0u8; FILE_CHUNK_BYTES];
        while offset < size {
            // The receiver reports a failure as soon as it happens; stop sending then.
            if let Ok(FileSignal::Done { error, .. }) = signals.try_recv() {
                return Err(failed(error));
            }
            let want = usize::try_from((size - offset).min(FILE_CHUNK_BYTES as u64))
                .unwrap_or(FILE_CHUNK_BYTES);
            let n = file.read(&mut buffer[..want]).await?;
            if n == 0 {
                return Err(BridgeError::Transfer(
                    "local file shrank during transfer".into(),
                ));
            }
            link.send(Message::FileChunk {
                transfer_id,
                offset,
                data: buffer[..n].to_vec(),
            })
            .await?;
            offset += n as u64;
        }
        link.send(Message::FileEnd { transfer_id }).await?;
        loop {
            match next_file_signal(signals, self.request_timeout).await? {
                FileSignal::Done { ok: true, .. } => {
                    return Ok(FileReceipt {
                        transfer_id,
                        size,
                        sha256: sha256.to_string(),
                        resumed_from,
                    });
                }
                FileSignal::Done { error, .. } => return Err(failed(error)),
                FileSignal::Accept(_) => continue,
            }
        }
    }
}

async fn next_file_signal(
    signals: &mut mpsc::UnboundedReceiver<FileSignal>,
    timeout: Duration,
) -> BridgeResult<FileSignal> {
    match tokio::time::timeout(timeout, signals.recv()).await {
        Ok(Some(signal)) => Ok(signal),
        Ok(None) => Err(BridgeError::Closed),
        Err(_) => Err(BridgeError::Timeout("file transfer response")),
    }
}

/// Keep a log response well inside one frame.
fn clamp_log_lines(lines: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut bytes = 0usize;
    // Newest lines are the most useful: walk backwards, then restore order.
    for line in lines.into_iter().rev().take(MAX_LOG_LINES as usize) {
        let line: String = line.chars().take(MAX_LOG_LINE_CHARS).collect();
        // JSON escaping can at worst multiply the size by six.
        bytes += line.len() * 6 + 4;
        if bytes > MAX_LOG_BYTES {
            break;
        }
        kept.push(line);
    }
    kept.reverse();
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_responses_are_bounded_and_keep_the_newest_lines() {
        let lines: Vec<String> = (0..5000).map(|i| format!("line {i}")).collect();
        let kept = clamp_log_lines(lines);
        assert_eq!(kept.len(), 1000);
        assert_eq!(kept.last().unwrap(), "line 4999");
        assert_eq!(kept.first().unwrap(), "line 4000");

        let huge = vec!["x".repeat(100_000); 100];
        let kept = clamp_log_lines(huge);
        assert!(kept.iter().all(|l| l.chars().count() == MAX_LOG_LINE_CHARS));
        let message = Message::LogResponse {
            request_id: Uuid::now_v7(),
            lines: kept,
            error: None,
        };
        assert!(message.encode().is_ok());
    }
}
