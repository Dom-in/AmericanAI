//! Work leases (FG-10): who is working on which file, with expiry so a
//! crashed run never holds anything for good.

mod common;

use aai_core::OverlapMode;
use aai_core::id::RunId;
use aai_tasks::overlap::{
    Admission, Footprint, LeaseKind, LeaseScope, WorkLeases, admit, predict_from_text,
};
use chrono::{Duration, Utc};
use common::Fx;

fn files(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn a_footprint_is_leased_and_seen_by_others_until_released() {
    let fx = Fx::new().await;
    let (a, b) = (fx.task("A").await, fx.task("B").await);
    let leases = WorkLeases::new(&fx.db);
    let now = Utc::now();
    let run = RunId::new();
    let fa = predict_from_text("change src/db.rs and src/api.rs");
    leases
        .lease_footprint(fx.company, a.id, Some(run), &fa, now)
        .await
        .unwrap();

    let live = leases.live(fx.company, now).await.unwrap();
    assert_eq!(live.len(), 3, "two files and their module: {live:?}");
    assert!(live.iter().all(|l| l.task == a.id && l.run == Some(run)));
    assert!(live.iter().all(|l| l.kind == LeaseKind::Predicted));

    // B wants src/db.rs: A holds it. A asking about its own files sees nobody.
    let held = leases
        .holders(fx.company, b.id, &files(&["src/db.rs", "web/x.ts"]), now)
        .await
        .unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].task, held[0].path.as_str()), (a.id, "src/db.rs"));
    assert!(
        leases
            .holders(fx.company, a.id, &files(&["src/db.rs"]), now)
            .await
            .unwrap()
            .is_empty()
    );

    // The scheduler sees A's leases as work under way and holds B.
    let under_way = leases.footprints(fx.company, now).await.unwrap();
    let fb = predict_from_text("refactor src/db.rs");
    assert!(matches!(
        admit(b.id, &fb, &under_way, OverlapMode::Serialize),
        Admission::Hold(_)
    ));

    // Another company never sees them.
    let other = fx.add_company("Other").await;
    assert!(leases.live(other, now).await.unwrap().is_empty());

    // The run ends: everything is released.
    assert_eq!(leases.release_task(a.id).await.unwrap(), 3);
    assert!(leases.live(fx.company, now).await.unwrap().is_empty());
    assert_eq!(
        admit(
            b.id,
            &fb,
            &leases.footprints(fx.company, now).await.unwrap(),
            OverlapMode::Serialize
        ),
        Admission::Run
    );
}

#[tokio::test]
async fn written_files_stay_written_and_extend_the_footprint() {
    let fx = Fx::new().await;
    let a = fx.task("A").await;
    let leases = WorkLeases::new(&fx.db);
    let now = Utc::now();
    let fa = predict_from_text("edit src/db.rs");
    leases
        .lease_footprint(fx.company, a.id, None, &fa, now)
        .await
        .unwrap();
    leases
        .lease_written(
            fx.company,
            a.id,
            None,
            &files(&["src/db.rs", "src/new.rs"]),
            now,
        )
        .await
        .unwrap();
    // Leasing the prediction again does not downgrade a written file.
    leases
        .lease_footprint(fx.company, a.id, None, &fa, now)
        .await
        .unwrap();
    let live = leases.live(fx.company, now).await.unwrap();
    let file = |p: &str| {
        live.iter()
            .find(|l| l.scope == LeaseScope::File && l.path == p)
            .map(|l| l.kind)
    };
    assert_eq!(file("src/db.rs"), Some(LeaseKind::Written));
    assert_eq!(file("src/new.rs"), Some(LeaseKind::Written));
}

#[tokio::test]
async fn leases_expire_on_their_own_unless_renewed() {
    let fx = Fx::new().await;
    let (a, b) = (fx.task("A").await, fx.task("B").await);
    let leases = WorkLeases::with_ttl(&fx.db, Duration::minutes(10));
    let t0 = Utc::now();
    let mut fp = Footprint::default();
    fp.add_file("src/db.rs", None);
    leases
        .lease_footprint(fx.company, a.id, None, &fp, t0)
        .await
        .unwrap();
    leases
        .lease_footprint(fx.company, b.id, None, &fp, t0)
        .await
        .unwrap();

    // A keeps working and renews; B's process died and never renews.
    let t1 = t0 + Duration::minutes(8);
    assert_eq!(leases.renew(a.id, t1).await.unwrap(), 2);

    let t2 = t0 + Duration::minutes(11);
    let live = leases.live(fx.company, t2).await.unwrap();
    assert!(!live.is_empty());
    assert!(
        live.iter().all(|l| l.task == a.id),
        "B's leases lapsed: {live:?}"
    );
    // Expired leases are gone from the table, not just hidden.
    assert_eq!(leases.renew(b.id, t2).await.unwrap(), 0);

    // Without renewal A's lapse too, so nothing can wait on them for ever.
    let t3 = t1 + Duration::minutes(10);
    assert!(leases.live(fx.company, t3).await.unwrap().is_empty());
}

#[tokio::test]
async fn startup_clears_what_a_crash_left_behind() {
    let fx = Fx::new().await;
    let a = fx.task("A").await;
    let now = Utc::now();
    {
        // The run that crashed.
        let leases = WorkLeases::new(&fx.db);
        leases
            .lease_footprint(
                fx.company,
                a.id,
                Some(RunId::new()),
                &predict_from_text("src/a.rs"),
                now,
            )
            .await
            .unwrap();
    }
    // Another task's run was already started again before the clean-up.
    let b = fx.task("B").await;
    let leases = WorkLeases::new(&fx.db);
    leases
        .lease_footprint(fx.company, b.id, None, &predict_from_text("src/b.rs"), now)
        .await
        .unwrap();
    // The application starts again: only B is working, so A's leases are stale.
    assert_eq!(leases.live(fx.company, now).await.unwrap().len(), 4);
    let working = std::collections::HashSet::from([b.id]);
    assert_eq!(leases.release_all_except(&working).await.unwrap(), 2);
    let live = leases.live(fx.company, now).await.unwrap();
    assert_eq!(live.len(), 2);
    assert!(live.iter().all(|l| l.task == b.id));
}

#[tokio::test]
async fn deleting_a_task_drops_its_leases() {
    let fx = Fx::new().await;
    let a = fx.task("A").await;
    let leases = WorkLeases::new(&fx.db);
    let now = Utc::now();
    leases
        .lease_footprint(fx.company, a.id, None, &predict_from_text("src/a.rs"), now)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tasks WHERE id=?")
        .bind(a.id.to_string())
        .execute(fx.db.pool())
        .await
        .unwrap();
    assert!(leases.live(fx.company, now).await.unwrap().is_empty());
}
