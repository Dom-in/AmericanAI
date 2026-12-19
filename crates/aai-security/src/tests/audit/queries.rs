//! Filtering, paging and searching the trail.

use super::*;

#[tokio::test]
async fn queries_filter_page_and_search() {
    let e = env().await;
    let company = CompanyId::new();
    let other = CompanyId::new();
    let task = TaskId::new();
    let run = RunId::new();
    let emp = EmployeeId::new();
    let a = e.svc.audit();
    let start = e.now();
    for i in 0..30 {
        e.clock.advance_secs(60);
        let mut en = AuditEntry::custom(ActorRef::employee(emp), if i % 2 == 0 { "tool.invoke" } else { "tool.denied" }, "tool", AuditOutcome::Allowed)
            .with_company(if i < 20 { company } else { other })
            .with_risk(if i % 5 == 0 { RiskLevel::High } else { RiskLevel::Low })
            .with_details(json!({ "path": format!("src/file_{i}.rs"), "note": if i == 7 { "100%_literal" } else { "plain" } }));
        if i == 3 {
            en = en.with_task(task).with_run(run);
            en.outcome = AuditOutcome::Denied;
        }
        a.record(en).await.unwrap();
    }
    a.record(AuditEntry::custom(
        ActorRef::system(),
        "system.start",
        "app",
        AuditOutcome::Allowed,
    ))
    .await
    .unwrap();
    let q = AuditQuery::default;

    // Pagination: newest first, stable cursor, no overlap, no loss.
    let p1 = a
        .query(&AuditQuery {
            limit: Some(10),
            ..q()
        })
        .await
        .unwrap();
    assert_eq!(
        p1.entries.iter().map(|r| r.seq).collect::<Vec<_>>(),
        (22..=31).rev().collect::<Vec<_>>()
    );
    assert_eq!(p1.next_before_seq, Some(22));
    let mut seen = p1.entries.len();
    let mut cursor = p1.next_before_seq;
    while let Some(c) = cursor {
        let p = a
            .query(&AuditQuery {
                limit: Some(10),
                before_seq: Some(c),
                ..q()
            })
            .await
            .unwrap();
        assert!(p.entries.iter().all(|r| r.seq < c));
        seen += p.entries.len();
        cursor = p.next_before_seq;
    }
    assert_eq!(seen, 31);
    assert_eq!(
        a.query(&AuditQuery {
            limit: Some(100_000),
            ..q()
        })
        .await
        .unwrap()
        .entries
        .len(),
        31,
        "limit is clamped, not an error"
    );

    assert_eq!(
        count(
            &e,
            AuditQuery {
                actor_kind: Some("employee".into()),
                ..q()
            }
        )
        .await,
        30
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                actor_kind: Some("system".into()),
                ..q()
            }
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                actor_kind: Some("martian".into()),
                ..q()
            }
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                actor_id: Some(emp.to_string()),
                ..q()
            }
        )
        .await,
        30
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                action: Some("tool.invoke".into()),
                ..q()
            }
        )
        .await,
        15
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                action: Some("tool.".into()),
                ..q()
            }
        )
        .await,
        30
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                action: Some("tool.*".into()),
                ..q()
            }
        )
        .await,
        30
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                action: Some("tool".into()),
                ..q()
            }
        )
        .await,
        0,
        "no implicit prefix match"
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                outcome: Some(AuditOutcome::Denied),
                ..q()
            }
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                min_risk: Some(RiskLevel::High),
                ..q()
            }
        )
        .await,
        6
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                min_risk: Some(RiskLevel::Low),
                ..q()
            }
        )
        .await,
        30,
        "entries without a risk do not match"
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                company_id: Some(company),
                ..q()
            }
        )
        .await,
        20
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                company_id: Some(company),
                action: Some("tool.denied".into()),
                ..q()
            }
        )
        .await,
        10
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                task_id: Some(task),
                ..q()
            }
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                run_id: Some(run),
                ..q()
            }
        )
        .await,
        1
    );
    let from = start + chrono::Duration::seconds(60 * 11);
    let to = start + chrono::Duration::seconds(60 * 21);
    assert_eq!(
        count(
            &e,
            AuditQuery {
                from: Some(from),
                to: Some(to),
                ..q()
            }
        )
        .await,
        10,
        "from inclusive, to exclusive"
    );
    // Text search, with LIKE wildcards treated literally.
    assert_eq!(
        count(
            &e,
            AuditQuery {
                text: Some("file_17.rs".into()),
                ..q()
            }
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                text: Some("FILE_17".into()),
                ..q()
            }
        )
        .await,
        1,
        "case-insensitive"
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                text: Some("100%_literal".into()),
                ..q()
            }
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                text: Some("%".into()),
                ..q()
            }
        )
        .await,
        1,
        "% is not a wildcard"
    );
    assert_eq!(
        count(
            &e,
            AuditQuery {
                text: Some("file_1_.rs".into()),
                ..q()
            }
        )
        .await,
        0,
        "_ is not a wildcard"
    );
    // Unknown filter fields from the UI are rejected, not ignored.
    assert!(serde_json::from_value::<AuditQuery>(json!({ "actorKind": "human" })).is_err());
}
