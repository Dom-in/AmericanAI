//! Thinking levels through the application: only known levels can be chosen,
//! an employee's choice reaches their runs and a conversation's its turns, a
//! choice the model lacks is never sent, and employee changes are authorised
//! and audited.

use aai_app::AppCore;
use aai_app::chat::TurnRequest;
use aai_app::conversations::NewConversation;
use aai_app::thinking::{ThinkingCost, ThinkingScope};
use aai_budget::{Limit, Period, Scope};
use aai_core::CoreError;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret,
    SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    account: AccountId,
    mock: MockProvider,
    _dir: tempfile::TempDir,
}

fn model(id: &str, levels: &[&str]) -> ModelInfo {
    let mut m = ModelInfo::basic(id);
    m.context_window = Some(32_000);
    m.capabilities.tools = Support::Yes;
    m.details = json!({"effort": {"supported_levels": levels, "default_level": "low"}});
    m
}

async fn world(models: Vec<ModelInfo>) -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(password("Olga"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Olga")))
        .await
        .unwrap()
        .0
        .actor();
    let mock = MockProvider::with_models(models);
    let account = core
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
        .unwrap()
        .id;
    core.gateway
        .install_provider(account, Arc::new(mock.clone()));
    core.gateway.discover_models(account).await.unwrap();
    World {
        core,
        authority,
        owner,
        company,
        account,
        mock,
        _dir: dir,
    }
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

impl World {
    async fn user(&self, name: &str, role: UserRole) -> Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope: CompanyScope::All,
                    credential: NewCredential::password(password(name)),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn hire(&self) -> EmployeeId {
        let e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn audited(&self, what: &str) -> usize {
        let audit = self
            .core
            .security
            .audit()
            .query(&AuditQuery::default())
            .await
            .unwrap();
        audit
            .entries
            .iter()
            .filter(|e| format!("{e:?}").contains(what))
            .count()
    }

    async fn task_run(&self, employee: EmployeeId) {
        let mut new = NewTask::new(self.company, "Write the guide");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core
            .owner_tasks()
            .assign(t.id, employee)
            .await
            .unwrap();
        self.mock.push(MockStep::Text("Done.".into()));
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(Duration::from_secs(20)).await);
    }

    async fn say(&self, scope: ThinkingScope, model: &str) {
        let ThinkingScope::Conversation(conversation_id) = scope else {
            panic!("not a conversation")
        };
        self.core
            .run_turn_as(
                &Actor::System,
                TurnRequest {
                    request_id: uuid::Uuid::now_v7().to_string(),
                    conversation_id,
                    text: Some("hi".into()),
                    account_id: self.account,
                    model_id: model.into(),
                    attachments: vec![],
                    older_files_ok: false,
                },
                |_| {},
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn an_employees_choice_reaches_their_runs_and_is_audited() {
    let w = world(vec![model("m", &["low", "high"])]).await;
    let ada = w.hire().await;
    let scope = ThinkingScope::Employee(ada);

    let v = w.core.thinking_view(&w.owner, scope).await.unwrap();
    assert_eq!((v.level, v.used), (None, None));
    assert_eq!(v.levels, [Effort::Low, Effort::High]);
    assert_eq!(v.default_level, Some(Effort::Low));
    assert_eq!(v.cost, ThinkingCost::Tokens, "no known price is not free");

    // A level the model is not known to have is refused, also for the owner.
    let refused = w
        .core
        .set_thinking_level(&w.owner, scope, Some(Effort::Max))
        .await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    // An agent cannot change how much its own work costs.
    let agent = w
        .core
        .set_thinking_level(&Actor::System, scope, Some(Effort::High))
        .await;
    assert!(
        matches!(agent, Err(CoreError::PermissionDenied(_))),
        "{agent:?}"
    );

    let v = w
        .core
        .set_thinking_level(&w.owner, scope, Some(Effort::High))
        .await
        .unwrap();
    assert_eq!((v.level, v.used), (Some(Effort::High), Some(Effort::High)));
    assert_eq!(
        w.audited("thinking_level").await,
        1,
        "the change is audited"
    );

    w.task_run(ada).await;
    let first = w.mock.requests().first().cloned().expect("a model call");
    assert_eq!(first.effort, Some(Effort::High));
}

#[tokio::test]
async fn a_conversations_choice_reaches_only_its_own_turns() {
    let w = world(vec![model("m", &["low", "high"]), model("plain", &[])]).await;
    let mut scopes = vec![];
    for _ in 0..2 {
        let c = w
            .core
            .conversations()
            .create(NewConversation {
                account_id: Some(w.account),
                model_id: Some("m".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        scopes.push(ThinkingScope::Conversation(c.id));
    }
    let (with, without) = (scopes[0], scopes[1]);
    // A read-only account may look, not change what answers cost.
    let viewer = w.user("Vic", UserRole::Viewer).await;
    assert!(w.core.thinking_view(&viewer, with).await.is_ok());
    let refused = w
        .core
        .set_thinking_level(&viewer, with, Some(Effort::High))
        .await;
    assert!(
        matches!(refused, Err(CoreError::PermissionDenied(_))),
        "{refused:?}"
    );
    w.core
        .set_thinking_level(&w.owner, with, Some(Effort::High))
        .await
        .unwrap();
    assert_eq!(
        w.audited("conversation.thinking_level").await,
        1,
        "a conversation's choice is audited too"
    );
    w.say(with, "m").await;
    w.say(without, "m").await;
    // The owner switches to a model without levels: nothing is sent.
    w.say(with, "plain").await;
    let sent: Vec<_> = w.mock.requests().iter().map(|r| r.effort).collect();
    assert_eq!(sent, [Some(Effort::High), None, None]);

    let v = w.core.thinking_view(&w.owner, with).await.unwrap();
    assert!(v.levels.is_empty());
    assert_eq!((v.level, v.used), (Some(Effort::High), None));
    // It can still be cleared.
    let v = w
        .core
        .set_thinking_level(&w.owner, with, None)
        .await
        .unwrap();
    assert_eq!(v.level, None);
}

/// The budget is checked with the output a level allows, not the 1,024
/// tokens assumed for a call without a limit.
#[tokio::test]
async fn the_budget_counts_the_output_a_thinking_level_allows() {
    let w = world(vec![model("m", &["low", "high", "max"])]).await;
    let ada = w.hire().await;
    w.core
        .budget
        .set_cap(
            Scope::company(w.company),
            Period::Monthly,
            Limit::Tokens { tokens: 20_000 },
            &w.owner,
        )
        .await
        .unwrap();

    // Without a level the run fits: under the cap it is sent, and counted,
    // 8,192 output tokens.
    w.task_run(ada).await;
    let first = w.mock.requests();
    assert_eq!(
        first.len(),
        1,
        "a call that 8,192 output tokens fit is made"
    );
    assert_eq!((first[0].max_tokens, first[0].effort), (Some(8192), None));

    // At `max` the same call may write 64,000 tokens, more than the cap.
    w.core
        .set_thinking_level(&w.owner, ThinkingScope::Employee(ada), Some(Effort::Max))
        .await
        .unwrap();
    w.task_run(ada).await;
    assert_eq!(
        w.mock.requests().len(),
        1,
        "the budget gate stops the call before it reaches the model"
    );
}
