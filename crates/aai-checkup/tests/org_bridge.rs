mod common;

use aai_bridge::grants::{FileGrant, GrantSet};
use aai_checkup::{FixAction, Severity, ids};
use aai_core::{ApprovalPolicy, RiskLevel};
use aai_org::{CompanyPolicy, EmployeeProfile};
use chrono::Duration;
use common::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn policy(p: &CompanyPolicy) -> Value {
    serde_json::to_value(p).unwrap()
}

#[tokio::test]
async fn default_companies_and_employees_are_fine() {
    let db = db().await;
    healthy_baseline(&db).await;
    company(&db, "c1", "Acme", json!({}), None).await;
    employee(&db, "e1", "c1", "Ada", json!({}), "available").await;
    assert!(check(&db).await.all_clear());
}

#[tokio::test]
async fn full_access_is_high_with_shell_and_warn_without() {
    let db = db().await;
    healthy_baseline(&db).await;
    let full = CompanyPolicy {
        approval_policy: ApprovalPolicy::AllowWithinLimits,
        ..Default::default()
    };
    let no_shell = CompanyPolicy {
        allowed_tools: vec!["fs.read".into()],
        ..full.clone()
    };
    company(&db, "c1", "Acme", policy(&full), None).await;
    company(&db, "c2", "Beta", policy(&no_shell), None).await;
    let report = check(&db).await;
    let found = only(&report, ids::COMPANY_FULL_ACCESS);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].severity, Severity::High);
    assert_eq!(found[0].subject.as_ref().unwrap().id, "c1");
    assert_eq!(found[1].severity, Severity::Warn);
    assert_eq!(
        found[0].fix.as_ref().unwrap().action,
        FixAction::SetCompanyApprovalPolicy {
            company_id: "c1".into(),
            policy: ApprovalPolicy::AskForHighRisk
        }
    );
}

#[tokio::test]
async fn hiring_without_approval_is_reported_with_a_fix() {
    let db = db().await;
    healthy_baseline(&db).await;
    let p = CompanyPolicy {
        recruitment_requires_approval: false,
        ..Default::default()
    };
    company(&db, "c1", "Acme", policy(&p), None).await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::COMPANY_UNAPPROVED_HIRING]);
    assert_eq!(
        report.findings[0].fix.as_ref().unwrap().action,
        FixAction::RequireRecruitmentApproval {
            company_id: "c1".into()
        }
    );
}

#[tokio::test]
async fn employees_who_may_approve_critical_actions_are_reported_unless_retired() {
    let db = db().await;
    healthy_baseline(&db).await;
    company(&db, "c1", "Acme", json!({}), None).await;
    let critical = EmployeeProfile {
        decision_authority: RiskLevel::Critical,
        ..Default::default()
    };
    let high = EmployeeProfile {
        decision_authority: RiskLevel::High,
        ..Default::default()
    };
    let critical = serde_json::to_value(&critical).unwrap();
    employee(&db, "e1", "c1", "Ada", critical.clone(), "working").await;
    employee(
        &db,
        "e2",
        "c1",
        "Bob",
        serde_json::to_value(&high).unwrap(),
        "working",
    )
    .await;
    employee(&db, "e3", "c1", "Cy", critical, "retired").await;
    let report = check(&db).await;
    let found = only(&report, ids::EMPLOYEE_APPROVES_CRITICAL);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject.as_ref().unwrap().id, "e1");
    assert_eq!(
        found[0].fix.as_ref().unwrap().action,
        FixAction::SetEmployeeDecisionAuthority {
            employee_id: "e1".into(),
            level: RiskLevel::High
        }
    );
}

#[tokio::test]
async fn a_corrupt_profile_makes_the_group_could_not_check() {
    let db = db().await;
    healthy_baseline(&db).await;
    company(&db, "c1", "Acme", json!({}), None).await;
    employee(
        &db,
        "e1",
        "c1",
        "Ada",
        json!({"decision_authority": "godlike"}),
        "working",
    )
    .await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::ORG_COULD_NOT_CHECK]);
    assert!(
        report.findings[0]
            .explanation
            .contains("profile of employee e1")
    );
}

async fn peer(
    db: &aai_storage::Db,
    id: &str,
    grants: &GrantSet,
    status: &str,
    last_seen: Option<Duration>,
) {
    exec(
        db,
        "INSERT INTO bridge_peers (device_id, public_key, name, role, status, grants, paired_at, last_seen_at) VALUES (?, ?, ?, 'node', ?, ?, ?, ?)",
        &[
            json!(id),
            json!(format!("key-{id}")),
            json!(format!("Laptop {id}")),
            json!(status),
            json!(serde_json::to_string(grants).unwrap()),
            json!(ago(Duration::days(100))),
            last_seen.map_or(Value::Null, |d| json!(ago(d))),
        ],
    )
    .await;
}

fn files(root: &str, overwrite: bool) -> GrantSet {
    GrantSet {
        file_transfer: Some(FileGrant {
            root: PathBuf::from(root),
            max_file_bytes: 1 << 20,
            allow_overwrite: overwrite,
        }),
        ..GrantSet::default()
    }
}

#[tokio::test]
async fn bridge_file_grants_covering_a_drive_or_profile_are_high() {
    let db = db().await;
    healthy_baseline(&db).await;
    let recent = Some(Duration::hours(1));
    peer(&db, "d1", &files("C:\\", true), "active", recent).await;
    peer(
        &db,
        "d2",
        &files("C:\\Users\\owner", false),
        "active",
        recent,
    )
    .await;
    peer(
        &db,
        "d3",
        &files("C:\\Users\\owner\\BridgeDrop", false),
        "active",
        recent,
    )
    .await;
    peer(&db, "d4", &files("D:\\", false), "revoked", recent).await;
    let report = check(&db).await;
    let found = only(&report, ids::BRIDGE_BROAD_FILE_ROOT);
    assert_eq!(found.len(), 2, "{:#?}", report.findings);
    assert!(found[0].title.contains("a whole drive"));
    assert!(
        found[0]
            .details
            .iter()
            .any(|d| d.contains("replace existing files"))
    );
    assert!(found[1].title.contains("profile"));
    assert_eq!(
        found[1].fix.as_ref().unwrap().action,
        FixAction::RevokeBridgePeer {
            device_id: "d2".into()
        }
    );
    assert_eq!(found[1].severity, Severity::High);
}

#[tokio::test]
async fn dormant_devices_with_powers_are_reported() {
    let db = db().await;
    healthy_baseline(&db).await;
    let runner = GrantSet {
        run_tasks: true,
        ..GrantSet::default()
    };
    peer(&db, "old", &runner, "active", Some(Duration::days(45))).await;
    peer(&db, "never", &runner, "active", None).await;
    peer(&db, "fresh", &runner, "active", Some(Duration::days(2))).await;
    // Only resource reports: nothing to misuse.
    peer(
        &db,
        "quiet",
        &GrantSet::default(),
        "active",
        Some(Duration::days(300)),
    )
    .await;
    let report = check(&db).await;
    let found = only(&report, ids::BRIDGE_PEER_DORMANT);
    let subjects: Vec<_> = found
        .iter()
        .map(|f| f.subject.as_ref().unwrap().id.as_str())
        .collect();
    assert_eq!(subjects, vec!["never", "old"]);
    assert!(found[0].details[0].starts_with("paired and never seen since"));
    assert!(found[1].title.contains("45 days"));
    assert!(found[1].explanation.contains("run tasks"));
}
