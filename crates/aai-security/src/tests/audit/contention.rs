//! Appends under write contention on a file database, and gap markers.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_appends_on_a_file_database_are_all_recorded() {
    let (_dir, db, svc) = file_env().await;
    let contention = spawn_contention(&db, 20);
    let appends: Vec<_> = (1..=50)
        .map(|i| {
            let audit = svc.audit().clone();
            tokio::spawn(async move { audit.record(entry(i)).await.map(|r| r.seq) })
        })
        .collect();
    let mut failures = Vec::new();
    for a in appends {
        if let Err(err) = a.await.unwrap() {
            failures.push(err.to_string());
        }
    }
    for c in contention {
        c.await.unwrap();
    }
    assert!(failures.is_empty(), "appends failed: {failures:?}");
    assert_eq!(svc.audit().len().await.unwrap(), 50);
    let report = svc.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");
    assert_eq!(report.entries_checked, 50);
    assert_eq!(report.anchor, AnchorStatus::Current);
    db.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn the_event_recorder_keeps_every_hire_under_contention() {
    let (_dir, db, svc) = file_env().await;
    let recorder = svc.spawn_event_recorder();
    let contention = spawn_contention(&db, 20);
    let bus = svc.inner.bus.clone();
    for i in 0..13 {
        bus.publish(Event::new(
            EventKind::EmployeeHired,
            format!("hired employee {i}"),
            json!({ "company_id": CompanyId::new(), "employee_id": EmployeeId::new() }),
        ));
        tokio::task::yield_now().await;
    }
    for c in contention {
        c.await.unwrap();
    }
    let mut waited = 0;
    while svc.audit().len().await.unwrap() < 13 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        waited += 1;
        assert!(
            waited < 1000,
            "the recorder lost hires: {} of 13",
            svc.audit().len().await.unwrap()
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    recorder.abort();
    assert_eq!(svc.audit().len().await.unwrap(), 13);
    assert!(svc.audit().verify_chain().await.unwrap().ok);
    db.close().await;
}

#[tokio::test]
async fn an_event_that_cannot_be_recorded_leaves_a_gap_marker() {
    let e = env().await;
    // Hires cannot be written (a non-busy failure, so no retry helps).
    sqlx::query(
        "CREATE TRIGGER refuse_hires BEFORE INSERT ON security_audit
         WHEN NEW.action = 'event.employee_hired'
         BEGIN SELECT RAISE(ABORT, 'disk says no'); END",
    )
    .execute(e.db.pool())
    .await
    .unwrap();
    let recorder = e.svc.spawn_event_recorder();
    e.bus.publish(Event::new(
        EventKind::EmployeeHired,
        "hired Ada",
        json!({ "employee_id": EmployeeId::new() }),
    ));
    let mut waited = 0;
    while e.svc.audit().len().await.unwrap() < 1 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        waited += 1;
        assert!(waited < 500, "no gap marker was written");
    }
    recorder.abort();
    let page = e.svc.audit().query(&AuditQuery::default()).await.unwrap();
    assert_eq!(page.entries.len(), 1);
    let marker = &page.entries[0];
    assert_eq!(marker.action, crate::audit::GAP_ACTION);
    assert_eq!(marker.outcome, AuditOutcome::Failed);
    assert_eq!(marker.details["lost"], 1);
    assert_eq!(
        marker.details["entries"][0]["action"],
        "event.employee_hired"
    );
    assert!(
        marker.details["entries"][0]["error"]
            .as_str()
            .unwrap()
            .contains("disk says no")
    );
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(report.ok, "the chain itself is intact");
    assert_eq!((report.recording_gaps, report.lost_entries), (1, 1));
    assert_eq!(e.svc.audit().unmarked_lost(), 0);
}

#[tokio::test]
async fn a_lost_entry_is_marked_ahead_of_the_next_append() {
    let e = env().await;
    let audit = e.svc.audit();
    audit.record(entry(1)).await.unwrap();
    audit.note_lost(&entry(2), &SecurityError::Internal("simulated".into()));
    audit.note_lost(&entry(3), &SecurityError::Internal("simulated".into()));
    let pending = audit.verify_chain().await.unwrap();
    assert_eq!((pending.recording_gaps, pending.lost_entries), (0, 2));
    let rec = audit.record(entry(4)).await.unwrap();
    assert_eq!(rec.seq, 3, "the marker went in first");
    let marker: (String, String) =
        sqlx::query_as("SELECT action, details FROM security_audit WHERE seq = 2")
            .fetch_one(e.db.pool())
            .await
            .unwrap();
    assert_eq!(marker.0, crate::audit::GAP_ACTION);
    assert!(marker.1.contains("\"lost\":2"));
    assert_eq!(audit.flush_lost().await.unwrap(), 0, "nothing left to mark");
    let report = audit.verify_chain().await.unwrap();
    assert!(report.ok);
    assert_eq!((report.recording_gaps, report.lost_entries), (1, 2));
    assert_eq!(report.anchor, AnchorStatus::Current);
}
