//! Skill proposal decisions: rejection, updates of locked skills, failed
//! installs and interrupted approvals.

mod common;

use aai_security::Actor;
use aai_skills::{ProposalState, Scope, SkillError, SkillRef};
use common::env;
use common::learned::{NAME, approval, owner, source};

#[tokio::test]
async fn rejection_is_final_for_that_source() {
    let e = env().await;
    let owner = owner(&e).await;
    let p = e
        .svc
        .propose_from_task(&Actor::System, source("w1", "d1"))
        .await
        .unwrap()
        .proposal;
    let rejected = e
        .svc
        .reject_skill_proposal(&owner, &p.id, "too specific")
        .await
        .unwrap();
    assert_eq!(rejected.state, ProposalState::Rejected);
    assert_eq!(rejected.decision_note.as_deref(), Some("too specific"));
    let err = e
        .svc
        .approve_skill_proposal(&owner, &p.id, approval(1))
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Conflict(_)), "{err}");
    let err = e
        .svc
        .reject_skill_proposal(&owner, &p.id, "again")
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Conflict(_)), "{err}");
    let again = e
        .svc
        .propose_from_task(&Actor::System, source("w1", "d1"))
        .await
        .unwrap();
    assert!(!again.created);
    assert_eq!(again.proposal.state, ProposalState::Rejected);
    let err = e
        .svc
        .reject_skill_proposal(&owner, "missing", "x")
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::NotFound { .. }), "{err}");
}

#[tokio::test]
async fn a_second_proposal_updates_the_skill_unless_it_is_locked() {
    let e = env().await;
    let owner = owner(&e).await;
    let first = e
        .svc
        .propose_from_task(&Actor::System, source("w1", "d1"))
        .await
        .unwrap()
        .proposal;
    let v1 = e
        .svc
        .approve_skill_proposal(&owner, &first.id, approval(1))
        .await
        .unwrap()
        .version;
    let skill = SkillRef::new(v1.package_id.clone(), NAME);
    e.svc.set_skill_locked(&owner, &skill, true).await.unwrap();

    let second = e
        .svc
        .propose_from_task(&Actor::System, source("w1", "d2"))
        .await
        .unwrap()
        .proposal;
    let err = e
        .svc
        .approve_skill_proposal(&owner, &second.id, approval(1))
        .await
        .unwrap_err();
    assert!(
        matches!(err, SkillError::Conflict(ref m) if m.contains("locked")),
        "{err}"
    );
    assert_eq!(
        e.svc.skill_proposal(&second.id).await.unwrap().state,
        ProposalState::Pending
    );

    e.svc.set_skill_locked(&owner, &skill, false).await.unwrap();
    let mut a = approval(1);
    a.scopes = vec![Scope::Employee("w9".into())];
    let done = e
        .svc
        .approve_skill_proposal(&owner, &second.id, a)
        .await
        .unwrap();
    assert_eq!(done.version.version, "1.1.0");
    let pkg = e.svc.package(&v1.package_id).await.unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some("1.1.0"));
    assert_eq!(pkg.previous_version.as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn a_failed_install_is_reported_and_the_proposal_goes_back_to_pending() {
    let e = env().await;
    let owner = owner(&e).await;
    // Files above 200 bytes are refused while staging, after the proposal was claimed.
    let small = aai_skills::Limits {
        max_file_bytes: 200,
        ..aai_skills::Limits::default()
    };
    let svc = aai_skills::SkillService::new(e.db.clone(), e.bus.clone(), e.data_dir())
        .unwrap()
        .with_limits(small);
    let p = svc
        .propose_from_task(&Actor::System, source("w1", "d1"))
        .await
        .unwrap()
        .proposal;
    let err = svc
        .approve_skill_proposal(&owner, &p.id, approval(1))
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::LimitExceeded(_)), "{err}");
    let p = svc.skill_proposal(&p.id).await.unwrap();
    assert_eq!(p.state, ProposalState::Pending);
    assert_eq!(p.last_error.as_deref(), Some(err.to_string().as_str()));
    assert!(svc.list_packages().await.unwrap().is_empty());
    let audit = svc.audit_log(None, 100).await.unwrap();
    assert!(audit.iter().any(|a| a.action == "skill_proposal_failed"));
    // With normal limits the same revision approves.
    e.svc
        .approve_skill_proposal(&owner, &p.id, approval(1))
        .await
        .unwrap();
}

#[tokio::test]
async fn interrupted_approvals_are_released_with_a_note() {
    let e = env().await;
    let p = e
        .svc
        .propose_from_task(&Actor::System, source("w1", "d1"))
        .await
        .unwrap()
        .proposal;
    sqlx::query("UPDATE skill_proposals SET state = 'approving' WHERE id = ?")
        .bind(&p.id)
        .execute(e.db.pool())
        .await
        .unwrap();
    assert_eq!(e.svc.release_interrupted_proposals().await.unwrap(), 1);
    let p = e.svc.skill_proposal(&p.id).await.unwrap();
    assert_eq!(p.state, ProposalState::Pending);
    assert_eq!(
        p.last_error.as_deref(),
        Some(aai_skills::INTERRUPTED_APPROVAL)
    );
    assert_eq!(e.svc.release_interrupted_proposals().await.unwrap(), 0);
}
