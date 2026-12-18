//! Reports end to end: build from seeded data, render, save, snapshot, schedule.

use crate::seed::{TaskSeed, UsageSeed, World, at};
use aai_analytics::report::table::Cell;
use aai_analytics::{
    AnalyticsError, AnalyticsService, BuiltinReport, Cadence, Page, Range, ReportDefinition,
    SectionKind, UtcOffset, to_csv, to_json, to_markdown,
};
use serde_json::json;

/// A small company with a week of history before `seed::now()`.
async fn seeded() -> World {
    let w = World::new().await;
    let eng = w.department("Engineering").await;
    let ada = w.employee("Ada", Some(eng)).await;
    let bob = w.employee("Bob, \"the builder\"", None).await;
    let acc = w.account("Main", "anthropic", Some(100.0)).await;
    let local = w.account("Ollama", "ollama", None).await;
    w.model(local, "llama", "local").await;
    let p = w.project("Apollo", "active", "2026-03-01T00:00:00Z").await;
    let done = w
        .task(
            TaskSeed::new("Design", "completed")
                .project(p)
                .assignee(ada)
                .started("2026-03-10T09:00:00Z")
                .completed("2026-03-12T09:00:00Z"),
        )
        .await;
    w.history(
        done,
        Some("in_progress"),
        "completed",
        "2026-03-12T09:00:00Z",
    )
    .await;
    let failed = w
        .task(TaskSeed::new("Deploy", "failed").project(p).assignee(bob))
        .await;
    w.history(
        failed,
        Some("in_progress"),
        "failed",
        "2026-03-13T09:00:00Z",
    )
    .await;
    w.task(
        TaskSeed::new("Docs", "ready")
            .project(p)
            .deadline("2026-03-15T00:00:00Z"),
    )
    .await;

    for day in 10..=13 {
        w.usage(
            UsageSeed::ok(acc, &format!("2026-03-{day}T10:00:00Z"), 0.25)
                .employee(ada)
                .task(done),
        )
        .await;
    }
    w.usage(UsageSeed::unpriced(acc, "2026-03-14T10:00:00Z").employee(bob))
        .await;
    w.usage(UsageSeed::failed(acc, "2026-03-14T11:00:00Z", "rate_limited").employee(bob))
        .await;
    w.usage(
        UsageSeed::ok(local, "2026-03-14T12:00:00Z", 0.0)
            .employee(ada)
            .model("llama"),
    )
    .await;

    let run = w
        .run(
            bob,
            Some(failed),
            "failed",
            "2026-03-13T08:00:00Z",
            Some("2026-03-13T09:00:00Z"),
            4,
        )
        .await;
    w.event(
        "agent_failed",
        "2026-03-13T09:00:00Z",
        json!({"run_id": run, "employee_id": bob, "company_id": w.company, "reason": "tool crashed"}),
    )
    .await;
    w.health_event(
        acc,
        "2026-03-14T11:00:00Z",
        "unavailable",
        Some("2026-03-14T11:30:00Z"),
    )
    .await;
    w.health_event(acc, "2026-03-14T11:30:00Z", "healthy", None)
        .await;
    w
}

fn custom(w: &World, sections: Vec<SectionKind>) -> ReportDefinition {
    ReportDefinition {
        name: "March check".to_string(),
        sections,
        filter: aai_analytics::Filter::company(w.company),
        range: Range::Custom {
            start: at("2026-03-09T00:00:00Z"),
            end: at("2026-03-16T00:00:00Z"),
        },
        bucket: None,
        utc_offset: UtcOffset::UTC,
    }
}

#[tokio::test]
async fn seeded_report_end_to_end() {
    let w = seeded().await;
    let def = custom(
        &w,
        SectionKind::ALL
            .iter()
            .copied()
            .filter(|s| *s != SectionKind::ProjectDetail)
            .collect(),
    );
    let report = w.svc.build_report(&def).await.unwrap();
    assert_eq!(report.sections.len(), 10);
    assert_eq!(report.generated_at, crate::seed::now());
    assert_eq!(
        (report.range.start, report.range.end),
        (at("2026-03-09T00:00:00Z"), at("2026-03-16T00:00:00Z"))
    );

    let usage = report
        .sections
        .iter()
        .find(|s| s.kind == SectionKind::Usage)
        .unwrap();
    assert!(
        usage
            .narrative
            .iter()
            .any(|l| l == "7 model request(s) were recorded; 1 failed (14.3%)."),
        "{:?}",
        usage.narrative
    );
    assert!(
        usage
            .narrative
            .iter()
            .any(|l| l.starts_with("Recorded cost: at least $1.00 - a lower bound")),
        "an incomplete cost is worded as a lower bound: {:?}",
        usage.narrative
    );
    assert!(usage.notes.iter().any(|n| n.contains("no API cost") && n.contains("not a statement that they were free")));
    let over_time = usage.tables.iter().find(|t| t.name == "over_time").unwrap();
    assert_eq!(
        over_time.rows.len(),
        7,
        "one row per day of the range, empty days included"
    );
    assert_eq!(over_time.rows[0][0], Cell::Text("2026-03-09".into()));
    assert_eq!(over_time.rows[0][1], Cell::Int(0));
    assert_eq!(
        over_time.rows[0][6],
        Cell::Unknown,
        "a day without requests has no known cost, not $0"
    );
    assert_eq!(usage.data["totals"]["requests"]["value"], json!(7));

    // Markdown: every section, the disclaimer, unknowns spelled out.
    let md = to_markdown(&report);
    assert!(md.starts_with("# March check\n"));
    for s in &report.sections {
        assert!(
            md.contains(&format!("## {}\n", s.title)),
            "missing section {}",
            s.title
        );
    }
    assert!(md.contains("\"unknown\" means the value was not recorded"));
    assert!(md.contains("Remaining provider quota: unknown"));
    assert!(md.contains("_Basis and coverage_"));
    assert!(md.contains("Bob, \"the builder\""));

    // CSV: one file per table, RFC 4180 quoting of the awkward employee name.
    let files = to_csv(&report);
    let table_count: usize = report.sections.iter().map(|s| s.tables.len()).sum();
    assert_eq!(files.len(), table_count);
    let by_employee = files
        .iter()
        .find(|f| f.name == "usage_by_employee.csv")
        .unwrap();
    assert!(
        by_employee
            .content
            .starts_with("employee,requests,failed,error_rate,")
    );
    assert!(
        by_employee
            .content
            .contains("\"Bob, \"\"the builder\"\"\",2,1,0.5,"),
        "{}",
        by_employee.content
    );
    assert!(by_employee.content.ends_with("\r\n"));
    for f in &files {
        let mut lines = f.content.split("\r\n").filter(|l| !l.is_empty());
        let header_cols = lines.next().unwrap().split(',').count();
        assert!(header_cols > 0, "{} has a header", f.name);
    }

    // JSON round-trips to the same report.
    let parsed: aai_analytics::Report = serde_json::from_str(&to_json(&report).unwrap()).unwrap();
    assert_eq!(parsed, report);
}

#[tokio::test]
async fn every_builtin_report_builds_from_seeded_data_and_from_nothing() {
    let w = seeded().await;
    let project: String = sqlx::query_scalar("SELECT id FROM projects")
        .fetch_one(w.pool())
        .await
        .unwrap();
    let project = project.parse().unwrap();
    for b in BuiltinReport::ALL {
        let def = b
            .definition(w.company, Some(project), UtcOffset::UTC)
            .unwrap();
        let report = w.svc.build_report(&def).await.unwrap();
        assert_eq!(report.title, b.name());
        assert_eq!(report.sections.len(), def.sections.len());
        assert!(!to_markdown(&report).is_empty());
    }
    assert!(matches!(
        BuiltinReport::ProjectStatus.definition(w.company, None, UtcOffset::UTC),
        Err(AnalyticsError::Invalid(_))
    ));

    let empty = World::new().await;
    for b in BuiltinReport::ALL {
        if b == BuiltinReport::ProjectStatus {
            continue;
        }
        let def = b.definition(empty.company, None, UtcOffset::UTC).unwrap();
        let report = empty.svc.build_report(&def).await.unwrap();
        let md = to_markdown(&report);
        assert!(!md.contains("NaN") && !md.contains("inf"), "{md}");
    }
}

#[tokio::test]
async fn project_status_report_lists_risk_findings() {
    let w = seeded().await;
    let project: String = sqlx::query_scalar("SELECT id FROM projects")
        .fetch_one(w.pool())
        .await
        .unwrap();
    let def = BuiltinReport::ProjectStatus
        .definition(w.company, Some(project.parse().unwrap()), UtcOffset::UTC)
        .unwrap();
    let report = w.svc.build_report(&def).await.unwrap();
    let s = &report.sections[0];
    assert_eq!(s.kind, SectionKind::ProjectDetail);
    let risks = s.tables.iter().find(|t| t.name == "risks").unwrap();
    let rules: Vec<&Cell> = risks.rows.iter().map(|r| &r[0]).collect();
    assert!(
        rules.contains(&&Cell::Text("overdue_task".into())),
        "{rules:?}"
    );
    assert!(
        rules.contains(&&Cell::Text("failed_task".into())),
        "{rules:?}"
    );
    let by_status = s
        .tables
        .iter()
        .find(|t| t.name == "tasks_by_status")
        .unwrap();
    assert_eq!(by_status.rows.len(), 3);
}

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
