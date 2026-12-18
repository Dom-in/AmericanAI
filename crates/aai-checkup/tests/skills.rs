//! Skill packages.
mod common;

use aai_checkup::{FixAction, Severity, ids};
use aai_skills::{
    FsAccess, FsScope, Permissions, ScanReport, Severity as ScanSeverity, SignatureRecord,
    SignatureState, VersionState,
};
use chrono::Duration;
use common::*;
use serde_json::{Value, json};

fn text<T: serde::Serialize>(v: T) -> String {
    match serde_json::to_value(v).unwrap() {
        Value::String(s) => s,
        other => other.to_string(),
    }
}

struct Version {
    state: VersionState,
    signature: SignatureRecord,
    scan: ScanReport,
    granted: Option<Permissions>,
}

fn approved() -> Version {
    Version {
        state: VersionState::Approved,
        signature: SignatureRecord::unsigned(),
        scan: ScanReport::empty(),
        granted: Some(Permissions::none()),
    }
}

async fn package(db: &aai_storage::Db, id: &str, first_party: bool, enabled: bool, v: Version) {
    exec(
        db,
        "INSERT INTO skill_packages (id, name, publisher, active_version, enabled, first_party, created_at, updated_at)
         VALUES (?, ?, 'someone', '1.0.0', ?, ?, ?, ?)",
        &[
            json!(id),
            json!(format!("Package {id}")),
            json!(enabled),
            json!(first_party),
            json!(ago(Duration::days(3))),
            json!(ago(Duration::days(3))),
        ],
    )
    .await;
    exec(
        db,
        "INSERT INTO skill_package_versions (package_id, version, state, manifest, origin, install_dir, content_hash, files,
                                             requested, granted, scan, signature, state_reason, created_at, updated_at)
         VALUES (?, '1.0.0', ?, '{}', 'folder', 'x', 'hash', '[]', '{}', ?, ?, ?, ?, ?, ?)",
        &[
            json!(id),
            json!(text(v.state)),
            v.granted.map_or(Value::Null, |g| json!(serde_json::to_string(&g).unwrap())),
            json!(serde_json::to_string(&v.scan).unwrap()),
            json!(serde_json::to_string(&v.signature).unwrap()),
            if v.state == VersionState::Quarantined {
                json!("SKILL.md no longer matches the approved hash")
            } else {
                Value::Null
            },
            json!(ago(Duration::days(3))),
            json!(ago(Duration::days(2))),
        ],
    )
    .await;
}

#[tokio::test]
async fn a_plain_approved_skill_is_fine() {
    let db = db().await;
    healthy_baseline(&db).await;
    package(&db, "p.ok", false, true, approved()).await;
    assert!(check(&db).await.all_clear());
}

#[tokio::test]
async fn quarantined_versions_are_high_and_offer_to_switch_the_package_off() {
    let db = db().await;
    healthy_baseline(&db).await;
    let q = || Version {
        state: VersionState::Quarantined,
        ..approved()
    };
    package(&db, "p.on", false, true, q()).await;
    package(&db, "p.off", false, false, q()).await;
    let report = check(&db).await;
    let found = only(&report, ids::SKILL_QUARANTINED);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|f| f.severity == Severity::High));
    let off = found
        .iter()
        .find(|f| f.subject.as_ref().unwrap().id == "p.off")
        .unwrap();
    assert!(off.fix.is_none(), "already switched off: nothing to fix");
    let on = found
        .iter()
        .find(|f| f.subject.as_ref().unwrap().id == "p.on")
        .unwrap();
    assert_eq!(
        on.fix.as_ref().unwrap().action,
        FixAction::DisableSkillPackage {
            package_id: "p.on".into()
        }
    );
    assert!(on.details.iter().any(|d| d.contains("approved hash")));
}

#[tokio::test]
async fn bad_signatures_serious_scans_and_broad_grants_are_reported() {
    let db = db().await;
    healthy_baseline(&db).await;
    let mut bad_sig = approved();
    bad_sig.signature.state = SignatureState::Invalid {
        reason: "the signature does not match the package contents".into(),
    };
    package(&db, "p.sig", false, true, bad_sig).await;

    let mut scary = approved();
    scary.scan.findings.push(aai_skills::Finding::new(
        ScanSeverity::High,
        aai_skills::FindingKind::PromptInjection,
        Some("SKILL.md"),
        "asks the agent to ignore its instructions",
    ));
    scary.scan.findings.push(aai_skills::Finding::new(
        ScanSeverity::Low,
        aai_skills::FindingKind::HiddenFile,
        Some(".x"),
        "hidden file",
    ));
    package(&db, "p.scan", false, true, scary).await;

    let mut broad = approved();
    let mut perms = Permissions::none();
    perms.filesystem.insert(FsScope {
        path: "C:\\".into(),
        access: FsAccess::Write,
    });
    perms.filesystem.insert(FsScope {
        path: "workspace/docs".into(),
        access: FsAccess::Read,
    });
    broad.granted = Some(perms);
    package(&db, "p.fs", false, true, broad).await;

    // First-party and switched-off packages are not judged here.
    let mut builtin = approved();
    builtin.signature.state = SignatureState::Invalid { reason: "x".into() };
    package(&db, "p.builtin", true, true, builtin).await;

    let report = check(&db).await;
    assert_eq!(
        ids(&report),
        vec![
            ids::SKILL_BROAD_FILESYSTEM,
            ids::SKILL_BAD_SIGNATURE,
            ids::SKILL_SERIOUS_SCAN
        ]
    );
    assert!(report.findings[0].title.contains("a whole drive"));
    assert_eq!(report.findings[0].severity, Severity::High);
    assert!(report.findings[2].details[0].contains("1 serious finding"));
}

#[tokio::test]
async fn versions_waiting_for_review_are_information() {
    let db = db().await;
    healthy_baseline(&db).await;
    let pending = Version {
        state: VersionState::PendingReview,
        granted: None,
        ..approved()
    };
    package(&db, "p.new", false, true, pending).await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::SKILL_AWAITING_REVIEW]);
    assert_eq!(report.findings[0].severity, Severity::Info);
    assert!(report.findings[0].title.starts_with("1 skill version"));
}

#[tokio::test]
async fn an_unreadable_scan_report_is_could_not_check() {
    let db = db().await;
    healthy_baseline(&db).await;
    package(&db, "p.bad", false, true, approved()).await;
    exec(
        &db,
        "UPDATE skill_package_versions SET scan = 'garbage'",
        &[],
    )
    .await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::SKL_COULD_NOT_CHECK]);
    assert!(
        report.findings[0]
            .explanation
            .contains("scan report of skill package p.bad 1.0.0")
    );
}
