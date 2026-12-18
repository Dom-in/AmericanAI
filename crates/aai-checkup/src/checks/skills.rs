//! Installed skill packages: integrity, signatures, scanner findings, broad
//! filesystem grants and versions waiting for review.

use super::Ctx;
use crate::error::{CheckResult, parse_json};
use crate::finding::{Finding, Fix, FixAction, Severity, Subject};
use crate::paths::broad_root;
use crate::{ids, sql};
use aai_skills::{Permissions, ScanReport, SignatureRecord, SignatureState, VersionState};

fn state_str(s: VersionState) -> CheckResult<String> {
    match serde_json::to_value(s) {
        Ok(serde_json::Value::String(v)) => Ok(v),
        _ => Err(crate::error::CheckError::Corrupt(format!(
            "skill version state {s:?} has no text form"
        ))),
    }
}

fn package(id: &str, name: &str) -> Subject {
    Subject::new("skill_package", id, Some(name.to_string()))
}

fn disable(id: &str) -> Fix {
    Fix::new(
        "Switch the package off",
        FixAction::DisableSkillPackage {
            package_id: id.to_string(),
        },
    )
}

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();

    let quarantined: Vec<(String, String, String, Option<String>, bool, bool)> =
        sqlx::query_as(sql::SKILL_QUARANTINED)
            .bind(state_str(VersionState::Quarantined)?)
            .fetch_all(cx.pool)
            .await?;
    for (id, name, version, reason, enabled, active) in quarantined {
        let mut f = Finding::new(
            ids::SKILL_QUARANTINED,
            Severity::High,
            format!("{name} {version} was changed on disk after you approved it"),
        )
        .explain(
            "The files of this skill package no longer match what you reviewed, so AmericanAI \
             quarantined it and will not give it to employees. Something modified the skills \
             folder. Uninstall the package or reinstall it from a source you trust.",
        )
        .about(package(&id, &name))
        .detail(format!(
            "{} version; package {}",
            if active { "active" } else { "inactive" },
            if enabled {
                "switched on"
            } else {
                "switched off"
            }
        ));
        if let Some(reason) = reason {
            f = f.detail(format!("reason: {}", super::short(&reason, 200)));
        }
        out.push(if enabled { f.fix(disable(&id)) } else { f });
    }

    type Row = (String, String, String, String, String, Option<String>);
    let active: Vec<Row> = sqlx::query_as(sql::SKILL_ACTIVE_THIRD_PARTY)
        .bind(state_str(VersionState::Approved)?)
        .fetch_all(cx.pool)
        .await?;
    for (id, name, version, signature, scan, granted) in active {
        let key = format!("{id} {version}");
        let signature: SignatureRecord =
            parse_json("signature of skill package", &key, &signature)?;
        if let SignatureState::Invalid { reason } = &signature.state {
            out.push(
                Finding::new(
                    ids::SKILL_BAD_SIGNATURE,
                    Severity::Warn,
                    format!("{name} has a signature that does not check out"),
                )
                .explain(
                    "The package carries a publisher signature, but it does not match its \
                     contents. It may have been modified after the publisher signed it.",
                )
                .about(package(&id, &name))
                .detail(format!("version {version}: {}", super::short(reason, 200)))
                .fix(disable(&id)),
            );
        }
        let scan: ScanReport = parse_json("scan report of skill package", &key, &scan)?;
        let serious = scan.serious().count();
        if serious > 0 {
            out.push(
                Finding::new(
                    ids::SKILL_SERIOUS_SCAN,
                    Severity::Warn,
                    format!("{name} is in use despite serious scanner findings"),
                )
                .explain(
                    "When this version was reviewed, the scanner flagged content at high or \
                     critical severity and it was approved anyway. If that was not deliberate, \
                     switch the package off and review it again.",
                )
                .about(package(&id, &name))
                .detail(format!("version {version}: {serious} serious finding(s)"))
                .fix(disable(&id)),
            );
        }
        let Some(granted) = granted else { continue };
        let granted: Permissions =
            parse_json("granted permissions of skill package", &key, &granted)?;
        for scope in &granted.filesystem {
            if let Some(kind) = broad_root(&scope.path, cx.home) {
                out.push(
                    Finding::new(
                        ids::SKILL_BROAD_FILESYSTEM,
                        Severity::High,
                        format!("{name} was granted {}", kind.describe()),
                    )
                    .explain(
                        "A skill's filesystem permission should name a project folder. This one \
                         covers far more, so a mistaken or malicious instruction could touch \
                         documents, keys or other programs' data.",
                    )
                    .about(package(&id, &name))
                    .detail(format!(
                        "version {version}: {:?} access to {}",
                        scope.access, scope.path
                    ))
                    .fix(disable(&id)),
                );
            }
        }
    }

    let (pending, oldest): (i64, Option<String>) = sqlx::query_as(sql::SKILL_PENDING_COUNT)
        .bind(state_str(VersionState::PendingReview)?)
        .fetch_one(cx.pool)
        .await?;
    if pending > 0 {
        let mut f = Finding::new(
            ids::SKILL_AWAITING_REVIEW,
            Severity::Info,
            format!("{pending} skill version(s) are waiting for your review"),
        )
        .explain("Employees cannot use them until you approve or reject them.")
        .fix(Fix::open("Review skills", "/skills"));
        if let Some(at) = oldest {
            f = f.detail(format!("oldest waiting since {at}"));
        }
        out.push(f);
    }
    Ok(out)
}
