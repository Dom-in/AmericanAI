//! Staffing connected to the app: the pool comes from the gateway, chains
//! are checked against it, the wizard creates a company with its boss, and
//! a boss's set-up for a hire waits for the owner.

use aai_app::AppCore;
use aai_app::staffing::{BossChoice, CompanyBasics, CreateCompanyRequest};
use aai_core::id::AccountId;
use aai_gateway::{Capabilities, ModelOverrides, NewAccount, ProviderKind, Support};
use aai_org::{NewEmployee, RoleKind};
use aai_security::Actor;
use aai_staffing::{
    BossAssignment, BossSetupMode, Chain, ChainStep, ConnectionStatus, FailureCondition, ModelKey,
    Position, ProposalStatus, Tier, TryStep, TryTarget,
};

async fn owner(core: &AppCore) -> Actor {
    let authority = core.security.take_session_authority().unwrap();
    if authority.needs_bootstrap().await.unwrap() {
        authority.bootstrap_owner("Owner", None).await.unwrap();
    }
    authority.start_unlocked_session().await.unwrap().0.actor()
}

/// A mock account whose two models report tools, structured output and a
/// large context, as a frontier model would.
async fn connected(core: &AppCore) -> AccountId {
    let a = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Offline demo".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway.discover_models(a.id).await.unwrap();
    for model in ["mock-fast", "mock-smart"] {
        let o = ModelOverrides {
            context_window: Some(200_000),
            capabilities: Some(Capabilities {
                tools: Support::Yes,
                structured_output: Support::Yes,
                ..Default::default()
            }),
            ..Default::default()
        };
        core.gateway
            .set_model_overrides(a.id, model, &o)
            .await
            .unwrap();
    }
    a.id
}

fn try_step(id: &str, account: AccountId, model: &str) -> ChainStep {
    ChainStep::Try(TryStep {
        id: id.into(),
        target: TryTarget::Local {
            account_id: account,
            model_id: model.into(),
        },
        max_attempts: 1,
        on_failure: vec![FailureCondition::Any],
    })
}

fn boss_chain(account: AccountId) -> Chain {
    Chain::new(
        aai_app::staffing::draft_employee_id(),
        vec![
            try_step("boss", account, "mock-smart"),
            ChainStep::AskOwner { id: "end".into() },
        ],
    )
}

fn request(account: AccountId, mode: BossSetupMode) -> CreateCompanyRequest {
    CreateCompanyRequest {
        basics: CompanyBasics {
            name: "Acme".into(),
            mission: "Make things".into(),
            template_id: None,
        },
        boss: Some(BossChoice {
            pool_item_id: String::new(),
            account_id: account,
            model_id: "mock-smart".into(),
        }),
        boss_app: None,
        boss_chain: boss_chain(account),
        boss_staffing_mode: mode,
        accept_warnings: false,
        boss_title: None,
    }
}

#[tokio::test]
async fn a_new_boss_gets_the_title_the_screen_sent_in_the_owners_language() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let account = connected(&core).await;
    let cases = [
        ("Blank", None, Some(" Prezes zarządu "), "Prezes zarządu"),
        (
            "From a template",
            Some("software_studio"),
            Some("Prezes zarządu"),
            "Prezes zarządu",
        ),
        ("No title sent", None, None, "Chief Executive Officer"),
        (
            "Blank title sent",
            None,
            Some("  "),
            "Chief Executive Officer",
        ),
    ];
    for (name, template, title, expected) in cases {
        let base = request(account, BossSetupMode::AskMe);
        let req = CreateCompanyRequest {
            basics: CompanyBasics {
                name: name.into(),
                mission: "Make things".into(),
                template_id: template.map(Into::into),
            },
            accept_warnings: true,
            boss_title: title.map(Into::into),
            ..base
        };
        let made = core.create_company_with_boss(&owner, &req).await.unwrap();
        let ceo = core.org.get_employee(made.ceo_id).await.unwrap();
        assert_eq!(ceo.title, expected, "{name}");
    }
}

#[tokio::test]
async fn the_pool_lists_connected_models_with_the_owners_tiers() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    assert!(core.connected_pool().await.unwrap().entries.is_empty());
    let account = connected(&core).await;
    let key = ModelKey::new("mock", "mock-smart");
    core.staffing
        .set_tier(&owner, &key, Tier::Frontier, "tested")
        .await
        .unwrap();
    let pool = core.connected_pool().await.unwrap();
    assert_eq!(pool.entries.len(), 2);
    let smart = pool.entries.iter().find(|e| e.facts.key == key).unwrap();
    assert_eq!(smart.connection_id, account);
    assert_eq!(smart.status, ConnectionStatus::Ready);
    assert_eq!(smart.tier, Tier::Frontier);
    assert!(pool.entries.iter().any(|e| e.tier == Tier::Unrated));
    // No review has been recorded, so nothing is measured.
    assert!(core.staffing_review_stats().await.unwrap().0.is_empty());
}

#[tokio::test]
async fn an_unrated_boss_needs_the_owners_confirmation() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let account = connected(&core).await;
    let report = core
        .staffing_draft_report(Position::Ceo, &boss_chain(account))
        .await
        .unwrap();
    // Only advice is against it: the owner may choose it, warned.
    assert!(!report.steps["boss"].eligible && report.steps["boss"].advice);
    let err = core
        .create_company_with_boss(&owner, &request(account, BossSetupMode::AskMe))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("confirm that you want"), "{err}");
    assert!(core.org.list_companies().await.unwrap().is_empty());

    // A system actor cannot confirm it for the owner.
    let confirmed = CreateCompanyRequest {
        accept_warnings: true,
        ..request(account, BossSetupMode::AskMe)
    };
    assert!(
        core.create_company_with_boss(&Actor::System, &confirmed)
            .await
            .is_err()
    );
    let made = core
        .create_company_with_boss(&owner, &confirmed)
        .await
        .unwrap();
    // The choice is recorded with the warning that was shown.
    let chosen = core.staffing.overrides_of(made.ceo_id).await.unwrap();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].model, ModelKey::new("mock", "mock-smart"));
    assert!(
        chosen[0].reason.contains("has no tier yet"),
        "{}",
        chosen[0].reason
    );
    let query = aai_security::AuditQuery {
        action: Some("staffing.company_with_boss".into()),
        ..Default::default()
    };
    let log = core.security.query_audit(&owner, &query).await.unwrap();
    assert!(
        log.entries[0]
            .details
            .to_string()
            .contains("has no tier yet"),
        "{:?}",
        log.entries[0].details
    );
    // The router now lets the boss use it; nobody else.
    let pool = core.connected_pool().await.unwrap();
    let snap = core.staffing.snapshot(&[made.ceo_id], &pool).await.unwrap();
    assert!(
        snap.eligible_for(
            &snap.subjects[&made.ceo_id],
            &ModelKey::new("mock", "mock-smart")
        )
        .is_eligible()
    );
}

/// Only what the app's screens can do: correct the model under AI Models, then
/// use the wizard.
#[tokio::test]
async fn a_model_the_owner_judged_strong_enough_can_be_the_boss() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let account = connected(&core).await;
    let refused = core
        .create_company_with_boss(&owner, &request(account, BossSetupMode::AskMe))
        .await;
    assert!(refused.is_err(), "nobody rated the model yet");

    let mut corrected = core
        .gateway
        .models(Some(account))
        .await
        .unwrap()
        .into_iter()
        .find(|m| m.info.model_id == "mock-smart")
        .unwrap()
        .overrides;
    corrected.tier = Some(5);
    core.correct_model(&owner, account, "mock-smart", &corrected)
        .await
        .unwrap();
    core.create_company_with_boss(&owner, &request(account, BossSetupMode::AskMe))
        .await
        .unwrap();

    // Another correction leaves the rating alone; taking the judgement back clears it.
    let key = ModelKey::new("mock", "mock-smart");
    let tier = async || core.staffing.tier_book().await.unwrap().tier_of(&key);
    corrected.strengths = vec!["plans".into()];
    core.correct_model(&owner, account, "mock-smart", &corrected)
        .await
        .unwrap();
    assert_eq!(tier().await, Tier::Frontier);
    corrected.tier = None;
    core.correct_model(&owner, account, "mock-smart", &corrected)
        .await
        .unwrap();
    assert_eq!(tier().await, Tier::Unrated);

    // Both ratings are in the audit log, the correction without one is not.
    let query = aai_security::AuditQuery {
        action: Some("staffing.tier.set".into()),
        ..Default::default()
    };
    let log = core.security.query_audit(&owner, &query).await.unwrap();
    assert_eq!(log.entries.len(), 2);
}

#[tokio::test]
async fn the_wizard_creates_the_company_and_the_boss_sets_up_a_hire() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let account = connected(&core).await;
    core.staffing
        .set_tier(
            &owner,
            &ModelKey::new("mock", "mock-smart"),
            Tier::Frontier,
            "tested",
        )
        .await
        .unwrap();
    let report = core
        .staffing_draft_report(Position::Ceo, &boss_chain(account))
        .await
        .unwrap();
    assert!(report.steps["boss"].eligible, "{report:?}");

    let created = core
        .create_company_with_boss(&owner, &request(account, BossSetupMode::AskMe))
        .await
        .unwrap();
    assert_eq!(created.hired, 1);
    let stored = core.staffing.chain(created.ceo_id).await.unwrap().unwrap();
    assert_eq!(stored.chain.employee_id, created.ceo_id);
    assert_eq!(
        core.staffing
            .boss_setup_mode(created.company_id)
            .await
            .unwrap(),
        BossSetupMode::AskMe
    );
    let ceo = core.org.get_employee(created.ceo_id).await.unwrap();
    assert_eq!(ceo.profile.model_policy.preferred_models, ["mock-smart"]);

    // The CEO proposes a model for a specialist; with "ask me" it waits.
    let mut hire = NewEmployee::new(
        created.company_id,
        "Rhea",
        "Researcher",
        RoleKind::Specialist,
    );
    hire.manager_id = Some(created.ceo_id);
    let hire = core.admin_hire_employee(&owner, hire).await.unwrap();
    let chain = Chain::new(
        hire.id,
        vec![
            try_step("fast", account, "mock-fast"),
            ChainStep::AskOwner { id: "end".into() },
        ],
    );
    let pool = core.connected_pool().await.unwrap();
    core.staffing
        .submit_boss_assignment(
            &Actor::Employee(created.ceo_id),
            created.ceo_id,
            &BossAssignment {
                hire_id: hire.id,
                chain,
                reason: "fast enough for research notes".into(),
            },
            &pool,
        )
        .await
        .unwrap();
    let proposals = core
        .staffing
        .boss_proposals(created.company_id)
        .await
        .unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].status, ProposalStatus::Pending);
    assert!(core.staffing.chain(hire.id).await.unwrap().is_none());
    let decided = core
        .staffing
        .decide_boss_proposal(&owner, &proposals[0].id, true, "ok", &pool)
        .await
        .unwrap();
    assert_eq!(decided.status, ProposalStatus::Approved);
    assert!(core.staffing.chain(hire.id).await.unwrap().is_some());
}

#[tokio::test]
async fn the_boss_tools_are_registered_for_task_proposers() {
    let core = AppCore::open_in_memory().await.unwrap();
    for id in [
        aai_app::staffing::OPTIONS_TOOL,
        aai_app::staffing::SET_UP_TOOL,
    ] {
        let tool = core.tools.get(id).expect(id);
        assert_eq!(tool.descriptor().permission, aai_app::staffing::PERMISSION);
    }
}
