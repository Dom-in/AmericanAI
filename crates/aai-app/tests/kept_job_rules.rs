//! Employees hired before the app kept their job's approval rule.
//!
//! `fixtures/hired_in_v012.json` holds the rows AmericanAI 0.1.2 wrote when
//! two people were hired in its own window: a DevOps Engineer and a Security
//! Auditor. Both jobs promise "Always ask".

use aai_app::AppCore;
use aai_comms::NotificationFilter;
use aai_core::ApprovalPolicy::{self, AllowWithinLimits, AlwaysAsk, AskForHighRisk};
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::{MemorySecretStore, SecretStore};
use aai_org::{EmployeePatch, NewCompany, NewEmployee, RoleKind};
use aai_storage::sqlx;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

const FIXTURE: &str = include_str!("fixtures/hired_in_v012.json");

struct Old {
    dir: tempfile::TempDir,
    secrets: Arc<MemorySecretStore>,
    company: CompanyId,
    devops: EmployeeId,
    auditor: EmployeeId,
}

async fn open(dir: &Path, secrets: &Arc<MemorySecretStore>) -> AppCore {
    let secrets: Arc<dyn SecretStore> = secrets.clone();
    AppCore::open_with_secrets(dir, secrets).await.unwrap()
}

async fn close(core: AppCore) {
    core.db.close().await;
    drop(core);
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap()
}

/// A data folder with what 0.1.2 left behind. `with_events` is whether its
/// record of the hires is there.
async fn left_by_v012(with_events: bool) -> Old {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), &secrets).await;
    let company = NewCompany::named("Druga firma");
    let company = core.org.create_company(company).await.unwrap().id;
    let old: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut ids = Vec::new();
    for e in old["employees"].as_array().unwrap() {
        sqlx::query(
            "INSERT INTO employees (id, company_id, name, title, role_kind, description, profile, \
             status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(text(e, "id"))
        .bind(company.to_string())
        .bind(text(e, "name"))
        .bind(text(e, "title"))
        .bind(text(e, "role_kind"))
        .bind(text(e, "description"))
        .bind(text(e, "profile"))
        .bind(text(e, "status"))
        .bind(text(e, "created_at"))
        .bind(text(e, "updated_at"))
        .execute(core.db.pool())
        .await
        .unwrap();
        ids.push(text(e, "id").parse::<EmployeeId>().unwrap());
    }
    for e in old["events"].as_array().unwrap() {
        if !with_events {
            break;
        }
        sqlx::query("INSERT INTO events (id, kind, at, summary, payload) VALUES (?, ?, ?, ?, ?)")
            .bind(text(e, "id"))
            .bind(text(e, "kind"))
            .bind(text(e, "at"))
            .bind(text(e, "summary"))
            .bind(text(e, "payload"))
            .execute(core.db.pool())
            .await
            .unwrap();
    }
    close(core).await;
    Old {
        dir,
        secrets,
        company,
        devops: ids[0],
        auditor: ids[1],
    }
}

async fn titles(core: &AppCore) -> Vec<String> {
    let filter = NotificationFilter::default();
    let list = core.notifications.list(&filter).await.unwrap();
    list.into_iter().map(|n| n.title).collect()
}

async fn owner(core: &AppCore) -> aai_security::Actor {
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

async fn rule(core: &AppCore, e: EmployeeId) -> ApprovalPolicy {
    core.org.approval_policy_of(e).await.unwrap()
}

#[tokio::test]
async fn the_first_start_after_the_update_gives_the_rule_back_and_says_so_once() {
    let old = left_by_v012(true).await;
    let core = open(old.dir.path(), &old.secrets).await;
    assert_eq!(rule(&core, old.devops).await, AlwaysAsk);
    assert_eq!(rule(&core, old.auditor).await, AlwaysAsk);
    let told = "Employees ask you first, as their job says";
    assert_eq!(titles(&core).await, [told]);

    // The owner leaves one of them to the company: that stands from now on.
    let actor = owner(&core).await;
    let patch = EmployeePatch {
        approval_policy: Some(AllowWithinLimits),
        ..Default::default()
    };
    core.admin_update_employee(&actor, old.devops, patch)
        .await
        .unwrap();
    close(core).await;
    let core = open(old.dir.path(), &old.secrets).await;
    assert_eq!(rule(&core, old.devops).await, AskForHighRisk);
    assert_eq!(rule(&core, old.auditor).await, AlwaysAsk);
    assert_eq!(titles(&core).await, [told], "told once");
}

#[tokio::test]
async fn without_the_record_the_note_on_the_models_or_the_instructions_name_the_job() {
    let old = left_by_v012(false).await;
    let core = open(old.dir.path(), &old.secrets).await;
    // Both still carry the instructions of their job.
    assert_eq!(rule(&core, old.devops).await, AlwaysAsk);
    assert_eq!(rule(&core, old.auditor).await, AlwaysAsk);

    // Their instructions were rewritten: the note is what is left.
    let mut e = NewEmployee::new(old.company, "Ada", "Ops", RoleKind::Specialist);
    e.description = "Keeps the servers up.".into();
    let ada = core.org.hire_employee(e).await.unwrap().id;
    core.keep_job_rules().await.unwrap();
    assert_eq!(
        rule(&core, ada).await,
        AskForHighRisk,
        "not hired from a job"
    );
    sqlx::query(
        "INSERT INTO staffing_chains (employee_id, version, chain, saved_by_user, \
         saved_by_session, note, saved_at) VALUES (?, 1, '{}', 'u', 's', \
         'hired as Release Manager, on a model that is not rated yet', '2026-12-20T10:00:00Z')",
    )
    .bind(ada.to_string())
    .execute(core.db.pool())
    .await
    .unwrap();
    core.keep_job_rules().await.unwrap();
    assert_eq!(rule(&core, ada).await, AlwaysAsk);
}

#[tokio::test]
async fn when_the_job_is_gone_they_ask_until_the_owner_decides_from_a_list() {
    let old = left_by_v012(true).await;
    let core = open(old.dir.path(), &old.secrets).await;
    let e = NewEmployee::new(old.company, "Ada", "Night Watch", RoleKind::Specialist);
    let ada = core.org.hire_employee(e).await.unwrap().id;
    let payload = serde_json::json!({
        "employee_id": ada,
        "recruitment": { "justification": "Hire from the job profile \"Night Watch\"." },
    });
    sqlx::query("INSERT INTO events (id, kind, at, summary, payload) VALUES ('01a299c5-0000-70f9-85dd-dbbe623b8f60', 'employee_hired', '2026-12-20T10:00:00Z', '', ?)")
        .bind(payload.to_string())
        .execute(core.db.pool())
        .await
        .unwrap();
    let kept = core.keep_job_rules().await.unwrap();
    assert_eq!(kept.job_gone, ["Ada"]);
    assert_eq!(rule(&core, ada).await, AlwaysAsk);
    let title = "Decide when these employees ask you";
    assert!(titles(&core).await.iter().any(|t| t == title));

    let actor = owner(&core).await;
    let list = core.job_rules_unclear(&actor).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].employee_id, list[0].job.as_str()),
        (ada, "Night Watch")
    );
    let patch = EmployeePatch {
        approval_policy: Some(AllowWithinLimits),
        ..Default::default()
    };
    core.admin_update_employee(&actor, ada, patch)
        .await
        .unwrap();
    assert!(core.job_rules_unclear(&actor).await.unwrap().is_empty());
    assert_eq!(rule(&core, ada).await, AskForHighRisk);
}
