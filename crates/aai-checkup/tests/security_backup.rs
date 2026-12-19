mod common;

use aai_checkup::{CheckStatus, FindingKind, FixAction, Severity, ids};
use aai_core::ApprovalPolicy;
use aai_security::{EgressDefault, PackageInstallPolicy, SecurityPolicy};
use chrono::Duration;
use common::*;
use serde_json::json;

#[tokio::test]
async fn a_fresh_install_has_no_lock_and_no_backup_and_every_group_runs() {
    let db = db().await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::NO_BACKUP, ids::APP_LOCK_OFF]);
    assert_eq!(report.worst(), Some(Severity::High));
    assert_eq!(report.checks.len(), 8);
    assert!(
        report
            .checks
            .iter()
            .all(|c| matches!(c.status, CheckStatus::Ran { .. })),
        "{:?}",
        report.checks
    );
    let lock = only(&report, ids::APP_LOCK_OFF)[0];
    assert!(lock.explanation.contains("never been set up"));
    assert_eq!(
        lock.fix.as_ref().unwrap().action,
        FixAction::OpenScreen {
            route: "/settings".into()
        }
    );
    let backup = only(&report, ids::NO_BACKUP)[0];
    assert_eq!(backup.fix.as_ref().unwrap().action, FixAction::BackUpNow);
}

#[tokio::test]
async fn a_locked_install_with_a_recent_backup_is_all_clear() {
    let db = db().await;
    healthy_baseline(&db).await;
    let report = check(&db).await;
    assert!(report.all_clear(), "{:#?}", report.findings);
    assert_eq!(report.worst(), None);
}

#[tokio::test]
async fn lock_turned_off_is_reported() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO security_state (id, auth_mode, updated_at) VALUES (1, 'unlocked', ?)",
        &[json!(ago(Duration::days(1)))],
    )
    .await;
    let report = check(&db).await;
    let f = only(&report, ids::APP_LOCK_OFF);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].severity, Severity::Warn);
    assert!(f[0].explanation.starts_with("The app lock is off."));
}

async fn audit_row(db: &aai_storage::Db, seq: i64, action: &str) {
    exec(
        db,
        "INSERT INTO security_audit (seq, id, at, actor_kind, action, resource_kind, outcome, details, prev_hash, hash, key_id, mac)
         VALUES (?, ?, ?, 'system', ?, 'audit', 'failed', '{}', ?, ?, 'k1', 'mac')",
        &[
            json!(seq),
            json!(format!("audit-{seq}")),
            json!(ago(Duration::hours(10 - seq))),
            json!(action),
            json!(format!("prev-{seq}")),
            json!(format!("hash-{seq}")),
        ],
    )
    .await;
}

#[tokio::test]
async fn audit_gap_and_tamper_markers_are_high() {
    let db = db().await;
    healthy_baseline(&db).await;
    audit_row(&db, 1, "approval.decided").await;
    audit_row(&db, 2, aai_security::audit::GAP_ACTION).await;
    audit_row(&db, 3, aai_security::audit::GAP_ACTION).await;
    audit_row(&db, 4, aai_security::audit::TAMPER_ACTION).await;
    let report = check(&db).await;
    assert_eq!(
        ids(&report),
        vec![ids::AUDIT_RECORDS_LOST, ids::AUDIT_TAMPER_DETECTED]
    );
    let lost = only(&report, ids::AUDIT_RECORDS_LOST)[0];
    assert_eq!(lost.severity, Severity::High);
    assert_eq!(lost.details[0], "2 marker(s) in the trail");
    let tamper = only(&report, ids::AUDIT_TAMPER_DETECTED)[0];
    assert_eq!(tamper.details[0], "1 marker(s) in the trail");
}

async fn store_policy(db: &aai_storage::Db, version: i64, policy: &str) {
    exec(
        db,
        "INSERT INTO security_policy_versions (version, policy, changed_by_kind, changed_at, reason) VALUES (?, ?, 'human', ?, 'test')",
        &[json!(version), json!(policy), json!(ago(Duration::days(1)))],
    )
    .await;
}

#[tokio::test]
async fn permissive_security_policy_settings_are_reported_from_the_latest_version() {
    let db = db().await;
    healthy_baseline(&db).await;
    let mut loose = SecurityPolicy::default();
    loose.network_egress.default = EgressDefault::AllowAll;
    loose.default_approval_policy = ApprovalPolicy::AllowWithinLimits;
    loose.package_install = PackageInstallPolicy::AllowVerified;
    // Version 1 is loose, version 2 (the one in force) is the default.
    store_policy(&db, 1, &serde_json::to_string(&loose).unwrap()).await;
    store_policy(
        &db,
        2,
        &serde_json::to_string(&SecurityPolicy::default()).unwrap(),
    )
    .await;
    assert!(check(&db).await.all_clear());

    store_policy(&db, 3, &serde_json::to_string(&loose).unwrap()).await;
    let report = check(&db).await;
    assert_eq!(
        ids(&report),
        vec![
            ids::EGRESS_ALLOW_ALL,
            ids::DEFAULT_POLICY_PERMISSIVE,
            ids::PACKAGES_INSTALL_UNASKED
        ]
    );
    assert!(report.findings[0].details[0].contains("version 3"));
}

#[tokio::test]
async fn an_unreadable_policy_is_could_not_check_and_other_groups_still_run() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO security_state (id, auth_mode, updated_at) VALUES (1, 'unlocked', ?)",
        &[json!(ago(Duration::days(1)))],
    )
    .await;
    store_policy(&db, 1, "{\"not\": \"a policy\"}").await;
    let report = check(&db).await;
    let cnc = only(&report, ids::SEC_COULD_NOT_CHECK);
    assert_eq!(cnc.len(), 1);
    assert_eq!(cnc[0].kind, FindingKind::CouldNotCheck);
    assert!(cnc[0].explanation.starts_with("could not check: "));
    assert!(cnc[0].explanation.contains("security policy version 1"));
    // The group's partial results are not shown as if complete.
    assert!(only(&report, ids::APP_LOCK_OFF).is_empty());
    // The backup group still ran.
    assert_eq!(only(&report, ids::NO_BACKUP).len(), 1);
    assert!(!report.all_clear());
    let sec = report.checks.iter().find(|c| c.group == "AAI-SEC").unwrap();
    assert!(matches!(sec.status, CheckStatus::CouldNotCheck { .. }));
}

#[tokio::test]
async fn an_old_backup_is_a_warning() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO security_state (id, auth_mode, updated_at) VALUES (1, 'locked', ?)",
        &[json!(ago(Duration::days(1)))],
    )
    .await;
    backup(&db, "b-old", "completed", Duration::days(10)).await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::BACKUP_OLD]);
    let f = &report.findings[0];
    assert!(f.explanation.contains("10 days ago"), "{}", f.explanation);
    assert!(f.details[0].contains("b-old"));
}

#[tokio::test]
async fn a_failed_latest_attempt_is_reported_next_to_the_good_one() {
    let db = db().await;
    healthy_baseline(&db).await;
    backup(&db, "b-bad", "failed", Duration::minutes(5)).await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::BACKUP_LAST_FAILED]);

    // A failure followed by a success is history, not a finding.
    backup(&db, "b-new", "completed", Duration::minutes(1)).await;
    assert!(check(&db).await.all_clear());
}

#[tokio::test]
async fn only_failed_backups_means_no_backup() {
    let db = db().await;
    exec(
        &db,
        "INSERT INTO security_state (id, auth_mode, updated_at) VALUES (1, 'locked', ?)",
        &[json!(ago(Duration::days(1)))],
    )
    .await;
    backup(&db, "b-bad", "failed", Duration::days(2)).await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::NO_BACKUP, ids::BACKUP_LAST_FAILED]);
}
