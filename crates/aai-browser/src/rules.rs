//! Domain allow/deny lists per scope.
//!
//! Rules exist at three levels: global, company and employee. The rules that
//! apply to a request are the union of the global rules, the rules of the
//! request's company and the rules of its employee.
//!
//! * A matching **deny** rule at any level refuses the host.
//! * If any applicable **allow** rule exists, the lists act as an allowlist:
//!   the host must match one of them.
//! * With no rules, every host is permitted (subject to the SSRF policy, which
//!   no rule can relax).

use crate::types::Scope;
use crate::{BrowserError, BrowserResult};
use aai_core::nethost::HostAllowlist;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleAction {
    Allow,
    Deny,
}

impl RuleAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

/// Which level a rule is attached to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "id")]
pub enum RuleScope {
    Global,
    Company(String),
    Employee(String),
}

impl RuleScope {
    fn parts(&self) -> (&'static str, &str) {
        match self {
            Self::Global => ("global", ""),
            Self::Company(id) => ("company", id),
            Self::Employee(id) => ("employee", id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainRule {
    pub id: String,
    pub scope: RuleScope,
    /// `example.com` (that host only) or `*.example.com` (any subdomain, not the apex).
    pub pattern: String,
    pub action: RuleAction,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
}

/// Normalise and validate a pattern.
pub fn normalize_pattern(pattern: &str) -> BrowserResult<String> {
    let p = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    let body = p.strip_prefix("*.").unwrap_or(&p);
    let ok = !body.is_empty()
        && body.split('.').all(|label| {
            !label.is_empty()
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        });
    if !ok {
        return Err(BrowserError::Invalid(format!(
            "domain pattern {pattern:?} must be 'host.name' or '*.host.name'"
        )));
    }
    Ok(p)
}

pub fn pattern_matches(pattern: &str, host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    match pattern.strip_prefix("*.") {
        Some(suffix) => {
            host.len() > suffix.len() + 1
                && host.ends_with(suffix)
                && host[..host.len() - suffix.len()].ends_with('.')
        }
        None => host == pattern,
    }
}

/// The rules applicable to one request, already filtered by scope.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DomainRuleSet {
    rules: Vec<DomainRule>,
    /// A further limit the caller imposes on this request (the network
    /// allowlist of third-party packages, see [`FetchRequest::confine_to`]):
    /// the host must also be on it. Checked on every hop.
    ///
    /// [`FetchRequest::confine_to`]: crate::FetchRequest::confine_to
    confinement: Option<HostAllowlist>,
}

impl DomainRuleSet {
    pub fn new(rules: Vec<DomainRule>) -> Self {
        Self {
            rules,
            confinement: None,
        }
    }

    /// These rules, with every host also required to be on `allowlist`
    /// (an empty list allows no host).
    pub fn confined(mut self, allowlist: HostAllowlist) -> Self {
        self.confinement = Some(allowlist);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.confinement.is_none()
    }

    /// `Ok(description)` when the host is permitted, `Err(DomainDenied)` otherwise.
    pub fn check(&self, host: &str) -> BrowserResult<String> {
        let confined = match &self.confinement {
            None => None,
            Some(list) => match list.check(host) {
                Ok(pattern) => Some(pattern),
                Err(why) => {
                    return Err(BrowserError::DomainDenied {
                        host: host.to_string(),
                        detail: format!("not on the network allowlist of this request: {why}"),
                    });
                }
            },
        };
        let detail = self.check_rules(host)?;
        Ok(match confined {
            Some(p) => format!("{detail}; network allowlist entry {p:?}"),
            None => detail,
        })
    }

    fn check_rules(&self, host: &str) -> BrowserResult<String> {
        if let Some(r) = self
            .rules
            .iter()
            .find(|r| r.action == RuleAction::Deny && pattern_matches(&r.pattern, host))
        {
            return Err(BrowserError::DomainDenied {
                host: host.to_string(),
                detail: format!("deny rule {:?} ({})", r.pattern, r.scope.parts().0),
            });
        }
        let mut allows = self
            .rules
            .iter()
            .filter(|r| r.action == RuleAction::Allow)
            .peekable();
        if allows.peek().is_none() {
            return Ok("no allowlist in effect".to_string());
        }
        match allows.find(|r| pattern_matches(&r.pattern, host)) {
            Some(r) => Ok(format!(
                "allow rule {:?} ({})",
                r.pattern,
                r.scope.parts().0
            )),
            None => Err(BrowserError::DomainDenied {
                host: host.to_string(),
                detail: "an allowlist is in effect and the host is not on it".to_string(),
            }),
        }
    }
}

#[derive(Clone)]
pub struct DomainRuleRepo {
    pool: SqlitePool,
}

impl DomainRuleRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Add a rule. Adding the same rule twice returns the existing one.
    pub async fn add(
        &self,
        scope: RuleScope,
        pattern: &str,
        action: RuleAction,
        created_by: &str,
    ) -> BrowserResult<DomainRule> {
        let pattern = normalize_pattern(pattern)?;
        let (kind, scope_id) = scope.parts();
        if kind != "global" && scope_id.trim().is_empty() {
            return Err(BrowserError::Invalid(
                "a company or employee rule needs a scope id".into(),
            ));
        }
        let rule = DomainRule {
            id: Uuid::now_v7().to_string(),
            scope: scope.clone(),
            pattern,
            action,
            created_by: created_by.to_string(),
            created_at: crate::types::now(),
        };
        let inserted = sqlx::query(
            "INSERT INTO browser_domain_rules (id, scope_kind, scope_id, pattern, action, created_by, created_at)
             VALUES (?,?,?,?,?,?,?) ON CONFLICT (scope_kind, scope_id, pattern, action) DO NOTHING",
        )
        .bind(&rule.id)
        .bind(kind)
        .bind(scope_id)
        .bind(&rule.pattern)
        .bind(action.as_str())
        .bind(&rule.created_by)
        .bind(ts(rule.created_at))
        .execute(&self.pool)
        .await?;
        if inserted.rows_affected() > 0 {
            return Ok(rule);
        }
        let row = sqlx::query(
            "SELECT id, scope_kind, scope_id, pattern, action, created_by, created_at FROM browser_domain_rules
             WHERE scope_kind=? AND scope_id=? AND pattern=? AND action=?",
        )
        .bind(kind)
        .bind(scope_id)
        .bind(&rule.pattern)
        .bind(action.as_str())
        .fetch_one(&self.pool)
        .await?;
        Ok(from_row(&row)?)
    }

    pub async fn remove(&self, id: &str) -> BrowserResult<bool> {
        let r = sqlx::query("DELETE FROM browser_domain_rules WHERE id=?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn list(&self) -> BrowserResult<Vec<DomainRule>> {
        let rows = sqlx::query(
            "SELECT id, scope_kind, scope_id, pattern, action, created_by, created_at FROM browser_domain_rules ORDER BY created_at, id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }

    /// Rules that apply to `scope`: global, plus its company's, plus its employee's.
    pub async fn applicable(&self, scope: &Scope) -> BrowserResult<DomainRuleSet> {
        let rows = sqlx::query(
            "SELECT id, scope_kind, scope_id, pattern, action, created_by, created_at FROM browser_domain_rules
             WHERE scope_kind='global'
                OR (scope_kind='company' AND scope_id=?)
                OR (scope_kind='employee' AND scope_id=?)
             ORDER BY created_at, id",
        )
        // An absent id binds NULL, which equals nothing.
        .bind(scope.company_id.as_deref())
        .bind(scope.employee_id.as_deref())
        .fetch_all(&self.pool)
        .await?;
        Ok(DomainRuleSet::new(
            rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?,
        ))
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<DomainRule, StorageError> {
    let kind: String = r.get("scope_kind");
    let scope_id: String = r.get("scope_id");
    let action: String = r.get("action");
    Ok(DomainRule {
        id: r.get("id"),
        scope: match kind.as_str() {
            "global" => RuleScope::Global,
            "company" => RuleScope::Company(scope_id),
            "employee" => RuleScope::Employee(scope_id),
            other => {
                return Err(StorageError::Corrupt(format!(
                    "domain rule scope {other:?}"
                )));
            }
        },
        pattern: r.get("pattern"),
        action: match action.as_str() {
            "allow" => RuleAction::Allow,
            "deny" => RuleAction::Deny,
            other => {
                return Err(StorageError::Corrupt(format!(
                    "domain rule action {other:?}"
                )));
            }
        },
        created_by: r.get("created_by"),
        created_at: parse_ts(r.get("created_at"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_storage::Db;

    #[test]
    fn patterns_match_exact_hosts_and_subdomains() {
        assert!(pattern_matches("example.com", "example.com"));
        assert!(pattern_matches("example.com", "EXAMPLE.com."));
        assert!(!pattern_matches("example.com", "www.example.com"));
        assert!(pattern_matches("*.example.com", "www.example.com"));
        assert!(pattern_matches("*.example.com", "a.b.example.com"));
        assert!(!pattern_matches("*.example.com", "example.com"));
        assert!(!pattern_matches("*.example.com", "notexample.com"));
        assert!(!pattern_matches("*.example.com", "evilexample.com"));
        assert!(!pattern_matches("example.com", "example.com.evil.net"));
    }

    #[test]
    fn invalid_patterns_are_rejected() {
        for bad in [
            "",
            "*.",
            "http://example.com",
            "exa mple.com",
            "a..b",
            "*.*.com",
            "example.com/path",
        ] {
            assert!(normalize_pattern(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            normalize_pattern(" *.Example.COM. ").unwrap(),
            "*.example.com"
        );
    }

    #[tokio::test]
    async fn scoped_rules_deny_and_allowlist() {
        let db = Db::open_in_memory().await.unwrap();
        let repo = DomainRuleRepo::new(db.pool().clone());
        repo.add(
            RuleScope::Global,
            "blocked.example",
            RuleAction::Deny,
            "user",
        )
        .await
        .unwrap();
        repo.add(
            RuleScope::Company("c1".into()),
            "docs.example",
            RuleAction::Allow,
            "user",
        )
        .await
        .unwrap();
        repo.add(
            RuleScope::Employee("e1".into()),
            "*.wiki.example",
            RuleAction::Allow,
            "user",
        )
        .await
        .unwrap();
        repo.add(
            RuleScope::Employee("e1".into()),
            "secret.wiki.example",
            RuleAction::Deny,
            "user",
        )
        .await
        .unwrap();

        // No scope: only the global deny applies, no allowlist.
        let none = repo.applicable(&Scope::default()).await.unwrap();
        assert!(none.check("anything.example").is_ok());
        assert!(matches!(
            none.check("blocked.example"),
            Err(BrowserError::DomainDenied { .. })
        ));

        // Company c1: allowlist in effect.
        let c1 = repo.applicable(&Scope::company("c1")).await.unwrap();
        assert!(c1.check("docs.example").is_ok());
        assert!(c1.check("other.example").is_err());
        assert!(c1.check("blocked.example").is_err());

        // Another company is unaffected by c1's allowlist.
        let c2 = repo.applicable(&Scope::company("c2")).await.unwrap();
        assert!(c2.check("other.example").is_ok());

        // Employee e1 in c1: union of allows, deny wins.
        let e1 = repo.applicable(&Scope::employee("c1", "e1")).await.unwrap();
        assert!(e1.check("docs.example").is_ok());
        assert!(e1.check("en.wiki.example").is_ok());
        assert!(e1.check("secret.wiki.example").is_err());
        assert!(e1.check("other.example").is_err());
    }

    #[tokio::test]
    async fn adding_twice_is_idempotent_and_rules_can_be_removed() {
        let db = Db::open_in_memory().await.unwrap();
        let repo = DomainRuleRepo::new(db.pool().clone());
        let a = repo
            .add(RuleScope::Global, "x.example", RuleAction::Deny, "user")
            .await
            .unwrap();
        let b = repo
            .add(
                RuleScope::Global,
                "X.example",
                RuleAction::Deny,
                "someone-else",
            )
            .await
            .unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(repo.list().await.unwrap().len(), 1);
        assert!(repo.remove(&a.id).await.unwrap());
        assert!(!repo.remove(&a.id).await.unwrap());
        assert!(
            repo.add(
                RuleScope::Company(" ".into()),
                "x.example",
                RuleAction::Deny,
                "user"
            )
            .await
            .is_err()
        );
    }
}
