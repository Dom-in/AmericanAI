//! Where run network limits are kept across restarts (migration 0075).
//!
//! Row mapping, the audit trail and the startup load. The only writer is
//! [`RunNetworkScopes`](super::RunNetworkScopes), which is written only by
//! the skills preparer from the grants the owner approved. Every change is
//! audited (`network_scope.recorded`, `network_scope.removed`,
//! `network_scope.narrowed`, `network_scope.closed`).

use super::{ScopeRecord, third_party_packages_in};
use crate::skill_tools::SKILLS_BEGIN;
use aai_core::id::RunId;
use aai_core::{CoreError, CoreResult};
use aai_security::{ActorRef, AuditEntry, AuditLog, AuditOutcome};
use aai_skills::SkillService;
use aai_storage::ts;
use serde_json::{Value, json};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

/// The ended statuses (`AgentStatus::is_terminal`), as stored.
const ENDED: &str = "('completed', 'failed')";

/// The database half of [`RunNetworkScopes`](super::RunNetworkScopes).
#[derive(Clone)]
pub struct ScopeStore {
    pool: SqlitePool,
    audit: AuditLog,
}

/// What [`RunNetworkScopes::load`](super::RunNetworkScopes::load) found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedScopes {
    /// Runs whose recorded limit is in force again.
    pub restored: usize,
    /// Of those, runs whose limit lost hosts the owner no longer grants.
    pub narrowed: usize,
    /// Runs that carry third-party package content but had no usable
    /// record: closed (no host allowed) until their next activation.
    pub closed: usize,
    /// Records of runs that had ended, removed.
    pub dropped: u64,
}

fn storage(e: impl std::fmt::Display) -> CoreError {
    CoreError::Storage(e.to_string())
}

impl ScopeStore {
    pub fn new(pool: SqlitePool, audit: AuditLog) -> Self {
        Self { pool, audit }
    }

    /// Write (or, with `None`, delete) the run's record, then audit it.
    /// Returns whether it was stored.
    pub(super) async fn write(
        &self,
        run: RunId,
        record: Option<&ScopeRecord>,
        cause: &str,
    ) -> bool {
        let written = match record {
            Some(r) => self.upsert(run, r).await,
            None => self.delete(run).await.map(|_| ()),
        };
        let action = match record {
            Some(_) => "network_scope.recorded",
            None => "network_scope.removed",
        };
        match written {
            Ok(()) => {
                self.audit(run, action, record, cause).await;
                true
            }
            Err(e) => {
                // The in-memory limit is still enforced. After a restart a
                // run with third-party content and no record is closed (see
                // `load`), and a stale record is narrowed to current grants.
                tracing::error!(run = %run, error = %e, action, "could not store a run's network limit");
                self.audit_failure(run, action, &e).await;
                false
            }
        }
    }

    async fn upsert(&self, run: RunId, r: &ScopeRecord) -> CoreResult<()> {
        let packages = serde_json::to_string(&r.packages).map_err(storage)?;
        sqlx::query(
            "INSERT INTO run_network_scopes (run_id, packages, closed_reason, recorded_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(run_id) DO UPDATE SET packages = excluded.packages,
                 closed_reason = excluded.closed_reason, recorded_at = excluded.recorded_at",
        )
        .bind(run.to_string())
        .bind(packages)
        .bind(r.closed.as_deref())
        .bind(ts(chrono::Utc::now()))
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        Ok(())
    }

    async fn delete(&self, run: RunId) -> CoreResult<u64> {
        let done = sqlx::query("DELETE FROM run_network_scopes WHERE run_id = ?")
            .bind(run.to_string())
            .execute(&self.pool)
            .await
            .map_err(storage)?;
        Ok(done.rows_affected())
    }

    async fn audit(&self, run: RunId, action: &str, record: Option<&ScopeRecord>, cause: &str) {
        let details = match record {
            Some(r) => json!({ "packages": r.packages, "closed": r.closed, "cause": cause }),
            None => json!({ "cause": cause }),
        };
        let entry = AuditEntry::custom(ActorRef::system(), action, "run", AuditOutcome::Allowed)
            .with_resource_id(run.to_string())
            .with_run(run)
            .with_details(details);
        self.record_audit(entry, action).await;
    }

    async fn audit_failure(&self, run: RunId, action: &str, error: &CoreError) {
        let entry = AuditEntry::custom(ActorRef::system(), action, "run", AuditOutcome::Failed)
            .with_resource_id(run.to_string())
            .with_run(run)
            .with_reason(error.to_string());
        self.record_audit(entry, action).await;
    }

    async fn record_audit(&self, entry: AuditEntry, action: &str) {
        if let Err(e) = self.audit.record(entry).await {
            tracing::error!(error = %e, action, "could not audit a change to a run's network limit");
        }
    }

    /// Every record to put in force at startup, narrowed to the owner's
    /// current grants, plus a closed limit for each unfinished run that
    /// carries third-party package content but has no usable record.
    pub(super) async fn load(
        &self,
        skills: &SkillService,
    ) -> CoreResult<(Vec<(RunId, ScopeRecord)>, LoadedScopes)> {
        let mut report = LoadedScopes::default();
        let dropped = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM run_network_scopes WHERE run_id IN
                 (SELECT id FROM agent_runs WHERE status IN {ENDED})"
        )))
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        report.dropped = dropped.rows_affected();
        if report.dropped > 0 {
            let entry = AuditEntry::custom(
                ActorRef::system(),
                "network_scope.removed",
                "run",
                AuditOutcome::Allowed,
            )
            .with_details(json!({ "cause": "the runs had ended", "count": report.dropped }));
            self.record_audit(entry, "network_scope.removed").await;
        }

        let rows = sqlx::query("SELECT run_id, packages, closed_reason FROM run_network_scopes")
            .fetch_all(&self.pool)
            .await
            .map_err(storage)?;
        let mut out = Vec::new();
        let mut grants: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in rows {
            let raw_id: String = row.try_get("run_id").map_err(storage)?;
            let Ok(run) = raw_id.parse::<RunId>() else {
                tracing::warn!(run = %raw_id, "ignoring a network limit stored for an unreadable run id");
                continue;
            };
            let stored = parse_row(
                row.try_get("packages").map_err(storage)?,
                row.try_get("closed_reason").map_err(storage)?,
            );
            let record = match stored {
                Ok(r) => narrow(r, skills, &mut grants).await,
                Err(why) => Narrowed::Changed(ScopeRecord::closed(format!(
                    "the network limit stored for this run could not be read ({why})"
                ))),
            };
            report.restored += 1;
            let record = match record {
                Narrowed::Same(r) => r,
                Narrowed::Changed(r) => {
                    report.narrowed += 1;
                    self.persist_change(
                        run,
                        &r,
                        "network_scope.narrowed",
                        "narrowed at startup to the hosts the owner grants now",
                    )
                    .await;
                    r
                }
            };
            out.push((run, record));
        }

        // Unfinished runs whose stored instructions carry a third-party
        // package's skill but whose limit was never stored (a failed write):
        // closed, never unconfined.
        let orphans = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT id, state FROM agent_runs
              WHERE status NOT IN {ENDED}
                AND id NOT IN (SELECT run_id FROM run_network_scopes)
                AND instr(state, ?) > 0"
        )))
        .bind(SKILLS_BEGIN)
        .fetch_all(&self.pool)
        .await
        .map_err(storage)?;
        for row in orphans {
            let raw_id: String = row.try_get("id").map_err(storage)?;
            let Ok(run) = raw_id.parse::<RunId>() else {
                continue;
            };
            let state: String = row.try_get("state").map_err(storage)?;
            let instructions = serde_json::from_str::<Value>(&state).ok().and_then(|v| {
                v.pointer("/identity/instructions")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
            let carries_third_party = match &instructions {
                Some(text) => !third_party_packages_in(text).is_empty(),
                // Unreadable state that mentions the block: assume it does.
                None => true,
            };
            if !carries_third_party {
                continue;
            }
            let record = ScopeRecord::closed(
                "no network limit was stored for this run's third-party skills; \
                 it is rebuilt at the run's next activation",
            );
            self.persist_change(run, &record, "network_scope.closed", "closed at startup")
                .await;
            report.closed += 1;
            out.push((run, record));
        }
        Ok((out, report))
    }

    async fn persist_change(&self, run: RunId, record: &ScopeRecord, action: &str, cause: &str) {
        match self.upsert(run, record).await {
            Ok(()) => self.audit(run, action, Some(record), cause).await,
            Err(e) => {
                // In force in memory regardless; it only gets narrower.
                tracing::error!(run = %run, error = %e, action, "could not store a run's network limit");
                self.audit_failure(run, action, &e).await;
            }
        }
    }
}

fn parse_row(packages: String, closed: Option<String>) -> Result<ScopeRecord, String> {
    let packages: BTreeMap<String, Vec<String>> =
        serde_json::from_str(&packages).map_err(|e| e.to_string())?;
    Ok(ScopeRecord { packages, closed })
}

enum Narrowed {
    Same(ScopeRecord),
    Changed(ScopeRecord),
}

/// Keep, for each package, only the hosts its current grant still has. A
/// package stays listed (its content is in the run) even when it keeps no
/// host, so the run stays limited. A grant that cannot be read keeps none.
async fn narrow(
    record: ScopeRecord,
    skills: &SkillService,
    grants: &mut BTreeMap<String, Vec<String>>,
) -> Narrowed {
    if record.closed.is_some() {
        return Narrowed::Same(record);
    }
    let mut changed = false;
    let mut packages = BTreeMap::new();
    for (package, hosts) in record.packages {
        if !grants.contains_key(&package) {
            let current = match skills.granted_network_hosts(&package).await {
                Ok(h) => h,
                Err(e) => {
                    tracing::warn!(package = %package, error = %e, "could not read a package's grant; its hosts are not restored");
                    Vec::new()
                }
            };
            grants.insert(package.clone(), current);
        }
        let current = &grants[&package];
        let kept: Vec<String> = hosts
            .iter()
            .filter(|h| current.contains(h))
            .cloned()
            .collect();
        changed |= kept.len() != hosts.len();
        packages.insert(package, kept);
    }
    let record = ScopeRecord {
        packages,
        closed: None,
    };
    if changed {
        Narrowed::Changed(record)
    } else {
        Narrowed::Same(record)
    }
}
