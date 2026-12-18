use crate::common::*;
use aai_core::id::EmployeeId;
use aai_security::Actor;
use aai_staffing::{
    CatalogueSnapshot, Chain, ChainStep, FailureCondition, Position, Price, Requirements,
    StaffingError, StaffingService, Tier, TryStep, TryTarget,
};

pub(crate) fn chain_for(employee: EmployeeId, provider: &str, model: &str) -> Chain {
    Chain::new(
        employee,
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

pub(crate) fn catalogue() -> CatalogueSnapshot {
    CatalogueSnapshot(vec![
        model("a", "big", Price::paid(3.0, 15.0)),
        model("b", "mid", Price::paid(1.0, 2.0)),
        model("c", "new", Price::Unknown),
    ])
}

#[tokio::test]
async fn tiers_need_a_person_and_are_logged() {
    let db = db_with(&[]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let k = key("a", "big");
    for robot in [Actor::System, Actor::Employee(EmployeeId::new())] {
        let err = svc
            .set_tier(&robot, &k, Tier::Frontier, "")
            .await
            .unwrap_err();
        assert!(matches!(err, StaffingError::PermissionDenied(_)), "{err}");
    }
    assert!(
        svc.list_tiers().await.unwrap().is_empty(),
        "nothing is rated by default"
    );
    svc.set_tier(&owner, &k, Tier::Strong, "tried it")
        .await
        .unwrap();
    let change = svc.set_tier(&owner, &k, Tier::Frontier, "").await.unwrap();
    assert_eq!(change.old_tier, Some(Tier::Strong));
    let tiers = svc.list_tiers().await.unwrap();
    assert_eq!(tiers.len(), 1);
    assert_eq!(tiers[0].tier, Tier::Frontier);
    assert_eq!(
        tiers[0].set_by,
        owner.human().unwrap().user_id().to_string()
    );
    svc.set_tier(&owner, &k, Tier::Unrated, "cleared")
        .await
        .unwrap();
    assert!(svc.list_tiers().await.unwrap().is_empty());
    let log = svc.tier_history(&k).await.unwrap();
    let seen: Vec<_> = log.iter().map(|c| (c.old_tier, c.new_tier)).collect();
    assert_eq!(
        seen,
        [
            (None, Tier::Strong),
            (Some(Tier::Strong), Tier::Frontier),
            (Some(Tier::Frontier), Tier::Unrated)
        ]
    );
}

#[tokio::test]
async fn requirements_default_and_validate() {
    let db = db_with(&[]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    assert_eq!(svc.requirements().await.unwrap(), Requirements::default());
    let mut r = Requirements {
        ceo_accepts_strong: true,
        ..Requirements::default()
    };
    svc.set_requirements(&owner, &r).await.unwrap();
    assert!(svc.requirements().await.unwrap().ceo_accepts_strong);
    r.ceo.min_tier = Tier::Light;
    assert!(matches!(
        svc.set_requirements(&owner, &r).await,
        Err(StaffingError::Invalid(_))
    ));
    assert!(matches!(
        svc.set_requirements(&Actor::System, &Requirements::default())
            .await,
        Err(StaffingError::PermissionDenied(_))
    ));
}

#[tokio::test]
async fn an_override_needs_a_human_and_a_reason_and_is_recorded() {
    let ceo = subject(Position::Ceo);
    let spec = subject_in(ceo.company_id, Position::Specialist);
    let db = db_with(&[&ceo, &spec]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let k = key("c", "new");
    let cat = catalogue();
    for robot in [Actor::System, Actor::Employee(ceo.employee_id)] {
        let err = svc
            .grant_override(&robot, ceo.employee_id, &k, "because")
            .await
            .unwrap_err();
        assert!(matches!(err, StaffingError::PermissionDenied(_)), "{err}");
    }
    let err = svc
        .grant_override(&owner, ceo.employee_id, &k, "   ")
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::Invalid(_)));
    let before = svc.eligibility_for(ceo.employee_id, &cat).await.unwrap();
    assert!(
        !before
            .iter()
            .find(|m| m.model == k)
            .unwrap()
            .eligibility
            .is_eligible()
    );

    let o = svc
        .grant_override(&owner, ceo.employee_id, &k, "evaluating it for a week")
        .await
        .unwrap();
    assert_eq!(o.granted_by, owner.human().unwrap().user_id().to_string());
    assert_eq!(o.reason, "evaluating it for a week");
    let after = svc.eligibility_for(ceo.employee_id, &cat).await.unwrap();
    assert!(
        after
            .iter()
            .find(|m| m.model == k)
            .unwrap()
            .eligibility
            .is_eligible()
    );
    let again = svc
        .grant_override(&owner, ceo.employee_id, &k, "twice")
        .await
        .unwrap_err();
    assert!(matches!(again, StaffingError::Conflict(_)));

    svc.revoke_override(&owner, ceo.employee_id, &o.id, "done")
        .await
        .unwrap();
    let all = svc.overrides_of(ceo.employee_id).await.unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].revoked_at.is_some() && all[0].revoked_by.is_some());
    let gone = svc.eligibility_for(ceo.employee_id, &cat).await.unwrap();
    assert!(
        !gone
            .iter()
            .find(|m| m.model == k)
            .unwrap()
            .eligibility
            .is_eligible()
    );

    // Rated models and specialists need no override.
    svc.set_tier(&owner, &key("b", "mid"), Tier::Light, "")
        .await
        .unwrap();
    assert!(
        svc.grant_override(&owner, ceo.employee_id, &key("b", "mid"), "x")
            .await
            .is_err()
    );
    let err = svc
        .grant_override(&owner, spec.employee_id, &k, "x")
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::Invalid(_)), "{err}");
}

#[tokio::test]
async fn chains_are_validated_versioned_and_undoable() {
    let director = subject(Position::Director);
    let db = db_with(&[&director]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let cat = catalogue();
    svc.set_tier(&owner, &key("a", "big"), Tier::Strong, "")
        .await
        .unwrap();
    svc.set_tier(&owner, &key("b", "mid"), Tier::Strong, "")
        .await
        .unwrap();
    let id = director.employee_id;
    assert!(svc.chain(id).await.unwrap().is_none());

    // An unrated model is refused for a director.
    let err = svc
        .save_chain(
            &owner,
            director.employee_id,
            &chain_for(id, "c", "new"),
            None,
            "",
            &cat,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, StaffingError::ChainRejected(ref p) if p[0].step == Some(0)),
        "{err}"
    );
    // Only a person may save.
    let err = svc
        .save_chain(
            &Actor::System,
            director.employee_id,
            &chain_for(id, "a", "big"),
            None,
            "",
            &cat,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::PermissionDenied(_)));

    let v1 = svc
        .save_chain(
            &owner,
            director.employee_id,
            &chain_for(id, "a", "big"),
            None,
            "first",
            &cat,
        )
        .await
        .unwrap();
    assert_eq!(v1.version, 1);
    let v2 = svc
        .save_chain(
            &owner,
            director.employee_id,
            &chain_for(id, "b", "mid"),
            Some(1),
            "",
            &cat,
        )
        .await
        .unwrap();
    assert_eq!(v2.version, 2);
    // A stale editor cannot overwrite.
    let stale = svc
        .save_chain(
            &owner,
            director.employee_id,
            &chain_for(id, "a", "big"),
            Some(1),
            "",
            &cat,
        )
        .await
        .unwrap_err();
    assert!(matches!(stale, StaffingError::Conflict(_)));

    let v3 = svc
        .revert_chain(&owner, director.employee_id, 1, Some(2), &cat)
        .await
        .unwrap();
    assert_eq!((v3.version, v3.reverted_from), (3, Some(1)));
    assert_eq!(v3.chain, v1.chain);
    assert_eq!(svc.chain(id).await.unwrap().unwrap(), v3);
    let history: Vec<_> = svc
        .chain_history(id)
        .await
        .unwrap()
        .iter()
        .map(|c| c.version)
        .collect();
    assert_eq!(history, [3, 2, 1]);

    // Undo is checked again: version 2's model was downgraded meanwhile.
    svc.set_tier(&owner, &key("b", "mid"), Tier::Light, "")
        .await
        .unwrap();
    let err = svc
        .revert_chain(&owner, director.employee_id, 2, Some(3), &cat)
        .await
        .unwrap_err();
    assert!(matches!(err, StaffingError::ChainRejected(_)));
    assert!(matches!(
        svc.revert_chain(&owner, director.employee_id, 9, Some(3), &cat)
            .await,
        Err(StaffingError::NotFound(_))
    ));
}
