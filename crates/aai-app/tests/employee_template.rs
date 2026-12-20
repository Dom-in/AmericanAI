//! "Export this employee as a template": what leaves, what never does, who
//! may do it, and that the result goes back in through the normal review.

use aai_app::AppCore;
use aai_app::jobs::template::EmployeeTemplatePreview;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_org::{NewCompany, NewEmployee, RoleKind, Skill};
use aai_security::{Actor, AuditQuery, SessionAuthority};
use aai_tasks::NewProject;

struct World {
    core: AppCore,
    _authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Olga Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let company = core
        .org
        .create_company(NewCompany::named("Bluebird Bakery Ltd"))
        .await
        .unwrap()
        .id;
    World {
        core,
        _authority: authority,
        owner,
        company,
        dir,
    }
}

const KEY: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

/// An employee whose job text is full of things that must not travel.
async fn leaky_employee(w: &World) -> EmployeeId {
    w.core
        .org
        .hire_employee(NewEmployee::new(
            w.company,
            "Tomasz Zieliński",
            "Baker",
            RoleKind::Specialist,
        ))
        .await
        .unwrap();
    w.core
        .owner_tasks()
        .create_project(NewProject::new(w.company, "Sourdough Relaunch"))
        .await
        .unwrap();
    let mut e = NewEmployee::new(
        w.company,
        "Wanda Kowalska",
        "Order Desk Lead",
        RoleKind::Specialist,
    );
    e.description = format!(
        "You are the company's Order Desk Lead. Takes orders for Bluebird Bakery.\n\n\
         Answer within one hour. Ask Tomasz about stock, or Olga Owner.\n\
         Log in with {KEY} at https://orders.bluebird.example/admin.\n\
         Price list: C:\\Users\\Olga Owner\\prices.xlsx. Mail orders@bluebird.example or call +48 601 234 567.\n\
         Sourdough Relaunch comes first.\n\n## Deliverable\nA confirmed order."
    );
    e.profile.responsibilities = vec!["Confirm every BLUEBIRD BAKERY order".into()];
    e.profile.skills = vec![Skill::new("Order handling", 4)];
    e.profile.tool_permissions = vec!["fs.read".into(), "web.search".into()];
    e.profile.model_policy.preferred_models = vec!["some-paid-model".into()];
    e.profile.model_policy.max_cost_per_task_usd = Some(12.5);
    w.core.org.hire_employee(e).await.unwrap().id
}

fn all_text(p: &EmployeeTemplatePreview) -> String {
    let mut s = format!("{} {} {} {:?}", p.title, p.summary, p.folder_name, p.notes);
    for f in &p.files {
        s.push_str(&f.path);
        s.push_str(&f.text);
    }
    s
}

#[tokio::test]
async fn secrets_and_company_data_stay_here() {
    let w = world().await;
    let id = leaky_employee(&w).await;
    let p = w
        .core
        .employee_template_preview(&w.owner, id)
        .await
        .unwrap();
    let text = all_text(&p).to_lowercase();
    for gone in [
        KEY,
        "ghp_",
        "bluebird",
        "wanda",
        "kowalska",
        "tomasz",
        "olga",
        "prices.xlsx",
        "orders@",
        "601 234",
        "sourdough",
        "some-paid-model",
        "12.5",
    ] {
        assert!(!text.contains(&gone.to_lowercase()), "{gone} is in {text}");
    }
    for id in [id.to_string(), w.company.to_string()] {
        assert!(!text.contains(&id), "{id}");
    }
    // The job itself is there.
    for kept in [
        "order desk lead",
        "answer within one hour",
        "a confirmed order.",
        "order handling",
        "fs.read",
    ] {
        assert!(text.contains(kept), "{kept} is missing from {text}");
    }
    let notes = p.notes.join("\n");
    for named in ["secret", "company name", "person's name", "project name"] {
        assert!(notes.contains(named), "{named}: {notes}");
    }
}

#[tokio::test]
async fn saving_writes_the_previewed_files_once_and_is_audited() {
    let w = world().await;
    let id = leaky_employee(&w).await;
    let p = w
        .core
        .employee_template_preview(&w.owner, id)
        .await
        .unwrap();
    let out = w.dir.path().join("out");
    std::fs::create_dir(&out).unwrap();

    let mut other = p.files.clone();
    other[1].text.push(' ');
    let err = w
        .core
        .employee_template_save(&w.owner, id, &out, &other)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Conflict(_)), "{err}");
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);

    let dir = w
        .core
        .employee_template_save(&w.owner, id, &out, &p.files)
        .await
        .unwrap();
    for f in &p.files {
        assert_eq!(std::fs::read_to_string(dir.join(&f.path)).unwrap(), f.text);
    }
    // Never over an existing folder.
    let again = w
        .core
        .employee_template_save(&w.owner, id, &out, &p.files)
        .await;
    assert!(matches!(again, Err(CoreError::Conflict(_))));
    let audited = w
        .core
        .security
        .audit()
        .query(&AuditQuery {
            action: Some("employee.template.export".into()),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    assert_eq!(audited.len(), 1);

    // It comes back in like any package: staged for review, then readable.
    let review = w
        .core
        .skill_stage(&w.owner, &dir.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(review.package.id, "template.order-desk-lead");
}

#[tokio::test]
async fn only_a_signed_in_owner_or_admin_exports() {
    let w = world().await;
    let id = leaky_employee(&w).await;
    for actor in [Actor::System, Actor::Employee(id)] {
        assert!(matches!(
            w.core.employee_template_preview(&actor, id).await,
            Err(CoreError::PermissionDenied(_))
        ));
        assert!(matches!(
            w.core
                .employee_template_save(&actor, id, w.dir.path(), &[])
                .await,
            Err(CoreError::PermissionDenied(_))
        ));
    }
}
