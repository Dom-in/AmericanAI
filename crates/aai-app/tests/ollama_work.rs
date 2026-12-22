//! Work on a single local Ollama model, against a loopback stand-in that
//! answers like Ollama does (see docs/integrations/providers/ollama.md "Tool
//! use errors"): a chat without tools gets an answer, a request with tools
//! fails the way a small model makes it fail. No real Ollama is contacted.
//! Requests go to the native `/api/chat`, the only one that takes
//! `options.num_ctx` (the context the model is loaded with).
//!
//! The owner's report: "all options exhausted: qwen3.5:4b on "Ollama":
//! already failed for this work", while chatting with the model works.

use aai_app::AppCore;
use aai_core::id::{AccountId, CompanyId, EmployeeId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_runtime::{AgentStatus, LOST_BAD_TOOL_CALLS, LOST_NO_TOOLS};
use aai_tasks::{NewTask, TaskStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const WAIT: Duration = Duration::from_secs(30);
const MODEL: &str = "qwen3.5:4b";

const TAGS: &str = r#"{"models":[{"name":"qwen3.5:4b","model":"qwen3.5:4b","size":3400000000,"details":{"family":"qwen35","parameter_size":"4B"}}]}"#;
/// `/api/show`: the model says it can use tools (as qwen3.5 does).
const SHOW: &str = r#"{"capabilities":["completion","tools","thinking"],"model_info":{"qwen35.context_length":262144}}"#;
/// One line of `/api/chat`: a whole answer, and the last line of a stream.
const ANSWER: &str = r#"{"model":"qwen3.5:4b","message":{"role":"assistant","content":"Hello! How can I help?"},"done":true,"done_reason":"stop","prompt_eval_count":20,"eval_count":7}"#;

/// How the stand-in fails a request that carries tools.
#[derive(Clone, Copy)]
enum WithTools {
    /// Ollama's Qwen 3.5 parser on a broken call: 500 with its own words.
    UnreadableCall,
    /// A model without the `tools` capability: 400.
    NoTools,
    /// It answers.
    Answers,
}

impl WithTools {
    fn response(self) -> (u16, &'static str) {
        match self {
            Self::UnreadableCall => (
                500,
                r#"{"error":"XML syntax error on line 1: unexpected EOF"}"#,
            ),
            Self::NoTools => (
                400,
                r#"{"error":"registry.ollama.ai/library/qwen3.5:4b does not support tools"}"#,
            ),
            Self::Answers => (200, ANSWER),
        }
    }
}

/// Read one whole HTTP request (headers and a Content-Length body).
async fn read_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text[..end]
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Requests to `/api/chat`: how many with tools, how many without, and their bodies.
#[derive(Default)]
struct Counts {
    with_tools: AtomicUsize,
    without: AtomicUsize,
    bodies: std::sync::Mutex<Vec<serde_json::Value>>,
}

async fn serve(mode: WithTools, counts: Arc<Counts>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let counts = counts.clone();
            tokio::spawn(async move {
                let req = read_request(&mut sock).await;
                let line = req.lines().next().unwrap_or_default().to_string();
                let body = req.split_once("\r\n\r\n").map_or("", |(_, b)| b);
                let (status, text) = if line.starts_with("GET /api/tags") {
                    (200, TAGS)
                } else if line.starts_with("POST /api/show") {
                    (200, SHOW)
                } else if line.starts_with("GET /api/version") {
                    (200, r#"{"version":"0.13.0"}"#)
                } else if line.starts_with("POST /api/chat") {
                    counts
                        .bodies
                        .lock()
                        .unwrap()
                        .push(serde_json::from_str(body).unwrap_or_default());
                    if body.contains(r#""tools":"#) {
                        counts.with_tools.fetch_add(1, Ordering::SeqCst);
                        mode.response()
                    } else {
                        counts.without.fetch_add(1, Ordering::SeqCst);
                        (200, ANSWER)
                    }
                } else {
                    (404, r#"{"error":"not found"}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                    text.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://{addr}")
}

struct World {
    core: AppCore,
    company: CompanyId,
    account: AccountId,
    counts: Arc<Counts>,
    _owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn world(mode: WithTools) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    let counts = Arc::new(Counts::default());
    let url = serve(mode, counts.clone()).await;
    let account = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Ollama,
            display_name: "Ollama".into(),
            base_url: Some(url),
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap()
        .id;
    core.gateway.discover_models(account).await.unwrap();
    World {
        core,
        company,
        account,
        counts,
        _owner: session.actor(),
        _dir: dir,
    }
}

impl World {
    async fn employee(&self) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn run_task(&self, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, "Fix the login bug");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        t.id
    }

    /// The run's status and the reason the owner reads.
    async fn outcome(&self, task: TaskId) -> (TaskStatus, AgentStatus, String) {
        let view = self.core.task_view(task).await.unwrap();
        let run = self.core.engine.store().get(view.runs[0].id).await.unwrap();
        (
            view.detail.task.status,
            run.status,
            run.state.status_reason.unwrap_or_default(),
        )
    }

    /// Chat with the model, as the chat page does: no tools.
    async fn chat(&self) -> Result<ChatResponse, GatewayError> {
        let req = ChatRequest {
            model: MODEL.into(),
            messages: vec![Message::user("Hello")],
            ..Default::default()
        };
        self.core
            .gateway
            .chat(self.account, &req, &CallContext::default())
            .await
    }
}

#[tokio::test]
async fn a_small_model_that_writes_unreadable_tool_calls_says_so_and_keeps_its_account() {
    let w = world(WithTools::UnreadableCall).await;
    // Chat works: no tools are sent, so nothing has to be parsed.
    assert_eq!(w.chat().await.unwrap().text(), "Hello! How can I help?");

    let ada = w.employee().await;
    let task = w.run_task(ada).await;

    let (task_status, run_status, reason) = w.outcome(task).await;
    assert_eq!(task_status, TaskStatus::Waiting);
    assert_eq!(run_status, AgentStatus::WaitingForResources);
    assert!(
        reason.starts_with(&format!("{MODEL} on \"")) && reason.contains(LOST_BAD_TOOL_CALLS),
        "{reason}"
    );
    assert!(
        reason.contains("XML syntax error"),
        "the provider's words stay: {reason}"
    );
    assert!(!reason.contains("already failed for this work"), "{reason}");
    // Asked again a few times, then no more: bounded.
    assert_eq!(w.counts.with_tools.load(Ordering::SeqCst), 3);

    // The model's broken answer is not the account's fault: chat still works,
    // and the account is not put on a cooldown.
    let account = w.core.gateway.account(w.account).await.unwrap();
    assert_eq!(
        account.health.consecutive_failures, 0,
        "{:?}",
        account.health
    );
    assert!(account.health.unavailable_until.is_none());
    assert!(w.chat().await.is_ok());
}

#[tokio::test]
async fn a_model_without_tools_says_it_cannot_use_tools() {
    let w = world(WithTools::NoTools).await;
    assert!(w.chat().await.is_ok());

    let ada = w.employee().await;
    let task = w.run_task(ada).await;

    let (task_status, run_status, reason) = w.outcome(task).await;
    // Before, this was an "invalid request" and the work failed for good.
    assert_eq!(task_status, TaskStatus::Waiting, "{reason}");
    assert_eq!(run_status, AgentStatus::WaitingForResources);
    assert!(
        reason.starts_with(&format!("{MODEL} on \"")) && reason.contains(LOST_NO_TOOLS),
        "{reason}"
    );
    // Retrying cannot give the model tools: asked once.
    assert_eq!(w.counts.with_tools.load(Ordering::SeqCst), 1);
}

/// Ollama loads a model with 4096 tokens of context unless told otherwise and
/// cuts a longer prompt without an error. Work prompts are longer than that, so
/// every request names the context, the same window the router plans with:
/// 16384 by default (not the trained 262144, which would not fit in memory),
/// or what the owner set for the model.
#[tokio::test]
async fn a_long_work_prompt_is_sent_with_a_context_it_fits_in() {
    let w = world(WithTools::Answers).await;
    // The router plans with the window the model is loaded with.
    let models = w.core.gateway.models(None).await.unwrap();
    let model = models.iter().find(|m| m.info.model_id == MODEL).unwrap();
    assert_eq!(
        model.info.context_window,
        Some(aai_gateway::providers::ollama::DEFAULT_CONTEXT)
    );

    let ada = w.employee().await;
    // About 9000 tokens: more than Ollama's default 4096, less than 16384.
    let long = "The login form must keep the user's e-mail after a failed attempt. ".repeat(500);
    let mut new = NewTask::new(w.company, "Fix the login bug");
    new.description = long.clone();
    new.status = Some(TaskStatus::Ready);
    let t = w.core.owner_tasks().create_task(new).await.unwrap();
    w.core.owner_tasks().assign(t.id, ada).await.unwrap();
    w.core.start_task_work(t.id).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");

    let work: Vec<_> = w
        .counts
        .bodies
        .lock()
        .unwrap()
        .iter()
        .filter(|b| b.get("tools").is_some())
        .cloned()
        .collect();
    assert!(!work.is_empty(), "no work request was sent");
    for body in &work {
        assert_eq!(body["options"]["num_ctx"], 16_384, "{}", body["options"]);
        let sent = body["messages"].to_string();
        assert!(sent.contains(long.trim_end()), "the whole task is sent");
        // Our own rough measure (4 characters a token) fits the window.
        assert!(sent.len() / 4 < 16_384, "{} characters", sent.len());
    }

    // The owner raises the window for the model: requests use it.
    w.core
        .gateway
        .set_model_overrides(
            w.account,
            MODEL,
            &ModelOverrides {
                context_window: Some(65_536),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(w.chat().await.is_ok());
    let last = w.counts.bodies.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last["options"]["num_ctx"], 65_536);
}
