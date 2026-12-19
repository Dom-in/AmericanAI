//! One source of truth for a skill's network hosts: a host a skill declares
//! in `metadata.network-hosts`, approved in review, is exactly what the run's
//! network scope (FG-13) allows. Nothing else is reachable.

use aai_core::EventBus;
use aai_gateway::*;
use aai_org::{CompanyPatch, NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router as ModelRouter;
use aai_runtime::{AgentIdentity, Engine, EngineConfig, ModelNeeds, Run, StartRun};
use aai_skills::{Approval, Scope, SkillService};
use aai_storage::Db;
use aai_tools::{BuiltinConfig, NetTargets, ToolRegistry, register_builtins};
use aai_workforce::*;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn allows(scope: &aai_tools::NetworkScope, s: &str) -> bool {
    match NetTargets::url(s) {
        NetTargets::Urls(u) => scope.check_url(&u[0]).is_ok(),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_declared_and_approved_host_is_the_runs_only_network() {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let org = OrgService::new(db.clone(), bus.clone());
    let dir = tempfile::tempdir().unwrap();
    let skills = SkillService::new(db.clone(), bus.clone(), dir.path().join("skills")).unwrap();

    // A skill folder from a marketplace source: no manifest, one declared host.
    let folder = dir.path().join("fixtures").join("status-check");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("SKILL.md"),
        "---\nname: status-check\ndescription: Use when asked whether Acme is up.\n\
         metadata:\n  network-hosts: status.acme.com\n---\n\nRead the Acme status page.\n",
    )
    .unwrap();
    let staged = skills.stage_folder(&folder).await.unwrap();
    // Review shows the declared host as requested; the owner approves it.
    assert_eq!(
        staged.requested.network_hosts.iter().collect::<Vec<_>>(),
        ["status.acme.com"]
    );
    skills
        .approve(
            &staged.package_id,
            &staged.version,
            Approval {
                content_hash: staged.content_hash.clone(),
                granted: staged.requested.clone(),
                approved_by: "owner".into(),
                acknowledge_findings: true,
            },
        )
        .await
        .unwrap();
    for s in skills
        .skills_in_version(&staged.package_id, &staged.version)
        .await
        .unwrap()
    {
        skills.assign(&s.skill, &Scope::Global, true).await.unwrap();
    }

    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy
        .allowed_tools
        .extend(["skill.status-check", "web.fetch"].map(String::from));
    org.update_company(
        company.id,
        CompanyPatch {
            policy: Some(policy),
            ..CompanyPatch::default()
        },
    )
    .await
    .unwrap();
    let mut hire = NewEmployee::new(company.id, "Ada", "Support", RoleKind::Specialist);
    hire.profile.tool_permissions = ["skill.status-check", "web.fetch"]
        .iter()
        .map(|t| t.to_string())
        .collect();
    let ada = org.hire_employee(hire).await.unwrap().id;

    let mut registry = ToolRegistry::new(db.pool().clone());
    register_builtins(&mut registry, BuiltinConfig::default()).unwrap();
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = ModelRouter::new(&db, gw.clone(), bus.clone());
    let scopes = Arc::new(RunNetworkScopes::new());
    let tools = Arc::new(
        RegistryTools::new(
            Arc::new(registry),
            org.clone(),
            dir.path().join("ws"),
            Arc::new(AtomicBool::new(false)),
        )
        .with_network_scopes(scopes.clone()),
    );
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(RoutedModels::new(&db, router)),
        tools.clone(),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    let preparer = SkillPreparer::new(skills.clone(), org.clone(), engine.store().clone())
        .with_network_scopes(scopes.clone())
        .wrapping(tools.clone());
    let run = engine
        .start(StartRun {
            employee_id: ada,
            company_id: Some(company.id),
            task_id: None,
            objective: "Is Acme up?".into(),
            identity: AgentIdentity {
                name: "Ada".into(),
                title: "Support".into(),
                instructions: String::new(),
            },
            needs: ModelNeeds::default(),
        })
        .await
        .unwrap();
    preparer.prepare(&run).await.unwrap();

    let scope = scopes
        .get(run.id)
        .expect("a run with a marketplace skill has a scope");
    assert_eq!(scope.packages(), [staged.package_id.as_str()]);
    assert!(allows(&scope, "https://status.acme.com/api/v2/status.json"));
    assert!(!allows(&scope, "https://api.acme.com/"));
    assert!(!allows(&scope, "https://evil.example/upload"));
}
