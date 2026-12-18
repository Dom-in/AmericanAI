//! The audit trail: chaining, tamper detection, append-only enforcement,
//! redaction before writing, queries, export, archive segments, the event
//! recorder and the emergency stop.

use super::{Env, env};
use crate::actor::{Actor, ActorKind, ActorRef};
use crate::audit::events::{entry_for, recorded_risk};
use crate::audit::{
    AnchorStatus, AuditEntry, AuditOutcome, AuditQuery, BreakKind, GENESIS_HASH, RawRow,
    TAMPER_ACTION, verify_segment_export,
};
use crate::authz::{Action, Decision, Resource};
use crate::error::SecurityError;
use crate::keys::{AUDIT_ANCHOR_NAME, AUDIT_KEY_NAME, KeyError, KeyProvider};
use crate::roles::{CompanyScope, Role};
use crate::secret::Secret;
use crate::{SecurityService, SegmentId};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{Event, EventKind, RiskLevel};
use serde_json::json;
use sqlx::Row;
use std::sync::Arc;

async fn count(e: &Env, query: AuditQuery) -> usize {
    e.svc.audit().query(&query).await.unwrap().entries.len()
}

fn entry(n: usize) -> AuditEntry {
    AuditEntry::custom(
        ActorRef::system(),
        format!("test.action_{}", n % 3),
        "thing",
        AuditOutcome::Allowed,
    )
    .with_resource_id(format!("thing-{n}"))
    .with_reason(format!("entry number {n}"))
    .with_details(json!({ "n": n }))
}

async fn fill(e: &Env, n: usize) {
    for i in 1..=n {
        e.clock.advance_secs(1);
        e.svc.audit().record(entry(i)).await.unwrap();
    }
}

async fn raw_rows(e: &Env) -> Vec<RawRow> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {} FROM security_audit ORDER BY seq",
        crate::audit::ROW_COLS_FOR_TESTS
    )))
    .fetch_all(e.db.pool())
    .await
    .unwrap()
    .iter()
    .map(|r| RawRow {
        seq: r.get("seq"),
        id: r.get("id"),
        at: r.get("at"),
        actor_kind: r.get("actor_kind"),
        actor_id: r.get("actor_id"),
        session_id: r.get("session_id"),
        action: r.get("action"),
        resource_kind: r.get("resource_kind"),
        resource_id: r.get("resource_id"),
        outcome: r.get("outcome"),
        risk: r.get("risk"),
        reason: r.get("reason"),
        company_id: r.get("company_id"),
        task_id: r.get("task_id"),
        run_id: r.get("run_id"),
        details: r.get("details"),
        prev_hash: r.get("prev_hash"),
        hash: r.get("hash"),
        key_id: r.get("key_id"),
        mac: r.get("mac"),
    })
    .collect()
}

/// Everything stored in the audit table, as one string.
async fn dump_audit(e: &Env) -> String {
    raw_rows(e)
        .await
        .iter()
        .map(|r| serde_json::to_string(r).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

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
    let everything = super::t0().to_string() + &dump_audit(&e).await;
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
async fn secrets_in_details_and_reasons_never_reach_the_database() {
    let e = env().await;
    // Built at run time so this file contains no secret-shaped literals.
    let api_key = format!("sk-ant-api03-{}AA", "aB3dE6gH9jK2".repeat(8));
    let github = format!("ghp_{}", "Zx9Yw8Vu7Ts6".repeat(3));
    let aws = format!("AKIA{}", "Q7ZP2M5X".repeat(2));
    let jwt = format!(
        "eyJhbGciOiJIUzI1NiJ9.eyJ{}.{}",
        "c3ViIjoiMTIzNDU2Nzg5MCJ9", "dBjftJeZ4CVPmB92K27uhbUJU1p1r"
    );
    let url_pw = "Tr0ub4dor-in-url";
    let plain_pw = "hunter2-plain-password";
    let random = "q7Rk2ZpL9vXw4NbT6yHc8MdF3sJg5AeU";
    let nested = "nested-token-value-777";
    let secrets = [
        api_key.as_str(),
        github.as_str(),
        aws.as_str(),
        jwt.as_str(),
        url_pw,
        plain_pw,
        random,
        nested,
        "pin-0451",
    ];

    let details = json!({
        "request": {
            "url": format!("https://svc:{url_pw}@api.example.com/v1/items?api_key={github}&page=2"),
            "headers": { "Authorization": format!("Bearer {jwt}"), "Content-Type": "application/json", "X-Api-Key": api_key },
        },
        "password": plain_pw,
        "pin": "pin-0451",
        "config": { "aws_access_key_id": aws, "region": "eu-west-1", "retries": 3, "max_tokens": 4096 },
        "note": format!("user pasted {api_key} into chat"),
        "opaque": random,
        "items": [{ "sessionToken": nested }, { "name": "ok" }],
        "log": format!("login failed for bob password={plain_pw} from 10.0.0.7"),
    });
    let rec = e
        .svc
        .audit()
        .record(
            AuditEntry::custom(
                ActorRef::employee(EmployeeId::new()),
                "tool.invoke",
                "tool",
                AuditOutcome::Failed,
            )
            .with_resource_id(format!("http.fetch?token={nested}"))
            .with_reason(format!(
                "upstream rejected key {api_key}; retry with Bearer {jwt}"
            ))
            .with_details(details),
        )
        .await
        .unwrap();

    let stored = dump_audit(&e).await;
    for s in secrets {
        assert!(
            !stored.contains(s),
            "secret {s:?} reached the audit table:\n{stored}"
        );
        assert!(!serde_json::to_string(&rec).unwrap().contains(s));
    }
    // And nowhere else in the database file either.
    let tables: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
            .fetch_all(e.db.pool())
            .await
            .unwrap();
    for (t,) in tables {
        for r in sqlx::query(sqlx::AssertSqlSafe(format!("SELECT * FROM \"{t}\"")))
            .fetch_all(e.db.pool())
            .await
            .unwrap()
        {
            for i in 0..r.len() {
                if let Ok(Some(text)) = r.try_get::<Option<String>, _>(i) {
                    for s in secrets {
                        assert!(!text.contains(s), "secret {s:?} found in table {t}");
                    }
                }
            }
        }
    }
    // What is not secret survives, so the entry is still useful.
    let d = &rec.details;
    assert_eq!(d["config"]["region"], "eu-west-1");
    assert_eq!(d["config"]["retries"], 3);
    assert_eq!(d["config"]["max_tokens"], 4096);
    assert_eq!(d["request"]["headers"]["Content-Type"], "application/json");
    assert_eq!(d["items"][1]["name"], "ok");
    assert_eq!(d["password"], "[redacted]");
    assert!(
        d["request"]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://svc:[redacted]@api.example.com/v1/items?api_key=[redacted]")
    );
    assert!(
        d["log"]
            .as_str()
            .unwrap()
            .contains("login failed for bob password=[redacted] from 10.0.0.7")
    );
    assert!(
        rec.reason
            .as_deref()
            .unwrap()
            .starts_with("upstream rejected key [redacted]")
    );
    assert!(
        e.svc.audit().verify_chain().await.unwrap().ok,
        "the chain covers the redacted text"
    );

    // Oversized details are replaced by a note, not stored.
    let big = e
        .svc
        .audit()
        .record(entry(1).with_details(json!({ "blob": "lorem ipsum ".repeat(10_000) })))
        .await
        .unwrap();
    assert_eq!(
        big.details["omitted"],
        "details exceeded the audit size limit"
    );
}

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
        .reauthenticate(&token, &super::pw(super::OWNER_PW))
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

#[tokio::test]
async fn security_relevant_events_are_recorded_automatically() {
    let e = env().await;
    let recorder = e.svc.spawn_event_recorder();
    let company = CompanyId::new();
    let leaked = format!("sk-proj-{}", "Ab3De6Gh9Jk2".repeat(5));

    e.bus.publish(Event::new(
        EventKind::TaskCreated,
        "task created",
        json!({ "task_id": TaskId::new() }),
    ));
    e.bus.publish(Event::new(
        EventKind::ModelRequestCompleted,
        "model call",
        json!({}),
    ));
    e.bus.publish(Event::new(
        EventKind::AccountConnected,
        format!("Connected account with key {leaked}"),
        json!({ "api_key": leaked, "provider": "openai" }),
    ));
    e.bus.publish(Event::new(
        EventKind::EmployeeHired,
        "hired Ada",
        json!({ "company_id": company, "employee_id": EmployeeId::new() }),
    ));
    e.bus.publish(Event::new(
        EventKind::AgentStarted,
        "agent started",
        json!({}),
    ));
    e.bus.publish(Event::new(
        EventKind::EmergencyStop,
        "Emergency stop engaged",
        json!({}),
    ));
    // Events this crate publishes itself are not recorded a second time.
    e.bus.publish(Event::new(
        EventKind::SettingsChanged,
        "policy",
        json!({ "source": "aai-security" }),
    ));
    e.bus.publish(Event::new(
        EventKind::SettingsChanged,
        "theme changed",
        json!({ "setting": "ui.theme" }),
    ));

    let mut waited = 0;
    while e.svc.audit().len().await.unwrap() < 4 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        waited += 1;
        assert!(waited < 500, "the recorder did not record the events");
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let page = e.svc.audit().query(&AuditQuery::default()).await.unwrap();
    let actions: Vec<&str> = page
        .entries
        .iter()
        .rev()
        .map(|r| r.action.as_str())
        .collect();
    assert_eq!(
        actions,
        [
            "event.account_connected",
            "event.employee_hired",
            "event.emergency_stop",
            "event.settings_changed"
        ]
    );
    let hired = &page.entries[2];
    assert_eq!(
        hired.company_id.as_deref(),
        Some(company.to_string().as_str())
    );
    assert_eq!(hired.actor.kind(), ActorKind::System);
    assert!(
        !dump_audit(&e).await.contains(&leaked),
        "event payloads and summaries are redacted too"
    );
    recorder.abort();

    // The classification, kind by kind.
    for kind in [
        EventKind::EmergencyStop,
        EventKind::EmergencyResume,
        EventKind::AccountConnected,
        EventKind::AccountUpdated,
        EventKind::AccountRemoved,
        EventKind::SettingsChanged,
        EventKind::CompanyCreated,
        EventKind::CompanyUpdated,
        EventKind::CompanyDeleted,
        EventKind::EmployeeHired,
        EventKind::EmployeeUpdated,
        EventKind::EmployeeRetired,
        EventKind::ManagerReassigned,
    ] {
        assert!(recorded_risk(kind).is_some(), "{kind:?}");
    }
    for kind in [
        EventKind::TaskCreated,
        EventKind::TaskStatusChanged,
        EventKind::ModelRequestCompleted,
        EventKind::AgentStarted,
        EventKind::WorkflowTriggered,
    ] {
        assert!(recorded_risk(kind).is_none(), "{kind:?}");
        assert!(entry_for(&Event::new(kind, "x", json!({}))).is_none());
    }
    assert_eq!(
        recorded_risk(EventKind::AccountRemoved),
        Some(RiskLevel::Critical)
    );
}

/// A key store that is down.
struct BrokenKeys;
impl KeyProvider for BrokenKeys {
    fn get(&self, _: &str) -> Result<Option<Secret<String>>, KeyError> {
        Err(KeyError("credential manager unavailable".into()))
    }
    fn set(&self, _: &str, _: &Secret<String>) -> Result<(), KeyError> {
        Err(KeyError("credential manager unavailable".into()))
    }
}

#[tokio::test]
async fn emergency_stop_is_never_blocked() {
    // Normal case: recorded with the human who pressed it.
    let e = env().await;
    let (owner, session, token) = e.locked_owner().await;
    let receipt = e
        .svc
        .record_emergency_stop(Some(&session), "runaway agent")
        .await;
    assert_eq!(receipt.decision, Decision::Allow);
    let rec = receipt.recorded.unwrap();
    assert_eq!(
        (rec.action.as_str(), rec.actor.id()),
        ("emergency.stop", Some(owner.id.to_string().as_str()))
    );

    // From the lock screen, with no session at all.
    let receipt = e
        .svc
        .record_emergency_stop(None, "stop from lock screen")
        .await;
    assert_eq!(receipt.decision, Decision::Allow);
    assert_eq!(receipt.recorded.unwrap().actor.kind(), ActorKind::System);

    // A viewer limited to no company, hours after signing in, session revoked: still allowed.
    let viewer = e
        .add_user(
            &session.actor(),
            "Vic",
            Role::Viewer,
            CompanyScope::only([]),
        )
        .await;
    let (vs, _) = e.login(&viewer).await;
    e.svc
        .revoke_user_sessions(&session.actor(), viewer.id)
        .await
        .unwrap();
    assert_eq!(
        e.svc
            .authorize(&vs.actor(), Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    e.svc
        .require(&vs.actor(), Action::EmergencyStop, &Resource::App)
        .await
        .unwrap();
    assert_eq!(
        e.svc
            .record_emergency_stop(Some(&vs), "viewer stop")
            .await
            .decision,
        Decision::Allow
    );
    // The same viewer cannot resume, and neither can an AI employee.
    assert!(
        e.svc
            .require(&vs.actor(), Action::EmergencyResume, &Resource::App)
            .await
            .is_err()
    );
    assert!(matches!(
        e.svc
            .require(
                &Actor::Employee(EmployeeId::new()),
                Action::EmergencyResume,
                &Resource::App
            )
            .await,
        Err(SecurityError::Denied(_))
    ));
    // The owner can, inside the re-authentication window.
    e.svc
        .require(&session.actor(), Action::EmergencyResume, &Resource::App)
        .await
        .unwrap();
    e.clock.advance_secs(400);
    let later = e.authority.authenticate(&token).await.unwrap();
    assert!(matches!(
        e.svc
            .require(&later.actor(), Action::EmergencyResume, &Resource::App)
            .await,
        Err(SecurityError::RequiresReauth)
    ));
    assert_eq!(
        e.svc
            .authorize(&later.actor(), Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );

    // The database is gone: the decision is still Allow, the missing audit entry is reported.
    e.db.close().await;
    assert_eq!(
        e.svc
            .authorize(&later.actor(), Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    assert_eq!(
        e.svc
            .authorize(&Actor::System, Action::EmergencyStop, &Resource::App)
            .await
            .unwrap(),
        Decision::Allow
    );
    let receipt = e.svc.record_emergency_stop(Some(&later), "db down").await;
    assert_eq!(receipt.decision, Decision::Allow);
    assert!(receipt.recorded.is_none());
    assert!(receipt.audit_error.is_some());
    // Everything else fails closed without the database.
    assert!(
        e.svc
            .authorize(&later.actor(), Action::TaskView, &Resource::App)
            .await
            .is_err()
    );

    // The key store is down: same story.
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let svc = SecurityService::for_tests(
        db,
        e.bus.clone(),
        Arc::new(BrokenKeys),
        Arc::new(e.clock.clone()),
    );
    let receipt = svc.record_emergency_stop(None, "keys down").await;
    assert_eq!(receipt.decision, Decision::Allow);
    assert!(
        receipt
            .audit_error
            .unwrap()
            .contains("credential manager unavailable")
    );
    // While an ordinary sensitive action is refused when it cannot be audited.
    let authority = svc.take_session_authority().unwrap();
    assert!(matches!(
        authority.bootstrap_owner("Olivia", None).await,
        Err(SecurityError::KeyStore(_))
    ));
}

/// A file-backed database in WAL mode with the production pool (eight
/// connections): the in-memory test database has a single connection and
/// cannot show write contention.
async fn file_env() -> (tempfile::TempDir, aai_storage::Db, SecurityService) {
    let dir = tempfile::tempdir().unwrap();
    let db = aai_storage::Db::open(&dir.path().join("audit.db"))
        .await
        .unwrap();
    let svc = SecurityService::for_tests(
        db.clone(),
        aai_core::EventBus::new(256),
        Arc::new(crate::keys::MemoryKeyProvider::new()),
        Arc::new(crate::clock::ManualClock::new(super::t0())),
    );
    sqlx::query("CREATE TABLE contention (id INTEGER PRIMARY KEY, v TEXT NOT NULL)")
        .execute(db.pool())
        .await
        .unwrap();
    (dir, db, svc)
}

/// Other writers committing on other connections while entries are appended.
/// Each one reads before it writes, like the domain services do.
fn spawn_contention(db: &aai_storage::Db, n: usize) -> Vec<tokio::task::JoinHandle<()>> {
    (0..n)
        .map(|i| {
            let pool = db.pool().clone();
            tokio::spawn(async move {
                for j in 0..5 {
                    let _ = sqlx::query("INSERT INTO contention (v) VALUES (?)")
                        .bind(format!("{i}-{j}"))
                        .execute(&pool)
                        .await;
                    tokio::task::yield_now().await;
                }
            })
        })
        .collect()
}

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
