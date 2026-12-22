//! The owner's own choice of a model staffing advises against.

use crate::common::*;
use crate::service::{catalogue, chain_for};
use aai_core::id::{AccountId, EmployeeId};
use aai_security::Actor;
use aai_staffing::{
    Chain, ChainStep, FailureCondition, Position, RouteDecision, StaffingError, StaffingService,
    TryStep, TryTarget, filter_candidates,
};

fn on_account(employee: EmployeeId, account: AccountId) -> Chain {
    Chain::new(
        employee,
        vec![
            ChainStep::Try(TryStep {
                id: "s1".into(),
                target: TryTarget::Account {
                    account_id: account,
                    model_id: "new".into(),
                },
                max_attempts: 1,
                on_failure: vec![FailureCondition::Any],
            }),
            ChainStep::AskOwner { id: "end".into() },
        ],
    )
}

#[tokio::test]
async fn the_owner_keeps_an_unrated_model_once_warned_and_it_is_recorded() {
    let director = subject(Position::Director);
    let other = subject_in(director.company_id, Position::Director);
    let db = db_with(&[&director, &other]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let cat = catalogue();
    let id = director.employee_id;
    let chain = chain_for(id, "c", "new");

    // Without the confirmation it is refused, with the warning as the reason.
    let err = svc
        .save_chain_accepting(&owner, id, &chain, None, "", &cat, false)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("has no tier yet"), "{err}");
    // Only a person can confirm it.
    let err = svc
        .save_chain_accepting(&Actor::System, id, &chain, None, "", &cat, true)
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::PermissionDenied(_)), "{err}");

    let (stored, chosen) = svc
        .save_chain_accepting(&owner, id, &chain, None, "editor", &cat, true)
        .await
        .unwrap();
    assert_eq!(stored.version, 1);
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].model, key("c", "new"));
    assert_eq!(
        chosen[0].granted_by,
        owner.human().unwrap().user_id().to_string()
    );
    // It accepts exactly the warning shown, nothing else.
    assert_eq!(chosen[0].accepts, ["unrated_boss"]);
    assert!(
        chosen[0].reason.contains("chosen although warned")
            && chosen[0].reason.contains("has no tier yet"),
        "{}",
        chosen[0].reason
    );

    // The router uses it for this employee only; for anyone else the
    // automatic choice still refuses it.
    let snap = svc.snapshot(&[id, other.employee_id], &cat).await.unwrap();
    let pick = |e| filter_candidates(&snap, e, vec![key("c", "new")], Clone::clone);
    assert!(matches!(pick(id), RouteDecision::Use(_)));
    assert!(matches!(
        pick(other.employee_id),
        RouteDecision::WaitForOwner { .. }
    ));

    // Saving the same choice again records nothing new.
    let (_, again) = svc
        .save_chain_accepting(&owner, id, &chain, Some(1), "", &cat, true)
        .await
        .unwrap();
    assert!(again.is_empty());
}

#[tokio::test]
async fn a_confirmation_never_outweighs_what_cannot_work() {
    let manager = subject(Position::Manager);
    let db = db_with(&[&manager]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let id = manager.employee_id;
    // An account that is not connected cannot be kept, warned or not.
    let err = svc
        .save_chain_accepting(
            &owner,
            id,
            &on_account(id, AccountId::new()),
            None,
            "",
            &catalogue(),
            true,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::ChainRejected(_)), "{err}");
    assert!(svc.overrides_of(id).await.unwrap().is_empty());
}

#[tokio::test]
async fn chain_and_choice_are_saved_together_or_not_at_all() {
    let director = subject(Position::Director);
    let db = db_with(&[&director]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let cat = catalogue();
    let id = director.employee_id;
    // A stale editor: the chain is refused, and no choice is left behind.
    let err = svc
        .save_chain_accepting(
            &owner,
            id,
            &chain_for(id, "c", "new"),
            Some(7),
            "",
            &cat,
            true,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::Conflict(_)), "{err}");
    assert!(svc.chain(id).await.unwrap().is_none());
    assert!(svc.overrides_of(id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_new_warning_needs_a_new_confirmation_and_replaces_the_old_choice() {
    let director = subject(Position::Director);
    let db = db_with(&[&director]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let cat = catalogue();
    let id = director.employee_id;
    // An override from before: unrated only.
    let old = svc
        .grant_override(&owner, id, &key("c", "new"), "trial")
        .await
        .unwrap();
    assert_eq!(old.accepts, ["unrated_boss"]);
    let chain = chain_for(id, "c", "new");
    svc.save_chain(&owner, id, &chain, None, "", &cat)
        .await
        .unwrap();
    // Now it is rated too low: that was never accepted, so it is a warning again.
    svc.set_tier(&owner, &key("c", "new"), aai_staffing::Tier::Light, "")
        .await
        .unwrap();
    let err = svc
        .save_chain(&owner, id, &chain, Some(1), "", &cat)
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::ChainRejected(_)), "{err}");
    let (_, chosen) = svc
        .save_chain_accepting(&owner, id, &chain, Some(1), "", &cat, true)
        .await
        .unwrap();
    assert_eq!(chosen[0].accepts, ["tier_too_low", "unrated_boss"]);
    let all = svc.overrides_of(id).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().any(|o| o.id == old.id && o.revoked_at.is_some()));
}
