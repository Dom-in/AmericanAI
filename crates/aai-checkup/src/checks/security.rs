//! App lock, audit trail markers and the installation's security policy.

use super::Ctx;
use crate::error::{CheckError, CheckResult, parse_json};
use crate::finding::{Finding, Fix, Severity};
use crate::{ids, sql};
use aai_core::ApprovalPolicy;
use aai_security::audit::{GAP_ACTION, TAMPER_ACTION};
use aai_security::{AuthMode, EgressDefault, PackageInstallPolicy, SecurityPolicy};

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();
    app_lock(cx, &mut out).await?;
    audit_markers(cx, &mut out).await?;
    policy(cx, &mut out).await?;
    Ok(out)
}

async fn app_lock(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let mode: Option<(String,)> = sqlx::query_as(sql::AUTH_MODE)
        .fetch_optional(cx.pool)
        .await?;
    let mode = match mode {
        Some((raw,)) => Some(
            serde_json::from_value::<AuthMode>(serde_json::Value::String(raw.clone()))
                .map_err(|_| CheckError::Corrupt(format!("unknown app lock mode {raw:?}")))?,
        ),
        None => None,
    };
    let state = match mode {
        Some(AuthMode::Locked) => return Ok(()),
        Some(AuthMode::Unlocked) => "The app lock is off.",
        None => "The app lock has never been set up.",
    };
    out.push(
        Finding::new(
            ids::APP_LOCK_OFF,
            Severity::Warn,
            "Anyone who can open the app is the owner",
        )
        .explain(format!(
            "{state} Whoever can use this Windows account can open AmericanAI and approve \
                 actions, change settings and read every company's work without a password. \
                 Turn on the app lock to require a password or PIN."
        ))
        .fix(Fix::open("Set up the app lock", "/settings")),
    );
    Ok(())
}

async fn audit_markers(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    for (action, id, title, text) in [
        (
            GAP_ACTION,
            ids::AUDIT_RECORDS_LOST,
            "Some audit entries could not be written",
            "The audit trail contains markers where entries were lost because they could not be \
             saved (for example a full or failing disk). The trail is still unbroken, but those \
             actions are not recorded. Check free disk space and the Audit Log screen.",
        ),
        (
            TAMPER_ACTION,
            ids::AUDIT_TAMPER_DETECTED,
            "The audit trail recorded signs of tampering",
            "AmericanAI once found audit entries removed or replaced and recorded that it did. \
             Someone with access to the data folder may have edited the database. Open the Audit \
             Log, verify the trail, and restore from a backup you trust if needed.",
        ),
    ] {
        let (count, first, last): (i64, Option<String>, Option<String>) =
            sqlx::query_as(sql::AUDIT_ACTION_COUNT)
                .bind(action)
                .fetch_one(cx.pool)
                .await?;
        if count == 0 {
            continue;
        }
        let mut f = Finding::new(id, Severity::High, title)
            .explain(text)
            .detail(format!("{count} marker(s) in the trail"))
            .fix(Fix::open("Open the audit log", "/audit"));
        if let (Some(first), Some(last)) = (first, last) {
            f = f.detail(format!("first {first}, latest {last}"));
        }
        out.push(f);
    }
    Ok(())
}

async fn policy(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let row: Option<(i64, String)> = sqlx::query_as(sql::LATEST_SECURITY_POLICY)
        .fetch_optional(cx.pool)
        .await?;
    // No stored version means the built-in default is in force.
    let (version, policy) = match row {
        Some((v, raw)) => (
            v,
            parse_json::<SecurityPolicy>("security policy version", &v.to_string(), &raw)?,
        ),
        None => (0, SecurityPolicy::default()),
    };
    let version_line = if version == 0 {
        "built-in default policy".to_string()
    } else {
        format!("security policy version {version}")
    };
    if policy.network_egress.default == EgressDefault::AllowAll {
        out.push(
            Finding::new(
                ids::EGRESS_ALLOW_ALL,
                Severity::Warn,
                "Employees may reach any website without asking",
            )
            .explain(
                "The network setting lets tools contact any public host. A model that reads a \
                     malicious page could send your data anywhere. Prefer asking before unlisted \
                     hosts and keep a short allow-list.",
            )
            .detail(version_line.clone())
            .fix(Fix::open("Review network access", "/settings")),
        );
    }
    if policy.default_approval_policy == ApprovalPolicy::AllowWithinLimits {
        out.push(
            Finding::new(
                ids::DEFAULT_POLICY_PERMISSIVE,
                Severity::Warn,
                "New companies start with full access",
            )
            .explain(
                "Companies that do not set their own approval policy let employees run everything \
                 except critical actions without asking you. The recommended default is to ask \
                 before high-risk actions.",
            )
            .detail(version_line.clone())
            .fix(Fix::open("Review the default approval policy", "/settings")),
        );
    }
    if policy.package_install == PackageInstallPolicy::AllowVerified {
        out.push(
            Finding::new(
                ids::PACKAGES_INSTALL_UNASKED,
                Severity::Info,
                "Verified packages install without asking",
            )
            .explain(
                "Packages that pass the scanner and come from a trusted source are installed \
                 without your decision. The scanner is heuristic; asking every time is safer.",
            )
            .detail(version_line)
            .fix(Fix::open("Review package installs", "/settings")),
        );
    }
    Ok(())
}
