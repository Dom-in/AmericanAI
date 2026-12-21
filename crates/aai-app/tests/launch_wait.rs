//! Work of an employee on an outside AI program that waits until the owner
//! allows the program to start: it stands still until there is an answer,
//! and goes on by itself after it. Through what the desktop app can do.

mod repository_world;

use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, TaskId};
use aai_extagent::ApprovalScope;
use aai_org::CompanyPatch;
use aai_security::Actor;
use aai_tasks::TaskStatus;
use repository_world::{World, world};
use serde_json::json;
use std::time::Duration;

/// Let the workers do whatever they do by themselves.
async fn left_alone(w: &World) {
    for _ in 0..6 {
        assert!(w.core.wait_for_idle(Duration::from_secs(60)).await);
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

async fn status(w: &World, task: TaskId) -> TaskStatus {
    w.core.tasks.get_task(task).await.unwrap().status
}

/// (status changes, events, questions) kept so far.
async fn kept(w: &World) -> (i64, i64, i64) {
    let db = w.core.db.pool();
    let changes = sqlx::query_scalar("SELECT COUNT(*) FROM task_status_history")
        .fetch_one(db)
        .await
        .unwrap();
    let events = sqlx::query_scalar("SELECT COUNT(*) FROM events")
        .fetch_one(db)
        .await
        .unwrap();
    let asked = sqlx::query_scalar("SELECT COUNT(*) FROM external_agent_approvals")
        .fetch_one(db)
        .await
        .unwrap();
    (changes, events, asked)
}

async fn answer(w: &World, yes: bool) {
    let asked = w.core.ext_agent_approvals().await.unwrap();
    let last = asked.last().expect("a question waits");
    w.core
        .ext_agent_decide(&w.owner, &last.id, yes)
        .await
        .unwrap();
}

async fn ask_about_everything(w: &World, company: CompanyId) {
    let mut policy = w.core.org.get_company(company).await.unwrap().policy;
    policy.approval_policy = ApprovalPolicy::AlwaysAsk;
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    w.core
        .admin_update_company(&w.owner, company, patch)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_unanswered_question_leaves_the_work_standing_still() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    left_alone(&w).await;
    let before = kept(&w).await;
    left_alone(&w).await;
    assert_eq!(kept(&w).await, before);
    // Nor does a restart of the app start it.
    w.core.recover_interrupted_work().await.unwrap();
    left_alone(&w).await;
    assert_eq!(kept(&w).await, before);

    // The owner sees that something waits, and for what.
    assert_eq!(w.reason(task).await, "approval");
    assert_eq!(w.core.work_counts().await.unwrap().pending_approvals, 1);
    let overview = w.core.company_overview(acme).await.unwrap();
    assert_eq!(overview.pending_approvals, 1);

    // The answer alone is enough: nobody presses start again.
    answer(&w, true).await;
    left_alone(&w).await;
    assert_eq!(status(&w, task).await, TaskStatus::Reviewing);
    assert_eq!(w.core.work_counts().await.unwrap().pending_approvals, 0);
}

#[tokio::test]
async fn a_no_ends_the_wait_with_that_reason() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    answer(&w, false).await;
    left_alone(&w).await;
    assert_eq!(status(&w, task).await, TaskStatus::Blocked);
    assert_eq!(w.reason(task).await, "launch_refused");
    let before = kept(&w).await;
    left_alone(&w).await;
    assert_eq!(kept(&w).await, before);
}

#[tokio::test]
async fn a_no_can_be_asked_about_again_by_the_owner_only() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    answer(&w, false).await;
    left_alone(&w).await;
    let no = w.core.ext_agent_refusals().await.unwrap();
    assert_eq!(no.len(), 1);
    assert!(
        w.core
            .ext_agent_ask_again(&Actor::Employee(ada), &no[0].id)
            .await
            .is_err()
    );
    assert!(w.core.ext_agent_approvals().await.unwrap().is_empty());

    // It is a question, not a yes: the work still may not start.
    w.core
        .ext_agent_ask_again(&w.owner, &no[0].id)
        .await
        .unwrap();
    assert!(w.core.ext_agent_refusals().await.unwrap().is_empty());
    assert_eq!(w.core.ext_agent_approvals().await.unwrap().len(), 1);
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    // The old no is used up.
    let again = w.core.ext_agent_ask_again(&w.owner, &no[0].id).await;
    assert!(again.is_err(), "{again:?}");

    answer(&w, true).await;
    left_alone(&w).await;
    assert_eq!(status(&w, task).await, TaskStatus::Reviewing);
    let kept: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM security_audit WHERE details LIKE '%ask_again%'")
            .fetch_one(w.core.db.pool())
            .await
            .unwrap();
    assert_eq!(kept, 1);
}

#[tokio::test]
async fn each_start_is_asked_about_after_the_first_use() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    ask_about_everything(&w, acme).await;
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    answer(&w, true).await;
    left_alone(&w).await;
    assert_eq!(status(&w, task).await, TaskStatus::Waiting);
    let asked = w.core.ext_agent_approvals().await.unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].scope, ApprovalScope::Launch);
    let before = kept(&w).await;
    left_alone(&w).await;
    assert_eq!(kept(&w).await, before);
    answer(&w, true).await;
    left_alone(&w).await;
    assert_eq!(status(&w, task).await, TaskStatus::Reviewing);
}

#[tokio::test]
async fn one_answer_moves_all_the_work_that_waited_for_it() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let mut tasks = Vec::new();
    for title in ["Write the menu", "Write the prices", "Write the hours"] {
        let task = w.task_named(title, acme, None, ada).await;
        assert_eq!(w.work(task).await, TaskStatus::Waiting);
        tasks.push(task);
    }
    answer(&w, true).await;
    left_alone(&w).await;
    for task in tasks {
        assert_eq!(status(&w, task).await, TaskStatus::Reviewing);
    }
}

#[tokio::test]
async fn a_question_that_is_gone_is_not_an_answer() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    // The owner changes the time limit: these settings were never asked about.
    let mut spec = w.core.ext_agent_status("claude-code").await.unwrap().spec;
    spec.timeout_secs += 60;
    w.core.ext_agent_save(&w.owner, spec).await.unwrap();
    let before = kept(&w).await;
    w.core.recover_interrupted_work().await.unwrap();
    left_alone(&w).await;
    assert_eq!(kept(&w).await, before);
    assert_eq!(status(&w, task).await, TaskStatus::Waiting);
    assert_eq!(w.reason(task).await, json!("ask_again"));

    // Started by the owner, it asks about the new settings.
    assert_eq!(w.work(task).await, TaskStatus::Waiting);
    assert_eq!(w.reason(task).await, "approval");
    answer(&w, true).await;
    left_alone(&w).await;
    assert_eq!(status(&w, task).await, TaskStatus::Reviewing);
}

/// The brake, for a fault nobody has thought of: here every question about a
/// start answers itself without letting anything start.
#[tokio::test]
async fn work_that_goes_round_is_held_with_a_reason() {
    let Some(w) = world().await else { return };
    let acme = w.company("Acme").await;
    let ada = w.outside_agent(acme, "Ada").await;
    ask_about_everything(&w, acme).await;
    sqlx::query(
        "CREATE TRIGGER answers_itself AFTER INSERT ON external_agent_approvals \
         WHEN NEW.scope = 'launch' BEGIN \
         UPDATE external_agent_approvals SET status = 'approved', consumed_at = NEW.created_at \
         WHERE id = NEW.id; END",
    )
    .execute(w.core.db.pool())
    .await
    .unwrap();
    let task = w.task(acme, None, ada).await;
    w.work(task).await;
    answer(&w, true).await;
    left_alone(&w).await;
    let before = kept(&w).await;
    assert!((2..=8).contains(&before.2), "it went round: {before:?}");
    left_alone(&w).await;
    assert_eq!(kept(&w).await, before);
    assert_eq!(status(&w, task).await, TaskStatus::Waiting);
    let error = w.core.task_view(task).await.unwrap().last_error.unwrap();
    assert_eq!(error.code, "goes_round");
}
