//! Hash chaining, the MAC, the anchor and tamper detection.

use super::*;

#[tokio::test]
async fn entries_are_chained_and_the_intact_trail_verifies() {
    let e = env().await;
    let empty = e.svc.audit().verify_chain().await.unwrap();
    assert!(empty.ok);
    assert_eq!(
        (empty.entries_checked, empty.head_seq, empty.anchor),
        (0, None, AnchorStatus::Empty)
    );

    fill(&e, 25).await;
    let rows = raw_rows(&e).await;
    assert_eq!(rows.len(), 25);
    assert_eq!(rows[0].prev_hash, GENESIS_HASH);
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(r.seq, i as i64 + 1, "sequence numbers are dense");
        assert_eq!(r.hash, r.compute_hash());
        assert_eq!(r.hash.len(), 64);
        assert_eq!(r.mac.len(), 64);
        if i > 0 {
            assert_eq!(
                r.prev_hash,
                rows[i - 1].hash,
                "row {} links to its predecessor",
                r.seq
            );
        }
    }
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");
    assert_eq!(
        (
            report.entries_checked,
            report.head_seq,
            report.first_break,
            report.anchor
        ),
        (25, Some(25), None, AnchorStatus::Current)
    );
    assert_eq!(report.tamper_alerts, 0);

    // The key and the anchor are in the key store, not in the database.
    let key = e.keys.get(AUDIT_KEY_NAME).unwrap().unwrap();
    assert_eq!(key.expose().len(), 64);
    assert_eq!(
        e.keys.get(AUDIT_ANCHOR_NAME).unwrap().unwrap().expose(),
        &format!("25:{}", rows[24].hash)
    );
    let everything = crate::tests::t0().to_string() + &dump_audit(&e).await;
    assert!(!everything.contains(key.expose().as_str()));

    // Concurrent writers still produce one unbroken chain.
    let mut tasks = Vec::new();
    for i in 0..20 {
        let audit = e.svc.audit().clone();
        tasks.push(tokio::spawn(async move {
            audit.record(entry(100 + i)).await.map(|r| r.seq)
        }));
    }
    let mut seqs = Vec::new();
    for t in tasks {
        seqs.push(t.await.unwrap().unwrap());
    }
    seqs.sort_unstable();
    assert_eq!(seqs, (26..=45).collect::<Vec<i64>>());
    assert!(e.svc.audit().verify_chain().await.unwrap().ok);
}

#[tokio::test]
async fn the_database_rejects_update_and_delete() {
    let e = env().await;
    let (_, session, _) = e.locked_owner().await;
    fill(&e, 3).await;
    let mut policy = e.svc.policy().await.unwrap();
    policy.agents.may_propose_tasks = false;
    e.svc
        .set_policy(&session.actor(), policy, "test")
        .await
        .unwrap();

    for sql in [
        "UPDATE security_audit SET reason = 'edited' WHERE seq = 2",
        "UPDATE security_audit SET outcome = 'allowed'",
        "DELETE FROM security_audit WHERE seq = 2",
        "DELETE FROM security_audit",
        "UPDATE security_policy_versions SET policy = '{}'",
        "DELETE FROM security_policy_versions",
    ] {
        let err = sqlx::query(sql).execute(e.db.pool()).await.expect_err(sql);
        assert!(err.to_string().contains("append-only"), "{sql}: {err}");
    }
    assert!(e.svc.audit().verify_chain().await.unwrap().ok);
    assert_eq!(
        raw_rows(&e)
            .await
            .iter()
            .filter(|r| r.reason.as_deref() == Some("edited"))
            .count(),
        0
    );
}

#[tokio::test]
async fn an_edited_row_is_detected() {
    let e = env().await;
    fill(&e, 10).await;
    e.tamper(
        "UPDATE security_audit SET outcome = 'denied', reason = 'nothing happened' WHERE seq = 4",
    )
    .await;
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(!report.ok);
    let b = report.first_break.unwrap();
    assert_eq!((b.seq, b.kind), (4, BreakKind::HashMismatch));
    assert_eq!(
        report.entries_checked, 3,
        "rows before the break were verified"
    );
}

#[tokio::test]
async fn an_edit_with_recomputed_hashes_fails_the_mac() {
    let e = env().await;
    fill(&e, 10).await;
    // The attacker edits row 4 and, knowing the (public) hash construction,
    // recomputes every hash from there to the end. They do not have the key.
    let mut rows = raw_rows(&e).await;
    e.tamper("DELETE FROM security_audit WHERE seq >= 4").await;
    rows[3].details = "{\"n\":\"forged\"}".into();
    let mut prev = rows[2].hash.clone();
    for r in rows.iter_mut().skip(3) {
        r.prev_hash = prev.clone();
        r.hash = r.compute_hash();
        prev = r.hash.clone();
        sqlx::query(
            "INSERT INTO security_audit (seq, id, at, actor_kind, actor_id, session_id, action, resource_kind, resource_id, outcome, risk,
                                         reason, company_id, task_id, run_id, details, prev_hash, hash, key_id, mac)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(r.seq)
        .bind(&r.id)
        .bind(&r.at)
        .bind(&r.actor_kind)
        .bind(&r.actor_id)
        .bind(&r.session_id)
        .bind(&r.action)
        .bind(&r.resource_kind)
        .bind(&r.resource_id)
        .bind(&r.outcome)
        .bind(&r.risk)
        .bind(&r.reason)
        .bind(&r.company_id)
        .bind(&r.task_id)
        .bind(&r.run_id)
        .bind(&r.details)
        .bind(&r.prev_hash)
        .bind(&r.hash)
        .bind(&r.key_id)
        .bind(&r.mac) // the old MAC is the best they can do
        .execute(e.db.pool())
        .await
        .unwrap();
    }
    // The plain hash chain is consistent again...
    let rows = raw_rows(&e).await;
    assert!(
        rows.windows(2)
            .all(|w| w[1].prev_hash == w[0].hash && w[1].hash == w[1].compute_hash())
    );
    // ...and the MAC gives it away.
    let report = e.svc.audit().verify_chain().await.unwrap();
    let b = report.first_break.unwrap();
    assert_eq!((b.seq, b.kind), (4, BreakKind::MacMismatch));
}

#[tokio::test]
async fn a_deleted_row_is_detected() {
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("DELETE FROM security_audit WHERE seq = 6").await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (6, BreakKind::SeqGap));

    // Deleting from the start is detected too.
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("DELETE FROM security_audit WHERE seq <= 3").await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (4, BreakKind::MissingStart));

    // Deleting a row and renumbering the rest to hide the gap breaks the hashes.
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("DELETE FROM security_audit WHERE seq = 6").await;
    e.tamper("UPDATE security_audit SET seq = seq - 1 WHERE seq > 6")
        .await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!(b.seq, 6);
    assert!(
        matches!(
            b.kind,
            BreakKind::PrevLinkMismatch | BreakKind::HashMismatch
        ),
        "{b:?}"
    );
}

#[tokio::test]
async fn reordered_rows_are_detected() {
    let e = env().await;
    fill(&e, 10).await;
    // Swap the positions of rows 5 and 6.
    e.tamper("UPDATE security_audit SET seq = 1000 WHERE seq = 5")
        .await;
    e.tamper("UPDATE security_audit SET seq = 5 WHERE seq = 6")
        .await;
    e.tamper("UPDATE security_audit SET seq = 6 WHERE seq = 1000")
        .await;
    let report = e.svc.audit().verify_chain().await.unwrap();
    let b = report.first_break.unwrap();
    assert_eq!(b.seq, 5, "{b:?}");
    assert!(matches!(
        b.kind,
        BreakKind::PrevLinkMismatch | BreakKind::HashMismatch
    ));

    // Swapping only the timestamps (to reorder events in time) is an edit.
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("UPDATE security_audit SET at = (SELECT at FROM security_audit WHERE seq = 9) WHERE seq = 2").await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (2, BreakKind::HashMismatch));
}

#[tokio::test]
async fn a_truncated_tail_is_detected_by_the_anchor() {
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("DELETE FROM security_audit WHERE seq > 7").await;
    // What is left is a perfectly valid chain; only the anchor outside the database knows better.
    let rows = raw_rows(&e).await;
    assert!(rows.windows(2).all(|w| w[1].prev_hash == w[0].hash));
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(!report.ok);
    let b = report.first_break.unwrap();
    assert_eq!((b.seq, b.kind), (8, BreakKind::Truncated));
    assert_eq!(report.entries_checked, 7);

    // Deleting everything is the extreme case.
    let e = env().await;
    fill(&e, 4).await;
    e.tamper("DELETE FROM security_audit").await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (1, BreakKind::Truncated));
}

#[tokio::test]
async fn truncation_followed_by_new_entries_leaves_a_permanent_alert() {
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("DELETE FROM security_audit WHERE seq > 7").await;

    // Same process: it remembers the last row it wrote.
    let rec = e.svc.audit().record(entry(99)).await.unwrap();
    assert_eq!(rec.seq, 9, "the alert took seq 8");
    let rows = raw_rows(&e).await;
    assert_eq!(rows[7].action, TAMPER_ACTION);
    assert_eq!(rows[7].outcome, "failed");
    assert!(rows[7].reason.as_deref().unwrap().contains("8..=10"));
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(report.ok, "the chain itself is whole again: {report:?}");
    assert_eq!(
        report.tamper_alerts, 1,
        "but the evidence of the truncation is in it"
    );

    // After a restart the anchor plays the same role.
    let e = env().await;
    fill(&e, 10).await;
    e.tamper("DELETE FROM security_audit WHERE seq > 7").await;
    let restarted = SecurityService::for_tests(
        e.db.clone(),
        e.bus.clone(),
        e.keys.clone(),
        Arc::new(e.clock.clone()),
    );
    restarted.audit().record(entry(99)).await.unwrap();
    assert_eq!(
        restarted
            .audit()
            .verify_chain()
            .await
            .unwrap()
            .tamper_alerts,
        1
    );

    // Replacing the newest row is noticed the same way.
    let e = env().await;
    fill(&e, 5).await;
    e.tamper("UPDATE security_audit SET hash = 'f00d' || substr(hash, 5), reason = 'rewritten' WHERE seq = 5").await;
    e.svc.audit().record(entry(99)).await.unwrap();
    let rows = raw_rows(&e).await;
    assert_eq!(rows[5].action, TAMPER_ACTION);
    assert!(
        rows[5]
            .reason
            .as_deref()
            .unwrap()
            .contains("row 5 was replaced")
    );
}

#[tokio::test]
async fn a_lost_key_or_anchor_is_reported_not_hidden() {
    let e = env().await;
    fill(&e, 5).await;
    // The key store entry disappears (Windows profile reset, say). A new
    // process creates a new key and can no longer vouch for the old rows.
    e.keys.remove(AUDIT_KEY_NAME);
    let restarted = SecurityService::for_tests(
        e.db.clone(),
        e.bus.clone(),
        e.keys.clone(),
        Arc::new(e.clock.clone()),
    );
    let b = restarted
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (1, BreakKind::UnknownKey));
    // It keeps recording regardless.
    assert_eq!(restarted.audit().record(entry(6)).await.unwrap().seq, 6);

    // A missing anchor is not a break but is reported.
    let e = env().await;
    fill(&e, 5).await;
    e.keys.remove(AUDIT_ANCHOR_NAME);
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(report.ok);
    assert_eq!(report.anchor, AnchorStatus::Missing);

    // A malformed key is an error, never silently replaced.
    let e = env().await;
    e.keys
        .set(AUDIT_KEY_NAME, &Secret::new("not hex".to_string()))
        .unwrap();
    assert!(matches!(
        e.svc.audit().record(entry(1)).await,
        Err(SecurityError::KeyStore(_))
    ));
}

#[tokio::test]
async fn a_value_of_the_wrong_type_is_a_finding_not_a_panic() {
    let e = env().await;
    fill(&e, 5).await;
    e.tamper("UPDATE security_audit SET reason = X'00FF' WHERE seq = 3")
        .await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (3, BreakKind::Unreadable));
    let read = e.svc.audit().query(&AuditQuery::default()).await;
    assert!(read.is_err(), "reading the page says so too");
}

/// The same data opened by a new process.
fn reopened(e: &Env) -> SecurityService {
    SecurityService::for_tests(
        e.db.clone(),
        e.bus.clone(),
        e.keys.clone(),
        Arc::new(e.clock.clone()),
    )
}

#[tokio::test]
async fn a_restored_trail_goes_on_without_an_alert() {
    for kept in [7, 0] {
        let e = env().await;
        fill(&e, 10).await;
        // What a restore does to the trail: only older rows are there.
        e.tamper(match kept {
            0 => "DELETE FROM security_audit",
            _ => "DELETE FROM security_audit WHERE seq > 7",
        })
        .await;
        let svc = reopened(&e);
        let rec = svc.audit().record_after_restore(entry(50)).await;
        let rec = rec.unwrap().expect("accepted");
        assert_eq!(rec.seq, kept + 1);
        assert_eq!(rec.details["expected_head_seq"], 10);
        assert_eq!(rec.details["found_head_seq"], kept);
        svc.audit().record(entry(51)).await.unwrap();
        let report = svc.audit().verify_chain().await.unwrap();
        assert!(report.ok && report.tamper_alerts == 0, "{report:?}");
        assert_eq!(report.anchor, AnchorStatus::Current);

        // Rows removed after that are noticed as before.
        e.tamper("DELETE FROM security_audit WHERE seq = (SELECT MAX(seq) FROM security_audit)")
            .await;
        let again = svc.audit().record_after_restore(entry(52)).await.unwrap();
        assert!(again.is_none(), "only as the first entry of a process");
        svc.audit().record(entry(53)).await.unwrap();
        let report = svc.audit().verify_chain().await.unwrap();
        assert_eq!(report.tamper_alerts, 1);
    }
}

#[tokio::test]
async fn a_restore_does_not_excuse_other_damage() {
    for damage in [
        "UPDATE security_audit SET reason = 'x' WHERE seq = 3",
        "UPDATE security_audit SET reason = X'00FF' WHERE seq = 3",
        "DELETE FROM security_audit WHERE seq = 3",
    ] {
        let e = env().await;
        fill(&e, 10).await;
        e.tamper("DELETE FROM security_audit WHERE seq > 7").await;
        e.tamper(damage).await;
        let svc = reopened(&e);
        let refused = svc.audit().record_after_restore(entry(50)).await.unwrap();
        assert!(refused.is_none(), "{damage}");
        assert_eq!(svc.audit().record(entry(51)).await.unwrap().seq, 9);
        let alerts = raw_rows_after(&e, 7).await;
        assert_eq!(alerts[0], TAMPER_ACTION, "{damage}");
    }

    // An intact trail has nothing to excuse, and nothing is written.
    let e = env().await;
    fill(&e, 3).await;
    let svc = reopened(&e);
    let nothing = svc.audit().record_after_restore(entry(50)).await.unwrap();
    assert!(nothing.is_none());
    assert_eq!(svc.audit().len().await.unwrap(), 3);
}

async fn raw_rows_after(e: &Env, seq: i64) -> Vec<String> {
    sqlx::query_scalar("SELECT action FROM security_audit WHERE seq > ? ORDER BY seq")
        .bind(seq)
        .fetch_all(e.db.pool())
        .await
        .unwrap()
}
