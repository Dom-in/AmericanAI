//! When an employee's agent app reports that its usage limit is reached, the
//! task waits for the reset, or a backup the owner chose carries it on in the
//! same folder until then. Never another account of the same vendor, nor two
//! apps of one company, nor an app whose company cannot be told. From a fresh
//! profile, with the fake Claude Code (a file `limit` next to it makes it
//! report its limit), the fake program copied as other companies' apps, and
//! the fake model provider.

mod repository_world;

use aai_app::ext_agents::{
    AtLimit, Backup, BackupCost, HandoverView, LimitPlan, LimitPlanView, ObservedUsage, Unusable,
};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_extagent::PromptDelivery;
use aai_extagent::UsageWindow;
use aai_gateway::MockStep;
use aai_runtime::StandIn;
use aai_security::AuditQuery;
use aai_tasks::TaskStatus;
use chrono::{DateTime, Duration, Utc};
use repository_world::{World, call, locked_world, program_as, spec, world};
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

/// Another company's app, which asks nobody and writes `hello.txt`: the fake
/// program as Antigravity's `agy` or Copilot's `copilot`, in a folder of its
/// own (a file `limit` there makes it report its limit). A file
/// `other_vendor` there tells the fake program to be that app.
async fn vendor_app(w: &World, id: &str, name: &str, program: &str) -> PathBuf {
    let dir = w.dir.path().join(id);
    let mut s = spec();
    s.id = id.into();
    s.display_name = name.into();
    s.executable = program_as(&dir, program).to_string_lossy().into_owned();
    std::fs::write(dir.join("other_vendor"), "").unwrap();
    s.args = match program {
        "agy" => vec!["-p".into(), "--output-format".into(), "stream-json".into()],
        _ => vec!["-s".into()],
    };
    s.prompt_delivery = PromptDelivery::Stdin;
    s.custom_cli_acknowledged = false;
    w.core.ext_agent_save(&w.owner, s).await.unwrap();
    dir
}

async fn other_app(w: &World) {
    vendor_app(w, "fake", "Fake agent", "agy").await;
}

/// A list written past the screen, as if by the owner or not.
async fn sneaked(w: &World, who: EmployeeId, backups: Vec<Backup>, by_owner: bool) {
    let mut saved = serde_json::to_value(LimitPlan {
        at_limit: AtLimit::HandOver,
        backups,
    })
    .unwrap();
    saved["by_owner"] = json!(by_owner);
    w.core
        .db
        .settings()
        .set(&format!("ext_agent.at_limit.{who}"), &saved)
        .await
        .unwrap();
}

/// An `fs_write` call with an id of its own: a repeated id would get the
/// first call's answer again.
fn call_numbered(i: usize, args: serde_json::Value) -> MockStep {
    let MockStep::Respond(mut r) = call("fs_write", args) else {
        unreachable!()
    };
    if let Some(aai_gateway::ContentPart::ToolCall { id, .. }) = r.message.content.first_mut() {
        *id = format!("c-fs_write-{i}");
    }
    MockStep::Respond(r)
}

fn refused_for(r: Result<LimitPlanView, CoreError>, code: &str) {
    match r {
        Err(CoreError::Invalid(m)) => assert!(m.ends_with(code), "{m}"),
        other => panic!("{other:?}"),
    }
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
    let tired = vendor_app(&w, "tired", "Tired agent", "copilot").await;
    let past = Utc::now() - Duration::hours(1);
    std::fs::write(tired.join("limit"), past.to_rfc3339()).unwrap();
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

#[tokio::test]
async fn two_apps_of_one_company_are_never_both_backups() {
    let Some(w) = world().await else { return };
    let one = vendor_app(&w, "agy-one", "Antigravity one", "agy").await;
    vendor_app(&w, "agy-two", "Antigravity two", "agy").await;
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let both = vec![app("agy-one"), app("agy-two")];
    refused_for(
        plan(&w, ada, AtLimit::HandOver, both.clone()).await,
        "two_of_one_vendor",
    );

    // Written past the screen: when the first reaches its limit in a
    // handover, the second of its company is not asked.
    sneaked(&w, ada, both, true).await;
    let view = w.core.ext_agent_limit_plan(&w.owner, ada).await.unwrap();
    assert_eq!(view.backups[1].unusable, Some(Unusable::TwoOfOneVendor));
    let later = Utc::now() + Duration::hours(1);
    std::fs::write(one.join("limit"), later.to_rfc3339()).unwrap();
    limited_until(&w, Utc::now() + Duration::hours(2));
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    // Claude Code's first use, then the first backup's.
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);
    assert!(
        w.core.ext_agent_approvals().await.unwrap().is_empty(),
        "the second app of the company is never asked for"
    );
    assert_eq!(handover_audits(&w, task).await, 1);
}

#[tokio::test]
async fn no_app_of_a_company_at_its_limit_carries_on() {
    let Some(w) = world().await else { return };
    vendor_app(&w, "agy-one", "Antigravity one", "agy").await;
    vendor_app(&w, "agy-two", "Antigravity two", "agy").await;
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    // One login of the company said it is at its limit in an earlier task.
    reported(&w, "agy-one", Utc::now() + Duration::hours(1)).await;
    let view = plan(&w, ada, AtLimit::HandOver, vec![app("agy-two")])
        .await
        .unwrap();
    assert_eq!(view.backups[0].unusable, Some(Unusable::AtLimit));
    assert!(view.backups[0].resets_at.is_some());

    w.core.start_task_work(task).await.unwrap();
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert!(w.core.ext_agent_approvals().await.unwrap().is_empty());
    assert_eq!(handover(&w, task).await, None);
}

#[tokio::test]
async fn an_app_on_the_owners_sign_in_is_the_owners_to_choose() {
    let Some(w) = locked_world().await else {
        return;
    };
    other_app(&w).await;
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let admin = w.admin().await;
    let refused = w
        .core
        .ext_agent_set_limit_plan(
            &admin,
            ada,
            LimitPlan {
                at_limit: AtLimit::HandOver,
                backups: vec![app("fake")],
            },
        )
        .await;
    assert!(
        matches!(refused, Err(CoreError::PermissionDenied(_))),
        "{refused:?}"
    );
    // A model on a key or on this computer is the admin's to choose.
    let view = w
        .core
        .ext_agent_set_limit_plan(
            &admin,
            ada,
            LimitPlan {
                at_limit: AtLimit::HandOver,
                backups: vec![model(&w).await],
            },
        )
        .await
        .unwrap();
    let offered = view.choices.iter().find(|c| c.backup == app("fake"));
    assert_eq!(offered.unwrap().unusable, Some(Unusable::OwnerOnly));

    // Written past the screen, not by the owner: never used.
    sneaked(&w, ada, vec![app("fake")], false).await;
    limited_until(&w, Utc::now() + Duration::hours(2));
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);
    assert!(w.core.ext_agent_approvals().await.unwrap().is_empty());
    assert_eq!(handover(&w, task).await, None);
}

#[tokio::test]
async fn an_app_whose_company_cannot_be_told_is_never_a_backup() {
    let Some(w) = world().await else { return };
    // Claude Code renamed, and Claude Code started through another program.
    let mut renamed = spec();
    renamed.id = "renamed".into();
    renamed.display_name = "Work agent".into();
    let exe = program_as(&w.dir.path().join("renamed"), "claude-work");
    renamed.executable = exe.to_string_lossy().into_owned();
    w.core.ext_agent_save(&w.owner, renamed).await.unwrap();
    let mut wrapped = spec();
    wrapped.id = "wrapped".into();
    wrapped.display_name = "Wrapped agent".into();
    wrapped.executable = "cmd".into();
    wrapped.args = vec!["/c".into(), "claude".into(), "-p".into()];
    wrapped.prompt_delivery = PromptDelivery::Stdin;
    w.core.ext_agent_save(&w.owner, wrapped).await.unwrap();
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    for id in ["renamed", "wrapped"] {
        refused_for(
            plan(&w, ada, AtLimit::HandOver, vec![app(id)]).await,
            "unknown_vendor",
        );
        let view = w.core.ext_agent_limit_plan(&w.owner, ada).await.unwrap();
        let offered = view.choices.iter().find(|c| c.backup == app(id)).unwrap();
        assert_eq!(offered.unusable, Some(Unusable::UnknownVendor), "{id}");
    }
}

#[tokio::test]
async fn a_model_carrying_on_works_only_in_the_tasks_folder() {
    let Some(w) = world().await else { return };
    let (acme, ada, task) = stopped_at_the_limit(&w).await;
    let here = folder(&w, task).await;
    // The company's own folder (its main checkout) and another task's.
    let company = w.core.workspaces_dir().join(acme.to_string());
    let other = here.parent().unwrap().join("another-task");
    std::fs::create_dir_all(&other).unwrap();
    let outside = [company.join("escaped.txt"), other.join("escaped.txt")];
    for (i, p) in outside.iter().enumerate() {
        w.mock.push(call_numbered(
            i,
            json!({ "path": p.to_string_lossy(), "content": "escaped" }),
        ));
    }
    let target = here.join("hello.txt").to_string_lossy().into_owned();
    w.mock
        .push(call(
            "fs_write",
            json!({ "path": target, "content": "by the model" }),
        ))
        .push(MockStep::Text("Done.".into()));
    plan(&w, ada, AtLimit::HandOver, vec![model(&w).await])
        .await
        .unwrap();
    w.core.start_task_work(task).await.unwrap();
    let status = w.settled(task).await;
    for p in &outside {
        assert!(!p.exists(), "{} was written", p.display());
    }
    assert_eq!(status, TaskStatus::Reviewing, "{}", w.reason(task).await);
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    let talk = w.core.engine.store().messages(runs[0].id).await.unwrap();
    let talk = serde_json::to_string(&talk).unwrap();
    assert_eq!(talk.matches("path_rejected").count(), 2, "{talk}");
    assert_eq!(
        std::fs::read_to_string(here.join("hello.txt")).unwrap(),
        "by the model"
    );
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    assert!(runs.iter().all(|r| r.state.stand_in.is_none()));
}

#[tokio::test]
async fn a_backup_models_turn_that_never_ended_is_put_right() {
    let Some(w) = world().await else { return };
    let (_, _, task) = stopped_at_the_limit(&w).await;
    let here = folder(&w, task).await;
    let store = w.core.engine.store();
    // As if the app closed while a model carried the task on.
    let mut run = store.list_for_task(task).await.unwrap().pop().unwrap();
    let own = run.state.needs.clone();
    run.state.stand_in = Some(StandIn {
        workspace: here,
        own_needs: own.clone(),
    });
    run.state.needs.policy = json!({ "only_listed": true });
    run.state.needs.tools = true;
    store.save(&mut run).await.unwrap();

    reported(&w, "claude-code", Utc::now() - Duration::minutes(1)).await;
    not_limited(&w);
    assert_eq!(w.work(task).await, TaskStatus::Reviewing);
    let run = store.get(run.id).await.unwrap();
    assert_eq!(run.state.needs, own);
    assert!(run.state.stand_in.is_none());
}

#[tokio::test]
async fn an_unreadable_handover_record_is_cleared_when_the_app_works_again() {
    let Some(w) = world().await else { return };
    let (_, _, task) = stopped_at_the_limit(&w).await;
    let key = format!("ext_agent.handover.{task}");
    let settings = w.core.db.settings();
    settings
        .set(&key, &json!({ "run": "not a run" }))
        .await
        .unwrap();
    reported(&w, "claude-code", Utc::now() - Duration::minutes(1)).await;
    not_limited(&w);
    assert_eq!(w.work(task).await, TaskStatus::Reviewing);
    let left: Option<serde_json::Value> = settings.get(&key).await.unwrap();
    assert!(left.as_ref().is_none_or(|v| v.is_null()), "{left:?}");
}

async fn ended_audits(w: &World, task: TaskId) -> usize {
    let q = AuditQuery {
        action: Some("task.update".into()),
        task_id: Some(task),
        ..Default::default()
    };
    let found = w.core.security.audit().query(&q).await.unwrap().entries;
    found
        .iter()
        .filter(|e| e.details.get("limit_handover_ended").is_some())
        .count()
}

#[tokio::test]
async fn a_backup_that_reaches_its_own_limit_is_no_longer_named_when_none_is_left() {
    let Some(w) = world().await else { return };
    // Reports a limit as soon as it starts.
    let tired = vendor_app(&w, "tired", "Tired agent", "copilot").await;
    let past = Utc::now() - Duration::hours(1);
    std::fs::write(tired.join("limit"), past.to_rfc3339()).unwrap();
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    plan(&w, ada, AtLimit::HandOver, vec![app("tired")])
        .await
        .unwrap();
    w.core.start_task_work(task).await.unwrap();
    // The tired agent's first use is the owner's to allow.
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Waiting);

    // Nobody works on it: the page does not say the tired agent carries on.
    assert_eq!(handover(&w, task).await, None);
    // Each handover and its end are in the record (the owner's answer may
    // start the work twice: each time the tired agent is asked again).
    let handed = handover_audits(&w, task).await;
    assert!(handed >= 1);
    assert_eq!(ended_audits(&w, task).await, handed);
    // The task waits, and says why.
    let runs = w.core.engine.store().list_for_task(task).await.unwrap();
    let reason = runs.last().unwrap().state.status_reason.clone();
    let reason = reason.unwrap_or_default();
    assert!(reason.contains("Tired agent does not carry on"), "{reason}");
    assert!(!folder(&w, task).await.join("hello.txt").exists());
}

#[tokio::test]
async fn the_next_backup_replaces_one_that_reached_its_own_limit() {
    let Some(w) = world().await else { return };
    let tired = vendor_app(&w, "tired", "Tired agent", "copilot").await;
    let past = Utc::now() - Duration::hours(1);
    std::fs::write(tired.join("limit"), past.to_rfc3339()).unwrap();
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
    assert_eq!(w.settled(task).await, TaskStatus::Waiting);
    assert_eq!(w.approve_launch(task).await, TaskStatus::Reviewing);
    assert!(matches!(
        handover(&w, task).await.unwrap().to,
        Backup::Model { .. }
    ));
    assert_eq!(handover_audits(&w, task).await, 2);
    assert_eq!(
        ended_audits(&w, task).await,
        1,
        "the tired agent's turn ended"
    );
}

#[tokio::test]
async fn a_run_held_by_a_backup_model_is_the_employees_own_again_off_the_agent_app() {
    let Some(w) = world().await else { return };
    let (_, ada, task) = stopped_at_the_limit(&w).await;
    let here = folder(&w, task).await;
    let store = w.core.engine.store();
    // As a backup model left it: pinned to one model, confined to the folder.
    let mut run = store.list_for_task(task).await.unwrap().pop().unwrap();
    let own = run.state.needs.clone();
    run.state.stand_in = Some(StandIn {
        workspace: here,
        own_needs: own.clone(),
    });
    run.state.needs.policy = json!({ "only_listed": true });
    run.state.needs.tools = true;
    store.save(&mut run).await.unwrap();

    // The owner moves Ada back onto RivoBot's own engine.
    w.core
        .ext_agent_set_staffing(&w.owner, ada, None)
        .await
        .unwrap();
    w.mock.push(MockStep::Text("Done.".into()));
    let _ = w.core.start_task_work(task).await;
    w.settled(task).await;
    let run = store.get(run.id).await.unwrap();
    assert!(run.state.stand_in.is_none());
    assert_eq!(run.state.needs, own);
}
