use crate::boss::{assign, chain, pool, team};
use aai_security::Actor;
use aai_staffing::{BossOutcome, BossSetupMode, ProposalStatus, StaffingError};

#[tokio::test]
async fn ask_me_is_the_default_and_waits_for_the_owner() {
    let t = team().await;
    let p = pool();
    assert_eq!(
        t.svc.boss_setup_mode(t.ceo.company_id).await.unwrap(),
        BossSetupMode::AskMe
    );
    let boss = Actor::Employee(t.ceo.employee_id);
    let out = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "open_ai", "key-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Pending { proposal_id } = out else {
        panic!("{out:?}")
    };
    assert!(
        t.svc.chain(t.spec.employee_id).await.unwrap().is_none(),
        "nothing applied yet"
    );
    let decided = t
        .svc
        .decide_boss_proposal(&t.owner, &proposal_id, true, "ok", &p)
        .await
        .unwrap();
    assert_eq!(decided.status, ProposalStatus::Approved);
    assert_eq!(decided.chain_version, Some(1));
    assert_eq!(
        t.svc
            .chain(t.spec.employee_id)
            .await
            .unwrap()
            .unwrap()
            .version,
        1
    );
    let again = t
        .svc
        .decide_boss_proposal(&t.owner, &proposal_id, false, "", &p)
        .await;
    assert!(matches!(again, Err(StaffingError::Conflict(_))));
}

#[tokio::test]
async fn auto_within_rules_applies_and_records() {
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
            &assign(&t.manager, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Applied {
        proposal_id,
        version,
    } = out
    else {
        panic!("{out:?}")
    };
    assert_eq!(version, 1);
    let stored = t.svc.chain(t.manager.employee_id).await.unwrap().unwrap();
    assert_eq!(stored.saved_by, format!("employee:{}", t.ceo.employee_id));
    let all = t.svc.boss_proposals(t.ceo.company_id).await.unwrap();
    assert_eq!(all[0].id, proposal_id);
    assert_eq!(all[0].status, ProposalStatus::Applied);
    // The owner can override at any time.
    let owner_chain = chain(&t.manager, "anthropic", "sub-model");
    let v2 = t
        .svc
        .save_chain(
            &t.owner,
            t.manager.employee_id,
            &owner_chain,
            Some(1),
            "mine",
            &p,
        )
        .await
        .unwrap();
    assert_eq!(v2.version, 2);
}

#[tokio::test]
async fn off_means_the_owner_does_it() {
    let t = team().await;
    t.svc
        .set_boss_setup_mode(&t.owner, t.ceo.company_id, BossSetupMode::Off)
        .await
        .unwrap();
    let boss = Actor::Employee(t.ceo.employee_id);
    let out = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "anthropic", "sub-model"),
            &pool(),
        )
        .await
        .unwrap();
    assert!(matches!(out, BossOutcome::Off { .. }));
    assert!(
        t.svc
            .boss_proposals(t.ceo.company_id)
            .await
            .unwrap()
            .is_empty()
    );
    let json = serde_json::to_value(&out).unwrap();
    assert_eq!(json["outcome"], "off");
}

#[tokio::test]
async fn a_newer_pending_proposal_supersedes_the_older() {
    let t = team().await;
    let p = pool();
    let boss = Actor::Employee(t.ceo.employee_id);
    let first = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "open_ai", "key-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Pending { proposal_id: first } = first else {
        panic!()
    };
    t.svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    let all = t.svc.boss_proposals(t.ceo.company_id).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(
        all.iter().find(|x| x.id == first).unwrap().status,
        ProposalStatus::Superseded
    );
    let declined = t
        .svc
        .decide_boss_proposal(&t.owner, &all[0].id, false, "no", &p)
        .await
        .unwrap();
    assert_eq!(declined.status, ProposalStatus::Declined);
    assert_eq!(declined.decision_note.as_deref(), Some("no"));
}

#[tokio::test]
async fn a_superseded_or_declined_proposal_is_never_applied() {
    let t = team().await;
    let p = pool();
    let boss = Actor::Employee(t.ceo.employee_id);
    let first = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Pending { proposal_id: first } = first else {
        panic!("{first:?}")
    };
    t.svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "open_ai", "key-model"),
            &p,
        )
        .await
        .unwrap();
    // The first one was superseded: approving it fails and writes no chain.
    let err = t
        .svc
        .decide_boss_proposal(&t.owner, &first, true, "", &p)
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::Conflict(_)), "{err}");
    assert!(t.svc.chain(t.spec.employee_id).await.unwrap().is_none());
    // Declined, then approved: still nothing written.
    let latest = t.svc.boss_proposals(t.ceo.company_id).await.unwrap()[0]
        .id
        .clone();
    t.svc
        .decide_boss_proposal(&t.owner, &latest, false, "no", &p)
        .await
        .unwrap();
    let err = t
        .svc
        .decide_boss_proposal(&t.owner, &latest, true, "", &p)
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::Conflict(_)), "{err}");
    assert!(t.svc.chain(t.spec.employee_id).await.unwrap().is_none());
    // A boss cannot decide its own proposals.
    let third = t
        .svc
        .submit_boss_assignment(
            &boss,
            t.ceo.employee_id,
            &assign(&t.spec, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Pending { proposal_id } = third else {
        panic!("{third:?}")
    };
    let err = t
        .svc
        .decide_boss_proposal(&boss, &proposal_id, true, "", &p)
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::PermissionDenied(_)), "{err}");
}

#[tokio::test]
async fn positions_and_companies_come_from_the_records_not_the_caller() {
    let t = team().await;
    let p = pool();
    // The specialist cannot act as a boss, whatever it claims: its position is read from the database.
    let spec = Actor::Employee(t.spec.employee_id);
    let out = t
        .svc
        .submit_boss_assignment(
            &spec,
            t.spec.employee_id,
            &assign(&t.manager, "anthropic", "sub-model"),
            &p,
        )
        .await
        .unwrap();
    let BossOutcome::Rejected { problems, .. } = out else {
        panic!("{out:?}")
    };
    assert!(
        problems.iter().any(|m| m.contains("not a boss")),
        "{problems:?}"
    );
    // Unknown employees are refused rather than trusted.
    let stranger = aai_core::id::EmployeeId::new();
    let err = t
        .svc
        .grant_override(&t.owner, stranger, &crate::common::key("x", "y"), "why")
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::NotFound(_)), "{err}");
    let loaded = t.svc.load_subjects(&[t.manager.employee_id]).await.unwrap();
    assert_eq!(loaded[0].company_id, t.ceo.company_id);
    assert_eq!(loaded[0].position, aai_staffing::Position::Manager);
    assert!(
        loaded[0].uses_tools,
        "the organisation's default policy requires tools"
    );
}
