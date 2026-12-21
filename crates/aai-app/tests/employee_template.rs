//! "Export this employee as a template": what leaves, what never does, who
//! may do it, and that the result goes back in through the normal review.

use aai_app::AppCore;
use aai_app::jobs::template::EmployeeTemplatePreview;
use aai_bundle::{FoundPiece, Piece, PieceKind, Place};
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
         Stock is on orders.bluebird.pl/admin, crm.bluebird.local and 10.0.0.5.\n\
         Use D:\\Clients\\Contract Jan Nowicki 2026.docx. Tell Tomaszowi.\n\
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
    // Not `removed` and `kept`: they are shown to the owner and never saved.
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
        "crm.",
        "10.0.0.5",
        "nowicki",
        "2026.docx",
        "orders@",
        "601 234",
        "sourdough",
        "some-paid-model",
        "12.5",
    ] {
        assert!(
            !text.replace("tomaszowi", "").contains(&gone.to_lowercase()),
            "{gone} is in {text}"
        );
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
    // The owner sees each removed piece as it was written, but never the key.
    let removed = |kind: PieceKind, text: &str| {
        assert!(
            p.removed.contains(&FoundPiece {
                place: Place::Instructions,
                piece: Piece {
                    kind,
                    text: text.into()
                },
            }),
            "{text}: {:?}",
            p.removed
        );
    };
    removed(PieceKind::Secret, "");
    removed(PieceKind::Company, "Bluebird Bakery");
    removed(PieceKind::Person, "Tomasz");
    removed(PieceKind::Project, "Sourdough Relaunch");
    removed(PieceKind::Address, "orders.bluebird.pl/admin");
    removed(PieceKind::Address, "crm.bluebird.local");
    removed(PieceKind::Address, "10.0.0.5");
    removed(
        PieceKind::Path,
        "D:\\Clients\\Contract Jan Nowicki 2026.docx",
    );
    assert!(!format!("{p:?}").contains("ghp_"));
    // Another form of a known name stays, and is pointed out.
    assert_eq!(p.kept.len(), 1, "{:?}", p.kept);
    assert_eq!(p.kept[0].piece.text, "Tomaszowi");
    assert_eq!(p.kept[0].piece.kind, PieceKind::Person);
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
    // The audit trail says what kind of thing was removed, not what it was.
    let entry = format!("{:?}", audited[0]).to_lowercase();
    assert!(entry.contains("instructions: address"), "{entry}");
    for private in [
        "bluebird",
        "tomasz",
        "10.0.0.5",
        "nowicki",
        "order desk lead",
        "order-desk-lead",
    ] {
        assert!(!entry.contains(private), "{private}: {entry}");
    }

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

/// The manifest of the template made from an employee with this job text.
async fn manifest_of(w: &World, title: &str, description: String) -> (Option<String>, String) {
    let mut e = NewEmployee::new(w.company, "Iga Lis", title, RoleKind::Specialist);
    e.description = description;
    let id = w.core.org.hire_employee(e).await.unwrap().id;
    let p = w
        .core
        .employee_template_preview(&w.owner, id)
        .await
        .unwrap();
    (p.license, p.files[0].text.clone())
}

#[tokio::test]
async fn our_own_job_texts_keep_their_licence() {
    let w = world().await;
    let spec = aai_jobs::builtin_profile("builtin:release_manager")
        .unwrap()
        .spec;
    let own = "license = \"AGPL-3.0-only\"";
    let (license, text) =
        manifest_of(&w, &spec.title, aai_jobs::employee_instructions(&spec)).await;
    assert_eq!(license.as_deref(), Some("AGPL-3.0-only"));
    assert!(text.contains(own), "{text}");
    assert!(text.contains("Keep that license"), "{text}");
    // Edited: the rest is still our text.
    let edited = format!("Be kind.\n{}\nNever rush.", spec.instructions);
    let (_, text) = manifest_of(&w, "Shipper", edited).await;
    assert!(text.contains(own), "{text}");
    // Your own words are yours to license.
    let (license, text) = manifest_of(&w, "Baker", "Bake bread every morning.".into()).await;
    assert_eq!(license, None);
    assert!(text.contains("license = \"Not stated\""), "{text}");
}

/// A title can hold a piece that was only pointed out, not removed. The audit
/// trail keeps kinds and places, never the title or a folder made from it.
#[tokio::test]
async fn the_audit_trail_never_holds_the_title() {
    let w = world().await;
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
    let mut e = NewEmployee::new(
        w.company,
        "Wanda Kowalska",
        "Desk Lead for Tomaszowi",
        RoleKind::Specialist,
    );
    e.description = "Answer within one hour.".into();
    let id = w.core.org.hire_employee(e).await.unwrap().id;
    let p = w
        .core
        .employee_template_preview(&w.owner, id)
        .await
        .unwrap();
    assert!(p.title.contains("Tomaszowi"), "{}", p.title);
    assert!(
        p.kept.iter().any(|k| k.piece.text == "Tomaszowi"),
        "{:?}",
        p.kept
    );
    let out = w.dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    w.core
        .employee_template_save(&w.owner, id, &out, &p.files)
        .await
        .unwrap();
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
    let entry = format!("{:?}", audited[0]).to_lowercase();
    assert!(entry.contains("title: person"), "{entry}");
    assert!(!entry.contains("tomasz"), "{entry}");
}

/// An employee imported without saying where they came from may hold
/// someone else's text. The refusal says so in plain words, not with the
/// internal mark.
#[tokio::test]
async fn an_employee_of_unknown_origin_is_refused_in_plain_words() {
    let w = world().await;
    let id = leaky_employee(&w).await;
    aai_jobs::HiringOptions::new(&w.core.db)
        .record_unknown_source(id)
        .await
        .unwrap();
    let err = w
        .core
        .employee_template_preview(&w.owner, id)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("imported without saying"), "{err}");
    assert!(!err.contains(aai_jobs::UNKNOWN_PACKAGE), "{err}");
}
