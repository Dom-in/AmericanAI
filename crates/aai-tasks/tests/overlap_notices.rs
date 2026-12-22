//! Overlap notices (FG-10, migration 0076): what the board shows about
//! overlapping work is kept across a restart, and the tasks held behind one
//! that ends are still named after it.

mod common;

use aai_core::id::{CompanyId, TaskId};
use aai_storage::Db;
use aai_tasks::overlap::{OverlapKind, OverlapNotice, OverlapNotices};
use chrono::{SubsecRound, Utc};
use common::Fx;

fn notice(company: CompanyId, task: TaskId, other: TaskId, kind: OverlapKind) -> OverlapNotice {
    OverlapNotice {
        company_id: company,
        task_id: task,
        other_task_id: other,
        other_title: "A".into(),
        kind,
        files: vec!["src/db.rs".into()],
        modules: vec!["src".into()],
        reason: format!("{kind} because of src/db.rs"),
        at: Utc::now().trunc_subsecs(6),
    }
}

#[tokio::test]
async fn notices_survive_a_restart_and_an_ended_task_still_names_its_waiters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.db");
    let fx = Fx::on_disk(&path).await;
    let (a, b, c) = (
        fx.task("A").await.id,
        fx.task("B").await.id,
        fx.task("C").await.id,
    );
    let notices = OverlapNotices::new(&fx.db);
    let held = notice(fx.company, b, a, OverlapKind::Held);
    notices
        .set_start(b, std::slice::from_ref(&held))
        .await
        .unwrap();
    notices
        .set_start(c, &[notice(fx.company, c, a, OverlapKind::Warned)])
        .await
        .unwrap();
    notices
        .add(&notice(fx.company, c, a, OverlapKind::WriteWarned))
        .await
        .unwrap();
    // Worked out from the leases when asked: never stored.
    notices
        .add(&notice(fx.company, a, c, OverlapKind::RunningTogether))
        .await
        .unwrap();
    let company = fx.company;
    fx.db.close().await;
    drop(fx);

    // A new process on the same file.
    let db = Db::open(&path).await.unwrap();
    let notices = OverlapNotices::new(&db);
    let stored = notices.for_company(company).await.unwrap();
    assert_eq!(stored.len(), 3, "{stored:?}");
    assert!(stored.contains(&held), "stored exactly: {stored:?}");
    assert!(
        !stored
            .iter()
            .any(|n| n.kind == OverlapKind::RunningTogether)
    );
    assert!(
        notices
            .for_company(CompanyId::new())
            .await
            .unwrap()
            .is_empty()
    );

    // A ends: B was held behind it and is named. B's wait is kept until B
    // starts, in case it cannot start now; the other notices about A go.
    assert_eq!(notices.ended(a).await.unwrap(), vec![b]);
    assert_eq!(
        notices.for_company(company).await.unwrap(),
        vec![held.clone()]
    );
    assert_eq!(notices.held().await.unwrap(), vec![held]);
    notices.set_start(b, &[]).await.unwrap();
    assert!(notices.for_company(company).await.unwrap().is_empty());
    assert!(notices.ended(a).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_new_start_replaces_start_notices_but_keeps_write_notices() {
    let fx = Fx::new().await;
    let (a, b, d) = (
        fx.task("A").await.id,
        fx.task("B").await.id,
        fx.task("D").await.id,
    );
    let notices = OverlapNotices::new(&fx.db);
    notices
        .set_start(b, &[notice(fx.company, b, a, OverlapKind::Held)])
        .await
        .unwrap();
    notices
        .add(&notice(fx.company, b, d, OverlapKind::WriteHeld))
        .await
        .unwrap();
    // The same kind about the same task replaces the older notice.
    let mut newer = notice(fx.company, b, d, OverlapKind::WriteHeld);
    newer.reason = "newer".into();
    notices.add(&newer).await.unwrap();

    // B starts again and now only warns about D.
    notices
        .set_start(b, &[notice(fx.company, b, d, OverlapKind::Warned)])
        .await
        .unwrap();
    let mut kinds: Vec<(TaskId, OverlapKind, String)> = notices
        .for_company(fx.company)
        .await
        .unwrap()
        .into_iter()
        .map(|n| (n.other_task_id, n.kind, n.reason))
        .collect();
    kinds.sort_by_key(|k| k.1);
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    assert_eq!((kinds[0].0, kinds[0].1), (d, OverlapKind::Warned));
    assert_eq!(
        (kinds[1].0, kinds[1].1, kinds[1].2.as_str()),
        (d, OverlapKind::WriteHeld, "newer")
    );
    // Nothing is held behind A any more.
    assert!(notices.ended(a).await.unwrap().is_empty());
}

#[tokio::test]
async fn deleting_a_task_removes_its_notices() {
    let fx = Fx::new().await;
    let (a, b) = (fx.task("A").await.id, fx.task("B").await.id);
    let notices = OverlapNotices::new(&fx.db);
    notices
        .set_start(b, &[notice(fx.company, b, a, OverlapKind::Held)])
        .await
        .unwrap();
    sqlx::query("DELETE FROM tasks WHERE id = ?")
        .bind(a.to_string())
        .execute(fx.db.pool())
        .await
        .unwrap();
    assert!(notices.for_company(fx.company).await.unwrap().is_empty());
}

/// A task ends while others write. Losing the answer ("database is locked",
/// code 517) would leave the tasks held behind it waiting for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ended_task_names_its_waiters_while_others_write() {
    let dir = tempfile::tempdir().unwrap();
    let fx = Fx::on_disk(&dir.path().join("app.db")).await;
    let b = fx.task("B").await.id;
    let c = fx.task("C").await.id;
    let notices = OverlapNotices::new(&fx.db);
    let (other, company) = (OverlapNotices::new(&fx.db), fx.company);
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = done.clone();
    let writer = tokio::spawn(async move {
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            other
                .add(&notice(company, c, b, OverlapKind::WriteWarned))
                .await
                .unwrap();
        }
    });
    let mut lost = Vec::new();
    for i in 0..60 {
        let a = fx.task(&format!("A{i}")).await.id;
        notices
            .set_start(b, &[notice(company, b, a, OverlapKind::Held)])
            .await
            .unwrap();
        match notices.ended(a).await {
            Ok(waiting) => assert_eq!(waiting, vec![b]),
            Err(e) => lost.push(e.to_string()),
        }
    }
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.await.unwrap();
    assert!(lost.is_empty(), "{} of 60 lost: {}", lost.len(), lost[0]);
}
