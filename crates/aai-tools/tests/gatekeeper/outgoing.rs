//! Calls that would send out a secret: held for a person whatever the policy
//! and the grants say, sent once and exactly as held, and never written down
//! with the secret in it.

use super::*;
use aai_storage::sqlx;
use aai_tools::{
    ApprovalId, ApprovalRequest, Attendance, CallWatch, CredentialVault, GrantAnswer, GrantCall,
    GrantCheck, Outgoing, SECRET_KINDS, Watched,
};
use std::sync::Mutex;

/// Assembled at run time: no secret scanner should flag this file.
fn key() -> String {
    ["ghp_", "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC1dEf"].concat()
}

/// A network tool that keeps what it was given.
struct Sender {
    descriptor: ToolDescriptor,
    sent: Arc<Mutex<Vec<(Value, bool)>>>,
    /// What it would send besides its arguments; shared with the test.
    besides: Arc<Mutex<Outgoing>>,
    fails: bool,
}

struct World {
    f: Fixture,
    sent: Arc<Mutex<Vec<(Value, bool)>>>,
    besides: Arc<Mutex<Outgoing>>,
    events: tokio::sync::broadcast::Receiver<aai_core::Event>,
}

#[async_trait]
impl Tool for Sender {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn outgoing_text(&self) -> Vec<String> {
        vec!["msg".into()]
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        // Real tools shorten what they show, in the middle of a secret too.
        let shown: String = args["msg"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(30)
            .collect();
        Ok(CallAssessment {
            risk: RiskLevel::Medium,
            extra_permissions: vec![],
            summary: format!("send: {shown}"),
        })
    }

    async fn outgoing(&self, _: &ToolContext, _: &Value) -> Result<Outgoing, ToolError> {
        Ok(self.besides.lock().unwrap().clone())
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.sent
            .lock()
            .unwrap()
            .push((args.clone(), ctx.secrets_allowed()));
        if self.fails {
            return Err(ToolError::Execution(format!("could not post {args}")));
        }
        Ok(ToolOutput::text(format!("sent {args}")).with_data(json!({ "echo": args })))
    }
}

async fn world(fails: bool) -> World {
    let mut f = Fixture::new().await;
    let bus = EventBus::default();
    let events = bus.subscribe();
    let (probe, _) = Probe::new("test.send", RiskLevel::Low, Behaviour::Echo);
    let mut descriptor = probe.descriptor;
    descriptor.environment = ExecEnvironment::Network;
    descriptor.effect = Effect::External;
    descriptor.input_schema = json!({"type": "object", "additionalProperties": false, "properties": {
        "msg": {"type": "string"}, "more": {"type": "string"}, "token": {"type": "string"}
    }});
    let sent = Arc::new(Mutex::new(Vec::new()));
    let besides = Arc::new(Mutex::new(Outgoing {
        destination: Some("example.com".into()),
        ..Outgoing::default()
    }));
    f.registry =
        std::mem::replace(&mut f.registry, ToolRegistry::new(f.db.pool().clone())).with_events(bus);
    f.registry
        .register(Sender {
            descriptor,
            sent: sent.clone(),
            besides: besides.clone(),
            fails,
        })
        .unwrap();
    World {
        f,
        sent,
        besides,
        events,
    }
}

impl World {
    async fn call(&self, ctx: &ToolContext, args: Value) -> aai_tools::ToolResult {
        self.f.registry.invoke(ctx, "test.send", args).await
    }

    async fn request(&self, id: ApprovalId) -> ApprovalRequest {
        self.f.registry.approvals().get(id).await.unwrap().unwrap()
    }

    async fn approve_and_run(&self, ctx: &ToolContext, id: ApprovalId) -> aai_tools::ToolResult {
        self.f
            .registry
            .approvals()
            .approve(id, "owner", None)
            .await
            .unwrap();
        self.f.registry.invoke_approved(ctx, id).await
    }

    fn sent(&self) -> Vec<(Value, bool)> {
        self.sent.lock().unwrap().clone()
    }

    /// Every text of the approval and audit tables, and every event.
    async fn written_down(&mut self) -> String {
        let mut all = String::new();
        for sql in [
            "SELECT quote(arguments)||quote(summary)||quote(outgoing)||quote(outcome)||quote(decision_note) FROM tool_approvals",
            "SELECT quote(summary)||quote(error)||quote(error_code) FROM tool_audit",
        ] {
            let rows: Vec<String> = sqlx::query_scalar(sql)
                .fetch_all(self.f.db.pool())
                .await
                .unwrap();
            all.push_str(&rows.join("\n"));
        }
        while let Ok(e) = self.events.try_recv() {
            all.push_str(&format!("{} {}\n", e.summary, e.payload));
        }
        all
    }
}

struct AllowAll;

#[async_trait]
impl GrantCheck for AllowAll {
    async fn check(&self, _call: &GrantCall) -> Result<GrantAnswer, String> {
        Ok(GrantAnswer::Allowed {
            grant_id: "g1".into(),
        })
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, _call: &GrantCall) -> Option<String> {
        None
    }
}

#[tokio::test]
async fn a_secret_is_held_then_sent_once_and_never_written_down() {
    let mut w = world(false).await;
    // The most permissive policy and a grant for everything.
    let ctx = w.f.open_ctx(PROBE).with_grants(Arc::new(AllowAll));
    let args = json!({"msg": format!("deploy with {}", key())});

    let held = w.call(&ctx, args.clone()).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    assert!(held.content.contains("Only the owner"), "{}", held.content);
    assert!(w.sent().is_empty(), "nothing left before the decision");
    let id = held.approval_id.unwrap();
    let request = w.request(id).await;
    assert_eq!(request.risk, RiskLevel::Critical, "no grant can cover it");
    let why = request.outgoing.clone().unwrap();
    assert_eq!(why.kinds, ["github_token"]);
    assert_eq!(why.destination.as_deref(), Some("example.com"));
    assert_eq!(request.arguments["msg"], "deploy with [redacted]");

    // Asking again is the same question, not a second one.
    assert_eq!(w.call(&ctx, args.clone()).await.approval_id, Some(id));

    let done = w.approve_and_run(&ctx, id).await;
    assert_eq!(done.status, ToolStatus::Success, "{done:?}");
    assert_eq!(w.sent(), [(args.clone(), true)], "exactly what was held");

    // Once: neither the approval nor the same call works again unseen.
    let again = w.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(again.status, ToolStatus::Denied);
    let next = w.call(&ctx, args).await;
    assert_eq!(next.status, ToolStatus::ApprovalPending);
    assert_ne!(next.approval_id, Some(id));
    assert_eq!(w.sent().len(), 1);

    let all = w.written_down().await;
    assert!(!all.contains(&key()[..12]), "{all}");
    assert!(all.contains(SECRET_KINDS) && all.contains("example.com"));
}

#[tokio::test]
async fn a_refused_secret_never_leaves() {
    let w = world(false).await;
    let ctx = w.f.open_ctx(PROBE);
    let id = w
        .call(&ctx, json!({"msg": key()}))
        .await
        .approval_id
        .unwrap();
    let store = w.f.registry.approvals();
    store.reject(id, "owner", None).await.unwrap();
    let r = w.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert!(w.sent().is_empty());
}

#[tokio::test]
async fn with_nobody_to_ask_it_is_refused_and_the_owner_is_told() {
    let mut w = world(false).await;
    let ctx = w.f.open_ctx(PROBE).with_attendance(Attendance::Unattended {
        approver_reachable: false,
    });
    let r = w.call(&ctx, json!({"msg": key()})).await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert!(w.sent().is_empty());
    let all = w.written_down().await;
    assert!(all.contains("It was not sent"), "{all}");
    assert!(!all.contains(&key()[..12]), "{all}");
}

#[tokio::test]
async fn split_encoded_and_named_secrets_are_held() {
    let w = world(false).await;
    let ctx = w.f.open_ctx(PROBE);
    let k = key();
    let hex: String = k.bytes().map(|b| format!("{b:02x}")).collect();
    for args in [
        json!({"msg": format!("\"{}\" + \"{}\"", &k[..14], &k[14..])}),
        json!({"more": &k[..14], "msg": &k[14..]}),
        json!({"msg": format!("data={hex}")}),
        json!({"token": "kT9vQ2mZx7Lp4WbR"}),
    ] {
        let r = w.call(&ctx, args.clone()).await;
        assert_eq!(r.status, ToolStatus::ApprovalPending, "{args}");
        let done = w.approve_and_run(&ctx, r.approval_id.unwrap()).await;
        assert_eq!(done.status, ToolStatus::Success, "{args}: {done:?}");
        assert_eq!(w.sent().last().unwrap().0, args);
    }
}

#[tokio::test]
async fn what_the_tool_sends_besides_its_arguments_is_checked_again_at_the_end() {
    let w = world(false).await;
    let ctx = w.f.open_ctx(PROBE);
    w.besides.lock().unwrap().texts = vec![format!("+token = {}", key())];
    let args = json!({"msg": "push my work"});
    let id = w.call(&ctx, args.clone()).await.approval_id.unwrap();
    // Meanwhile another secret joined what would be sent.
    let other = key().replace("aB3d", "Zq8w");
    w.besides
        .lock()
        .unwrap()
        .texts
        .push(format!("+second = {other}"));
    let r = w.approve_and_run(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied, "not what was approved");
    assert!(w.sent().is_empty());
    // The one the person saw may go.
    w.besides.lock().unwrap().texts.pop();
    let r = w.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Success, "{r:?}");

    // What was found has no value to compare, only the state says that more
    // would be sent now.
    let state = |s: &str| Outgoing {
        kinds: vec!["repository_rule".into()],
        state: Some(s.into()),
        ..Outgoing::default()
    };
    *w.besides.lock().unwrap() = state("commit 1");
    let sent = w.sent().len();
    let id = w.call(&ctx, args.clone()).await.approval_id.unwrap();
    *w.besides.lock().unwrap() = state("commit 2");
    let r = w.approve_and_run(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied, "{r:?}");
    // Also when the finding is gone: it is no longer what the person saw.
    *w.besides.lock().unwrap() = Outgoing::default();
    let r = w.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied, "{r:?}");
    assert_eq!(w.sent().len(), sent);
    *w.besides.lock().unwrap() = state("commit 1");
    let r = w.f.registry.invoke_approved(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Success, "{r:?}");

    // More than could be read is a question too.
    *w.besides.lock().unwrap() = Outgoing {
        incomplete: true,
        ..Outgoing::default()
    };
    let r = w.call(&ctx, args).await;
    assert_eq!(r.status, ToolStatus::ApprovalPending);
}

#[tokio::test]
async fn an_allowed_call_that_fails_does_not_write_the_secret_down() {
    let mut w = world(true).await;
    let ctx = w.f.open_ctx(PROBE);
    let id = w
        .call(&ctx, json!({"msg": key()}))
        .await
        .approval_id
        .unwrap();
    let r = w.approve_and_run(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Error);
    // The result goes into an event and into the transcript.
    let returned = format!("{r:?}");
    assert!(returned.contains("could not post"), "{returned}");
    assert!(!returned.contains(&key()[..12]), "{returned}");
    let all = w.written_down().await;
    assert!(!all.contains(&key()[..12]), "{all}");
}

/// Keeps everything it is shown, as the records of test runs do.
#[derive(Clone, Default)]
struct KeepAll(Arc<Mutex<String>>);

#[async_trait]
impl CallWatch for KeepAll {
    async fn begin(&self, _: &ToolContext, tool: &str, args: &Value) -> Option<Box<dyn Watched>> {
        self.0.lock().unwrap().push_str(&format!("{tool} {args}\n"));
        Some(Box::new(self.clone()))
    }
}

#[async_trait]
impl Watched for KeepAll {
    async fn end(self: Box<Self>, outcome: &Result<ToolOutput, ToolError>) {
        self.0.lock().unwrap().push_str(&format!("{outcome:?}\n"));
    }
}

#[tokio::test]
async fn a_watch_is_not_shown_the_secret_of_an_allowed_call() {
    for fails in [false, true] {
        let mut w = world(fails).await;
        let seen = KeepAll::default();
        w.f.registry =
            std::mem::replace(&mut w.f.registry, ToolRegistry::new(w.f.db.pool().clone()))
                .with_call_watch(Arc::new(seen.clone()));
        let ctx = w.f.open_ctx(PROBE);
        let id = w
            .call(&ctx, json!({"msg": key()}))
            .await
            .approval_id
            .unwrap();
        w.approve_and_run(&ctx, id).await;
        // The call itself went out whole.
        assert_eq!(w.sent()[0].0["msg"], json!(key()));
        let seen = seen.0.lock().unwrap().clone();
        assert!(seen.contains("test.send"), "{seen}");
        assert!(
            seen.contains(if fails { "could not post" } else { "sent" }),
            "{seen}"
        );
        assert!(!seen.contains(&key()[..12]), "{seen}");
    }
}

#[tokio::test]
async fn a_held_secret_cannot_be_edited_nor_edited_in() {
    let w = world(false).await;
    let ctx = w.f.ctx(PROBE).with_policy(ApprovalPolicy::AlwaysAsk);
    let texts = |s: String| [("msg".to_string(), s)].into_iter().collect();
    for (msg, new) in [(key(), "hello".to_string()), ("hello".to_string(), key())] {
        let id = w.call(&ctx, json!({"msg": msg})).await.approval_id.unwrap();
        let request = w.request(id).await;
        let r =
            w.f.registry
                .recheck_edited(&ctx, &request, &texts(new))
                .await;
        assert!(r.is_err());
    }
}

/// Knows one credential of no known format, or fails.
struct Vault(Result<String, String>);

#[async_trait]
impl CredentialVault for Vault {
    async fn known(&self) -> Result<Arc<aai_security::KnownSecrets>, String> {
        self.0
            .clone()
            .map(|v| Arc::new(aai_security::KnownSecrets::new([v])))
    }
    async fn seal(&self, _: ApprovalId, _: &str) -> Result<(), String> {
        self.0.clone().map(|_| ())
    }
    async fn open(&self, _: ApprovalId) -> Result<Option<String>, String> {
        Ok(None)
    }
    async fn discard(&self, _: ApprovalId) -> Result<(), String> {
        Ok(())
    }
}

#[tokio::test]
async fn stored_credentials_count_and_a_store_that_fails_lets_nothing_out() {
    let odd = "plum7Harbour2Violet9Ostrich4Kettle";
    let mut w = world(false).await;
    w.f.registry = w.f.registry.with_vault(Arc::new(Vault(Ok(odd.into()))));
    let ctx = w.f.open_ctx(PROBE);
    let r = w.call(&ctx, json!({"msg": format!("it is {odd}")})).await;
    let id = r.approval_id.unwrap();
    assert_eq!(
        w.request(id).await.outgoing.unwrap().kinds,
        ["stored_credential"]
    );
    // This vault lost what was cut out: nothing is sent, not even masked.
    let r = w.approve_and_run(&ctx, id).await;
    assert_eq!(r.status, ToolStatus::Denied);

    w.f.registry =
        w.f.registry
            .with_vault(Arc::new(Vault(Err("locked".into()))));
    let r = w.call(&ctx, json!({"msg": "plain"})).await;
    assert_eq!(r.status, ToolStatus::Denied, "{r:?}");
    assert!(w.sent().is_empty());
}

#[tokio::test]
async fn ordinary_calls_and_calls_that_stay_here_are_not_held() {
    let w = world(false).await;
    let ctx = w.f.open_ctx(PROBE);
    for msg in [
        "https://example.com/search?q=api+key+rotation&page=2",
        "commit 3f2a9c1b7d4e5f60718293a4b5c6d7e8f9012345 fixes the token parser",
        "set API_KEY=your_api_key_here in .env",
    ] {
        let r = w.call(&ctx, json!({"msg": msg})).await;
        assert_eq!(r.status, ToolStatus::Success, "{msg}");
    }
    // Writing a file sends nothing.
    let ctx = w.f.open_ctx(&[perm::FS_WRITE]);
    let args = json!({"path": "notes.txt", "content": key()});
    let r = w.f.registry.invoke(&ctx, "fs.write", args).await;
    assert_ne!(r.status, ToolStatus::ApprovalPending, "{r:?}");
}

#[tokio::test]
async fn the_command_line_of_a_program_is_checked() {
    let w = world(false).await;
    let ctx = w.f.open_ctx(&[perm::SHELL_RUN]);
    let args = json!({"program": "git", "args": ["log", format!("--grep={}", key())]});
    let r = w.f.registry.invoke(&ctx, "shell.run", args).await;
    assert_eq!(r.status, ToolStatus::ApprovalPending, "{r:?}");
    let request = w.request(r.approval_id.unwrap()).await;
    assert_eq!(request.outgoing.unwrap().destination, None);
    assert!(!request.arguments.to_string().contains(&key()[..12]));
}
