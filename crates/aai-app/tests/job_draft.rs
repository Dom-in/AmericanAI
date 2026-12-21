//! "Describe the job" through AppCore: the draft without a model, the one
//! request with one, and everything that must prevent that request.

use aai_app::AppCore;
use aai_app::jobs::{AiPart, AiSkip, DraftRequest, HireModelRef};
use aai_budget::{Limit, Period, Scope};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::{MockProvider, MockStep, NewAccount, ProviderError, ProviderKind};
use aai_jobs::describe::DraftBasis;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::Actor;
use std::sync::Arc;

struct World {
    core: AppCore,
    mock: MockProvider,
    owner: Actor,
    company: CompanyId,
    model: HireModelRef,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let account = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(account.id, Arc::new(mock.clone()));
    core.gateway.discover_models(account.id).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let company = core
        .org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id;
    World {
        model: HireModelRef {
            provider: "mock".into(),
            model_id: "m".into(),
            account_id: account.id,
        },
        core,
        mock,
        owner,
        company,
        _dir: dir,
    }
}

impl World {
    fn with_model(&self) -> DraftRequest {
        DraftRequest {
            description: "Someone who answers questions about our bakery".into(),
            company_id: Some(self.company),
            model: Some(self.model.clone()),
        }
    }

    async fn skip(&self) -> (AiSkip, bool) {
        let d = self
            .core
            .job_draft(&self.owner, &self.with_model())
            .await
            .unwrap();
        assert_ne!(d.draft.basis, DraftBasis::Model, "the fallback is used");
        match d.ai {
            AiPart::NotUsed {
                why, request_sent, ..
            } => (why, request_sent),
            other => panic!("expected no model draft, got {other:?}"),
        }
    }

    async fn hire_boss(&self) -> EmployeeId {
        let boss = NewEmployee::new(self.company, "Ada", "CEO", RoleKind::Ceo);
        self.core.org.hire_employee(boss).await.unwrap().id
    }

    async fn limit_tokens(&self, tokens: u64) {
        self.core
            .budget
            .set_cap(
                Scope {
                    company: self.company,
                    employee: None,
                },
                Period::Daily,
                Limit::Tokens { tokens },
                &self.owner,
            )
            .await
            .unwrap();
    }
}

const REPLY: &str = r#"```json
{"title":"Bakery Helper","summary":"Answers customers.","duties":["Answer questions"],
 "skills":[{"name":"Customer care","level":4}],"tools":["docs.write","bank.transfer"],
 "min_tier":"light","instructions":"- Be kind.","deliverable":"A clear answer."}
```"#;

#[tokio::test]
async fn without_a_model_nothing_is_sent_or_saved() {
    let w = world().await;
    let d = w
        .core
        .job_draft(
            &w.owner,
            &DraftRequest {
                description: "Research our competitors every week".into(),
                company_id: None,
                model: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(d.ai, AiPart::NotAsked);
    assert!(matches!(d.draft.basis, DraftBasis::Template { .. }));
    assert!(w.mock.requests().is_empty());
    assert!(w.core.jobs.custom().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_picked_model_writes_a_draft_that_grants_nothing() {
    let w = world().await;
    let boss = w.hire_boss().await;
    w.mock.push(MockStep::Text(REPLY.into()));
    let d = w.core.job_draft(&w.owner, &w.with_model()).await.unwrap();
    assert_eq!(d.ai, AiPart::Wrote { model: "m".into() });
    assert_eq!(d.draft.spec.title, "Bakery Helper");
    assert_eq!(d.draft.spec.tools, ["docs.write"]);
    assert_eq!(d.draft.unknown_tools, ["bank.transfer"]);
    assert_eq!(w.mock.requests().len(), 1);
    assert!(w.mock.requests()[0].tools.is_empty());
    assert!(w.core.jobs.custom().await.unwrap().is_empty());
    let staff = w.core.org.list_employees(w.company, true).await.unwrap();
    assert_eq!(staff.iter().map(|e| e.id).collect::<Vec<_>>(), [boss]);

    // The owner saves it like any profile of their own.
    let saved = w.core.jobs.create(&w.owner, d.draft.spec).await.unwrap();
    assert_eq!(saved.title(), "Bakery Helper");
}

#[tokio::test]
async fn a_bad_answer_or_a_failure_falls_back_and_says_so() {
    let w = world().await;
    w.mock.push(MockStep::Text("Sorry, I cannot.".into()));
    assert_eq!(w.skip().await, (AiSkip::Unusable, true));
    w.mock.push(MockStep::Fail(ProviderError::Network(
        "connection reset".into(),
    )));
    assert_eq!(w.skip().await, (AiSkip::Failed, true));
    assert_eq!(w.mock.requests().len(), 2, "asked once each time");
}

#[tokio::test]
async fn only_a_signed_in_person_may_ask_a_model() {
    let w = world().await;
    for actor in [Actor::System, Actor::Employee(EmployeeId::new())] {
        assert!(matches!(
            w.core.job_draft(&actor, &w.with_model()).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn stops_pauses_and_missing_models_prevent_the_request() {
    let w = world().await;
    w.core.set_emergency_stop(true).await.unwrap();
    assert_eq!(w.skip().await, (AiSkip::EmergencyStop, false));
    w.core.set_emergency_stop(false).await.unwrap();

    w.core
        .org
        .pause(aai_org::PauseScope::Company(w.company), "holiday", &w.owner)
        .await
        .unwrap();
    assert_eq!(w.skip().await, (AiSkip::Paused, false));

    let other = w
        .core
        .org
        .create_company(NewCompany::named("Beta"))
        .await
        .unwrap()
        .id;
    let mut req = w.with_model();
    req.company_id = Some(other);
    req.model.as_mut().unwrap().model_id = "not-there".into();
    let d = w.core.job_draft(&w.owner, &req).await.unwrap();
    assert!(matches!(
        d.ai,
        AiPart::NotUsed {
            why: AiSkip::NotReady,
            request_sent: false,
            ..
        }
    ));
    assert!(w.mock.requests().is_empty());
}

#[tokio::test]
async fn a_spending_limit_holds_for_drafts_too() {
    let w = world().await;
    w.limit_tokens(100).await;
    assert_eq!(w.skip().await, (AiSkip::NoBoss, false));
    w.hire_boss().await;
    assert_eq!(w.skip().await, (AiSkip::SpendingLimit, false));
    assert!(w.mock.requests().is_empty());
}
