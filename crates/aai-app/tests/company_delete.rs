//! Deleting a company: what goes, what stays, who may, and what happens to
//! work that is running, to another company, and to an app stopped halfway.

mod chat_world;

use aai_app::AppCore;
use aai_app::company_delete::{CompanyDeletion, RunningKind};
use aai_app::extensions::apps::{AppScope, ConnectAppInput};
use aai_app::knowledge::{Audience, DocumentDraft, KnowledgeSave};
use aai_automation::{Step, Trigger, WebhookResult, WorkflowSpec};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, EventKind, RiskLevel};
use aai_gateway::{MemorySecretStore, SecretError, SecretStore};
use aai_mcp::{AccessScope, McpTransport, NewMcpServer};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, AuditQuery};
use aai_storage::sqlx::{self, Row};
use aai_tasks::NewTask;
use chat_world::{WAIT, World, world};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

async fn count(core: &AppCore, sql: &'static str, id: impl ToString) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id.to_string())
        .fetch_one(core.db.pool())
        .await
        .unwrap()
}

/// Every table and column that still holds one of `ids`, in whatever form.
async fn traces(core: &AppCore, ids: &[String]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for table in tables(core).await {
        for column in columns(core, &table).await {
            for id in ids {
                let sql = format!(
                    "SELECT COUNT(*) FROM \"{table}\" WHERE instr(CAST(\"{column}\" AS TEXT), ?) > 0"
                );
                let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                    .bind(id)
                    .fetch_one(core.db.pool())
                    .await
                    .unwrap();
                if n > 0 {
                    found.insert(table.clone());
                }
            }
        }
    }
    found
}

/// Plain tables; the full-text indexes follow theirs by trigger.
async fn tables(core: &AppCore) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND sql NOT LIKE '%VIRTUAL TABLE%'
           AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '%_fts%' ORDER BY name",
    )
    .fetch_all(core.db.pool())
    .await
    .unwrap()
}

async fn columns(core: &AppCore, table: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info(?)")
        .bind(table)
        .fetch_all(core.db.pool())
        .await
        .unwrap()
}

/// Another company with one of everything the first has.
async fn neighbour(w: &World) -> (CompanyId, EmployeeId) {
    let company = w
        .core
        .org
        .create_company(NewCompany::named("Neighbour"))
        .await
        .unwrap()
        .id;
    let bob = w
        .core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Bob",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    w.core
        .owner_tasks()
        .create_task(NewTask::new(company, "Bob's task"))
        .await
        .unwrap();
    (company, bob)
}

fn named(company: Option<CompanyId>, name: &str, trigger: Trigger, text: &str) -> WorkflowSpec {
    let mut spec = WorkflowSpec::new(
        name,
        trigger,
        vec![Step::action("n", "notify.owner", json!({ "title": text }))],
    );
    spec.company = company;
    spec
}

#[tokio::test]
async fn it_goes_with_everything_of_its_own_and_another_company_is_untouched() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.say(ada, "Hello").await;
    w.until(ada, |p| p.messages.len() >= 2).await;
    w.settle().await;
    let task = NewTask::new(w.company, "Tidy up");
    let task = w.core.owner_tasks().create_task(task).await.unwrap().id;
    w.core
        .team_chat_set_pinned(&w.owner, ada, true)
        .await
        .unwrap();
    for key in [
        format!("ext_agent.staffing.{ada}"),
        format!("planner.hold.{task}"),
    ] {
        w.core.db.settings().set(&key, &"x").await.unwrap();
    }
    let document = KnowledgeSave {
        replacing: None,
        draft: DocumentDraft {
            title: "Handbook".into(),
            body: "The secret word is zanzibar.".into(),
            file_name: None,
            audience: Audience::Company,
        },
    };
    w.core
        .knowledge_save(&w.owner, w.company, document)
        .await
        .unwrap();
    w.core.company_work_stop(&w.owner, w.company).await.unwrap();
    let (other, bob) = neighbour(&w).await;
    w.core
        .team_chat_post(&w.owner, bob, "Hello Bob")
        .await
        .unwrap();
    w.settle().await;
    let bobs = count(
        &w.core,
        "SELECT COUNT(*) FROM comms_messages WHERE instr(author, ?1) > 0 OR body = 'Hello Bob'",
        bob,
    )
    .await;

    let preview = w
        .core
        .company_delete_preview(&w.owner, w.company)
        .await
        .unwrap();
    assert_eq!(preview.name, "Studio");
    assert_eq!(preview.contents.employees, 1);
    assert_eq!(preview.contents.tasks, w.tasks().await.len() as i64);
    assert_eq!(preview.contents.chats, 1);
    assert_eq!(preview.contents.documents, 1);
    assert!(preview.recorded.requests >= 1, "{:?}", preview.recorded);
    assert!(preview.running.is_empty(), "{:?}", preview.running);

    // The name has to be typed; a wrong one deletes nothing.
    let wrong = w
        .core
        .company_delete(&w.owner, w.company, "Neighbour")
        .await;
    assert!(matches!(wrong, Err(CoreError::Invalid(_))), "{wrong:?}");
    let done = w
        .core
        .company_delete(&w.owner, w.company, " Studio ")
        .await
        .unwrap();
    assert_eq!(
        done,
        CompanyDeletion::Deleted {
            name: "Studio".into(),
            cleanup_pending: false
        }
    );

    // Only records of what happened still name it.
    let ids = [w.company.to_string(), ada.to_string(), task.to_string()];
    let left = traces(&w.core, &ids).await;
    let allowed: BTreeSet<String> = RECORDS.iter().map(|t| t.to_string()).collect();
    let unexpected: Vec<_> = left.difference(&allowed).collect();
    assert!(unexpected.is_empty(), "still named in {unexpected:?}");

    let indexed = "SELECT COUNT(*) FROM knowledge_fts WHERE knowledge_fts MATCH ?";
    assert_eq!(count(&w.core, indexed, "zanzibar").await, 0);

    // What it used is still recorded, under its name.
    let gone = w.core.deleted_companies(&w.owner).await.unwrap();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].name, "Studio");
    assert_eq!(gone[0].recorded, preview.recorded);
    assert_eq!(gone[0].employees[&ada.to_string()], "Ada");
    assert_eq!(
        count(
            &w.core,
            "SELECT COUNT(*) FROM model_usage WHERE employee_id = ?",
            ada
        )
        .await,
        preview.recorded.requests
    );
    let now = aai_core::now();
    let day = chrono::Duration::days(1);
    let range =
        aai_analytics::TimeRange::new(now - day, now + day, aai_analytics::UtcOffset::UTC).unwrap();
    let used = aai_analytics::AnalyticsService::new(w.core.db.clone())
        .usage_breakdown(
            &Default::default(),
            &range,
            aai_analytics::resources::usage::UsageGroup::Employee,
            aai_analytics::Page::first(50),
        )
        .await
        .unwrap();
    assert!(
        used.items
            .iter()
            .any(|r| r.label.as_deref() == Some("Ada (Studio)")),
        "{:?}",
        used.items
    );
    let page = w.core.activity(Default::default()).await.unwrap();
    assert_eq!(
        page.names.deleted_companies[&w.company.to_string()],
        "Studio"
    );
    assert_eq!(page.names.employees[&ada.to_string()].name, "Ada");
    assert!(
        page.events
            .iter()
            .any(|e| e.kind == EventKind::CompanyDeleted)
    );
    let trail = w
        .core
        .audit_page(
            &w.owner,
            &AuditQuery {
                action: Some("company.delete".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let entry = &trail.entries[0];
    assert_eq!(entry.details["name"], "Studio");
    assert_eq!(entry.details["contents"]["employees"], 1);

    // The neighbour has everything it had.
    let list = w.core.companies_for(&w.owner).await.unwrap();
    assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), [other]);
    let theirs = w
        .core
        .company_delete_preview(&w.owner, other)
        .await
        .unwrap();
    assert_eq!(
        (theirs.contents.employees, theirs.contents.chats),
        (1, 1),
        "{theirs:?}"
    );
    assert_eq!(
        count(
            &w.core,
            "SELECT COUNT(*) FROM comms_messages WHERE instr(author, ?1) > 0 OR body = 'Hello Bob'",
            bob
        )
        .await,
        bobs
    );
    // And the last company can go as well.
    w.core
        .company_delete(&w.owner, other, "Neighbour")
        .await
        .unwrap();
    assert!(w.core.companies_for(&w.owner).await.unwrap().is_empty());
    let briefing = w.core.briefing().await.unwrap();
    assert!(briefing.companies.is_empty());
    assert!(
        w.core
            .team_chat_list(&w.owner)
            .await
            .unwrap()
            .companies
            .is_empty()
    );
    let again = w.core.company_delete(&w.owner, other, "Neighbour").await;
    assert!(
        matches!(again, Err(CoreError::NotFound { .. })),
        "{again:?}"
    );
}

#[tokio::test]
async fn running_work_has_to_end_first_and_stop_ends_it() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let task = w.busy_task(ada).await;
    let blocked = w
        .core
        .company_delete(&w.owner, w.company, "Studio")
        .await
        .unwrap();
    let CompanyDeletion::StillRunning { running } = blocked else {
        panic!("{blocked:?}")
    };
    assert_eq!(running[0].kind, RunningKind::Task);
    assert_eq!(running[0].title, "Tidy the notes");
    assert!(w.core.org.get_company(w.company).await.is_ok());

    let left = w
        .core
        .company_delete_stop(&w.owner, w.company)
        .await
        .unwrap();
    // It is asked to stop, and counts as running until it has.
    if !left.is_empty() {
        assert_eq!(left[0].kind, RunningKind::Task);
    }
    w.open();
    assert!(w.core.wait_for_idle(WAIT).await);
    let done = w
        .core
        .company_delete(&w.owner, w.company, "Studio")
        .await
        .unwrap();
    assert!(matches!(done, CompanyDeletion::Deleted { .. }), "{done:?}");
    // Neither the task nor its person can be started or written to again.
    assert!(w.core.start_task_work(task).await.is_err());
    assert!(
        w.core
            .team_chat_post(&w.owner, ada, "Are you there?")
            .await
            .is_err()
    );
    w.settle().await;
    assert_eq!(
        count(
            &w.core,
            "SELECT COUNT(*) FROM agent_runs WHERE employee_id = ?",
            ada
        )
        .await,
        0
    );
}

/// What is running according to the database counts too (a repository action,
/// another device), and it is looked at inside the deleting transaction.
#[tokio::test]
async fn an_automation_step_under_way_blocks_the_deletion() {
    let w = world().await;
    let spec = named(Some(w.company), "Nightly", Trigger::Manual, "x");
    let wf = w.core.automation.create(spec).await.unwrap();
    let run = w
        .core
        .automation_run_now(&w.owner, wf.id)
        .await
        .unwrap()
        .run
        .unwrap();
    sqlx::query("UPDATE automation_runs SET status = 'running' WHERE id = ?")
        .bind(run.id.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let blocked = w
        .core
        .company_delete(&w.owner, w.company, "Studio")
        .await
        .unwrap();
    let CompanyDeletion::StillRunning { running } = blocked else {
        panic!("{blocked:?}")
    };
    assert_eq!(running[0].kind, RunningKind::Automation);
    assert_eq!(running[0].title, "Nightly");
}

#[tokio::test]
async fn its_automations_and_the_ones_that_name_it_never_fire_again() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let on_hire = Trigger::Event {
        kinds: vec![EventKind::SettingsChanged],
        topics: vec!["ping".into()],
        filter: Default::default(),
    };
    let hook = Trigger::Webhook {
        token: String::new(),
        secret_ref: None,
    };
    let engine = &w.core.automation;
    engine
        .create(named(Some(w.company), "Own event", on_hire.clone(), "own"))
        .await
        .unwrap();
    let hook = engine
        .create(named(Some(w.company), "Own hook", hook, "hook"))
        .await
        .unwrap();
    let Trigger::Webhook { token, .. } = &hook.spec.trigger else {
        panic!("{hook:?}")
    };
    let about = engine
        .create(named(
            None,
            "About Ada",
            on_hire.clone(),
            &format!("see {ada}"),
        ))
        .await
        .unwrap();
    let free = engine
        .create(named(None, "Of nobody", on_hire, "free"))
        .await
        .unwrap();

    let preview = w
        .core
        .company_delete_preview(&w.owner, w.company)
        .await
        .unwrap();
    assert_eq!(preview.contents.automations, 2);
    assert_eq!(preview.automations_switched_off, ["About Ada"]);
    w.core
        .company_delete(&w.owner, w.company, "Studio")
        .await
        .unwrap();

    assert!(!engine.get(about.id).await.unwrap().spec.enabled);
    assert!(engine.get(free.id).await.unwrap().spec.enabled);
    let answer = engine.handle_webhook(token, &[], b"{}").await.unwrap();
    assert!(
        !matches!(
            answer,
            WebhookResult::Accepted { .. } | WebhookResult::Skipped { .. }
        ),
        "{answer:?}"
    );
    let event = aai_core::Event::new(EventKind::SettingsChanged, "x", json!({}));
    engine.on_event(&event).await.unwrap();
    engine
        .tick(aai_core::now() + chrono::Duration::days(8))
        .await
        .unwrap();
    let runs: Vec<String> = sqlx::query_scalar("SELECT workflow_id FROM automation_runs")
        .fetch_all(w.core.db.pool())
        .await
        .unwrap();
    assert!(
        runs.iter().all(|r| *r == free.id.to_string()) && !runs.is_empty(),
        "{runs:?}"
    );
}

#[tokio::test]
async fn only_the_owner_at_the_desk_and_with_a_recent_passphrase() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    for actor in [Actor::System, Actor::Employee(ada)] {
        let refused = w.core.company_delete(&actor, w.company, "Studio").await;
        assert!(
            matches!(refused, Err(CoreError::PermissionDenied(_))),
            "{refused:?}"
        );
        assert!(
            w.core
                .company_delete_preview(&actor, w.company)
                .await
                .is_err()
        );
        assert!(w.core.company_delete_stop(&actor, w.company).await.is_err());
        assert!(w.core.deleted_companies(&actor).await.is_err());
    }
    assert!(aai_security::Action::CompanyDelete.always_requires_reauth());
    assert!(aai_security::Action::CompanyDelete.risk() >= RiskLevel::High);
    assert!(w.core.org.get_company(w.company).await.is_ok());
}

/// A credential store that can refuse to delete.
#[derive(Default)]
struct Stuck {
    inner: MemorySecretStore,
    stuck: AtomicBool,
}

impl SecretStore for Stuck {
    fn get(&self, name: &str) -> Result<Option<String>, SecretError> {
        self.inner.get(name)
    }
    fn set(&self, name: &str, secret: &str) -> Result<(), SecretError> {
        self.inner.set(name, secret)
    }
    fn delete(&self, name: &str) -> Result<(), SecretError> {
        if self.stuck.load(Ordering::SeqCst) {
            return Err(SecretError::Store("busy".into()));
        }
        self.inner.delete(name)
    }
}

async fn open(dir: &Path, secrets: &Arc<Stuck>) -> AppCore {
    let secrets: Arc<dyn SecretStore> = secrets.clone();
    AppCore::open_with_secrets(dir, secrets).await.unwrap()
}

async fn owner(core: &AppCore, first: bool) -> Actor {
    let authority = core.security.take_session_authority().unwrap();
    if first {
        authority.bootstrap_owner("Owner", None).await.unwrap();
    }
    authority.start_unlocked_session().await.unwrap().0.actor()
}

/// A company made and staffed the way the window does it.
async fn studio(core: &AppCore, me: &Actor) -> (CompanyId, EmployeeId) {
    let company = core
        .admin_create_company(me, NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let hire = NewEmployee::new(company, "Ada", "Developer", RoleKind::Specialist);
    (
        company,
        core.admin_hire_employee(me, hire).await.unwrap().id,
    )
}

fn github(company_id: CompanyId) -> ConnectAppInput {
    ConnectAppInput {
        app_id: "github".into(),
        scope: AppScope::Company { company_id },
        git_account: None,
        values: BTreeMap::from([("token".to_string(), "not-a-real-token".to_string())]),
    }
}

#[tokio::test]
async fn its_own_credentials_go_shared_connections_stay_and_an_interrupted_cleanup_is_finished() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Stuck::default());
    let core = open(dir.path(), &secrets).await;
    let me = owner(&core, true).await;
    let (company, ada) = studio(&core, &me).await;
    let other = core
        .org
        .create_company(NewCompany::named("Neighbour"))
        .await
        .unwrap()
        .id;
    let app = core.app_connect(&me, github(company)).await.unwrap();
    let server = core.mcp.get_server(app.server_id).await.unwrap();
    let McpTransport::Http(http) = &server.transport else {
        panic!("GitHub is a remote server")
    };
    let aai_mcp::HttpAuth::Bearer { token } = &http.auth else {
        panic!("the token is a bearer reference")
    };
    let token = token.as_str().to_string();
    let mut both = AccessScope::company(company.to_string());
    both.companies.push(other.to_string());
    both.employees.push(ada.to_string());
    let shared = core
        .mcp
        .add_server(NewMcpServer {
            name: "Shared notes".into(),
            transport: server.transport.clone(),
            scope: both,
            trust: Default::default(),
            enabled: false,
            tool_defaults: Default::default(),
        })
        .await
        .unwrap()
        .id;
    let preview = core.company_delete_preview(&me, company).await.unwrap();
    assert_eq!(preview.connections_removed, ["GitHub"]);

    // The company goes; its credential cannot be removed at the moment.
    secrets.stuck.store(true, Ordering::SeqCst);
    let done = core.company_delete(&me, company, "Studio").await.unwrap();
    assert!(
        matches!(
            done,
            CompanyDeletion::Deleted {
                cleanup_pending: true,
                ..
            }
        ),
        "{done:?}"
    );
    assert!(secrets.get(&token).unwrap().is_some());
    core.db.close().await;
    drop(core);

    // The next start (housekeeping) finishes it.
    secrets.stuck.store(false, Ordering::SeqCst);
    let core = open(dir.path(), &secrets).await;
    let noted: String = sqlx::query_scalar("SELECT cleanup FROM deleted_companies WHERE id = ?")
        .bind(company.to_string())
        .fetch_one(core.db.pool())
        .await
        .unwrap();
    core.finish_company_deletions().await.unwrap();
    assert!(secrets.get(&token).unwrap().is_none());
    assert_eq!(
        count(
            &core,
            "SELECT COUNT(*) FROM deleted_companies WHERE id = ? AND cleanup IS NULL",
            company
        )
        .await,
        1
    );
    let servers = core.mcp.list_servers().await.unwrap();
    assert_eq!(servers.iter().map(|s| s.id).collect::<Vec<_>>(), [shared]);
    assert_eq!(servers[0].scope, AccessScope::company(other.to_string()));

    // Tried once more after the owner connected GitHub for the other
    // company: that connection is not the deleted company's.
    let me = owner(&core, false).await;
    let theirs = core.app_connect(&me, github(other)).await.unwrap();
    sqlx::query("UPDATE deleted_companies SET cleanup = ?")
        .bind(noted)
        .execute(core.db.pool())
        .await
        .unwrap();
    core.finish_company_deletions().await.unwrap();
    assert!(core.mcp.get_server(theirs.server_id).await.is_ok());

    // The same for a tool server that was given to another company.
    sqlx::query("UPDATE deleted_companies SET cleanup = ?")
        .bind(json!({ "apps": [], "servers": [shared], "secrets": [] }).to_string())
        .execute(core.db.pool())
        .await
        .unwrap();
    core.finish_company_deletions().await.unwrap();
    assert!(core.mcp.get_server(shared).await.is_ok());
    core.db.close().await;
}

#[tokio::test]
async fn stopped_in_the_middle_nothing_is_deleted_and_a_backup_brings_a_deleted_one_back() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Stuck::default());
    let core = open(dir.path(), &secrets).await;
    let me = owner(&core, true).await;
    let (company, ada) = studio(&core, &me).await;
    let backup = core.backup_create(&me, None).await.unwrap().path;

    // The last statement of the transaction fails: everything is back.
    sqlx::raw_sql(
        "CREATE TRIGGER t_stop AFTER DELETE ON companies BEGIN SELECT RAISE(ABORT, 'stopped'); END",
    )
    .execute(core.db.pool())
    .await
    .unwrap();
    assert!(core.company_delete(&me, company, "Studio").await.is_err());
    assert_eq!(core.org.get_employee(ada).await.unwrap().name, "Ada");
    assert!(core.deleted_companies(&me).await.unwrap().is_empty());
    sqlx::raw_sql("DROP TRIGGER t_stop")
        .execute(core.db.pool())
        .await
        .unwrap();

    core.company_delete(&me, company, "Studio").await.unwrap();
    assert!(core.companies_for(&me).await.unwrap().is_empty());
    let plan = core.restore_plan(&backup, None).await.unwrap();
    core.restore_stage(&me, &plan.confirmation_token, None, false)
        .await
        .unwrap();
    core.db.close().await;
    drop(core);

    let core = open(dir.path(), &secrets).await;
    let me = owner(&core, false).await;
    let list = core.companies_for(&me).await.unwrap();
    assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), [company]);
    assert_eq!(core.org.get_employee(ada).await.unwrap().name, "Ada");
    core.db.close().await;
}

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[tokio::test]
async fn a_working_copy_with_changes_is_named_and_stays_on_disk() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let repo = w.dir.path().join("owners-project");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    let manager = aai_git::WorktreeManager::new(
        w.core.db.pool().clone(),
        aai_git::GitCli::new(),
        w.core.workspaces_dir(),
    );
    let mut paths = Vec::new();
    for branch in ["agent/changed", "agent/clean"] {
        let made = manager
            .create(aai_git::worktree::NewWorktree {
                repo_root: repo.clone(),
                repository_id: None,
                base_ref: "main".into(),
                vars: aai_git::pr::TemplateVars {
                    employee_id: Some(ada),
                    ..Default::default()
                },
                branch: Some(branch.into()),
            })
            .await
            .unwrap();
        paths.push(made.path);
    }
    std::fs::write(paths[0].join("b.txt"), "not merged").unwrap();

    let preview = w
        .core
        .company_delete_preview(&w.owner, w.company)
        .await
        .unwrap();
    assert_eq!(preview.worktrees.len(), 1, "{:?}", preview.worktrees);
    assert_eq!(preview.worktrees[0].branch, "agent/changed");
    assert_eq!(preview.worktrees[0].changed_files, Some(1));
    w.core
        .company_delete(&w.owner, w.company, "Studio")
        .await
        .unwrap();
    assert!(paths[0].join("b.txt").exists() && paths[1].exists());
    assert!(repo.join("a.txt").exists());
}

/// Tables that keep naming a deleted company, or something in it, on
/// purpose: they record what happened, or belong to the owner.
const RECORDS: &[&str] = &[
    "deleted_companies",
    "deleted_company_refs",
    "events",
    "model_usage",
    "security_audit",
];

/// Tables whose rows stay but which this file's worlds do not fill.
const STAY: &[&str] = &[
    // The trail of what was done and what was asked for.
    "browser_audit",
    "mcp_calls",
    "model_call_effort",
    "tool_audit",
    // The history of the owner's repositories; goes with the repository.
    // `run_id` is a GitHub run in the first, a check run in the second.
    "ci_watch_flaky",
    "project_check_results",
    "repo_action_runs",
    "repo_sync_outcomes",
    // This device's work for another installation; `task_id` is that one's.
    "bridge_held_leases",
    // The owner's choice per repository; it falls back to "prepare only"
    // (open_prs.rs). The prepared pull requests, git_proposals, go.
    "git_finish_choices",
    // The trigger takes the company's people and projects off them.
    "git_repositories",
    "git_trace",
    "git_worktrees",
];

/// A table that names a company, an employee, a task or a project must go
/// with the company, be cleaned by a trigger, or be listed as staying.
#[tokio::test]
async fn every_table_is_accounted_for() {
    const NAMES: &[&str] = &[
        "company_id",
        "employee_id",
        "task_id",
        "project_id",
        "department_id",
        "scope_id",
        "run_id",
        "source_task_id",
        "source_employee_id",
    ];
    let w = world().await;
    let all = tables(&w.core).await;
    // What a trigger deletes, and what follows through ON DELETE CASCADE.
    let triggers: Vec<String> = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND sql LIKE '%DELETE ON %'",
    )
    .fetch_all(w.core.db.pool())
    .await
    .unwrap();
    let emptied: BTreeSet<&str> = triggers
        .iter()
        .flat_map(|t| {
            let w: Vec<&str> = t.split_whitespace().collect();
            w.windows(3)
                .filter(|p| p[0] == "DELETE" && p[1] == "FROM")
                .map(|p| p[2])
                .collect::<Vec<_>>()
        })
        .map(|t| t.trim_end_matches(';'))
        .collect();
    let mut goes: BTreeSet<String> = emptied.iter().map(|t| t.to_string()).collect();
    goes.insert("companies".to_string());
    loop {
        let before = goes.len();
        for table in &all {
            let parents = sqlx::query(
                "SELECT \"table\" AS parent FROM pragma_foreign_key_list(?) WHERE on_delete = 'CASCADE'",
            )
            .bind(table)
            .fetch_all(w.core.db.pool())
            .await
            .unwrap();
            if parents
                .iter()
                .any(|r| goes.contains(&r.get::<String, _>("parent")))
            {
                goes.insert(table.clone());
            }
        }
        if goes.len() == before {
            break;
        }
    }
    let mut missing = Vec::new();
    for table in &all {
        let named: Vec<String> = columns(&w.core, table)
            .await
            .into_iter()
            .filter(|c| NAMES.contains(&c.as_str()))
            .collect();
        let known = goes.contains(table)
            || RECORDS.contains(&table.as_str())
            || STAY.contains(&table.as_str());
        if !named.is_empty() && !known {
            missing.push(format!("{table} ({})", named.join(", ")));
        }
    }
    assert!(
        missing.is_empty(),
        "decide what deleting a company does to these (migration 0126 says how): {missing:#?}"
    );
}
