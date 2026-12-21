//! Scenario 3: the emergency stop during a run. Everything halts, and the stop
//! survives a restart on the same data directory until it is released.

use crate::support::*;
use aai_app::AppCore;
use aai_core::{EventKind, RefusalCode};
use aai_gateway::{MemorySecretStore, MockProvider, MockStep, SecretStore};
use aai_org::NewCompany;
use aai_runtime::AgentStatus;
use aai_storage::Db;
use aai_tasks::TaskStatus;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

/// Open the application over the database file in `data_dir`, as a fresh
/// process would. The credential store is shared, like the OS keyring.
async fn open(data_dir: &Path, secrets: Arc<dyn SecretStore>) -> AppCore {
    let db = Db::open(&data_dir.join("americanai.db")).await.unwrap();
    AppCore::assemble(db, secrets, data_dir.join("workspaces"))
        .await
        .unwrap()
}

#[tokio::test]
async fn the_emergency_stop_halts_a_run_and_survives_a_restart_until_released() {
    let dir = tempfile::tempdir().unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::default());
    let core = open(dir.path(), secrets.clone()).await;
    let (acc, _) = add_mock(&core, "Main", 1, &["m"]).await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = hire(&core, company, "Ada", &["fs.read", "fs.write"]).await;
    let task = ready_task(&core, company, "Write notes", ada, &[]).await;
    let workspace = dir.path().join("workspaces").join(company.to_string());
    let log = EventLog::start(&core.bus);

    // The stop is engaged while the model is answering its first request: the
    // request is cut off, so the answer never reaches the run.
    let scripted = MockProvider::new(&["m"]);
    scripted
        .push(call(
            "fs_write",
            json!({"path": "notes.md", "content": "x"}),
        ))
        .push(MockStep::Text("Done.".into()));
    let hook_core = core.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    core.gateway.install_provider(
        acc.id,
        Arc::new(Hooked {
            inner: scripted,
            calls: calls.clone(),
            on_call: Arc::new(move |n| {
                let core = hook_core.clone();
                Box::pin(async move {
                    if n == 0 {
                        core.set_emergency_stop(true).await.unwrap();
                    }
                })
            }),
        }),
    );
    core.start_task_work(task).await.unwrap();
    assert!(core.wait_for_idle(WAIT).await);

    // Everything halted: the tool call never ran, the run is paused.
    assert!(
        core.is_stopped(),
        "model calls: {}, runs: {:?}",
        calls.load(std::sync::atomic::Ordering::SeqCst),
        core.task_view(task)
            .await
            .unwrap()
            .runs
            .iter()
            .map(|r| (r.status, r.status_reason.clone()))
            .collect::<Vec<_>>()
    );
    let run = core.task_view(task).await.unwrap().runs.remove(0);
    assert_eq!(run.status, AgentStatus::Paused);
    assert_eq!(
        run.status_reason.as_deref(),
        Some("emergency stop is engaged")
    );
    assert!(
        !workspace.join("notes.md").exists(),
        "no tool ran after the stop"
    );
    assert_eq!(
        core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Waiting
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let refused = core.start_task_work(task).await.unwrap_err();
    assert!(
        refused.is_refused_for(RefusalCode::EmergencyStop),
        "{refused}"
    );
    let events = log.snapshot().await;
    assert!(events.iter().any(|e| e.kind == EventKind::EmergencyStop));

    // Restart on the same data directory: still stopped.
    drop(core);
    let restarted = open(dir.path(), secrets.clone()).await;
    assert!(restarted.is_stopped(), "the stop survives a restart");
    assert!(restarted.ensure_running().is_err());
    let account = restarted.gateway.accounts().await.unwrap().remove(0);
    let after = MockProvider::new(&["m"]);
    after
        .push(call(
            "fs_write",
            json!({"path": "notes.md", "content": "x"}),
        ))
        .push(MockStep::Text("Done.".into()));
    restarted
        .gateway
        .install_provider(account.id, Arc::new(after.clone()));
    let report = restarted.recover_interrupted_work().await.unwrap();
    assert!(
        report.interrupted.iter().all(|r| !r.resumed),
        "nothing resumes while stopped: {report:?}"
    );
    let refused = restarted.start_task_work(task).await.unwrap_err();
    assert!(
        refused.is_refused_for(RefusalCode::EmergencyStop),
        "{refused}"
    );
    let refused = restarted.resume_waiting().await.unwrap_err();
    assert!(
        refused.is_refused_for(RefusalCode::EmergencyStop),
        "{refused}"
    );
    assert!(restarted.wait_for_idle(WAIT).await);
    assert!(restarted.work_running().is_empty());
    assert!(
        after.requests().is_empty(),
        "no model was called while stopped"
    );
    assert!(!workspace.join("notes.md").exists());

    // A second restart, still stopped.
    let again = open(dir.path(), secrets.clone()).await;
    assert!(again.is_stopped());
    drop(again);

    // Released: the same run asks the model again, and its tool call runs.
    restarted.set_emergency_stop(false).await.unwrap();
    assert!(!restarted.is_stopped());
    restarted.start_task_work(task).await.unwrap();
    assert!(restarted.wait_for_idle(WAIT).await);
    assert_eq!(
        restarted.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Completed
    );
    assert!(workspace.join("notes.md").exists());
    let view = restarted.task_view(task).await.unwrap();
    assert_eq!(
        view.runs.len(),
        1,
        "the paused run was continued, not replaced"
    );
    assert_eq!(view.runs[0].status, AgentStatus::Completed);

    // And the release is persisted too.
    let released = open(dir.path(), secrets).await;
    assert!(!released.is_stopped());
}
