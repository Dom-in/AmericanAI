//! Scenario 2: a usage limit mid-run. The first account reports its quota is
//! exhausted after a tool call has finished; the run hands over to another
//! account and model, and the finished tool call is not repeated.

use crate::support::*;
use aai_core::EventKind;
use aai_gateway::{MockStep, ProviderError};
use aai_runtime::{AgentStatus, HandoverReason};
use aai_tasks::TaskStatus;
use serde_json::json;

#[tokio::test]
async fn a_quota_error_mid_run_hands_over_and_does_not_repeat_finished_tool_calls() {
    let w = world().await; // "Main" account, priority 1, model "m"
    let (_, backup) = add_mock(&w.core, "Backup", 2, &["m2"]).await;
    let log = EventLog::start(&w.core.bus);
    let ada = w.employee("Ada", &["fs.read", "fs.write"]).await;
    let task = w.task("Write the report", ada, &[]).await;

    w.mock
        .push(call(
            "fs_write",
            json!({"path": "report.md", "content": "first draft"}),
        ))
        .push(MockStep::Fail(ProviderError::QuotaExhausted(
            "monthly usage limit reached".into(),
        )));
    backup.push(MockStep::Text("Report finished.".into()));

    w.core.start_task_work(task).await.unwrap();
    w.idle().await;

    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert_eq!(
        w.mock.requests().len(),
        2,
        "a hard usage limit is not retried on the same account"
    );
    assert_eq!(backup.requests().len(), 1);

    // The handover report was saved, with the reason.
    let view = w.core.task_view(task).await.unwrap();
    assert_eq!(view.runs.len(), 1, "the same run continued");
    assert_eq!(view.runs[0].status, AgentStatus::Completed);
    let detail = w.core.run_detail(&w.owner, view.runs[0].id).await.unwrap();
    assert!(
        detail.handovers.iter().any(|h| matches!(
            &h.reason,
            HandoverReason::UsageLimit { detail } if detail.contains("monthly usage limit")
        )),
        "{:?}",
        detail.handovers
    );

    // The work continued on the other account and model, with the report.
    let to_backup = &backup.requests()[0];
    assert_eq!(to_backup.model, "m2");
    let sys = to_backup.system.clone().unwrap_or_default();
    assert!(sys.contains("Handover report"), "{sys}");
    assert_eq!(
        to_backup.messages,
        w.mock.requests()[1].messages,
        "the same conversation continues"
    );
    let events = log.snapshot().await;
    assert!(
        events.iter().any(|e| e.kind == EventKind::AgentHandover),
        "a handover was published"
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == EventKind::AgentModelSwitched),
        "a model switch was published"
    );

    // The finished tool call was not repeated: the new model saw its result,
    // and it ran exactly once.
    let results = tool_results(to_backup);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0].0, "c-fs_write");
    assert!(!results[0].2, "{results:?}");
    assert_eq!(
        tool_calls(to_backup)
            .iter()
            .filter(|(_, name)| name == "fs_write")
            .count(),
        1
    );
    let writes = view
        .tool_calls
        .iter()
        .filter(|a| a.tool == "fs.write")
        .count();
    assert_eq!(writes, 1, "fs.write ran once: {:?}", view.tool_calls);
    let executed = detail
        .executions
        .iter()
        .filter(|e| e.tool.contains("write"))
        .count();
    assert_eq!(executed, 1, "{:?}", detail.executions);
    assert_eq!(
        std::fs::read_to_string(w.workspace().join("report.md")).unwrap(),
        "first draft"
    );
}
