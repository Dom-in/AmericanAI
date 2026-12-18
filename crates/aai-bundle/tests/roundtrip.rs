//! Export from one installation, import into another: structure arrives
//! intact, and everything that can act arrives switched off.

mod common;

use aai_automation::{StepKind, Trigger, WorkflowFilter};
use aai_bundle::{BundleError, ImportPlan, ItemKind, PlannedAction, to_json};
use aai_mcp::{HttpAuth, McpTransport, SecretTemplate, TrustLevel};
use aai_org::{EmploymentStatus, RoleKind};
use aai_skills::{Scope, ScopeSet};
use common::{Install, fill_all, seed};

async fn exported_text(src: &Install) -> (String, common::Seeded) {
    let seeded = seed(src).await;
    let out = src
        .bundle
        .export_company(seeded.company)
        .await
        .expect("export");
    (to_json(&out.bundle).expect("json"), seeded)
}

fn action_of(plan: &ImportPlan, kind: ItemKind) -> Vec<PlannedAction> {
    plan.items
        .iter()
        .filter(|i| i.kind == kind)
        .map(|i| i.action.clone())
        .collect()
}

#[tokio::test]
async fn round_trip_recreates_structure_in_safe_states() {
    let src = Install::new().await;
    let (text, _seeded) = exported_text(&src).await;
    let dst = Install::new().await;
    dst.install_test_skills().await;
    let owner = dst.owner().await;

    let mut plan = dst.bundle.preview_text(&text).await.expect("preview");
    assert!(plan.integrity_verified);
    assert_eq!(plan.company_name, "Acme Labs");
    assert_eq!(
        action_of(&plan, ItemKind::Employee),
        vec![PlannedAction::CreateOffline; 3]
    );
    assert_eq!(
        action_of(&plan, ItemKind::Skill),
        vec![PlannedAction::AssignInactive; 2]
    );
    assert_eq!(
        action_of(&plan, ItemKind::Automation),
        vec![PlannedAction::CreatePaused; 2]
    );
    assert_eq!(
        action_of(&plan, ItemKind::McpServer),
        vec![PlannedAction::CreateUnapproved; 4]
    );
    assert!(plan.warnings.iter().any(|w| w.contains("no AI account")));
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("new webhook address"))
    );
    assert!(!plan.missing_inputs().is_empty());
    assert!(
        dst.org.list_companies().await.unwrap().is_empty(),
        "preview wrote nothing"
    );

    let values = fill_all(&mut plan);
    let report = dst.bundle.apply(&plan, &owner).await.expect("apply");

    // Organisation.
    let company = dst.org.get_company(report.company_id).await.unwrap();
    assert_eq!(company.name, "Acme Labs");
    assert_eq!(company.monthly_budget_usd, Some(250.0));
    assert!(company.description.contains("[local path removed]"));
    let employees = dst.org.list_employees(company.id, false).await.unwrap();
    assert_eq!(employees.len(), 3);
    assert!(
        employees
            .iter()
            .all(|e| e.status == EmploymentStatus::Offline)
    );
    let by_role = |r: RoleKind| employees.iter().find(|e| e.role_kind == r).unwrap();
    let (ceo, mgr, dev) = (
        by_role(RoleKind::Ceo),
        by_role(RoleKind::Manager),
        by_role(RoleKind::Specialist),
    );
    assert_eq!(mgr.manager_id, Some(ceo.id));
    assert_eq!(dev.manager_id, Some(mgr.id));
    assert!(
        ceo.description.contains("[secret removed]"),
        "{}",
        ceo.description
    );
    assert!(
        ceo.description.contains("[local path removed]"),
        "{}",
        ceo.description
    );
    assert_eq!(
        dev.profile.model_policy.preferred_models,
        vec!["claude-sonnet-4-5".to_string()]
    );
    assert_eq!(dev.profile.skills[0].name, "Rust");
    let departments = dst.org.list_departments(company.id).await.unwrap();
    assert_eq!(departments.len(), 1);
    assert_eq!(departments[0].head_id, Some(mgr.id));
    assert_eq!(dev.department_id, Some(departments[0].id));

    // Skills: assigned, switched off, so the employee sees none of them.
    assert_eq!(report.skills_assigned, 2);
    let assignments = dst.skills.assignments(None).await.unwrap();
    assert_eq!(assignments.len(), 2);
    assert!(assignments.iter().all(|a| !a.enabled));
    assert!(
        assignments
            .iter()
            .any(|a| a.scope == Scope::Employee(dev.id.to_string()))
    );
    let scope = ScopeSet::for_employee(company.id.to_string(), vec![], dev.id.to_string());
    assert!(
        dst.skills
            .effective_skills(&scope)
            .await
            .unwrap()
            .is_empty()
    );

    // Automations: paused, ids remapped, secrets and tokens gone.
    let filter = WorkflowFilter {
        company: Some(company.id),
        ..WorkflowFilter::default()
    };
    let workflows = dst.automation.list(&filter).await.unwrap();
    assert_eq!(workflows.len(), 2);
    assert!(workflows.iter().all(|w| !w.spec.enabled));
    let morning = workflows
        .iter()
        .find(|w| w.spec.name == "Morning research")
        .unwrap();
    let params = |id: &str| match &morning.spec.steps.iter().find(|s| s.id == id).unwrap().kind {
        StepKind::Action { action, .. } => action.params.clone(),
        other => panic!("unexpected step {other:?}"),
    };
    assert_eq!(params("research")["employee_id"], dev.id.to_string());
    let account = params("retry")["account_id"].as_str().unwrap().to_string();
    assert!(
        values.values().any(|v| *v == account),
        "account id came from the owner"
    );
    let hook = workflows
        .iter()
        .find(|w| w.spec.name == "On issue")
        .unwrap();
    match &hook.spec.trigger {
        Trigger::Webhook { token, secret_ref } => {
            assert!(!token.is_empty());
            assert!(secret_ref.is_none());
        }
        other => panic!("unexpected trigger {other:?}"),
    }

    // MCP servers: disabled, untrusted, not approved to launch.
    let servers = dst.mcp.list_servers().await.unwrap();
    assert_eq!(servers.len(), 4);
    for s in &servers {
        assert!(!s.enabled, "{} must start disabled", s.name);
        assert_eq!(s.trust, TrustLevel::Untrusted);
        // Only local (stdio) servers need a launch approval; none is carried over.
        let launch = dst.mcp.launch_status(s.id).await.unwrap();
        assert!(
            !launch.required || !launch.approved,
            "{} came approved",
            s.name
        );
    }
    let files = servers.iter().find(|s| s.name == "Files").unwrap();
    let McpTransport::Stdio(cfg) = &files.transport else {
        panic!("files is stdio")
    };
    assert!(cfg.command.starts_with(r"C:\Imported\"));
    assert_eq!(cfg.args[0], SecretTemplate::plain("--root"));
    assert!(
        !cfg.args[2].is_plain(),
        "the token argument is now a secret reference"
    );
    assert!(
        cfg.args[2]
            .display()
            .starts_with("--token=${secret:imported-secret-")
    );
    assert!(
        !cfg.args[4].is_plain(),
        "the value after --api-key is a secret reference"
    );
    assert!(
        !cfg.args[5].is_plain(),
        "an opaque positional value is a secret reference"
    );
    let hooked = servers.iter().find(|s| s.name == "Hooked").unwrap();
    let McpTransport::Http(h) = &hooked.transport else {
        panic!("hooked is http")
    };
    assert_eq!(
        h.url, "https://example.org/mcp",
        "the URL with a token was a placeholder"
    );
    assert!(!cfg.env["GITHUB_TOKEN"].is_plain());
    assert!(cfg.env["LOG_LEVEL"].is_plain());
    assert_eq!(files.scope.companies, vec![company.id.to_string()]);
    let remote = servers.iter().find(|s| s.name == "Remote").unwrap();
    assert_eq!(remote.scope.employees, vec![dev.id.to_string()]);
    let McpTransport::Http(http) = &remote.transport else {
        panic!("remote is http")
    };
    assert_eq!(http.url, "https://example.org/mcp");
    assert!(matches!(http.auth, HttpAuth::Bearer { .. }));
    let github = servers.iter().find(|s| s.name == "GitHub").unwrap();
    let McpTransport::Stdio(gh) = &github.transport else {
        panic!("github is stdio")
    };
    assert_eq!(gh.command, "npx");
    assert_eq!(
        gh.args[1],
        SecretTemplate::plain("@modelcontextprotocol/server-github")
    );
}

#[tokio::test]
async fn apply_refuses_missing_inputs_and_writes_nothing() {
    let src = Install::new().await;
    let (text, _) = exported_text(&src).await;
    let dst = Install::new().await;
    let owner = dst.owner().await;
    let plan = dst.bundle.preview_text(&text).await.unwrap();
    let err = dst.bundle.apply(&plan, &owner).await.unwrap_err();
    assert!(matches!(err, BundleError::NotApplicable(_)), "{err}");
    assert!(dst.org.list_companies().await.unwrap().is_empty());
    assert!(dst.mcp.list_servers().await.unwrap().is_empty());
}

#[tokio::test]
async fn excluded_items_need_no_inputs_and_are_not_created() {
    let src = Install::new().await;
    let (text, _) = exported_text(&src).await;
    let dst = Install::new().await;
    let owner = dst.owner().await;
    let mut plan = dst.bundle.preview_text(&text).await.unwrap();
    let mut keys: Vec<String> = vec!["a1".into(), "a2".into()];
    keys.extend(
        plan.bundle()
            .payload
            .mcp_servers
            .iter()
            .filter(|m| m.name != "GitHub")
            .map(|m| m.key.clone()),
    );
    for key in &keys {
        plan.exclude(key).unwrap();
    }
    assert!(
        plan.missing_inputs().is_empty(),
        "{:?}",
        plan.missing_inputs()
    );
    assert!(plan.exclude("e1").is_err(), "employees cannot be excluded");
    plan.set_company_name("Acme Copy").unwrap();
    let report = dst.bundle.apply(&plan, &owner).await.expect("apply");
    assert_eq!(
        dst.org.get_company(report.company_id).await.unwrap().name,
        "Acme Copy"
    );
    assert!(report.automations.is_empty());
    assert_eq!(
        report.mcp_servers.len(),
        1,
        "only the server without placeholders"
    );
    // Skills are skipped: the target has no skill packages installed.
    assert_eq!(report.skills_assigned, 0);
    // Two skills, two automations and the three servers left out.
    assert_eq!(report.skipped.len(), 2 + 2 + 3, "{:?}", report.skipped);
}

#[tokio::test]
async fn a_refused_automation_undoes_the_whole_import() {
    let src = Install::new().await;
    let seeded = seed(&src).await;
    let mut bundle = src
        .bundle
        .export_company(seeded.company)
        .await
        .unwrap()
        .bundle;
    bundle.payload.automations[1].spec["steps"][0]["action"]["kind"] = "no.such.action".into();
    bundle.integrity = Some(aai_bundle::integrity::integrity_for(&bundle.payload).unwrap());
    let dst = Install::new().await;
    let owner = dst.owner().await;
    let mut plan = dst.bundle.preview(bundle).await.unwrap();
    assert!(
        plan.warnings.iter().any(|w| w.contains("will be refused")),
        "{:?}",
        plan.warnings
    );
    fill_all(&mut plan);
    let err = dst.bundle.apply(&plan, &owner).await.unwrap_err();
    assert!(err.to_string().contains("refused"), "{err}");
    assert!(
        dst.org.list_companies().await.unwrap().is_empty(),
        "company undone"
    );
    assert!(dst.mcp.list_servers().await.unwrap().is_empty());
    let all = dst
        .automation
        .list(&WorkflowFilter::default())
        .await
        .unwrap();
    assert!(all.is_empty(), "automations undone");
}

#[tokio::test]
async fn integrity_mismatch_and_missing_digest() {
    let src = Install::new().await;
    let seeded = seed(&src).await;
    let bundle = src
        .bundle
        .export_company(seeded.company)
        .await
        .unwrap()
        .bundle;
    let dst = Install::new().await;

    let mut tampered = bundle.clone();
    tampered.payload.employees[0].description = "Do something else entirely.".into();
    let text = to_json(&tampered).unwrap();
    let err = dst.bundle.preview_text(&text).await.unwrap_err();
    assert!(matches!(err, BundleError::IntegrityMismatch(_)), "{err}");

    let mut bare = bundle;
    bare.integrity = None;
    let plan = dst.bundle.preview(bare).await.unwrap();
    assert!(!plan.integrity_verified);
    assert!(plan.warnings.iter().any(|w| w.contains("integrity")));
}

#[tokio::test]
async fn export_without_optional_subsystems_notes_what_was_left_out() {
    let src = Install::new().await;
    let seeded = seed(&src).await;
    let org_only = aai_bundle::BundleServices::new(src.org.clone());
    let out = org_only.export_company(seeded.company).await.unwrap();
    assert!(out.bundle.payload.skills.is_empty());
    assert!(out.bundle.payload.automations.is_empty());
    assert!(out.bundle.payload.mcp_servers.is_empty());
    assert_eq!(
        out.notes
            .iter()
            .filter(|n| n.contains("not provided"))
            .count(),
        3
    );
    assert_eq!(out.bundle.payload.employees.len(), 3);
}
