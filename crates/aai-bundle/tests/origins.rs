//! An employee hired from a marketplace package may reach only the websites
//! the owner granted that package. Exporting and importing the company must
//! not lose that, and a file that does not say gets the stricter limit.

mod common;

use aai_bundle::{BundleError, ImportPlan, OriginDef, to_json};
use aai_core::id::{CompanyId, EmployeeId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use common::{Install, SKILL_A};
use serde_json::{Value, json};

fn from_package(id: &str) -> OriginDef {
    OriginDef::Package {
        package_id: id.into(),
        version: "1.0.0".into(),
        content_path: "agents/reviewer.json".into(),
        content_hash: "ab12".into(),
    }
}

/// A company with Rita from `package` and Hana hired by hand.
async fn source(package: &str) -> (Install, CompanyId) {
    let src = Install::new().await;
    let company = src
        .org
        .create_company(NewCompany::named("Origin Co"))
        .await
        .unwrap()
        .id;
    for (name, origin) in [("Rita", Some(from_package(package))), ("Hana", None)] {
        let new = NewEmployee::new(company, name, "Reviewer", RoleKind::Specialist);
        let id = src.org.hire_employee(new).await.unwrap().id;
        if origin.is_some() {
            src.origins.0.lock().unwrap().insert(id, origin);
        }
    }
    (src, company)
}

async fn exported(src: &Install, company: CompanyId) -> Value {
    let out = src.bundle.export_company(company).await.unwrap();
    serde_json::from_str(&to_json(&out.bundle).unwrap()).unwrap()
}

/// A file from before origins were written, or with them cut out.
fn without_origins(mut file: Value) -> Value {
    for e in file["payload"]["employees"].as_array_mut().unwrap() {
        e.as_object_mut().unwrap().remove("origin");
    }
    file["integrity"] = Value::Null;
    file
}

fn key_of(plan: &ImportPlan, name: &str) -> String {
    let all = &plan.bundle().payload.employees;
    all.iter().find(|e| e.name == name).unwrap().key.clone()
}

fn warned(plan: &ImportPlan, what: &str) -> bool {
    plan.warnings.iter().any(|w| w.contains(what))
}

async fn named(dst: &Install, company: CompanyId, name: &str) -> EmployeeId {
    let all = dst.org.list_employees(company, false).await.unwrap();
    all.into_iter().find(|e| e.name == name).unwrap().id
}

#[tokio::test]
async fn the_package_goes_through_export_and_import_and_out_again() {
    let (src, company) = source("acme.agents").await;
    let file = exported(&src, company).await;
    let dst = Install::new().await;
    let plan = dst.bundle.preview_text(&file.to_string()).await.unwrap();
    // Not installed here: no website, and the owner is told.
    assert!(warned(
        &plan,
        "Rita was hired from the package acme.agents, which is not in use here"
    ));
    // The limit is not something to tick away.
    assert!(
        plan.permission_changes
            .iter()
            .all(|c| !c.id.ends_with(".network"))
    );
    let owner = dst.owner().await;
    let report = dst.bundle.apply(&plan, &owner).await.unwrap();
    let rita = named(&dst, report.company_id, "Rita").await;
    let recorded = dst.origins.0.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1, "only Rita is limited");
    assert_eq!(recorded[&rita], Some(from_package("acme.agents")));

    // And once more, from the copy.
    let again = exported(&dst, report.company_id).await;
    let employees = again["payload"]["employees"].as_array().unwrap();
    let rita = employees.iter().find(|e| e["name"] == "Rita").unwrap();
    assert_eq!(rita["origin"]["package_id"], "acme.agents");
}

#[tokio::test]
async fn a_file_without_origins_gives_no_website_until_the_owner_accepts_it() {
    let (src, company) = source("acme.agents").await;
    let file = without_origins(exported(&src, company).await).to_string();
    let dst = Install::new().await;
    let mut plan = dst.bundle.preview_text(&file).await.unwrap();
    assert!(warned(
        &plan,
        "does not say whether these employees came from"
    ));
    let hana = format!("{}.network", key_of(&plan, "Hana"));
    let change = plan
        .permission_changes
        .iter()
        .find(|c| c.id == hana)
        .unwrap();
    assert_eq!(change.default, "no website");
    assert!(!change.accepted);
    plan.accept_permission(&hana).unwrap();

    let owner = dst.owner().await;
    let report = dst.bundle.apply(&plan, &owner).await.unwrap();
    let rita = named(&dst, report.company_id, "Rita").await;
    let recorded = dst.origins.0.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1, "Hana was accepted, Rita was not");
    assert_eq!(recorded[&rita], None);

    // Exporting the copy does not turn "not known" into "no package".
    let again = exported(&dst, report.company_id).await;
    let employees = again["payload"]["employees"].as_array().unwrap();
    let rita = employees.iter().find(|e| e["name"] == "Rita").unwrap();
    assert!(rita.get("origin").is_none());
}

#[tokio::test]
async fn nothing_is_imported_where_the_limit_cannot_be_recorded() {
    let (src, company) = source("acme.agents").await;
    let file = exported(&src, company).await;
    let dst = Install::new().await;
    let mut bundle = dst.bundle.clone();
    bundle.origins = None;
    let owner = dst.owner().await;
    for text in [file.to_string(), without_origins(file).to_string()] {
        let plan = bundle.preview_text(&text).await.unwrap();
        let err = bundle.apply(&plan, &owner).await.unwrap_err();
        assert!(matches!(err, BundleError::NotApplicable(_)), "{err}");
        assert!(dst.org.list_companies().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn an_installed_package_is_named_and_a_different_version_is_said() {
    let (src, company) = source(SKILL_A.0).await;
    let file = exported(&src, company).await;
    let dst = Install::new().await;
    dst.install_test_skills().await;
    let plan = dst.bundle.preview_text(&file.to_string()).await.unwrap();
    assert!(warned(&plan, "may reach only the websites you allowed"));
    assert!(warned(&plan, "differs from the one in the file"));
}

#[tokio::test]
async fn a_package_id_that_cannot_exist_is_refused() {
    let (src, company) = source("acme.agents").await;
    for id in ["", "unknown:import", "Acme Agents", "../x"] {
        let mut file = exported(&src, company).await;
        file["integrity"] = Value::Null;
        for e in file["payload"]["employees"].as_array_mut().unwrap() {
            e["origin"] = json!({
                "kind": "package", "package_id": id, "version": "1.0.0",
                "content_path": "a.json", "content_hash": "ab",
            });
        }
        let refused = src.bundle.preview_text(&file.to_string()).await;
        assert!(matches!(refused, Err(BundleError::Rejected(_))), "{id:?}");
    }
}

#[tokio::test]
async fn a_file_saying_no_package_is_pointed_out_and_web_tools_still_need_accepting() {
    let (src, company) = source("acme.agents").await;
    let mut file = exported(&src, company).await;
    for e in file["payload"]["employees"].as_array_mut().unwrap() {
        if e["name"] == "Hana" {
            e["origin"] = json!({ "kind": "no_package" });
            e["tool_permissions"] = json!(["web.fetch"]);
        }
    }
    file["integrity"] = Value::Null;
    let dst = Install::new().await;
    let plan = dst.bundle.preview_text(&file.to_string()).await.unwrap();
    assert!(warned(
        &plan,
        "According to the file these employees came from no package: Hana. That cannot be checked."
    ));
    let hana = key_of(&plan, "Hana");
    let web = plan
        .permission_changes
        .iter()
        .find(|c| c.id.starts_with(&hana) && c.id.contains("web.fetch"))
        .unwrap_or_else(|| panic!("{:?}", plan.permission_changes));
    assert!(!web.accepted);
    // There is no package limit to record for her.
    assert!(
        plan.permission_changes
            .iter()
            .all(|c| c.id != format!("{hana}.network"))
    );
}
