//! Scenario 4: a non-human actor trying to decide on a held action is refused,
//! and each refusal is in the audit trail.

use crate::support::*;
use aai_core::CoreError;
use aai_gateway::MockStep;
use aai_security::{ActorKind, AuditOutcome, AuditQuery};
use aai_tasks::TaskStatus;
use aai_tools::ApprovalStatus;
use serde_json::json;

#[tokio::test]
async fn a_non_human_cannot_approve_and_the_refusal_is_audited() {
    let w = world().await;
    let ada = w.employee("Ada", &["fs.read", "fs.write"]).await;
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("old.txt"), "stale").unwrap();
    w.mock
        .push(call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Finished.".into()));
    let task = w.task("Remove the stale file", ada, &[]).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;

    let pending = w.core.approvals_pending(None).await.unwrap();
    assert_eq!(pending.len(), 1);
    let id = pending[0].request.id;
    let before = w
        .core
        .security
        .audit()
        .query(&AuditQuery {
            action: Some("approval.".into()),
            outcome: Some(AuditOutcome::Denied),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries
        .len();

    let other = w.employee("Grace", &[]).await;
    let refused_actors = [
        aai_security::Actor::Employee(ada),
        aai_security::Actor::Employee(other),
        aai_security::Actor::System,
    ];
    for actor in &refused_actors {
        let r = w
            .core
            .approve_tool_call(actor, id, Some("approving it myself".into()))
            .await;
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    }
    w.idle().await;

    // Nothing changed.
    let still = w.core.approvals_pending(None).await.unwrap();
    assert_eq!(still.len(), 1);
    assert_eq!(still[0].request.status, ApprovalStatus::Pending);
    assert_eq!(still[0].request.decided_by, None);
    assert!(w.workspace().join("old.txt").exists());
    assert_eq!(w.status(task).await, TaskStatus::Waiting);

    // Each refusal is on record, attributed to who tried, and the trail verifies.
    let denied = w
        .core
        .security
        .audit()
        .query(&AuditQuery {
            action: Some("approval.".into()),
            outcome: Some(AuditOutcome::Denied),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    assert_eq!(denied.len() - before, refused_actors.len(), "{denied:?}");
    assert!(
        denied.iter().all(|e| e.actor.kind() != ActorKind::Human),
        "{denied:?}"
    );
    assert!(
        denied.iter().any(|e| e.actor.kind() == ActorKind::Employee
            && e.actor.id() == Some(ada.to_string().as_str())),
        "the requesting employee's own attempt is recorded: {denied:?}"
    );
    assert!(
        denied.iter().any(|e| e.actor.kind() == ActorKind::System),
        "{denied:?}"
    );
    let report = w.core.security.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");
}
