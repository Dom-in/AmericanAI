//! Report definitions, snapshots and schedules.

use super::*;

#[tokio::test]
async fn definitions_are_validated_saved_updated_and_deleted() {
    let w = World::new().await;
    let mut bad = custom(&w, vec![SectionKind::ProjectDetail]);
    assert!(matches!(
        w.svc.save_definition(&bad).await,
        Err(AnalyticsError::Invalid(_))
    ));
    bad.sections.clear();
    assert!(matches!(
        w.svc.build_report(&bad).await,
        Err(AnalyticsError::Invalid(_))
    ));

    let def = custom(&w, vec![SectionKind::Usage]);
    let saved = w.svc.save_definition(&def).await.unwrap();
    assert_eq!(saved.definition, def);
    assert_eq!(saved.company_id, Some(w.company.to_string()));
    assert_eq!(
        w.svc.list_definitions(Some(w.company)).await.unwrap(),
        vec![saved.clone()]
    );
    assert!(w.svc.list_definitions(None).await.unwrap().is_empty());

    let mut changed = def.clone();
    changed.name = "Renamed".into();
    changed.sections.push(SectionKind::Incidents);
    let updated = w.svc.update_definition(&saved.id, &changed).await.unwrap();
    assert_eq!(updated.definition, changed);
    assert_eq!(
        w.svc
            .get_definition(&saved.id)
            .await
            .unwrap()
            .definition
            .name,
        "Renamed"
    );
    assert!(matches!(
        w.svc.update_definition("missing", &changed).await,
        Err(AnalyticsError::NotFound { .. })
    ));

    assert!(w.svc.delete_definition(&saved.id).await.unwrap());
    assert!(!w.svc.delete_definition(&saved.id).await.unwrap());
    assert!(matches!(
        w.svc.get_definition(&saved.id).await,
        Err(AnalyticsError::NotFound { .. })
    ));
}

#[tokio::test]
async fn snapshots_are_immutable() {
    let w = seeded().await;
    let def = custom(&w, vec![SectionKind::Usage, SectionKind::Incidents]);
    let report = w.svc.build_report(&def).await.unwrap();
    let info = w.svc.save_snapshot(&report, None).await.unwrap();
    assert_eq!(info.title, "March check");
    assert_eq!(info.generated_at, report.generated_at);

    // The data changes afterwards: a rebuilt report differs, the snapshot does not.
    let acc: String =
        sqlx::query_scalar("SELECT id FROM provider_accounts ORDER BY display_name LIMIT 1")
            .fetch_one(w.pool())
            .await
            .unwrap();
    w.usage(UsageSeed::ok(
        acc.parse().unwrap(),
        "2026-03-15T10:00:00Z",
        4.0,
    ))
    .await;
    sqlx::query("DELETE FROM events")
        .execute(w.pool())
        .await
        .unwrap();
    let rebuilt = w.svc.build_report(&def).await.unwrap();
    assert_ne!(rebuilt, report);
    let stored = w.svc.get_snapshot(&info.id).await.unwrap();
    assert_eq!(
        stored.report, report,
        "the snapshot is what was known when it was generated"
    );
    assert_eq!(stored.info, info);

    // The database itself refuses to rewrite a snapshot.
    for sql in [
        "UPDATE analytics_report_snapshots SET report = '{}' WHERE id = ?",
        "UPDATE analytics_report_snapshots SET title = 'edited' WHERE id = ?",
        "UPDATE analytics_report_snapshots SET generated_at = '2030-01-01T00:00:00.000000Z' WHERE id = ?",
    ] {
        let err = sqlx::query(sql)
            .bind(&info.id)
            .execute(w.pool())
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("report snapshots are immutable"),
            "{err}"
        );
    }
    assert_eq!(w.svc.get_snapshot(&info.id).await.unwrap().report, report);

    let list = w
        .svc
        .list_snapshots(Some(w.company), Page::default())
        .await
        .unwrap();
    assert_eq!((list.total, list.items.len()), (1, 1));
    assert_eq!(
        w.svc
            .list_snapshots(None, Page::default())
            .await
            .unwrap()
            .total,
        0
    );

    // Deleting is allowed; it removes the snapshot, it does not alter it.
    assert!(w.svc.delete_snapshot(&info.id).await.unwrap());
    assert!(matches!(
        w.svc.get_snapshot(&info.id).await,
        Err(AnalyticsError::NotFound { .. })
    ));
}

#[tokio::test]
async fn schedules_become_due_run_and_move_on() {
    let w = seeded().await;
    let saved = w
        .svc
        .save_definition(&custom(&w, vec![SectionKind::Usage]))
        .await
        .unwrap();
    // now() is Friday 2026-03-20 12:00 UTC; due daily at 13:00 local (+01:00) = 12:00 UTC.
    let plus1 = UtcOffset::from_minutes(60).unwrap();
    let cadence = Cadence::Day {
        minute_of_day: 13 * 60,
        utc_offset: plus1,
    };
    let s = w.svc.schedule_report(&saved.id, cadence).await.unwrap();
    assert_eq!(
        s.next_run_at,
        at("2026-03-21T12:00:00Z"),
        "strictly after now"
    );
    assert!(s.enabled && s.last_run_at.is_none());
    assert!(w.svc.due_schedules().await.unwrap().is_empty());
    assert!(matches!(
        w.svc
            .schedule_report(
                &saved.id,
                Cadence::Week {
                    weekday: 7,
                    minute_of_day: 0,
                    utc_offset: plus1
                }
            )
            .await,
        Err(AnalyticsError::Invalid(_))
    ));
    assert!(matches!(
        w.svc.schedule_report("missing", cadence).await,
        Err(AnalyticsError::NotFound { .. })
    ));

    let later = AnalyticsService::as_of(w.db.clone(), at("2026-03-21T12:05:00Z"));
    let due = later.due_schedules().await.unwrap();
    assert_eq!(due.len(), 1);
    let snap = later.run_schedule(&due[0].id).await.unwrap();
    assert_eq!(snap.definition_id.as_deref(), Some(saved.id.as_str()));
    let after = later.list_schedules(Some(&saved.id)).await.unwrap();
    assert_eq!(after[0].last_run_at, Some(at("2026-03-21T12:05:00Z")));
    assert_eq!(after[0].last_snapshot_id.as_deref(), Some(snap.id.as_str()));
    assert_eq!(after[0].next_run_at, at("2026-03-22T12:00:00Z"));
    assert!(later.due_schedules().await.unwrap().is_empty());

    assert!(later.set_schedule_enabled(&s.id, false).await.unwrap());
    let much_later = AnalyticsService::as_of(w.db.clone(), at("2026-04-01T00:00:00Z"));
    assert!(
        much_later.due_schedules().await.unwrap().is_empty(),
        "disabled schedules are never due"
    );
    assert!(
        !much_later
            .set_schedule_enabled("missing", true)
            .await
            .unwrap()
    );

    // Deleting the definition removes its schedules and keeps the snapshot.
    assert!(w.svc.delete_definition(&saved.id).await.unwrap());
    assert!(w.svc.list_schedules(None).await.unwrap().is_empty());
    let kept = w.svc.get_snapshot(&snap.id).await.unwrap();
    assert_eq!(
        kept.info.definition_id.as_deref(),
        Some(saved.id.as_str()),
        "a loose reference: the snapshot stays as stored"
    );
}
