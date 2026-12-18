//! Exports and sealed archive segments.

use super::*;

#[tokio::test]
async fn exports_are_permission_checked_audited_and_safe_to_open() {
    let e = env().await;
    let (_, session, _) = e.locked_owner().await;
    let o = session.actor();
    let company = CompanyId::new();
    e.svc
        .audit()
        .record(
            AuditEntry::custom(
                ActorRef::employee(EmployeeId::new()),
                "tool.invoke",
                "tool",
                AuditOutcome::Failed,
            )
            .with_company(company)
            .with_reason("=HYPERLINK(\"http://evil.example\",\"click\")")
            .with_details(json!({ "text": "a \"quoted\", comma\nand newline" })),
        )
        .await
        .unwrap();
    let before = e.svc.audit().len().await.unwrap();

    let json_text = e
        .svc
        .export_audit_json(&o, &AuditQuery::default())
        .await
        .unwrap();
    let parsed: Vec<serde_json::Value> = serde_json::from_str(&json_text).unwrap();
    assert_eq!(
        parsed.len() as i64,
        before + 1,
        "the export entry itself is included"
    );
    assert!(
        parsed
            .iter()
            .all(|r| r["hash"].as_str().is_some_and(|h| h.len() == 64))
    );

    let csv = e
        .svc
        .export_audit_csv(
            &o,
            &AuditQuery {
                action: Some("tool.invoke".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mut lines = csv.split("\r\n");
    assert!(lines.next().unwrap().starts_with("seq,id,at,actor_kind,"));
    assert!(
        csv.contains("\"'=HYPERLINK(\"\"http://evil.example\"\",\"\"click\"\")\""),
        "formula cells are defused and quoted:\n{csv}"
    );
    assert!(
        csv.contains("\"\"text\"\""),
        "quotes inside a cell are doubled"
    );
    assert_eq!(
        e.svc.audit().len().await.unwrap(),
        before + 2,
        "both exports are on record"
    );

    // Members cannot read the trail; scoped managers only their companies; nobody else exports.
    let member = e.add_user(&o, "Mia", Role::Member, CompanyScope::All).await;
    let manager = e
        .add_user(&o, "Mona", Role::Manager, CompanyScope::only([company]))
        .await;
    let (ms, _) = e.login(&member).await;
    let (gs, _) = e.login(&manager).await;
    assert!(matches!(
        e.svc.query_audit(&ms.actor(), &AuditQuery::default()).await,
        Err(SecurityError::Denied(_))
    ));
    assert!(matches!(
        e.svc.query_audit(&gs.actor(), &AuditQuery::default()).await,
        Err(SecurityError::Denied(_))
    ));
    let scoped = AuditQuery {
        company_id: Some(company),
        ..Default::default()
    };
    assert_eq!(
        e.svc
            .query_audit(&gs.actor(), &scoped)
            .await
            .unwrap()
            .entries
            .len(),
        1
    );
    let elsewhere = AuditQuery {
        company_id: Some(CompanyId::new()),
        ..Default::default()
    };
    assert!(matches!(
        e.svc.query_audit(&gs.actor(), &elsewhere).await,
        Err(SecurityError::Denied(_))
    ));
    assert!(matches!(
        e.svc.export_audit_csv(&gs.actor(), &scoped).await,
        Err(SecurityError::Denied(_))
    ));
    for actor in [Actor::Employee(EmployeeId::new()), Actor::System] {
        assert!(matches!(
            e.svc.query_audit(&actor, &AuditQuery::default()).await,
            Err(SecurityError::Denied(_))
        ));
        assert!(matches!(
            e.svc
                .export_audit_json(&actor, &AuditQuery::default())
                .await,
            Err(SecurityError::Denied(_))
        ));
    }
}

#[tokio::test]
async fn rows_leave_only_through_a_sealed_segment() {
    let e = env().await;
    let (_, session, token) = e.locked_owner().await;
    let o = session.actor();
    fill(&e, 20).await;
    let total = e.svc.audit().len().await.unwrap();

    // Only owners archive; an admin, an employee and the system cannot.
    let admin = e.add_user(&o, "Adam", Role::Admin, CompanyScope::All).await;
    let (admin_session, _) = e.login(&admin).await;
    assert!(matches!(
        e.svc.seal_audit_segment(&admin_session.actor(), 5).await,
        Err(SecurityError::Denied(_))
    ));
    assert!(matches!(
        e.svc.seal_audit_segment(&Actor::System, 5).await,
        Err(SecurityError::Denied(_))
    ));
    // And only with a recent password check.
    e.clock.advance_secs(301);
    let stale = e.authority.authenticate(&token).await.unwrap();
    assert!(matches!(
        e.svc.seal_audit_segment(&stale.actor(), 5).await,
        Err(SecurityError::RequiresReauth)
    ));
    let o = e
        .authority
        .reauthenticate(&token, &crate::tests::pw(crate::tests::OWNER_PW))
        .await
        .unwrap()
        .actor();

    // The newest row can never be sealed away.
    let head = e.svc.audit().len().await.unwrap();
    assert!(matches!(
        e.svc.seal_audit_segment(&o, head).await,
        Err(SecurityError::Invalid(_))
    ));
    assert!(matches!(
        e.svc.seal_audit_segment(&o, 0).await,
        Err(SecurityError::Invalid(_))
    ));

    // Seal rows 1..=10. Nothing is deleted yet and the trail still verifies.
    let sealed = e.svc.seal_audit_segment(&o, 10).await.unwrap();
    assert_eq!(
        (
            sealed.info.first_seq,
            sealed.info.last_seq,
            sealed.info.entry_count,
            sealed.info.pruned
        ),
        (1, 10, 10, false)
    );
    assert_eq!(sealed.info.first_prev_hash, GENESIS_HASH);
    assert!(e.svc.audit().len().await.unwrap() > total);
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");
    assert_eq!(report.segments_checked, 1);

    // The export verifies against its checkpoint; any change to it does not.
    assert_eq!(
        verify_segment_export(&sealed.export_json, &sealed.info).unwrap(),
        10
    );
    let forged = sealed
        .export_json
        .replacen("entry number 3", "entry number X", 1);
    assert_ne!(forged, sealed.export_json);
    assert!(matches!(
        verify_segment_export(&forged, &sealed.info),
        Err(SecurityError::AuditIntegrity(_))
    ));

    // Without the checkpoint's permission the database still refuses deletes...
    let err = sqlx::query("DELETE FROM security_audit WHERE seq = 15")
        .execute(e.db.pool())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("append-only"));
    // ...and the checkpoint itself cannot be altered or removed.
    for sql in [
        "UPDATE security_audit_segments SET last_seq = 19",
        "DELETE FROM security_audit_segments",
    ] {
        assert!(
            sqlx::query(sql)
                .execute(e.db.pool())
                .await
                .unwrap_err()
                .to_string()
                .contains("append-only"),
            "{sql}"
        );
    }

    // Pruning needs the digest of the stored export.
    assert!(matches!(
        e.svc
            .prune_audit_segment(&o, sealed.info.id, &"0".repeat(64))
            .await,
        Err(SecurityError::Invalid(_))
    ));
    assert!(matches!(
        e.svc
            .prune_audit_segment(&o, SegmentId::new(), &sealed.info.export_sha256)
            .await,
        Err(SecurityError::NotFound { .. })
    ));
    assert!(matches!(
        e.svc
            .prune_audit_segment(
                &admin_session.actor(),
                sealed.info.id,
                &sealed.info.export_sha256
            )
            .await,
        Err(SecurityError::Denied(_))
    ));
    assert_eq!(
        e.svc
            .prune_audit_segment(
                &o,
                sealed.info.id,
                &sealed.info.export_sha256.to_uppercase()
            )
            .await
            .unwrap(),
        10
    );

    // The rows are gone, the chain continues from the checkpoint, and it all verifies.
    let rows = raw_rows(&e).await;
    assert_eq!(rows[0].seq, 11);
    assert_eq!(rows[0].prev_hash, sealed.info.last_hash);
    let report = e.svc.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");
    assert_eq!(report.anchor, AnchorStatus::Current);
    let listed = e.svc.audit().list_segments().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].pruned);
    assert_eq!(listed[0].sealed_by.kind(), ActorKind::Human);
    // Sealing, pruning and the refusals are themselves on record.
    let archive = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("audit.archive".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(
        archive
            .entries
            .iter()
            .filter(|r| r.outcome == AuditOutcome::Allowed)
            .count()
            >= 3
    );
    assert!(
        archive
            .entries
            .iter()
            .any(|r| r.outcome == AuditOutcome::Denied)
    );
    assert!(
        archive
            .entries
            .iter()
            .any(|r| r.outcome == AuditOutcome::Failed)
    );

    // A second segment continues where the first ended; an unpruned sealed segment verifies too.
    let second = e.svc.seal_audit_segment(&o, 18).await.unwrap();
    assert_eq!(
        (second.info.first_seq, second.info.first_prev_hash.as_str()),
        (11, sealed.info.last_hash.as_str())
    );
    assert!(
        matches!(
            e.svc.seal_audit_segment(&o, 15).await,
            Err(SecurityError::Invalid(_))
        ),
        "already sealed"
    );
    assert!(e.svc.audit().verify_chain().await.unwrap().ok);

    // Tampering is still caught after archiving: remove rows that no segment covers.
    e.tamper("DELETE FROM security_audit WHERE seq BETWEEN 19 AND 21")
        .await;
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (19, BreakKind::SeqGap));
}

#[tokio::test]
async fn a_forged_segment_checkpoint_is_detected() {
    let e = env().await;
    fill(&e, 10).await;
    // Someone with file access deletes rows 1..=6 and writes a checkpoint to cover for it.
    let rows = raw_rows(&e).await;
    sqlx::query("DROP TRIGGER security_audit_no_delete")
        .execute(e.db.pool())
        .await
        .unwrap();
    sqlx::query("DELETE FROM security_audit WHERE seq <= 6")
        .execute(e.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO security_audit_segments (id, first_seq, last_seq, entry_count, first_prev_hash, last_hash, export_sha256,
                                              sealed_at, sealed_by_kind, sealed_by_id, key_id, mac)
         VALUES (?, 1, 6, 6, ?, ?, ?, '2026-06-01T09:00:00.000000Z', 'system', NULL, ?, ?)",
    )
    .bind(SegmentId::new().to_string())
    .bind(GENESIS_HASH)
    .bind(&rows[5].hash)
    .bind("0".repeat(64))
    .bind(&rows[5].key_id)
    .bind("ab".repeat(32))
    .execute(e.db.pool())
    .await
    .unwrap();
    let b = e
        .svc
        .audit()
        .verify_chain()
        .await
        .unwrap()
        .first_break
        .unwrap();
    assert_eq!((b.seq, b.kind), (1, BreakKind::SegmentInvalid));
}
