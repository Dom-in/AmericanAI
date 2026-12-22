//! When an employee's agent app reports that its usage limit is reached, the
//! task waits for the reset, or a backup the owner chose carries it on in the
//! same folder until then. Never another account of the same vendor. From a
//! fresh profile, with the fake Claude Code (a file `limit` next to it makes it
//! report its limit) and the fake model provider.

mod repository_world;

use aai_app::ext_agents::{
    AtLimit, Backup, BackupCost, HandoverView, LimitPlan, LimitPlanView, ObservedUsage, Unusable,
};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_extagent::UsageWindow;
use aai_gateway::MockStep;
use aai_security::AuditQuery;
use aai_tasks::TaskStatus;
use chrono::{DateTime, Duration, Utc};
use repository_world::{World, call, spec, world};
use serde_json::json;
use std::path::PathBuf;

/// The fake Claude Code reports its limit, until `at`.
fn limited_until(w: &World, at: DateTime<Utc>) {
    std::fs::write(w.dir.path().join("limit"), at.to_rfc3339()).unwrap();
}

fn not_limited(w: &World) {
    std::fs::remove_file(w.dir.path().join("limit")).unwrap();
}

/// What an agent app last reported, as if it had said so in a run.
async fn reported(w: &World, agent: &str, resets_at: DateTime<Utc>) {
    let seen = ObservedUsage {
        observed_at: Utc::now(),
        windows: vec![UsageWindow {
            window: "five_hour".into(),
            used_percent: None,
            resets_at: Some(resets_at),
            limited: true,
        }],
    };
    w.core
        .db
        .settings()
        .set(&format!("ext_agent.usage.{agent}"), &seen)
        .await
        .unwrap();
}

async fn plan(
    w: &World,
    who: EmployeeId,
    at_limit: AtLimit,
    backups: Vec<Backup>,
) -> Result<LimitPlanView, CoreError> {
    w.core
        .ext_agent_set_limit_plan(&w.owner, who, LimitPlan { at_limit, backups })
        .await
}

fn app(id: &str) -> Backup {
    Backup::App { agent: id.into() }
}

async fn model(w: &World) -> Backup {
    let account = w.core.gateway.accounts().await.unwrap()[0].id;
    Backup::Model {
        account_id: account,
        model_id: "m".into(),
    }
}

async fn handover(w: &World, task: TaskId) -> Option<HandoverView> {
    w.core
        .task_work_place(&w.owner, task)
        .await
        .unwrap()
        .handover
}

async fn folder(w: &World, task: TaskId) -> PathBuf {
    w.core.task_folder(&w.owner, task).await.unwrap()
}

/// Another vendor's app, which asks nobody and writes `hello.txt`.
async fn other_app(w: &World) {
    w.core.ext_agent_save(&w.owner, spec()).await.unwrap();
}

/// Ada's Claude Code begins the task and stops at its limit; the task waits.
async fn stopped_at_the_limit(w: &World) -> (CompanyId, EmployeeId, TaskId) {
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    limited_until(w, Utc::now() + Duration::hours(2));
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);
    (acme, ada, task)
}

async fn handover_audits(w: &World, task: TaskId) -> usize {
    let q = AuditQuery {
        action: Some("task.update".into()),
        task_id: Some(task),
        ..Default::default()
    };
    let found = w.core.security.audit().query(&q).await.unwrap().entries;
    found
        .iter()
        .filter(|e| e.details.get("limit_handover").is_some())
        .count()
}

#[tokio::test]
async fn by_default_the_task_waits_for_the_reset() {
    let Some(w) = world().await else { return };
    other_app(&w).await;
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    let view = w.core.ext_agent_limit_plan(&w.owner, ada).await.unwrap();
    assert_eq!(view.at_limit, AtLimit::Wait);
    assert_eq!(view.agent.as_deref(), Some("claude-code"));
    assert!(view.may_change);
    assert!(view.choices.iter().any(|c| c.backup == app("fake")));

    let here = folder(&w, task).await;
    assert!(here.join("started.txt").is_file());
    assert!(!here.join("hello.txt").exists(), "nobody else carried on");
    assert_eq!(handover(&w, task).await, None);
    assert_eq!(handover_audits(&w, task).await, 0);
}

#[tokio::test]
async fn another_vendors_app_carries_on_in_the_same_folder_and_hands_back_after_the_reset() {
    let Some(w) = world().await else { return };
    other_app(&w).await;
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let view = plan(&w, ada, AtLimit::HandOver, vec![app("fake")])
        .await
        .unwrap();
    assert_eq!(view.backups[0].cost, Some(BackupCost::OwnPlan));
    assert_eq!(view.backups[0].unusable, None);

    let reset = Utc::now() + Duration::hours(2);
    limited_until(&w, reset);
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    // Claude Code's first use, then the backup's own first use: the owner's.
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);
    let now = handover(&w, task).await.expect("a backup carries on");
    assert_eq!(now.from, "claude-code");
    assert_eq!(now.to, app("fake"));
    assert_eq!(now.to_name, "Fake agent");
    assert_eq!(now.cost, Some(BackupCost::OwnPlan));
    let until = now.until.expect("the vendor said when");
    assert!((until - reset).num_seconds().abs() <= 1, "{until} {reset}");
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);

    let here = folder(&w, task).await;
    assert!(here.join("started.txt").is_file(), "the work so far stays");
    let told = std::fs::read_to_string(here.join("hello.txt")).unwrap();
    assert!(told.contains("Greet the visitors"), "{told}");
    assert!(
        told.contains("the previous run by Claude Code stopped at its usage limit"),
        "{told}"
    );
    assert_eq!(handover_audits(&w, task).await, 1);

    // The reset passed: the task's page no longer says so, and the next
    // task is Claude Code's own again.
    reported(&w, "claude-code", Utc::now() - Duration::minutes(1)).await;
    not_limited(&w);
    assert_eq!(handover(&w, task).await, None);
    let next = w.task_named("Write the menu", acme, None, ada).await;
    assert_eq!(w.work(next).await, TaskStatus::Reviewing);
    let own = std::fs::read_to_string(folder(&w, next).await.join("hello.txt")).unwrap();
    assert!(own.contains("Write the menu"), "{own}");
    assert!(!own.contains("usage limit"), "{own}");
    assert_eq!(handover(&w, next).await, None);
    assert_eq!(handover_audits(&w, next).await, 0);
}

#[tokio::test]
async fn a_model_the_engine_runs_carries_on_and_its_changes_go_to_review() {
    let Some(w) = world().await else { return };
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    let here = folder(&w, task).await;
    let target = here.join("hello.txt").to_string_lossy().into_owned();
    w.mock
        .push(call(
            "fs_write",
            json!({ "path": target, "content": "written by the model" }),
        ))
        .push(MockStep::Text("Done: the greeting is written.".into()));
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    let own = runs.last().unwrap().state.needs.clone();
    let view = plan(&w, ada, AtLimit::HandOver, vec![model(&w).await])
        .await
        .unwrap();
    // The fake provider runs on this computer: no charge.
    assert_eq!(view.backups[0].cost, Some(BackupCost::Free));

    w.core.start_task_work(task).await.unwrap();
    assert_eq!(w.settled(task).await, TaskStatus::Reviewing);
    let written = std::fs::read_to_string(here.join("hello.txt")).unwrap();
    assert_eq!(written, "written by the model");
    assert!(here.join("started.txt").is_file());
    let now = handover(&w, task).await.expect("the model carries on");
    assert!(matches!(now.to, Backup::Model { .. }));
    // It was told why, as data, and where the files are.
    let asked = w.mock.requests();
    let text = serde_json::to_string(&asked[0].messages).unwrap();
    assert!(
        text.contains("stopped at its usage limit"),
        "{}",
        &text[..text.len().min(2000)]
    );
    let result = w.core.tasks.get_task(task).await.unwrap().result.unwrap();
    assert!(
        result.summary.contains("changed file(s)"),
        "{}",
        result.summary
    );
    // The employee's own model needs are back for the next run.
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    assert_eq!(runs.last().unwrap().state.needs, own);
}

#[tokio::test]
async fn another_account_of_the_same_vendor_is_never_a_backup() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let work = w
        .core
        .vendor_account_add(&w.owner, "claude-code", "Work")
        .await
        .unwrap();
    let id = work.agent_id.clone();
    for same in [app(&id), app("claude-code")] {
        let refused = plan(&w, ada, AtLimit::HandOver, vec![same]).await;
        assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    }
    let view = w.core.ext_agent_limit_plan(&w.owner, ada).await.unwrap();
    let offered = view.choices.iter().find(|c| c.backup == app(&id)).unwrap();
    assert_eq!(offered.unusable, Some(Unusable::SameVendor));

    // Written past the screen: still never used.
    let sneaked = LimitPlan {
        at_limit: AtLimit::HandOver,
        backups: vec![app(&id)],
    };
    w.core
        .db
        .settings()
        .set(&format!("ext_agent.at_limit.{ada}"), &sneaked)
        .await
        .unwrap();
    w.core.ext_agent_set_enabled(&w.owner, &id, true).await.ok();
    limited_until(&w, Utc::now() + Duration::hours(2));
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);
    assert_eq!(handover(&w, task).await, None);
    assert!(!folder(&w, task).await.join("hello.txt").exists());
    assert!(w.core.ext_agent_approvals().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_backup_at_its_own_limit_is_skipped() {
    let Some(w) = world().await else { return };
    other_app(&w).await;
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    reported(&w, "fake", Utc::now() + Duration::hours(1)).await;
    let here = folder(&w, task).await;
    let target = here.join("hello.txt").to_string_lossy().into_owned();
    w.mock
        .push(call(
            "fs_write",
            json!({ "path": target, "content": "by the model" }),
        ))
        .push(MockStep::Text("Done.".into()));
    let view = plan(
        &w,
        ada,
        AtLimit::HandOver,
        vec![app("fake"), model(&w).await],
    )
    .await
    .unwrap();
    assert_eq!(view.backups[0].unusable, Some(Unusable::AtLimit));
    assert!(view.backups[0].resets_at.is_some());

    w.core.start_task_work(task).await.unwrap();
    assert_eq!(w.settled(task).await, TaskStatus::Reviewing);
    assert_eq!(
        std::fs::read_to_string(here.join("hello.txt")).unwrap(),
        "by the model"
    );
    assert!(matches!(
        handover(&w, task).await.unwrap().to,
        Backup::Model { .. }
    ));
}

#[tokio::test]
async fn a_backup_that_reaches_its_own_limit_while_working_hands_on_to_the_next() {
    let Some(w) = world().await else { return };
    // Reports a limit (with a reset already past) as soon as it starts.
    let mut tired = spec();
    tired.id = "tired".into();
    tired.display_name = "Tired agent".into();
    tired.args = vec!["limit".into(), "{prompt_file}".into()];
    w.core.ext_agent_save(&w.owner, tired).await.unwrap();
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    let here = folder(&w, task).await;
    let target = here.join("hello.txt").to_string_lossy().into_owned();
    w.mock
        .push(call(
            "fs_write",
            json!({ "path": target, "content": "by the model" }),
        ))
        .push(MockStep::Text("Done.".into()));
    plan(
        &w,
        ada,
        AtLimit::HandOver,
        vec![app("tired"), model(&w).await],
    )
    .await
    .unwrap();
    w.core.start_task_work(task).await.unwrap();
    // The tired agent's first use is the owner's to allow.
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    assert_eq!(
        std::fs::read_to_string(here.join("hello.txt")).unwrap(),
        "by the model"
    );
    assert_eq!(handover_audits(&w, task).await, 2, "tired, then the model");
}

#[tokio::test]
async fn the_emergency_stop_hands_nothing_over() {
    let Some(w) = world().await else { return };
    other_app(&w).await;
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    plan(&w, ada, AtLimit::HandOver, vec![app("fake")])
        .await
        .unwrap();
    assert!(w.core.engage_emergency_stop().await.saved);
    let _ = w.core.start_task_work(task).await;
    assert_ne!(w.settled(task).await, TaskStatus::Reviewing);
    assert_eq!(handover(&w, task).await, None);
    assert!(!folder(&w, task).await.join("hello.txt").exists());

    // Released, the backup carries on as chosen.
    w.core.release_emergency_stop().await.unwrap();
    w.core.start_task_work(task).await.unwrap();
    w.settled(task).await;
    assert!(handover(&w, task).await.is_some());
}

#[tokio::test]
async fn only_the_owner_chooses_backups() {
    let Some(w) = world().await else { return };
    other_app(&w).await;
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    for nobody in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(ada),
    ] {
        let refused = w
            .core
            .ext_agent_set_limit_plan(&nobody, ada, LimitPlan::default())
            .await;
        assert!(
            matches!(refused, Err(CoreError::PermissionDenied(_))),
            "{refused:?}"
        );
    }
    // Someone without an agent app has nothing to set.
    let bob = w.hire(acme, "Bob", &[]).await;
    let none = plan(&w, bob, AtLimit::HandOver, vec![app("fake")]).await;
    assert!(matches!(none, Err(CoreError::Invalid(_))), "{none:?}");
}
