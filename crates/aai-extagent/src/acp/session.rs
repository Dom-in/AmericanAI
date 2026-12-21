//! One ACP conversation: start the agent, give it the task, pass its
//! permission requests to a person, and shut it down.

use super::ask::{Choices, PermissionAnswer, PermissionBroker, cancelled, question};
use super::tracker::Tracker;
use super::wire::{self, INVALID_PARAMS, Line, LineReader, MAX_MESSAGE, METHOD_NOT_FOUND};
use super::{
    ERR_AUTH_REQUIRED, ID_INITIALIZE, ID_NEW_SESSION, ID_PROMPT, Incoming, PROTOCOL_VERSION,
};
use crate::error::{ExtAgentError, ExtResult};
use crate::launch::{
    Confined, ExitKind, HeadTail, LaunchOutcome, LaunchPlan, capture, join, spawn_confined,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinError, JoinSet};
use tokio_util::sync::CancellationToken;

/// How long one question waits for a person. Then the answer is no.
const MAX_WAIT_FOR_PERSON: Duration = Duration::from_secs(12 * 60 * 60);
/// Hard end of a run, time spent waiting for a person included.
const MAX_TOTAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Time to exit by itself after the task ended and stdin closed.
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// Questions open at the same time, and in one run.
const MAX_OPEN_ASKS: usize = 8;
const MAX_ASKS: usize = 500;
/// Output lines that are not protocol messages before the run is given up.
const MAX_JUNK_LINES: usize = 1000;

pub(crate) struct AcpRun<'a> {
    /// `stdin` is ignored: the conversation uses its own pipe.
    pub plan: &'a LaunchPlan,
    pub prompt: &'a str,
    /// The API key in key mode, kept out of every question.
    pub secret: Option<&'a str>,
    /// Who answers permission requests. `None`: all are declined.
    pub broker: Option<Arc<dyn PermissionBroker>>,
    pub cancel: &'a CancellationToken,
}

enum End {
    /// The agent answered `session/prompt` with a stop reason.
    TurnEnded,
    TimedOut,
    Cancelled,
    /// The agent's output ended first.
    Gone,
    /// We gave up, with fixed owner-facing text.
    Failed(String),
}

/// Run one task. The second value is notes for the owner; they hold fixed
/// text and numbers only, never the agent's words. The third is how many of
/// its requests were declined.
pub(crate) async fn run(run: AcpRun<'_>) -> ExtResult<(LaunchOutcome, Vec<String>, usize)> {
    if run.cancel.is_cancelled() {
        return Err(ExtAgentError::Cancelled);
    }
    let started = Instant::now();
    let Confined { mut child, guard } = spawn_confined(run.plan, Stdio::piped())?;
    let missing = |what: &str| ExtAgentError::ProcessControl(format!("{what} was not captured"));
    let stdin = child.stdin.take().ok_or_else(|| missing("stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| missing("stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| missing("stderr"))?;
    let err_task = tokio::spawn(capture(stderr, run.plan.max_stderr_bytes, None));
    let (out, outbox) = mpsc::unbounded_channel();
    tokio::spawn(write_messages(stdin, outbox));

    let mut talk = Talk::new(&run, stdout, out);
    let end = talk.converse().await;
    // One still open when it ended was not allowed either.
    let declined = talk.declined + talk.open.len();
    let (seen, mut notes) = talk.hang_up(&end, &mut child).await;
    let exit = match end {
        Ok(End::TurnEnded) => Ok(ExitKind::TurnEnded),
        Ok(End::TimedOut) => Ok(ExitKind::TimedOut),
        Ok(End::Cancelled) => Err(ExtAgentError::Cancelled),
        Ok(End::Failed(reason)) => Ok(ExitKind::Stopped { reason }),
        Ok(End::Gone) => Ok(ExitKind::Stopped {
            reason: match exit_code(&mut child).await {
                Some(c) => {
                    format!("the agent ended before the task was finished (exit code {c})")
                }
                None => "the agent closed the connection before the task was finished".into(),
            },
        }),
        Err(e) => Err(e),
    };
    // Always the whole tree, as for every other CLI.
    guard.terminate();
    if let Err(e) = child.start_kill() {
        tracing::debug!(error = %e, "direct child kill after job termination");
    }
    child
        .wait()
        .await
        .map_err(|e| ExtAgentError::io("reaping the agent", e))?;
    let err = join(err_task).await?;
    drop(guard);
    let exit = exit?;
    if let ExitKind::Stopped { reason } = &exit {
        notes.push(reason.clone());
    }
    let seen = seen.finish();
    Ok((
        LaunchOutcome {
            exit,
            stdout: seen.text,
            stderr: err.text,
            stdout_truncated: seen.truncated,
            stderr_truncated: err.truncated,
            duration: started.elapsed(),
        },
        notes,
        declined,
    ))
}

async fn exit_code(child: &mut Child) -> Option<i32> {
    match tokio::time::timeout(EXIT_GRACE, child.wait()).await {
        Ok(Ok(status)) => status.code(),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "reading the agent's exit code");
            None
        }
        Err(_) => None,
    }
}

/// Writes messages until the conversation hangs up, then closes stdin.
/// On its own task, so a full pipe never stops us from reading.
async fn write_messages(mut stdin: ChildStdin, mut outbox: mpsc::UnboundedReceiver<Value>) {
    while let Some(message) = outbox.recv().await {
        let line = format!("{message}\n");
        let written = match stdin.write_all(line.as_bytes()).await {
            Ok(()) => stdin.flush().await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            // The agent is gone; the reader sees the end of its output.
            tracing::debug!(error = %e, "writing to the agent");
            return;
        }
    }
}

/// A question a person is deciding.
struct Open {
    id: Value,
    call: String,
    choices: Choices,
    task: AbortHandle,
}

struct Talk<'a> {
    run: &'a AcpRun<'a>,
    reader: LineReader<ChildStdout>,
    seen: HeadTail,
    out: mpsc::UnboundedSender<Value>,
    session: Option<String>,
    tracker: Tracker,
    asks: JoinSet<(String, PermissionAnswer)>,
    /// By the request id's JSON text.
    open: HashMap<String, Open>,
    asked: usize,
    declined: usize,
    not_one_time: usize,
    junk: usize,
    mode_changed: bool,
}

impl<'a> Talk<'a> {
    fn new(run: &'a AcpRun<'a>, stdout: ChildStdout, out: mpsc::UnboundedSender<Value>) -> Self {
        Self {
            run,
            reader: LineReader::new(stdout, MAX_MESSAGE),
            seen: HeadTail::new(run.plan.max_stdout_bytes),
            out,
            session: None,
            tracker: Tracker::default(),
            asks: JoinSet::new(),
            open: HashMap::new(),
            asked: 0,
            declined: 0,
            not_one_time: 0,
            junk: 0,
            mode_changed: false,
        }
    }

    fn send(&self, message: Value) {
        if self.out.send(message).is_err() {
            tracing::debug!("the agent's input is closed; message dropped");
        }
    }

    /// Withdraw open questions and close the agent's stdin. After a normal
    /// end the agent gets a moment to exit by itself.
    async fn hang_up(self, end: &ExtResult<End>, child: &mut Child) -> (HeadTail, Vec<String>) {
        let notes = self.notes();
        let Self {
            mut reader,
            mut seen,
            out,
            mut asks,
            ..
        } = self;
        asks.abort_all();
        drop(out);
        if matches!(end, Ok(End::TurnEnded)) {
            // Keep reading, so the agent cannot block on a full pipe.
            let drain = async {
                loop {
                    match reader.next().await {
                        Ok(Line::Text(t)) => seen.push_line(&t),
                        Ok(Line::TooLong) => {}
                        Ok(Line::Eof) => break,
                        Err(e) => {
                            tracing::debug!(error = %e, "reading the agent's last output");
                            break;
                        }
                    }
                }
            };
            let exited = async { tokio::join!(drain, child.wait()) };
            if tokio::time::timeout(EXIT_GRACE, exited).await.is_err() {
                tracing::debug!("the agent did not exit by itself; it is stopped");
            }
        }
        (seen, notes)
    }

    async fn converse(&mut self) -> ExtResult<End> {
        self.send(wire::request(
            ID_INITIALIZE,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                // Nothing is offered: the agent uses its own tools in the worktree.
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false,
                },
                "clientInfo": {
                    "name": "americanai",
                    "title": "AmericanAI",
                    "version": env!("CARGO_PKG_VERSION"),
                },
            }),
        ));
        let started = Instant::now();
        // The agent's own time: it does not run while a person decides.
        let mut left = self.run.plan.timeout;
        loop {
            let counting = self.open.is_empty();
            let total_left = MAX_TOTAL.saturating_sub(started.elapsed());
            let limit = if counting {
                left.min(total_left)
            } else {
                total_left
            };
            let turn = Instant::now();
            tokio::select! {
                biased;
                _ = self.run.cancel.cancelled() => return Ok(End::Cancelled),
                _ = tokio::time::sleep(limit) => return Ok(End::TimedOut),
                Some(done) = self.asks.join_next(), if !self.asks.is_empty() => {
                    self.answered(done);
                }
                line = self.reader.next() => {
                    let line = line
                        .map_err(|e| ExtAgentError::io("reading the agent's output", e))?;
                    if let Some(end) = self.received(line) {
                        return Ok(end);
                    }
                }
            }
            if counting {
                left = left.saturating_sub(turn.elapsed());
            }
        }
    }

    fn received(&mut self, line: Line) -> Option<End> {
        let text = match line {
            Line::Eof => return Some(End::Gone),
            Line::TooLong => {
                return Some(End::Failed(format!(
                    "the agent sent a message larger than {} MB",
                    MAX_MESSAGE / (1024 * 1024)
                )));
            }
            Line::Text(t) => t,
        };
        self.seen.push_line(&text);
        if text.trim().is_empty() {
            return None;
        }
        match wire::parse_line(&text) {
            Some(Incoming::Response { id, result }) => self.response(&id, result),
            Some(Incoming::Request { id, method, params }) => {
                self.request(id, &method, &params);
                None
            }
            Some(Incoming::Notification { method, params }) => {
                self.notification(&method, &params);
                None
            }
            None => {
                self.junk += 1;
                (self.junk > MAX_JUNK_LINES).then(|| {
                    End::Failed(
                        "the program's output is not the Agent Client Protocol; check that its \
                         start arguments turn the protocol on"
                            .into(),
                    )
                })
            }
        }
    }

    fn response(&mut self, id: &Value, result: Result<Value, wire::RpcError>) -> Option<End> {
        let expected = match (&self.session, id.as_u64()) {
            (None, Some(n @ (ID_INITIALIZE | ID_NEW_SESSION))) => n,
            (Some(_), Some(ID_PROMPT)) => ID_PROMPT,
            _ => {
                tracing::debug!("the agent answered something that was not asked");
                return None;
            }
        };
        let result = match result {
            Ok(r) => r,
            Err(e) if e.code == ERR_AUTH_REQUIRED => {
                return Some(End::Failed("the agent asks you to sign in first".into()));
            }
            // Its message is untrusted: it is in the report's fenced part only.
            Err(e) => {
                return Some(End::Failed(format!(
                    "the agent reported an error (code {})",
                    e.code
                )));
            }
        };
        match expected {
            ID_INITIALIZE => self.open_session(&result),
            ID_NEW_SESSION => self.give_task(&result),
            _ => Some(End::TurnEnded),
        }
    }

    fn open_session(&mut self, initialized: &Value) -> Option<End> {
        let version = initialized.get("protocolVersion").and_then(Value::as_u64);
        if version != Some(PROTOCOL_VERSION) {
            return Some(End::Failed(match version {
                Some(v) => format!(
                    "the agent speaks version {v} of the Agent Client Protocol; AmericanAI \
                     speaks version {PROTOCOL_VERSION}"
                ),
                None => "the agent did not say which protocol version it speaks".into(),
            }));
        }
        let Some(cwd) = self.run.plan.cwd.to_str() else {
            return Some(End::Failed("the worktree path is not valid Unicode".into()));
        };
        self.send(wire::request(
            ID_NEW_SESSION,
            "session/new",
            json!({ "cwd": cwd, "mcpServers": [] }),
        ));
        None
    }

    fn give_task(&mut self, opened: &Value) -> Option<End> {
        let Some(session) = opened.get("sessionId").and_then(Value::as_str) else {
            return Some(End::Failed("the agent did not open a session".into()));
        };
        self.send(wire::request(
            ID_PROMPT,
            "session/prompt",
            json!({
                "sessionId": session,
                "prompt": [{ "type": "text", "text": self.run.prompt }],
            }),
        ));
        self.session = Some(session.to_string());
        None
    }

    fn our_session(&self, params: &Value) -> bool {
        self.session.is_some()
            && params.get("sessionId").and_then(Value::as_str) == self.session.as_deref()
    }

    fn notification(&mut self, method: &str, params: &Value) {
        match method {
            "session/update" if self.our_session(params) => {
                let Some(update) = params.get("update") else {
                    return;
                };
                match update.get("sessionUpdate").and_then(Value::as_str) {
                    Some("tool_call" | "tool_call_update") => {
                        if let Some(changed) = self.tracker.update(update) {
                            // The person is looking at something else now.
                            self.withdraw(|o| o.call == changed);
                        }
                    }
                    Some("current_mode_update") => self.mode_changed = true,
                    _ => {}
                }
            }
            "$/cancel_request" => {
                if let Some(id) = params.get("requestId")
                    && let Some(o) = self.open.remove(&id.to_string())
                {
                    o.task.abort();
                    self.send(wire::ok(&o.id, cancelled()));
                }
            }
            _ => {}
        }
    }

    /// Decline open questions that no longer stand.
    fn withdraw(&mut self, stale: impl Fn(&Open) -> bool) {
        let gone: Vec<String> = self
            .open
            .iter()
            .filter(|(_, o)| stale(o))
            .map(|(k, _)| k.clone())
            .collect();
        for key in gone {
            if let Some(o) = self.open.remove(&key) {
                o.task.abort();
                self.reply(&o.id, &o.choices, PermissionAnswer::Decline);
            }
        }
    }

    fn reply(&mut self, id: &Value, choices: &Choices, answer: PermissionAnswer) {
        if answer == PermissionAnswer::Decline {
            self.declined += 1;
        }
        self.send(wire::ok(id, choices.reply(answer)));
    }

    fn request(&mut self, id: Value, method: &str, params: &Value) {
        if method != "session/request_permission" {
            self.send(wire::error(
                &id,
                METHOD_NOT_FOUND,
                "AmericanAI does not offer this method",
            ));
            return;
        }
        let key = id.to_string();
        let call = params
            .pointer("/toolCall/toolCallId")
            .and_then(Value::as_str);
        let (true, Some(call), false) =
            (self.our_session(params), call, self.open.contains_key(&key))
        else {
            self.send(wire::error(
                &id,
                INVALID_PARAMS,
                "not a valid permission request for this session",
            ));
            return;
        };
        let choices = Choices::read(params.get("options").unwrap_or(&Value::Null));
        if choices.allow_once.is_none() {
            self.not_one_time += 1;
            self.reply(&id, &choices, PermissionAnswer::Decline);
            return;
        }
        let known = self.tracker.describe(call, &params["toolCall"]);
        let room = self.asked < MAX_ASKS && self.open.len() < MAX_OPEN_ASKS;
        let (Some(broker), Some(ask), true) = (
            self.run.broker.clone(),
            question(known, self.run.secret),
            room,
        ) else {
            self.reply(&id, &choices, PermissionAnswer::Decline);
            return;
        };
        self.asked += 1;
        let answered = key.clone();
        let task = self.asks.spawn(async move {
            let answer = tokio::time::timeout(MAX_WAIT_FOR_PERSON, broker.ask(ask))
                .await
                .unwrap_or(PermissionAnswer::Decline);
            (answered, answer)
        });
        self.open.insert(
            key,
            Open {
                id,
                call: call.to_string(),
                choices,
                task,
            },
        );
    }

    fn answered(&mut self, done: Result<(String, PermissionAnswer), JoinError>) {
        match done {
            Ok((key, answer)) => {
                if let Some(o) = self.open.remove(&key) {
                    self.reply(&o.id, &o.choices, answer);
                }
            }
            // Withdrawn and already answered.
            Err(e) if e.is_cancelled() => {}
            Err(e) => {
                tracing::error!(error = %e, "asking for permission failed; declined");
                let failed = e.id();
                self.withdraw(|o| o.task.id() == failed);
            }
        }
    }

    fn notes(&self) -> Vec<String> {
        let mut notes = Vec::new();
        if self.declined > 0 {
            notes.push(format!(
                "{} permission request(s) of the agent were not allowed",
                self.declined
            ));
        }
        if self.not_one_time > 0 {
            notes.push(format!(
                "{} of them offered no one-time permission; AmericanAI never gives a lasting one",
                self.not_one_time
            ));
        }
        if self.mode_changed {
            notes.push(
                "the agent changed its own working mode during the run; it may have asked less \
                 often after that, so check the changes with care"
                    .into(),
            );
        }
        notes
    }
}
