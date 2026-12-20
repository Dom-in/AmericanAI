//! The context meter and "Compact now" (aai-app `context_meter`), end to end
//! against a mock provider and an in-memory database.

use aai_app::AppCore;
use aai_app::context_meter::{CompactWhen, ContextMeter, ContextTarget};
use aai_context::ContextPart;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, AuditRecord, CompanyScope, NewCredential, NewUser,
    Role as UserRole, Secret, SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    authority: SessionAuthority,
    company: CompanyId,
    other: CompanyId,
    owner: Actor,
    mock: MockProvider,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = NewCompany::named("Studio");
    let company = core.org.create_company(company).await.unwrap().id;
    let other = NewCompany::named("Elsewhere");
    let other = core.org.create_company(other).await.unwrap().id;
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let login = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap();
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    World {
        core,
        authority,
        company,
        other,
        owner: login.0.actor(),
        mock,
        _dir: dir,
    }
}

fn call(id: &str, name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
                name: name.into(),
                arguments: args,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

impl World {
    async fn manager(&self, name: &str, company: CompanyId) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role: UserRole::Manager,
            scope: CompanyScope::only([company]),
            credential: NewCredential::password(password(name)),
        };
        let user = self.core.security.create_user(&self.owner, new).await;
        self.authority
            .login(user.unwrap().id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn employee(&self) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    /// Ada writes and reads a file several times, then stops for an answer.
    async fn blocked_run(&self, who: EmployeeId) -> RunId {
        for i in 0..5 {
            let path = format!("part{i}.txt");
            let content = format!("line {i} of the notes\n").repeat(60);
            self.mock
                .push(call(
                    &format!("w{i}"),
                    "fs_write",
                    json!({"path": path, "content": content}),
                ))
                .push(call(&format!("r{i}"), "fs_read", json!({"path": path})));
        }
        self.mock.push(call(
            "stop",
            "report_blocker",
            json!({"reason": "unsure which format"}),
        ));
        let mut new = NewTask::new(self.company, "Write the notes");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        self.core.task_view(t.id).await.unwrap().runs[0].id
    }

    async fn meter(&self, target: ContextTarget) -> Option<ContextMeter> {
        self.core.context_meter(&self.owner, target).await.unwrap()
    }

    async fn audited(&self, outcome: AuditOutcome) -> Vec<AuditRecord> {
        let q = AuditQuery {
            action: Some("run.compact".into()),
            outcome: Some(outcome),
            ..Default::default()
        };
        self.core.security.audit().query(&q).await.unwrap().entries
    }
}

fn tokens(m: &ContextMeter, part: ContextPart) -> u32 {
    let shares = &m.measure.as_ref().unwrap().shares;
    shares.iter().find(|s| s.part == part).unwrap().tokens
}

#[tokio::test]
async fn the_meter_shows_what_fills_the_context_and_compacting_shrinks_it() {
    let w = world().await;
    let ada = w.employee().await;
    assert!(w.meter(ContextTarget::Employee(ada)).await.is_none());
    let run = w.blocked_run(ada).await;

    let before = w.meter(ContextTarget::Employee(ada)).await.unwrap();
    assert_eq!(before.run_id, run);
    assert!(before.estimated && !before.executing);
    for part in [
        ContextPart::Instructions,
        ContextPart::Tools,
        ContextPart::Files,
        ContextPart::ToolOutput,
        ContextPart::Conversation,
    ] {
        assert!(tokens(&before, part) > 0, "{part:?}");
    }
    assert_eq!(tokens(&before, ContextPart::Summary), 0);
    let free = before.can_free_tokens.expect("a long enough history");

    let asked = w.mock.requests().len();
    let stored = w.core.run_detail(&w.owner, run).await.unwrap().transcript;
    let done = w.core.context_compact(&w.owner, run).await.unwrap();
    assert_eq!((done.when, done.frees_tokens), (CompactWhen::Now, free));

    let after = w.meter(ContextTarget::Run(run)).await.unwrap();
    assert!(after.compacted_at.is_some());
    assert!(tokens(&after, ContextPart::Summary) > 0);
    let total = |m: &ContextMeter| m.measure.as_ref().unwrap().total_tokens;
    assert!(total(&after) < total(&before));
    // No model was asked and the stored conversation is as it was.
    assert_eq!(w.mock.requests().len(), asked);
    assert_eq!(
        w.core.run_detail(&w.owner, run).await.unwrap().transcript,
        stored
    );

    let audit = w.audited(AuditOutcome::Allowed).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].company_id, Some(w.company.to_string()));
    assert_eq!(audit[0].details["frees_tokens_estimate"], json!(free));

    // Again: nothing left to gain.
    let again = w.core.context_compact(&w.owner, run).await.unwrap_err();
    assert!(matches!(again, CoreError::Conflict(_)), "{again}");
}

#[tokio::test]
async fn only_people_allowed_in_the_company_may_look_or_compact() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.blocked_run(ada).await;
    let outsider = w.manager("Otto", w.other).await;
    for actor in [&outsider, &Actor::Employee(ada), &Actor::System] {
        for target in [ContextTarget::Run(run), ContextTarget::Employee(ada)] {
            let err = w.core.context_meter(actor, target).await.unwrap_err();
            assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
        }
        let err = w.core.context_compact(actor, run).await.unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    }
    assert_eq!(w.audited(AuditOutcome::Denied).await.len(), 3);
    let m = w.meter(ContextTarget::Run(run)).await.unwrap();
    assert_eq!(m.compacted_at, None);

    let manager = w.manager("Mona", w.company).await;
    w.core.context_compact(&manager, run).await.unwrap();
}
