//! Security policy settings: the document, its validation and its versioned store.
//!
//! Changing the policy goes through [`crate::SecurityService::set_policy`],
//! which authorises the actor and audits the change. This module only holds
//! the data and the append-only table.

use crate::actor::{ActorKind, ActorRef};
use crate::authz::Action;
use crate::error::{SecurityError, SecurityResult};
use crate::roles::Role;
use aai_core::{ApprovalPolicy, RiskLevel};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use std::collections::BTreeSet;

/// Who must approve a request of one risk level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiskRequirement {
    /// Lowest role that may approve. The permission matrix still applies: this
    /// can only make approval stricter.
    pub min_approver_role: Role,
    /// Approving needs a recent password check.
    pub require_reauth: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiskRequirements {
    pub low: RiskRequirement,
    pub medium: RiskRequirement,
    pub high: RiskRequirement,
    pub critical: RiskRequirement,
}

impl RiskRequirements {
    pub fn for_level(&self, risk: RiskLevel) -> RiskRequirement {
        match risk {
            RiskLevel::Low => self.low,
            RiskLevel::Medium => self.medium,
            RiskLevel::High => self.high,
            RiskLevel::Critical => self.critical,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionPolicy {
    /// A session unused for this long expires.
    pub idle_timeout_secs: u64,
    /// A session expires this long after login, used or not.
    pub absolute_timeout_secs: u64,
    /// How long a password check counts for the most sensitive actions.
    pub reauth_window_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockoutPolicy {
    /// Consecutive failures tolerated before the first lock.
    pub max_attempts: u32,
    /// First lock duration; doubles with every further failure.
    pub base_lock_secs: u64,
    /// Upper bound of a single lock.
    pub max_lock_secs: u64,
}

impl LockoutPolicy {
    /// Lock duration after `failures` consecutive failures; `None` below the threshold.
    pub fn lock_secs(&self, failures: u32) -> Option<u64> {
        if failures < self.max_attempts {
            return None;
        }
        let doublings = (failures - self.max_attempts).min(32);
        Some(
            self.base_lock_secs
                .saturating_mul(1u64 << doublings)
                .min(self.max_lock_secs),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentAutonomy {
    /// AI employees may propose tasks on their own initiative.
    pub may_propose_tasks: bool,
    /// AI employees may propose hiring (always subject to `aai-org` approval rules).
    pub may_propose_recruitment: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EgressDefault {
    /// No outbound network access for tools.
    DenyAll,
    /// Only hosts on the allow-list.
    AllowListedOnly,
    /// Allow-listed hosts run; any other host needs human approval.
    AskForUnlisted,
    /// Any public host (private-network protections of the tools still apply).
    AllowAll,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressPolicy {
    pub default: EgressDefault,
    /// Host names (no scheme, no port, no path), lower case. A leading `*.`
    /// is passed through for the consumer to interpret as "any subdomain".
    pub allowed_hosts: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageInstallPolicy {
    /// Nobody installs packages or MCP servers until the policy is changed.
    Deny,
    /// Every install needs a human decision.
    RequireApproval,
    /// Packages that pass the scanner and come from a trusted source install
    /// without asking; everything else needs a human decision.
    AllowVerified,
}

/// The security policy of this installation.
///
/// `deny_unknown_fields` everywhere: a payload cannot smuggle in extra fields
/// (such as a claimed author), and a typo is an error rather than a silently
/// ignored setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecurityPolicy {
    /// Approval policy for companies that do not set their own.
    pub default_approval_policy: ApprovalPolicy,
    /// Who must approve requests of each risk level.
    pub risk: RiskRequirements,
    /// Actions that need a recent password check, in addition to the ones the
    /// matrix always protects (`Action::always_requires_reauth`).
    pub reauth_actions: BTreeSet<Action>,
    pub session: SessionPolicy,
    pub lockout: LockoutPolicy,
    pub agents: AgentAutonomy,
    pub network_egress: EgressPolicy,
    pub package_install: PackageInstallPolicy,
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            default_approval_policy: ApprovalPolicy::AskForHighRisk,
            risk: RiskRequirements {
                low: RiskRequirement {
                    min_approver_role: Role::Member,
                    require_reauth: false,
                },
                medium: RiskRequirement {
                    min_approver_role: Role::Member,
                    require_reauth: false,
                },
                high: RiskRequirement {
                    min_approver_role: Role::Manager,
                    require_reauth: false,
                },
                critical: RiskRequirement {
                    min_approver_role: Role::Admin,
                    require_reauth: true,
                },
            },
            reauth_actions: [
                Action::AccountManage,
                Action::EmergencyResume,
                Action::DevicePair,
                Action::AuditArchive,
            ]
            .into_iter()
            .collect(),
            session: SessionPolicy {
                idle_timeout_secs: 30 * 60,
                absolute_timeout_secs: 12 * 60 * 60,
                reauth_window_secs: 5 * 60,
            },
            lockout: LockoutPolicy {
                max_attempts: 5,
                base_lock_secs: 30,
                max_lock_secs: 15 * 60,
            },
            agents: AgentAutonomy {
                may_propose_tasks: true,
                may_propose_recruitment: true,
            },
            network_egress: EgressPolicy {
                default: EgressDefault::AskForUnlisted,
                allowed_hosts: BTreeSet::new(),
            },
            package_install: PackageInstallPolicy::RequireApproval,
        }
    }
}

const DAY: u64 = 24 * 60 * 60;

impl SecurityPolicy {
    /// Reject settings that would make the policy meaningless or unsafe.
    pub fn validate(&self) -> SecurityResult<()> {
        let bad = |m: String| Err(SecurityError::Invalid(m));
        let s = &self.session;
        if !(60..=30 * DAY).contains(&s.idle_timeout_secs) {
            return bad("session idle timeout must be between 1 minute and 30 days".into());
        }
        if s.absolute_timeout_secs < s.idle_timeout_secs || s.absolute_timeout_secs > 90 * DAY {
            return bad(
                "session absolute timeout must be at least the idle timeout and at most 90 days"
                    .into(),
            );
        }
        if !(30..=60 * 60).contains(&s.reauth_window_secs) {
            return bad("re-authentication window must be between 30 seconds and 1 hour".into());
        }
        let l = &self.lockout;
        if !(3..=20).contains(&l.max_attempts) {
            return bad("lockout threshold must be between 3 and 20 attempts".into());
        }
        if !(1..=60 * 60).contains(&l.base_lock_secs)
            || l.max_lock_secs < l.base_lock_secs
            || l.max_lock_secs > DAY
        {
            return bad("lockout durations must satisfy 1s <= base <= max <= 24h".into());
        }
        if self.risk.critical.min_approver_role < Role::Admin {
            return bad("critical approvals need at least an admin".into());
        }
        for (name, req) in [
            ("low", self.risk.low),
            ("medium", self.risk.medium),
            ("high", self.risk.high),
        ] {
            if req.min_approver_role < Role::Member {
                return bad(format!(
                    "{name}-risk approvals need at least a member; viewers never approve"
                ));
            }
        }
        if self.network_egress.allowed_hosts.len() > 1000 {
            return bad("at most 1000 allowed hosts".into());
        }
        for host in &self.network_egress.allowed_hosts {
            let ok = !host.is_empty()
                && host.len() <= 253
                && host.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '*')
                });
            if !ok {
                return bad(format!(
                    "allowed host {host:?} must be a lower-case host name without scheme, port or path"
                ));
            }
        }
        Ok(())
    }
}

/// One change between two policy documents, for the audit trail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PolicyChange {
    /// Dotted path of the changed setting, e.g. `session.idle_timeout_secs`.
    pub path: String,
    pub old: Value,
    pub new: Value,
}

/// Leaf-level differences between two policies.
pub fn diff(old: &SecurityPolicy, new: &SecurityPolicy) -> SecurityResult<Vec<PolicyChange>> {
    let mut out = Vec::new();
    diff_value(
        "",
        &serde_json::to_value(old)?,
        &serde_json::to_value(new)?,
        &mut out,
    );
    Ok(out)
}

fn diff_value(path: &str, old: &Value, new: &Value, out: &mut Vec<PolicyChange>) {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys {
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                diff_value(
                    &child,
                    a.get(k).unwrap_or(&Value::Null),
                    b.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        _ if old != new => out.push(PolicyChange {
            path: path.to_string(),
            old: old.clone(),
            new: new.clone(),
        }),
        _ => {}
    }
}

/// A stored policy version.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PolicyVersion {
    /// 0 is the built-in default that applies before any change.
    pub version: i64,
    pub policy: SecurityPolicy,
    pub changed_by: Option<ActorRef>,
    pub changed_at: Option<DateTime<Utc>>,
    pub reason: Option<String>,
}

/// Append-only store of policy versions (`security_policy_versions`).
#[derive(Clone)]
pub(crate) struct PolicyStore {
    pool: SqlitePool,
}

const COLS: &str = "version, policy, changed_by_kind, changed_by_id, changed_at, reason";

impl PolicyStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn current(&self) -> SecurityResult<PolicyVersion> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM security_policy_versions ORDER BY version DESC LIMIT 1"
        )))
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(r) => from_row(&r),
            None => Ok(PolicyVersion {
                version: 0,
                policy: SecurityPolicy::default(),
                changed_by: None,
                changed_at: None,
                reason: None,
            }),
        }
    }

    /// Newest first.
    pub(crate) async fn history(&self, limit: i64) -> SecurityResult<Vec<PolicyVersion>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM security_policy_versions ORDER BY version DESC LIMIT ?"
        )))
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// Insert version `expected_previous + 1`. Fails with `Conflict` when
    /// someone else changed the policy in the meantime.
    pub(crate) async fn insert(
        &self,
        expected_previous: i64,
        policy: &SecurityPolicy,
        by: &ActorRef,
        at: DateTime<Utc>,
        reason: &str,
    ) -> SecurityResult<i64> {
        let version = expected_previous + 1;
        let res = sqlx::query(
            "INSERT INTO security_policy_versions (version, policy, changed_by_kind, changed_by_id, changed_at, reason)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE (SELECT COALESCE(MAX(version), 0) FROM security_policy_versions) = ?7",
        )
        .bind(version)
        .bind(serde_json::to_string(policy)?)
        .bind(by.kind().as_str())
        .bind(by.id())
        .bind(ts(at))
        .bind(reason)
        .bind(expected_previous)
        .execute(&self.pool)
        .await?;
        if res.rows_affected() != 1 {
            return Err(SecurityError::Conflict(
                "the security policy was changed concurrently; reload and retry".into(),
            ));
        }
        Ok(version)
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> SecurityResult<PolicyVersion> {
    let kind: String = r.get("changed_by_kind");
    let kind = ActorKind::parse(&kind)
        .ok_or_else(|| StorageError::Corrupt(format!("policy author kind {kind:?}")))?;
    Ok(PolicyVersion {
        version: r.get("version"),
        policy: serde_json::from_str(r.get("policy"))?,
        changed_by: Some(ActorRef::from_stored(kind, r.get("changed_by_id"), None)),
        changed_at: Some(parse_ts(r.get("changed_at"))?),
        reason: r.get("reason"),
    })
}
