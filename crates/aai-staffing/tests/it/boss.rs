use crate::common::*;
use aai_core::id::{AccountId, CompanyId};
use aai_security::Actor;
use aai_staffing::{
    BossAssignment, BossOutcome, BossSetupMode, Chain, ChainStep, ConnectedPool, ConnectionKind,
    ConnectionStatus, FailureCondition, MAX_BOSS_RETRIES, ModelCatalogue, PoolEntry, Position,
    Price, StaffingError, StaffingService, StaffingSubject, Tier, TierBook, TryStep, TryTarget,
    boss_authority,
};

fn entry(kind: ConnectionKind, provider: &str, id: &str, status: ConnectionStatus) -> PoolEntry {
    let price = match kind {
        ConnectionKind::Local => Price::Local,
        ConnectionKind::Subscription => Price::Subscription,
        ConnectionKind::ApiKey => Price::paid(1.0, 2.0),
    };
    let m = model_on(AccountId::new(), provider, id, price);
    PoolEntry {
        connection_id: m.account_id,
        kind,
        connection_name: format!("{provider} connection"),
        provider_name: m.provider_name,
        facts: m.facts,
        status,
        tier: Tier::Frontier, // a pool cannot promote itself: ignored by eligibility
    }
}

pub(crate) fn pool() -> ConnectedPool {
    ConnectedPool::new(vec![
        entry(
            ConnectionKind::Subscription,
            "anthropic",
            "sub-model",
            ConnectionStatus::Ready,
        ),
        entry(
            ConnectionKind::ApiKey,
            "open_ai",
            "key-model",
            ConnectionStatus::Ready,
        ),
        entry(
            ConnectionKind::Local,
            "ollama",
            "local-model",
            ConnectionStatus::Ready,
        ),
        entry(
            ConnectionKind::ApiKey,
            "gemini",
            "signed-out",
            ConnectionStatus::NeedsSignIn,
        ),
    ])
}

pub(crate) fn chain(hire: &StaffingSubject, provider: &str, model: &str) -> Chain {
    Chain::new(
        hire.employee_id,
        vec![
            ChainStep::Try(TryStep {
                id: "s1".into(),
                target: TryTarget::Provider {
                    provider: provider.into(),
                    model_id: model.into(),
                },
                max_attempts: 2,
                on_failure: vec![FailureCondition::Any],
            }),
            ChainStep::AskOwner { id: "end".into() },
        ],
    )
}

pub(crate) fn assign(hire: &StaffingSubject, provider: &str, model: &str) -> BossAssignment {
    BossAssignment {
        hire_id: hire.employee_id,
        chain: chain(hire, provider, model),
        reason: "good fit".into(),
    }
}

pub(crate) struct Team {
    pub(crate) svc: StaffingService,
    pub(crate) owner: Actor,
    pub(crate) ceo: StaffingSubject,
    pub(crate) manager: StaffingSubject,
    pub(crate) spec: StaffingSubject,
}

pub(crate) async fn team() -> Team {
    let company = CompanyId::new();
    let ceo = subject_in(company, Position::Ceo);
    let manager = subject_in(company, Position::Manager);
    let spec = subject_in(company, Position::Specialist);
    let db = db_with(&[&ceo, &manager, &spec]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    svc.set_tier(&owner, &key("anthropic", "sub-model"), Tier::Frontier, "")
        .await
        .unwrap();
    svc.set_tier(&owner, &key("open_ai", "key-model"), Tier::Light, "")
        .await
        .unwrap();
    Team {
        svc,
        owner,
        ceo,
        manager,
        spec,
    }
}

#[test]
fn the_pool_offers_only_ready_connections() {
    let p = pool();
    let models = p.available_models();
    assert_eq!(models.len(), 3);
    assert!(
        models
            .iter()
            .any(|m| m.facts.local && m.facts.key.model_id == "local-model")
    );
    let shown = p.with_tiers(&TierBook::new());
    assert!(shown.entries.iter().all(|e| e.tier == Tier::Unrated));
}

#[test]
fn authority_rules() {
    let company = CompanyId::new();
    let ceo = subject_in(company, Position::Ceo);
    let director = subject_in(company, Position::Director);
    let manager = subject_in(company, Position::Manager);
    let spec = subject_in(company, Position::Specialist);
    assert!(boss_authority(&ceo, &director).is_empty());
    assert!(boss_authority(&manager, &spec).is_empty());
    assert!(
        !boss_authority(&ceo, &ceo).is_empty(),
        "never its own chain"
    );
    assert!(
        !boss_authority(&director, &ceo).is_empty(),
        "never the CEO's"
    );
    assert!(
        !boss_authority(&manager, &director).is_empty(),
        "only someone senior"
    );
    assert!(!boss_authority(&spec, &spec.clone()).is_empty());
    let outsider = subject(Position::Specialist);
    assert!(!boss_authority(&ceo, &outsider).is_empty());
}

#[tokio::test]
async fn bosses_cannot_exceed_the_rules_and_have_a_retry_cap() {
    let t = team().await;
    let p = pool();
    t.svc
        .set_boss_setup_mode(&t.owner, t.ceo.company_id, BossSetupMode::AutoWithinRules)
        .await
        .unwrap();
    let boss = Actor::Employee(t.ceo.employee_id);
    // A Light model for a manager: rejected with a readable reason.
    let out = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.manager, "open_ai", "key-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Rejected {
        problems,
        retries_left,
        ..
    } = out
    else {
        panic!("{out:?}")
    };
    assert!(problems[0].contains("Standard or better"), "{problems:?}");
    assert_eq!(retries_left, MAX_BOSS_RETRIES - 1);
    // Outside the pool (signed out) or unknown: rejected too.
    for (prov, m) in [("gemini", "signed-out"), ("x", "made-up")] {
        let out = t
            .svc
            .submit_boss_assignment(&boss, t.ceo.employee_id, &assign(&t.manager, prov, m), &p)
            .await
            .unwrap();
        assert!(matches!(out, BossOutcome::Rejected { .. }), "{out:?}");
    }
    let out = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.manager, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    assert!(
        matches!(out, BossOutcome::RetryLimitReached { .. }),
        "{out:?}"
    );
    assert!(t.svc.chain(t.manager.employee_id).await.unwrap().is_none());
    t.svc
        .reset_boss_retries(&t.owner, t.manager.employee_id)
        .await
        .unwrap();
    let out = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.manager, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    assert!(matches!(out, BossOutcome::Applied { .. }), "{out:?}");
}

#[tokio::test]
async fn the_boss_chain_is_owner_only() {
    let t = team().await;
    let p = pool();
    t.svc
        .set_boss_setup_mode(&t.owner, t.ceo.company_id, BossSetupMode::AutoWithinRules)
        .await
        .unwrap();
    let boss = Actor::Employee(t.ceo.employee_id);
    let out = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.ceo, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Rejected { problems, .. } = out else {
        panic!("{out:?}")
    };
    assert!(problems[0].contains("owner only"), "{problems:?}");
    // Someone else posing as the boss is refused outright.
    let err = t
        .svc
        .submit_boss_assignment(
            &Actor::Employee(t.spec.employee_id),
            t.ceo.employee_id,
            &assign(&t.spec, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::PermissionDenied(_)));
    assert!(matches!(
        t.svc
            .submit_boss_assignment(
                &t.owner,
                t.ceo.employee_id,
                &assign(&t.spec, "anthropic", "sub-model"),
                &p
            )
            .await,
        Err(StaffingError::PermissionDenied(_))
    ));
    // The owner sets the CEO's chain from the pool.
    let v = t
        .svc
        .save_chain(
            &t.owner,
            t.ceo.employee_id,
            &chain(&t.ceo, "anthropic", "sub-model"),
            None,
            "",
            &p,
        )
        .await
        .unwrap();
    assert_eq!(v.version, 1);
    // Only a person may change the company setting.
    assert!(
        t.svc
            .set_boss_setup_mode(&boss, t.ceo.company_id, BossSetupMode::Off)
            .await
            .is_err()
    );
}
