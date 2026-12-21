//! What a deleted company leaves outside the database: credentials and app
//! connections that were only its own. Planned before the deletion, noted in
//! its transaction, done after it, and tried again until it is done.

use super::storage;
use crate::AppCore;
use crate::extensions::apps::AppScope;
use crate::extensions::apps::catalogue::builtin_catalogue;
use crate::jobs::analysis_files::delete_copies;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_mcp::{AccessScope, McpError, McpServerId, McpServerPatch};
use aai_storage::sqlx;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

/// No secret values: names in the credential store, and ids.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Cleanup {
    /// Connected apps by app id, with the server each had: the owner may
    /// connect the same app for another company before a later try.
    pub apps: Vec<(String, McpServerId)>,
    pub servers: Vec<McpServerId>,
    pub secrets: Vec<String>,
    /// Files copied into the company's folder for the analysis of a task, as
    /// its go-ahead lists them. The originals are never touched.
    #[serde(default)]
    pub copies: Vec<(TaskId, Vec<String>)>,
    /// The folders they may be in: the usual one, and one of the owner's if
    /// the company works there. Noted, because what says so goes with the
    /// company. Nothing but the copies is ever deleted in them.
    #[serde(default)]
    pub folders: Vec<PathBuf>,
    /// What the owner knows these as, for the confirmation.
    #[serde(skip)]
    pub names: Vec<String>,
}

impl Cleanup {
    pub(super) fn to_json(&self) -> CoreResult<String> {
        serde_json::to_string(self).map_err(|e| CoreError::Internal(e.to_string()))
    }
}

/// Everyone and everything the scope lets in belongs to the company.
fn only_for(scope: &AccessScope, company: &str, employees: &HashSet<String>) -> bool {
    !(scope.companies.is_empty() && scope.employees.is_empty())
        && nobody_else(scope, company, employees)
}

/// As [`only_for`], or nobody at all: a retry finds the scope already
/// emptied of the company.
fn nobody_else(scope: &AccessScope, company: &str, employees: &HashSet<String>) -> bool {
    !scope.everyone
        && scope.companies.iter().all(|c| c == company)
        && scope.employees.iter().all(|e| employees.contains(e))
}

impl AppCore {
    /// Find the connections and credentials only `company` uses.
    pub(super) async fn plan_cleanup(&self, company: CompanyId) -> CoreResult<Cleanup> {
        let id = company.to_string();
        let employees: HashSet<String> = super::facts::employees(self.db.pool(), company)
            .await?
            .iter()
            .map(ToString::to_string)
            .collect();
        let mut plan = Cleanup::default();
        let servers = self.mcp.list_servers().await?;
        let mut of_apps = HashSet::new();
        for (app, c) in self.app_connections().await? {
            let (AppScope::Company { company_id } | AppScope::Employee { company_id, .. }) =
                &c.scope;
            of_apps.insert(c.server_id);
            let shared = servers
                .iter()
                .any(|s| s.id == c.server_id && !nobody_else(&s.scope, &id, &employees));
            if *company_id == company && !shared {
                let known = builtin_catalogue()?.apps.iter().find(|a| a.id == app);
                plan.names
                    .push(known.map_or_else(|| app.clone(), |a| a.name.clone()));
                plan.apps.push((app, c.server_id));
            }
        }
        for s in servers {
            if !of_apps.contains(&s.id) && only_for(&s.scope, &id, &employees) {
                plan.names.push(s.name);
                plan.servers.push(s.id);
            }
        }
        // Channels that only get this company's news. One that also posts
        // about repositories stays.
        let posts: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, name FROM update_posts p WHERE company_id = ?
               AND NOT EXISTS (SELECT 1 FROM update_post_repos r WHERE r.post_id = p.id)",
        )
        .bind(&id)
        .fetch_all(self.db.pool())
        .await
        .map_err(storage)?;
        for (post, name) in posts {
            plan.secrets.push(format!("update_posts.{post}"));
            plan.names.push(name);
        }
        plan.secrets.extend(self.webhook_secrets_of(&id).await?);
        let analysis: Vec<(String, String)> = sqlx::query_as(
            "SELECT task_id, files FROM analysis_authorisations WHERE company_id = ?",
        )
        .bind(&id)
        .fetch_all(self.db.pool())
        .await
        .map_err(storage)?;
        for (task, files) in analysis {
            let bad = |e: String| CoreError::Storage(format!("analysis files of {task}: {e}"));
            let files = serde_json::from_str(&files).map_err(|e| bad(e.to_string()))?;
            let id = task.parse().map_err(|_| bad("not a task id".into()))?;
            plan.copies.push((id, files));
        }
        if !plan.copies.is_empty() {
            plan.folders = vec![aai_workforce::company_workspace(
                self.workspaces_dir(),
                Some(company),
            )];
            let now = self.folders.of(Some(company));
            if !plan.folders.contains(&now) {
                plan.folders.push(now);
            }
        }
        Ok(plan)
    }

    /// Signing secrets named by the company's webhook automations and by no
    /// other automation.
    async fn webhook_secrets_of(&self, company: &str) -> CoreResult<BTreeSet<String>> {
        let (mut own, mut others) = (BTreeSet::new(), HashSet::new());
        for (of, secret) in self.webhook_secrets().await? {
            // Only the automations' own namespace is ever touched.
            let Some(secret) =
                secret.filter(|s| s.starts_with(crate::automations::AUTOMATION_SECRET_PREFIX))
            else {
                continue;
            };
            if of.as_deref() == Some(company) {
                own.insert(secret);
            } else {
                others.insert(secret);
            }
        }
        own.retain(|s| !others.contains(s));
        Ok(own)
    }

    /// Every automation's company and signing secret, if it has them.
    async fn webhook_secrets(&self) -> CoreResult<Vec<(Option<String>, Option<String>)>> {
        sqlx::query_as(
            "SELECT company_id, json_extract(definition, '$.trigger.secret_ref')
             FROM automation_workflows WHERE json_valid(definition)",
        )
        .fetch_all(self.db.pool())
        .await
        .map_err(storage)
    }

    /// Do the cleanup and note that it is done. `false`: something is left,
    /// and stays noted for the next try. That can be days later, so each
    /// thing is looked at again: what another company uses by then stays.
    pub(super) async fn clean_up_after(&self, company: CompanyId, mut plan: Cleanup) -> bool {
        let mut left = Cleanup::default();
        for (app, server) in plan.apps {
            if let Err(e) = self.forget_app_of(company, &app, server).await {
                tracing::error!(%app, error = %e, "a deleted company's app connection could not be removed yet");
                left.apps.push((app, server));
            }
        }
        for server in plan.servers {
            match self.forget_server_of(company, server).await {
                Ok(()) => {}
                Err(e) => {
                    tracing::error!(%server, error = %e, "a deleted company's connection could not be removed yet");
                    left.servers.push(server);
                }
            }
        }
        for name in plan.secrets {
            let done = match self.webhook_secrets().await {
                Ok(used) if used.iter().any(|(_, s)| s.as_ref() == Some(&name)) => Ok(()),
                Ok(_) => self
                    .secrets
                    .delete(&name)
                    .map_err(|e| CoreError::Internal(e.to_string())),
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                tracing::error!(%name, error = %e, "a deleted company's credential could not be removed yet");
                left.secrets.push(name);
            }
        }
        if !plan.copies.is_empty() {
            let (copies, folders) = (plan.copies.clone(), plan.folders.clone());
            let kept = tokio::task::spawn_blocking(move || {
                plan.copies.retain(|(task, files)| {
                    // Each folder is tried, also after one that failed.
                    let failed = plan
                        .folders
                        .iter()
                        .filter(|root| !delete_copies(root, *task, files));
                    failed.count() > 0
                });
                plan.copies
            })
            .await;
            left.copies = kept.unwrap_or_else(|e| {
                tracing::error!(error = %e, "deleting the files copied for analysis stopped");
                copies
            });
            if !left.copies.is_empty() {
                left.folders = folders;
            }
        }
        if let Err(e) = self.leave_shared_connections(company).await {
            // Harmless: the ids it still lists belong to nobody any more.
            tracing::warn!(error = %e, "shared connections still list a deleted company");
        }
        self.refresh_mcp_gates().await;
        let done = left == Cleanup::default();
        let note = if done {
            Ok(None)
        } else {
            left.to_json().map(Some)
        };
        let saved = match note {
            Ok(note) => sqlx::query("UPDATE deleted_companies SET cleanup = ? WHERE id = ?")
                .bind(note)
                .bind(company.to_string())
                .execute(self.db.pool())
                .await
                .map(drop)
                .map_err(storage),
            Err(e) => Err(e),
        };
        if let Err(e) = saved {
            tracing::error!(error = %e, "the cleanup of a deleted company could not be noted; it is done again later");
        }
        done
    }

    /// Remove an app's connection if it is still the one with `server` and
    /// nobody outside the deleted company uses it.
    async fn forget_app_of(
        &self,
        company: CompanyId,
        app: &str,
        server: McpServerId,
    ) -> CoreResult<()> {
        match self.app_connections().await?.get(app) {
            Some(c) if c.server_id == server && self.unshared(company, server).await? => {
                self.app_forget(app).await
            }
            _ => Ok(()),
        }
    }

    /// Remove a tool server nobody outside the deleted company uses.
    async fn forget_server_of(&self, company: CompanyId, server: McpServerId) -> CoreResult<()> {
        if !self.unshared(company, server).await? {
            return Ok(());
        }
        match self.mcp.remove_server(server).await {
            Ok(()) | Err(McpError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Nobody outside the deleted `company` is let in, or it is gone.
    async fn unshared(&self, company: CompanyId, server: McpServerId) -> CoreResult<bool> {
        let gone = self.deleted_employees(company).await?;
        match self.mcp.get_server(server).await {
            Ok(s) => Ok(nobody_else(&s.scope, &company.to_string(), &gone)),
            Err(McpError::NotFound { .. }) => Ok(true),
            Err(e) => Err(e.into()),
        }
    }

    async fn deleted_employees(&self, company: CompanyId) -> CoreResult<HashSet<String>> {
        let gone: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM deleted_company_refs WHERE company_id = ? AND kind = 'employee'",
        )
        .bind(company.to_string())
        .fetch_all(self.db.pool())
        .await
        .map_err(storage)?;
        Ok(gone.into_iter().collect())
    }

    /// Take the company and its people off connections others use too.
    async fn leave_shared_connections(&self, company: CompanyId) -> CoreResult<()> {
        let id = company.to_string();
        let gone = self.deleted_employees(company).await?;
        for s in self.mcp.list_servers().await? {
            let mut scope = s.scope.clone();
            scope.companies.retain(|c| *c != id);
            scope.employees.retain(|e| !gone.contains(e));
            if scope != s.scope {
                let patch = McpServerPatch {
                    scope: Some(scope),
                    ..Default::default()
                };
                self.mcp.update_server(s.id, patch).await?;
            }
        }
        Ok(())
    }

    /// Finish deletions the app was stopped in the middle of, or whose
    /// credentials could not be removed. Part of housekeeping, which runs at
    /// start and every hour.
    pub async fn finish_company_deletions(&self) -> CoreResult<()> {
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT id, cleanup FROM deleted_companies WHERE cleanup IS NOT NULL")
                .fetch_all(self.db.pool())
                .await
                .map_err(storage)?;
        for (id, plan) in rows {
            let company = id
                .parse()
                .map_err(|_| CoreError::Storage(format!("company id {id:?}")))?;
            let plan = serde_json::from_str(&plan)
                .map_err(|e| CoreError::Storage(format!("cleanup of company {id}: {e}")))?;
            self.clean_up_after(company, plan).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_is_the_companys_own_only_when_nobody_else_is_let_in() {
        let staff: HashSet<String> = ["ada".to_string()].into();
        let own = |s: &AccessScope| only_for(s, "a", &staff);
        assert!(own(&AccessScope::company("a")));
        assert!(own(&AccessScope::employee("ada")));
        assert!(!own(&AccessScope::nobody()), "not set up yet, not theirs");
        assert!(!own(&AccessScope::everyone()));
        assert!(!own(&AccessScope::company("b")));
        let mut shared = AccessScope::company("a");
        shared.employees.push("bob".into());
        assert!(!own(&shared));
        // At a retry the company is already taken off its own.
        assert!(nobody_else(&AccessScope::nobody(), "a", &staff));
        assert!(!nobody_else(&AccessScope::company("b"), "a", &staff));
        assert!(!nobody_else(&AccessScope::everyone(), "a", &staff));
    }
}
