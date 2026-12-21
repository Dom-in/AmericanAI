//! Putting a run's files back as they were before it (aai-undo), behind the
//! security service.
//!
//! Restoring overwrites or deletes workspace files, so it is authorised like
//! the other destructive owner actions: `files.restore` through
//! [`aai_security::SecurityService::require`], with the role matrix, the
//! user's company scope (checked against the run's company), the session and
//! the policy. A refusal is written to the audit trail there; each restored
//! file is recorded as a `files.restore` entry. aai-undo still checks that
//! the actor is a person, as a second line.

use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::rewind::undo_err;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use aai_core::{CoreResult, Event, EventKind};
use aai_org::OrgError;
use aai_runtime::RuntimeError;
use aai_security::{Action, Actor};
use aai_undo::{RestoreOptions, RestoreRecord, SeenFile};
use serde_json::json;
use std::path::Path;

impl AppCore {
    /// The company a run belongs to: the run's own, else its employee's.
    /// `None` when neither is known; then only users who cover every company
    /// may act on the run.
    pub(crate) async fn run_company(
        &self,
        run_id: RunId,
        employee: EmployeeId,
    ) -> CoreResult<Option<CompanyId>> {
        match self.engine.store().get(run_id).await {
            Ok(run) if run.company_id.is_some() => return Ok(run.company_id),
            Ok(_) | Err(RuntimeError::RunNotFound(_)) => {}
            Err(e) => return Err(e.into()),
        }
        match self.org.get_employee(employee).await {
            Ok(e) => Ok(Some(e.company_id)),
            Err(OrgError::EmployeeNotFound(_)) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Authorise `actor` to restore files of `run_id`. Returns the run's
    /// company for the audit entries. Refusals are audited by the security
    /// service.
    async fn authorise_restore(
        &self,
        actor: &Actor,
        run_id: RunId,
    ) -> CoreResult<Option<CompanyId>> {
        let info = self.undo.run(run_id).await.map_err(undo_err)?;
        self.require_run(actor, Action::FilesRestore, run_id, info.employee_id)
            .await
    }

    /// Restore every file of the run as `actor`. Files changed after the run
    /// are left alone unless `options.force`.
    pub async fn restore_run_files(
        &self,
        actor: &Actor,
        run_id: RunId,
        options: RestoreOptions,
    ) -> CoreResult<Vec<RestoreRecord>> {
        let company = self.authorise_restore(actor, run_id).await?;
        let records = self
            .undo
            .restore_run(run_id, actor, options)
            .await
            .map_err(undo_err)?;
        self.record_restores(actor, company, &records).await;
        Ok(records)
    }

    /// Restore every file of the run as `actor`, only when the run's files
    /// are still the ones the person saw (`seen`). Otherwise a conflict, and
    /// nothing is restored.
    pub async fn restore_seen_run_files(
        &self,
        actor: &Actor,
        run_id: RunId,
        seen: &[SeenFile],
        options: RestoreOptions,
    ) -> CoreResult<Vec<RestoreRecord>> {
        let company = self.authorise_restore(actor, run_id).await?;
        let records = self
            .undo
            .restore_seen_run(run_id, seen, actor, options)
            .await
            .map_err(undo_err)?;
        self.record_restores(actor, company, &records).await;
        Ok(records)
    }

    /// Restore one file of the run as `actor`.
    pub async fn restore_run_file(
        &self,
        actor: &Actor,
        run_id: RunId,
        path: &Path,
        options: RestoreOptions,
    ) -> CoreResult<RestoreRecord> {
        let company = self.authorise_restore(actor, run_id).await?;
        let record = self
            .undo
            .restore_file(run_id, path, actor, options)
            .await
            .map_err(undo_err)?;
        self.record_restores(actor, company, std::slice::from_ref(&record))
            .await;
        Ok(record)
    }

    /// One `files.restore` audit entry per file, then one `FilesRestored` event.
    async fn record_restores(
        &self,
        actor: &Actor,
        company: Option<CompanyId>,
        records: &[RestoreRecord],
    ) {
        for r in records {
            let mut change = ChangeRecord::new("files.restore", "file")
                .id(r.path.display())
                .details(json!({
                    "run_id": r.run_id,
                    "employee_id": r.employee_id,
                    "outcome": r.outcome,
                    "detail": r.detail,
                    "forced": r.forced,
                    "replaced_hash": r.replaced_hash,
                }));
            if let Some(c) = company {
                change = change.company(c);
            }
            self.record_change(actor, change).await;
        }
        if let Some(first) = records.first() {
            self.bus.publish(Event::new(
                EventKind::FilesRestored,
                format!("{} file(s) were restored from before a run", records.len()),
                json!({ "run_id": first.run_id, "employee_id": first.employee_id, "files": records.len() }),
            ));
        }
    }
}
