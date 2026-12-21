//! Deleting a company, for good, by the owner.
//!
//! **Erased, not hidden.** Migration 0126 says why and does it: `DELETE FROM
//! companies` cascades and its trigger clears what names the company by id.
//! After that no timer, webhook, chat message or search can find the company,
//! and the foreign keys refuse anything that tries to add to it.
//!
//! **Nothing running is deleted.** Work, chat answers and automation steps
//! are stopped first ([`AppCore::company_delete_stop`]) and must have ended.
//! [`AppCore::company_delete`] looks again while nothing can start: it holds
//! the gate every start passes through, and reads the database inside the
//! transaction that deletes.
//!
//! **What stays.** The audit trail, and what its AI use cost: the
//! `model_usage` rows are not touched, and `deleted_companies` keeps the name
//! they are shown under. On disk nothing is removed: not the company's folder,
//! not a worktree, not a branch, not a repository.
//!
//! **Interrupted halfway.** The database part is one transaction. What is
//! outside it (credentials, app connections only this company used) is noted
//! in that transaction and done after it; if the app stops in between, the
//! next start finishes it ([`AppCore::finish_company_deletions`]).

mod cleanup;
mod facts;

pub use facts::{
    CompanyContents, CompanyDeletionPreview, KeptWorktree, RecordedUse, RunningKind, RunningPiece,
};

use crate::AppCore;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_security::{Action, Actor, Resource, Role};
use aai_storage::sqlx::{self, Row};
use aai_storage::{StorageError, parse_ts};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;

fn storage(e: sqlx::Error) -> CoreError {
    StorageError::from(e).into()
}

/// How a request to delete ended.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CompanyDeletion {
    /// It is gone. `cleanup_pending`: a credential could not be removed yet;
    /// the app tries again by itself.
    Deleted { name: String, cleanup_pending: bool },
    /// Nothing was deleted: this is still going on.
    StillRunning { running: Vec<RunningPiece> },
}

/// What is still known about a deleted company.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeletedCompany {
    pub id: CompanyId,
    pub name: String,
    pub deleted_at: DateTime<Utc>,
    pub recorded: RecordedUse,
    /// Id to name, for records that still name them.
    pub employees: BTreeMap<String, String>,
}

/// Only the owner. Employees, the assistant and automations are no person;
/// a phone or Discord is refused by the matrix, which asks for the
/// passphrase at the desk.
fn require_owner(actor: &Actor) -> CoreResult<()> {
    match actor.human() {
        Some(h) if h.role() == Role::Owner => Ok(()),
        _ => Err(CoreError::PermissionDenied(
            "only the owner can delete a company".into(),
        )),
    }
}

impl AppCore {
    /// What deleting `company` would remove, keep and still has to wait for.
    pub async fn company_delete_preview(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CompanyDeletionPreview> {
        require_owner(actor)?;
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        self.deletion_preview(company).await
    }

    /// Stop everything of the company that is running: its work (the team
    /// map's Stop, so nothing new starts either), its automations' unfinished
    /// runs, repository actions in its work folders and the chat answers being
    /// written. Returns what has not ended
    /// yet. Not deleting afterwards leaves the company stopped until Start.
    pub async fn company_delete_stop(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<RunningPiece>> {
        require_owner(actor)?;
        self.company_work_stop(actor, company).await?;
        for run in facts::unfinished_automation_runs(self.db.pool(), company).await? {
            if let Err(e) = self
                .automation
                .cancel_run(run, "the owner stopped the company")
                .await
            {
                // Ended on its own in between: nothing left to stop.
                tracing::debug!(run = %run, error = %e, "an automation run was not cancelled");
            }
        }
        for run in facts::repository_actions(self.db.pool(), company).await? {
            self.repo_action_run_stop(actor, run).await?;
        }
        for employee in facts::employees(self.db.pool(), company).await? {
            self.chat_stop_writing(employee);
        }
        self.running_now(company).await
    }

    /// Delete `company`. `typed_name` is what the owner typed; it must be the
    /// company's name now.
    pub async fn company_delete(
        &self,
        actor: &Actor,
        company: CompanyId,
        typed_name: &str,
    ) -> CoreResult<CompanyDeletion> {
        require_owner(actor)?;
        self.security
            .require(actor, Action::CompanyDelete, &Resource::Company(company))
            .await?;
        let preview = self.deletion_preview(company).await?;
        if typed_name.trim() != preview.name.trim() {
            return Err(CoreError::Invalid(
                "the name typed is not the company's name".into(),
            ));
        }
        if !preview.running.is_empty() {
            return Ok(CompanyDeletion::StillRunning {
                running: preview.running,
            });
        }
        let checks = [(
            Action::CompanyDelete,
            Resource::Company(company),
            json!({
                "name": preview.name,
                "contents": preview.contents,
                "recorded": preview.recorded,
                "folder_kept": preview.folder,
                "worktrees_kept": preview.worktrees,
            }),
        )];
        let by = actor.to_ref().id().unwrap_or_default().to_string();
        self.audited(
            actor,
            &checks,
            self.erase_company(company, &preview.name, &by),
        )
        .await
    }

    async fn erase_company(
        &self,
        company: CompanyId,
        name: &str,
        by: &str,
    ) -> CoreResult<CompanyDeletion> {
        let cleanup = self.plan_cleanup(company).await?;
        let (employees, tasks) = {
            // Held until the rows are gone: no work and no chat answer starts
            // between the look and the deletion.
            let _no_starts = self.work.starts.write().await;
            let mut running = self.running_in_memory(company).await?;
            let mut tx = aai_storage::begin_write(self.db.pool())
                .await
                .map_err(storage)?;
            running.extend(facts::running_on_record(&mut tx, company).await?);
            if !running.is_empty() {
                return Ok(CompanyDeletion::StillRunning { running });
            }
            let now: Option<String> = sqlx::query_scalar("SELECT name FROM companies WHERE id = ?")
                .bind(company.to_string())
                .fetch_optional(&mut *tx)
                .await
                .map_err(storage)?;
            match now {
                Some(now) if now == name => {}
                Some(_) => {
                    return Err(CoreError::Conflict(
                        "the company was renamed meanwhile; look again before deleting it".into(),
                    ));
                }
                None => return Err(CoreError::not_found("company", company)),
            }
            let members = facts::members(&mut tx, company).await?;
            facts::keep_record(&mut tx, company, name, by, &cleanup).await?;
            sqlx::query("DELETE FROM companies WHERE id = ?")
                .bind(company.to_string())
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
            tx.commit().await.map_err(storage)?;
            members
        };
        self.work.forget(&employees, &tasks);
        for task in tasks {
            self.work.review.remove(task);
        }
        self.bus.publish(Event::new(
            EventKind::CompanyDeleted,
            format!(
                "Deleted company \"{name}\" and its {} employee records",
                employees.len()
            ),
            json!({ "company_id": company, "name": name, "employees_removed": employees.len() }),
        ));
        let cleanup_pending = !self.clean_up_after(company, cleanup).await;
        Ok(CompanyDeletion::Deleted {
            name: name.to_string(),
            cleanup_pending,
        })
    }

    /// Deleted companies, newest first, for the records that still name them
    /// (usage, activity and the audit trail).
    pub async fn deleted_companies(&self, actor: &Actor) -> CoreResult<Vec<DeletedCompany>> {
        self.reading(actor, crate::Readable::OwnerData).await?;
        let pool = self.db.pool();
        let mut names: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let refs: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT company_id, id, name FROM deleted_company_refs
             WHERE kind = 'employee' AND name IS NOT NULL",
        )
        .fetch_all(pool)
        .await
        .map_err(storage)?;
        for (company, id, name) in refs {
            names.entry(company).or_default().insert(id, name);
        }
        sqlx::query("SELECT * FROM deleted_companies ORDER BY deleted_at DESC, id")
            .fetch_all(pool)
            .await
            .map_err(storage)?
            .iter()
            .map(|r| {
                let id: String = r.try_get("id").map_err(storage)?;
                Ok(DeletedCompany {
                    employees: names.remove(&id).unwrap_or_default(),
                    id: id
                        .parse()
                        .map_err(|_| CoreError::Storage(format!("company id {id:?}")))?,
                    name: r.try_get("name").map_err(storage)?,
                    deleted_at: parse_ts(r.try_get("deleted_at").map_err(storage)?)?,
                    recorded: RecordedUse::from_row(r).map_err(storage)?,
                })
            })
            .collect()
    }
}
