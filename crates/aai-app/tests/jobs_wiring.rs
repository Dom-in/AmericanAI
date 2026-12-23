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
        accept_unrated: false,
        accept_warnings: false,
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

async fn unrated_choices(w: &World) -> Vec<aai_security::AuditRecord> {
    let q = aai_security::AuditQuery {
        action: Some("job.hire.unrated_model".into()),
        ..Default::default()
    };
    w.core.security.audit().query(&q).await.unwrap().entries
}

/// A newcomer: one connected account, nothing rated.
#[tokio::test]
async fn a_person_may_choose_an_unrated_model_and_only_knowingly() {
    let w = world().await;
    let mut model = mock_model(&w).await;
    model.model_id = "mock-fast".into();
    model.provider = "made up".into();
    let models = w.core.job_hire_models(RESEARCHER, w.company).await.unwrap();
    let fast = models.iter().find(|m| m.model_id == "mock-fast").unwrap();
    assert_eq!(fast.tier, aai_staffing::Tier::Unrated);
    assert!(!fast.eligible, "unrated never counts as good enough");
    assert!(fast.unrated_choice, "{:?}", fast.reason);
    let smart = models.iter().find(|m| m.model_id == "mock-smart").unwrap();
    assert!(smart.eligible && !smart.unrated_choice);

    let mut request = json!({
        "profile_id": RESEARCHER,
        "profile_version": w.core.jobs.get(RESEARCHER).await.unwrap().version,
        "company_id": w.company,
        "department_id": null,
        "manager_id": null,
        "name": "Iris",
        "model": model,
        "stated_purpose": null,
    });
    // A caller that says nothing about the missing rating is refused.
    let silent: ProfileHire = serde_json::from_value(request.clone()).unwrap();
    let Err(CoreError::Invalid(why)) = w.core.job_hire_confirm(&w.owner, &silent).await else {
        panic!("an unrated model needs the person's word");
    };
    assert!(why.contains("not rated yet"), "{why}");

    request["accept_unrated"] = json!(true);
    let knowing: ProfileHire = serde_json::from_value(request).unwrap();
    for not_a_person in [Actor::System, Actor::Employee(EmployeeId::new())] {
        assert!(matches!(
            w.core.job_hire_confirm(&not_a_person, &knowing).await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
    assert!(
        w.core
            .org
            .list_employees(w.company, true)
            .await
            .unwrap()
            .is_empty()
    );
    let HireOutcome::Hired { employee_id, .. } =
        w.core.job_hire_confirm(&w.owner, &knowing).await.unwrap()
    else {
        panic!("expected a hire");
    };
    assert!(w.core.staffing.chain(employee_id).await.unwrap().is_some());
    let audit = unrated_choices(&w).await;
    assert_eq!(audit.len(), 1);
    assert_eq!(
        audit[0].resource_id.as_deref(),
        Some(employee_id.to_string().as_str())
    );
    assert_eq!(audit[0].details["model"]["model_id"], "mock-fast");
    // The provider that is connected, not the name the request gave it.
    assert_eq!(audit[0].details["model"]["provider"], "mock");
}

/// Accepting "not rated" opens nothing else: a model rated too low, or one
/// with another problem, stays refused until the person accepts its warnings.
#[tokio::test]
async fn accepting_an_unrated_model_does_not_open_a_weak_one() {
    let w = world().await;
    let mut model = mock_model(&w).await;
    model.model_id = "mock-fast".into();
    let key = aai_staffing::ModelKey::new("mock", "mock-fast");
    w.core
        .staffing
        .set_tier(&w.owner, &key, aai_staffing::Tier::Light, "test")
        .await
        .unwrap();
    let models = w.core.job_hire_models(RESEARCHER, w.company).await.unwrap();
    let fast = models.iter().find(|m| m.model_id == "mock-fast").unwrap();
    assert!(!fast.eligible && !fast.unrated_choice);
    let hire = ProfileHire {
        profile_id: RESEARCHER.into(),
        profile_version: w.core.jobs.get(RESEARCHER).await.unwrap().version,
        company_id: w.company,
        department_id: None,
        manager_id: None,
        name: None,
        model,
        stated_purpose: None,
        accept_unrated: true,
        accept_warnings: false,
    };
    assert!(matches!(
        w.core.job_hire_confirm(&w.owner, &hire).await,
        Err(CoreError::Invalid(_))
    ));
    assert!(unrated_choices(&w).await.is_empty());

    // Below the job's level is advice: the owner may still choose it, warned.
    assert!(fast.warning_choice);
    let warning = fast.reason.clone().unwrap();
    assert!(warning.contains("this job needs"), "{warning}");
    let knowing = ProfileHire {
        accept_unrated: false,
        accept_warnings: true,
        ..hire
    };
    // Only a person; nothing automatic can confirm a warning.
    assert!(matches!(
        w.core.job_hire_confirm(&Actor::System, &knowing).await,
        Err(CoreError::PermissionDenied(_))
    ));
    let HireOutcome::Hired { employee_id, .. } =
        w.core.job_hire_confirm(&w.owner, &knowing).await.unwrap()
    else {
        panic!("expected a hire");
    };
    let q = aai_security::AuditQuery {
        action: Some("job.hire.model_with_warnings".into()),
        ..Default::default()
    };
    let audit = w.core.security.audit().query(&q).await.unwrap().entries;
    assert_eq!(audit.len(), 1);
    assert_eq!(
        audit[0].resource_id.as_deref(),
        Some(employee_id.to_string().as_str())
    );
    assert_eq!(audit[0].details["warning"], warning.as_str());
}

/// Saying "I know it is not rated" does not help against anything else.
async fn stays_refused(w: &World, model: HireModelRef, profile_id: &str) {
    let models = w.core.job_hire_models(profile_id, w.company).await.unwrap();
    let m = models
        .iter()
        .find(|m| m.model_id == model.model_id)
        .unwrap();
    assert_eq!(m.tier, aai_staffing::Tier::Unrated);
    assert!(!m.eligible && !m.unrated_choice && !m.can_check_tools);
    // The missing rating is not what stands in the way, so it is not named.
    let reason = m.reason.as_deref().unwrap();
    assert!(!reason.contains("Unrated"), "{reason}");
    let hire = ProfileHire {
        profile_id: profile_id.into(),
        profile_version: w.core.jobs.get(profile_id).await.unwrap().version,
        company_id: w.company,
        department_id: None,
        manager_id: None,
        name: None,
        model,
        stated_purpose: None,
        accept_unrated: true,
        accept_warnings: false,
    };
    assert!(matches!(
        w.core.job_hire_confirm(&w.owner, &hire).await,
        Err(CoreError::Invalid(_))
    ));
    assert!(unrated_choices(w).await.is_empty());
}

#[tokio::test]
async fn an_unrated_model_that_is_not_ready_stays_refused() {
    let w = world().await;
    let mut model = mock_model(&w).await;
    model.model_id = "mock-fast".into();
    let off = aai_gateway::ModelOverrides {
        disabled: true,
        ..Default::default()
    };
    w.core
        .gateway
        .set_model_overrides(model.account_id, "mock-fast", &off)
        .await
        .unwrap();
    stays_refused(&w, model, RESEARCHER).await;
}

#[tokio::test]
async fn an_unrated_model_without_needed_image_support_stays_refused() {
    let w = world().await;
    let mut model = mock_model(&w).await;
    model.model_id = "mock-fast".into();
    let blind = aai_gateway::ModelOverrides {
        capabilities: Some(aai_gateway::Capabilities {
            tools: aai_gateway::Support::Yes,
            vision: aai_gateway::Support::No,
            ..Default::default()
        }),
        ..Default::default()
    };
    w.core
        .gateway
        .set_model_overrides(model.account_id, "mock-fast", &blind)
        .await
        .unwrap();
    let mut spec = w.core.jobs.get(RESEARCHER).await.unwrap().spec;
    spec.title = "Photo researcher".into();
    spec.needs_vision = true;
    let job = w.core.jobs.create(&w.owner, spec).await.unwrap();
    stays_refused(&w, model, &job.id).await;
}

/// Everything the owner does goes through the hire dialog and the task page:
/// nothing is granted or recorded by hand here.
#[tokio::test]
async fn the_owners_go_ahead_lets_a_reverse_engineer_read_only_the_picked_files() {
    let w = world().await;
    let model = mock_model(&w).await;
    let job = aai_jobs::REVERSE_ENGINEER;
    let hire = ProfileHire {
        profile_id: job.into(),
        profile_version: w.core.jobs.get(job).await.unwrap().version,
        company_id: w.company,
        department_id: None,
        manager_id: None,
        name: Some("Rex".into()),
        model,
        stated_purpose: Some(aai_app::jobs::StatedPurpose {
            purpose: AnalysisPurpose::Interoperability,
            statement: "Read our own old save files".into(),
            rights_confirmed: true,
        }),
        accept_unrated: false,
        accept_warnings: false,
    };
    let HireOutcome::Hired { employee_id, .. } =
        w.core.job_hire_confirm(&w.owner, &hire).await.unwrap()
    else {
        panic!("expected a hire");
    };
    let mut new = NewTask::new(w.company, "Look at the save format");
    new.assignee = Some(employee_id);
    let task = w.core.owner_tasks().create_task(new).await.unwrap().id;

    let before = w.core.analysis_go_ahead(task).await.unwrap();
    assert!(before.needed && before.switches_on_tools);
    assert!(before.authorisation.is_none());

    // Two files with one name, from outside the company's folder.
    let outside = w.dir.path().join("pictures");
    std::fs::create_dir_all(outside.join("old")).unwrap();
    let picked = vec![outside.join("save.dat"), outside.join("old/save.dat")];
    std::fs::write(&picked[0], b"\x7fELF new").unwrap();
    std::fs::write(&picked[1], b"\x7fELF old").unwrap();
    let allow = async |actor: &Actor, picked: Vec<std::path::PathBuf>, confirmed: bool| {
        w.core
            .allow_analysis_files(
                actor,
                w.company,
                task,
                AnalysisPurpose::Interoperability,
                "Read our own old save files to import them",
                picked,
                confirmed,
            )
            .await
    };
    for nobody in [Actor::System, Actor::Employee(employee_id)] {
        assert!(allow(&nobody, picked.clone(), true).await.is_err());
    }
    assert!(allow(&w.owner, picked.clone(), false).await.is_err());
    assert!(allow(&w.owner, vec![], true).await.is_err());
    let still = w.core.analysis_go_ahead(task).await.unwrap();
    assert!(still.authorisation.is_none() && still.switches_on_tools);

    let auth = allow(&w.owner, picked.clone(), true).await.unwrap();
    assert_eq!(auth.files.len(), 2);
    let after = w.core.analysis_go_ahead(task).await.unwrap();
    assert!(!after.switches_on_tools);
    let notes = w.core.task_notes(&w.owner, task).await.unwrap();
    assert!(notes[0].note.body.contains(&auth.files[1]));

    // What a run of this employee may do now.
    let ws = w.core.workspaces_dir().join(w.company.to_string());
    let mut perms = PermissionSet::new();
    for tool in w.core.org.effective_tools(employee_id).await.unwrap() {
        perms.grant(&tool);
    }
    let mut ctx = ToolContext::new(RunId::new(), employee_id, Workspace::new(&ws).unwrap())
        .with_permissions(perms);
    ctx.company_id = Some(w.company);
    ctx.task_id = Some(task);
    let status = async |path: &str| {
        w.core
            .tools
            .invoke(&ctx, "re.identify", json!({ "path": path }))
            .await
            .status
    };
    std::fs::write(ws.join("other.dat"), b"\x7fELF other").unwrap();
    for file in &auth.files {
        assert_eq!(status(file).await, ToolStatus::Success, "{file}");
    }
    assert_ne!(status("other.dat").await, ToolStatus::Success);

    assert!(
        w.core
            .withdraw_analysis_files(&w.owner, w.company, task)
            .await
            .unwrap()
    );
    assert_ne!(status(&auth.files[0]).await, ToolStatus::Success);
    assert!(!ws.join(&auth.files[0]).exists());
    assert!(picked[0].exists(), "the original is never touched");

    // Deleting the company deletes copies too; what employees made stays.
    let again = allow(&w.owner, picked.clone(), true).await.unwrap();
    let preview = w.core.company_delete_preview(&w.owner, w.company).await;
    assert_eq!(preview.unwrap().contents.analysis_copies, 2);
    assert!(again.files.iter().all(|f| ws.join(f).exists()));
    w.core
        .company_delete(&w.owner, w.company, "Acme")
        .await
        .unwrap();
    assert!(again.files.iter().all(|f| !ws.join(f).exists()));
    assert!(ws.join("other.dat").exists());
    assert!(picked.iter().all(|p| p.exists()));
}
