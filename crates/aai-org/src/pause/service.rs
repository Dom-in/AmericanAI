//! [`OrgService`] methods for scoped pauses.

use super::repo::PauseRepo;
use super::{ActingHuman, PauseReason, PauseRecord, PauseScope, pause_text, require_human};
use crate::error::{OrgError, OrgResult};
use crate::repo::{CompanyRepo, DepartmentRepo, EmployeeRepo};
use crate::service::OrgService;
use aai_core::EventKind;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_security::Actor;
use serde_json::json;
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

/// Largest page of pause history returned at once.
pub const MAX_PAUSE_HISTORY: u32 = 500;

/// The company a scope belongs to and a display name for messages, failing
/// if the target does not exist (or, for an employee, is retired).
async fn resolve_scope(
    conn: &mut SqliteConnection,
    scope: PauseScope,
) -> OrgResult<(CompanyId, String)> {
    match scope {
        PauseScope::Company(id) => {
            let c = CompanyRepo::get(conn, id)
                .await?
                .ok_or(OrgError::CompanyNotFound(id))?;
            Ok((c.id, format!("company \"{}\"", c.name)))
        }
        PauseScope::Department(id) => {
            let d = DepartmentRepo::get(conn, id)
                .await?
                .ok_or(OrgError::DepartmentNotFound(id))?;
            Ok((d.company_id, format!("department \"{}\"", d.name)))
        }
        PauseScope::Employee(id) => {
            let e = EmployeeRepo::get(conn, id)
                .await?
                .ok_or(OrgError::EmployeeNotFound(id))?;
            Ok((e.company_id, e.name))
        }
    }
}

/// Record a pause on exactly `scope`; `None` when it is already paused (the
/// older pause then stays as it is).
pub(crate) async fn hold_in(
    conn: &mut SqliteConnection,
    scope: PauseScope,
    company_id: CompanyId,
    reason: String,
    by: ActingHuman,
) -> OrgResult<Option<PauseRecord>> {
    if PauseRepo::active_for_scope(conn, scope).await?.is_some() {
        return Ok(None);
    }
    let record = PauseRecord {
        id: uuid::Uuid::now_v7().to_string(),
        company_id,
        scope,
        reason,
        paused_by: by,
        paused_at: crate::now(),
        resumed_by: None,
        resumed_at: None,
        resume_note: String::new(),
    };
    PauseRepo::insert(conn, &record).await?;
    Ok(Some(record))
}

impl OrgService {
    /// Hold new work for `scope` until a person resumes it.
    ///
    /// Requires a human `actor` (see [`require_human`]) and a non-empty
    /// reason. Fails with `Conflict` when the scope is already paused or the
    /// employee is retired. Running work is not touched: the worker lets the
    /// current step finish and starts nothing new (see `PAUSE_WIRING.md`).
    pub async fn pause(
        &self,
        scope: PauseScope,
        reason: &str,
        actor: &Actor,
    ) -> OrgResult<PauseRecord> {
        let reason = pause_text("pause reason", reason, true)?;
        let mut tx = self.begin().await?;
        let (company_id, name) = resolve_scope(&mut tx, scope).await?;
        let by = require_human(actor, company_id, "pause work")?;
        if let PauseScope::Employee(id) = scope {
            let e = EmployeeRepo::get(&mut tx, id)
                .await?
                .ok_or(OrgError::EmployeeNotFound(id))?;
            if !e.is_employed() {
                return Err(OrgError::Conflict(format!(
                    "{} is retired; there is no work to pause",
                    e.name
                )));
            }
        }
        let Some(record) = hold_in(&mut tx, scope, company_id, reason, by).await? else {
            return Err(OrgError::Conflict(format!("{name} is already paused")));
        };
        tx.commit().await?;
        self.emit_pause_change(&record, &name, "paused");
        Ok(record)
    }

    /// Lift the active pause on exactly `scope` and return the closed record.
    ///
    /// Requires a human `actor`. Fails with `Conflict` when `scope` itself is
    /// not paused (a pause on a wider or narrower scope is a separate record
    /// and stays in place).
    pub async fn resume(
        &self,
        scope: PauseScope,
        note: &str,
        actor: &Actor,
    ) -> OrgResult<PauseRecord> {
        let note = pause_text("resume note", note, false)?;
        let mut tx = self.begin().await?;
        let (company_id, name) = resolve_scope(&mut tx, scope).await?;
        let by = require_human(actor, company_id, "resume work")?;
        let Some(active) = PauseRepo::active_for_scope(&mut tx, scope).await? else {
            return Err(OrgError::Conflict(format!("{name} is not paused")));
        };
        if !PauseRepo::close(&mut tx, &active.id, &by, crate::now(), &note).await? {
            return Err(OrgError::Conflict(format!(
                "the pause on {name} was lifted by someone else"
            )));
        }
        let record = PauseRepo::get(&mut tx, &active.id).await?.ok_or_else(|| {
            OrgError::Storage(aai_storage::StorageError::Corrupt(format!(
                "pause {} vanished while it was being resumed",
                active.id
            )))
        })?;
        tx.commit().await?;
        self.emit_pause_change(&record, &name, "resumed");
        Ok(record)
    }

    /// Whether `employee` must hold off new work, and why.
    ///
    /// One indexed query; meant to be called by the worker before it picks up
    /// each piece of work. Returns `Ok(None)` for an unknown employee too
    /// (the worker has its own not-found handling); errors are storage
    /// errors only, and a caller must treat an error as "do not start".
    pub async fn is_paused(&self, employee: EmployeeId) -> OrgResult<Option<PauseReason>> {
        let mut conn = self.conn().await?;
        let found = PauseRepo::for_employee(&mut conn, employee).await?;
        Ok(found.map(|p| p.as_reason()))
    }

    /// The active pause on exactly `scope`, if any (for the screens' Pause /
    /// Resume buttons).
    pub async fn active_pause(&self, scope: PauseScope) -> OrgResult<Option<PauseRecord>> {
        let mut conn = self.conn().await?;
        Ok(PauseRepo::active_for_scope(&mut conn, scope).await?)
    }

    /// Every active pause in a company, oldest first.
    pub async fn active_pauses(&self, company: CompanyId) -> OrgResult<Vec<PauseRecord>> {
        let mut conn = self.conn().await?;
        Ok(PauseRepo::active_for_company(&mut conn, company).await?)
    }

    /// Pauses of a company, active and resumed, newest first, at most `limit`
    /// (capped at [`MAX_PAUSE_HISTORY`]).
    pub async fn pause_history(
        &self,
        company: CompanyId,
        limit: u32,
    ) -> OrgResult<Vec<PauseRecord>> {
        let mut conn = self.conn().await?;
        let limit = limit.min(MAX_PAUSE_HISTORY);
        Ok(PauseRepo::history_for_company(&mut conn, company, limit).await?)
    }

    /// Every currently held employee of a company with the pause that holds
    /// them (same precedence as [`OrgService::is_paused`]), for badges on the
    /// org chart and employee lists. Retired employees are left out.
    pub async fn paused_employees(
        &self,
        company: CompanyId,
    ) -> OrgResult<HashMap<EmployeeId, PauseReason>> {
        let mut conn = self.conn().await?;
        let ctx = crate::service::internals::load_context(&mut conn, company).await?;
        let active = PauseRepo::active_for_company(&mut conn, company).await?;
        drop(conn);
        let parents: HashMap<DepartmentId, Option<DepartmentId>> = ctx
            .departments
            .iter()
            .map(|d| (d.id, d.parent_id))
            .collect();
        let mut out = HashMap::new();
        for e in ctx.roster.all().iter().filter(|e| e.is_employed()) {
            let chain = department_chain(e.department_id, &parents);
            let best = active
                .iter()
                .filter(|p| match p.scope {
                    PauseScope::Company(_) => true,
                    PauseScope::Department(d) => chain.contains(&d),
                    PauseScope::Employee(id) => id == e.id,
                })
                .min_by_key(|p| (precedence(p.scope), p.paused_at, p.id.clone()));
            if let Some(p) = best {
                out.insert(e.id, p.as_reason());
            }
        }
        Ok(out)
    }

    pub(crate) fn emit_pause_change(&self, record: &PauseRecord, name: &str, change: &str) {
        let kind = match record.scope {
            PauseScope::Employee(_) => EventKind::EmployeeUpdated,
            PauseScope::Company(_) | PauseScope::Department(_) => EventKind::CompanyUpdated,
        };
        let payload = json!({
            "company_id": record.company_id,
            "employee_id": match record.scope { PauseScope::Employee(id) => Some(id), _ => None },
            "change": change,
            "pause": record,
        });
        let summary = match change {
            "paused" => format!("Paused {name}"),
            _ => format!("Resumed {name}"),
        };
        self.emit(kind, summary, payload);
    }
}

/// Ordering used when several pauses cover one employee: broadest first.
fn precedence(scope: PauseScope) -> u8 {
    match scope {
        PauseScope::Company(_) => 0,
        PauseScope::Department(_) => 1,
        PauseScope::Employee(_) => 2,
    }
}

/// A department and its ancestors, nearest first; stops on a cycle.
fn department_chain(
    start: Option<DepartmentId>,
    parents: &HashMap<DepartmentId, Option<DepartmentId>>,
) -> HashSet<DepartmentId> {
    let mut seen = HashSet::new();
    let mut cur = start;
    while let Some(d) = cur {
        if !seen.insert(d) {
            break;
        }
        cur = parents.get(&d).copied().flatten();
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_walks_up_and_survives_cycles() {
        let (a, b, c) = (
            DepartmentId::new(),
            DepartmentId::new(),
            DepartmentId::new(),
        );
        let mut parents = HashMap::from([(a, None), (b, Some(a)), (c, Some(b))]);
        assert_eq!(
            department_chain(Some(c), &parents),
            HashSet::from([a, b, c])
        );
        assert!(department_chain(None, &parents).is_empty());
        parents.insert(a, Some(c));
        assert_eq!(
            department_chain(Some(c), &parents),
            HashSet::from([a, b, c])
        );
    }

    #[test]
    fn broadest_scope_wins() {
        let c = precedence(PauseScope::Company(CompanyId::new()));
        let d = precedence(PauseScope::Department(DepartmentId::new()));
        let e = precedence(PauseScope::Employee(EmployeeId::new()));
        assert!(c < d && d < e);
    }
}
