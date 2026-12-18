use crate::common::*;
use crate::service::{catalogue, chain_for};
use aai_core::id::CompanyId;
use aai_staffing::{Position, ProposalPrefs, ReviewSnapshot, StaffingService, Tier};

#[tokio::test]
async fn company_apply_skips_who_cannot_take_the_chain() {
    let company = CompanyId::new();
    let ceo = subject_in(company, Position::Ceo);
    let manager = subject_in(company, Position::Manager);
    let spec = subject_in(company, Position::Specialist);
    let db = db_with(&[&ceo, &manager, &spec]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let cat = catalogue();
    svc.set_tier(&owner, &key("b", "mid"), Tier::Standard, "")
        .await
        .unwrap();
    let template = chain_for(manager.employee_id, "b", "mid");
    let result = svc
        .save_chain_for_many(
            &owner,
            &[ceo.employee_id, manager.employee_id, spec.employee_id],
            &template,
            "",
            &cat,
        )
        .await
        .unwrap();
    assert_eq!(result.saved, 2);
    assert_eq!(result.skipped.len(), 1);
    assert_eq!(result.skipped[0].employee_name, ceo.name);
    assert!(
        result.skipped[0].reason.contains("Frontier"),
        "{:?}",
        result.skipped
    );
    let saved = svc.chain(spec.employee_id).await.unwrap().unwrap();
    assert_eq!(saved.chain.employee_id, spec.employee_id);
    let json = serde_json::to_value(&result).unwrap();
    assert!(json["skipped"][0]["employee_name"].is_string());
}

#[tokio::test]
async fn proposals_and_palette_come_from_what_is_connected() {
    let company = CompanyId::new();
    let director = subject_in(company, Position::Director);
    let spec = subject_in(company, Position::Specialist);
    let db = db_with(&[&director, &spec]).await;
    let svc = StaffingService::new(&db);
    let owner = human_owner().await;
    let cat = catalogue();
    svc.set_tier(&owner, &key("a", "big"), Tier::Strong, "")
        .await
        .unwrap();
    let p = svc
        .propose_chain(
            director.employee_id,
            &cat,
            &ReviewSnapshot::default(),
            &ProposalPrefs::default(),
        )
        .await
        .unwrap();
    assert_eq!(p.tiers.len(), 1, "only the Strong model qualifies");
    assert!(
        svc.chain(director.employee_id).await.unwrap().is_none(),
        "a proposal never applies itself"
    );
    let saved = svc
        .save_chain(
            &owner,
            director.employee_id,
            &p.to_chain(),
            None,
            "accepted proposal",
            &cat,
        )
        .await
        .unwrap();
    assert_eq!(saved.version, 1);
    let all = svc
        .propose_for_company(
            &[director.employee_id, spec.employee_id],
            &cat,
            &ReviewSnapshot::default(),
            &ProposalPrefs::default(),
        )
        .await
        .unwrap();
    assert_eq!(all[1].tiers.len(), 3);
    let options = svc.model_options(&cat).await.unwrap();
    assert_eq!(options.len(), 3);
    assert_eq!(
        options.iter().find(|o| o.model_id == "big").unwrap().tier,
        Tier::Strong
    );
    assert_eq!(
        options.iter().find(|o| o.model_id == "new").unwrap().tier,
        Tier::Unrated
    );
    let report = svc
        .eligibility_report(director.employee_id, &p.to_chain(), &cat)
        .await
        .unwrap();
    assert_eq!(report.minimum_tier, Some(Tier::Strong));
    assert!(report.steps.values().all(|s| s.eligible));
}

#[tokio::test]
async fn suggestions_never_apply_themselves() {
    let db = db_with(&[]).await;
    let svc = StaffingService::new(&db);
    let rows = svc
        .suggest_tiers(&catalogue(), &ReviewSnapshot::default())
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);
    for r in &rows {
        assert_eq!(r.current, Tier::Unrated);
        assert!(r.suggestion.label.starts_with("suggested from: "));
    }
    assert!(svc.list_tiers().await.unwrap().is_empty());
}
