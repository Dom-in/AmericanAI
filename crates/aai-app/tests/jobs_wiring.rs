//! Job profiles wired into the app: the organisation adapter, the hire
//! preview and confirm, and the owner's authorisation enforced on every
//! `re.*` tool call through the app's registry.

use aai_app::AppCore;
use aai_app::jobs::{HireModelRef, HireOutcome, ProfileHire};
use aai_core::CoreError;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, RunId};
use aai_gateway::{NewAccount, ProviderKind};
use aai_jobs::{AnalysisPurpose, OrgDirectory, RESEARCHER};
use aai_org::{NewCompany, RecruitmentDecision};
use aai_security::Actor;
use aai_tasks::NewTask;
use aai_tools::{PermissionSet, ToolContext, ToolStatus, Workspace};
use serde_json::json;

struct World {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let company = core
        .org
        .create_company(NewCompany::named("Acme"))
        .await
        .unwrap()
        .id;
    World {
        core,
        owner,
        company,
        dir,
    }
}

#[tokio::test]
async fn the_org_adapter_reads_companies_and_departments() {
    let w = world().await;
    let org = w.core.org_jobs();
    let facts = org.company(w.company).await.unwrap().unwrap();
    assert_eq!(facts.name, "Acme");
    assert!(!facts.allowed_tools.is_empty());
    assert!(org.company(CompanyId::new()).await.unwrap().is_none());
    assert!(
        org.department_company(DepartmentId::new())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn preview_shows_the_decision_and_withheld_tools() {
    let w = world().await;
    let p = w
        .core
        .job_hire_preview(RESEARCHER, w.company, None)
        .await
        .unwrap();
    assert_eq!(p.proposal.profile_id, RESEARCHER);
    assert!(
        p.proposal
            .tools_withheld
            .contains(&"research.notebook".to_string()),
        "the notebook grant is not in the default policy"
    );
    assert!(matches!(
        p.decision,
        RecruitmentDecision::Approved { .. } | RecruitmentDecision::NeedsApproval { .. }
    ));
}

async fn mock_model(w: &World) -> HireModelRef {
    let a = w
        .core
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
    w.core.gateway.discover_models(a.id).await.unwrap();
    let key = aai_staffing::ModelKey::new("mock", "mock-smart");
    w.core
        .staffing
        .set_tier(&w.owner, &key, aai_staffing::Tier::Frontier, "test")
        .await
        .unwrap();
    HireModelRef {
        provider: "mock".into(),
        model_id: "mock-smart".into(),
        account_id: a.id,
    }
}

#[tokio::test]
async fn confirm_hires_only_for_a_signed_in_person() {
    let w = world().await;
    let model = mock_model(&w).await;
    let models = w.core.job_hire_models(RESEARCHER, w.company).await.unwrap();
    let smart = models
        .iter()
        .find(|m| m.model_id == "mock-smart")
        .expect("the connected model is offered");
    assert!(smart.eligible, "{:?}", smart.reason);
    // An unrated model never meets the Researcher's minimum tier.
    if let Some(fast) = models.iter().find(|m| m.model_id == "mock-fast") {
        assert!(!fast.eligible);
    }

    let hire = ProfileHire {
        profile_id: RESEARCHER.into(),
        profile_version: w.core.jobs.get(RESEARCHER).await.unwrap().version,
        company_id: w.company,
        department_id: None,
        manager_id: None,
        name: Some("Iris".into()),
        model,
        stated_purpose: None,
    };
    for not_a_person in [Actor::System, Actor::Employee(EmployeeId::new())] {
        assert!(matches!(
            w.core.job_hire_confirm(&not_a_person, &hire).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    let stale = ProfileHire {
        profile_version: hire.profile_version + 1,
        ..hire.clone()
    };
    assert!(matches!(
        w.core.job_hire_confirm(&w.owner, &stale).await,
        Err(CoreError::Conflict(_))
    ));
    let HireOutcome::Hired {
        employee_id,
        employee_name,
        ..
    } = w.core.job_hire_confirm(&w.owner, &hire).await.unwrap()
    else {
        panic!("expected a hire");
    };
    assert_eq!(employee_name, "Iris");
    let e = w.core.org.get_employee(employee_id).await.unwrap();
    assert_eq!(e.title, "Researcher");
    assert_eq!(e.profile.model_policy.preferred_models, vec!["mock-smart"]);
    let chain = w.core.staffing.chain(employee_id).await.unwrap();
    assert!(chain.is_some(), "the chosen model is saved as the chain");
}

#[tokio::test]
async fn re_tools_need_the_owners_authorisation_for_the_file() {
    let w = world().await;
    let ws_root = w.dir.path().join("acme");
    std::fs::create_dir_all(ws_root.join("samples")).unwrap();
    std::fs::write(ws_root.join("samples/a.bin"), b"\x7fELF not really").unwrap();
    std::fs::write(ws_root.join("samples/b.bin"), b"other").unwrap();
    let task = w
        .core
        .owner_tasks()
        .create_task(NewTask::new(w.company, "Look at the save format"))
        .await
        .unwrap()
        .id;

    let mut perms = PermissionSet::new();
    perms.grant("re.analyze");
    let mut ctx = ToolContext::new(
        RunId::new(),
        EmployeeId::new(),
        Workspace::new(&ws_root).unwrap(),
    )
    .with_permissions(perms);
    ctx.company_id = Some(w.company);
    ctx.task_id = Some(task);
    let call = |path: &'static str| {
        let ctx = ctx.clone();
        let tools = w.core.tools.clone();
        async move {
            tools
                .invoke(&ctx, "re.identify", json!({ "path": path }))
                .await
        }
    };

    let refused = call("samples/a.bin").await;
    assert_ne!(refused.status, ToolStatus::Success);
    assert!(
        refused
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("no authorisation"),
        "{:?}",
        refused.error
    );

    // Only a person records it, and only for this company's task.
    assert!(
        w.core
            .record_analysis_authorisation(
                &Actor::System,
                w.company,
                task,
                AnalysisPurpose::Interoperability,
                "Read our own old save files to import them",
                &["samples/a.bin".into()],
                true,
            )
            .await
            .is_err()
    );
    w.core
        .record_analysis_authorisation(
            &w.owner,
            w.company,
            task,
            AnalysisPurpose::Interoperability,
            "Read our own old save files to import them",
            &["samples/a.bin".into()],
            true,
        )
        .await
        .unwrap();
    let ok = call("samples/a.bin").await;
    assert_eq!(ok.status, ToolStatus::Success, "{:?}", ok.error);
    let other = call("samples/b.bin").await;
    assert_ne!(other.status, ToolStatus::Success);

    // Another company's run cannot use it.
    let mut foreign = ctx.clone();
    foreign.company_id = Some(CompanyId::new());
    let r = w
        .core
        .tools
        .invoke(&foreign, "re.identify", json!({ "path": "samples/a.bin" }))
        .await;
    assert_ne!(r.status, ToolStatus::Success);

    // Withdrawn: refused again.
    assert!(
        w.core
            .revoke_analysis_authorisation(&w.owner, w.company, task)
            .await
            .unwrap()
    );
    assert_ne!(call("samples/a.bin").await.status, ToolStatus::Success);
}

#[tokio::test]
async fn research_and_code_tools_are_registered() {
    let w = world().await;
    let ids: Vec<String> = w
        .core
        .tools
        .descriptors()
        .into_iter()
        .map(|d| d.id.clone())
        .collect();
    for id in aai_researchkit::TOOL_IDS {
        assert!(ids.iter().any(|i| i == id), "{id} missing");
    }
    assert!(ids.iter().any(|i| i.starts_with("code.")));
    assert!(ids.iter().any(|i| i == "re.identify"));
}
