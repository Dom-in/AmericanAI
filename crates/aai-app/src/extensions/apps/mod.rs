//! Apps (integrations) from the Marketplace: GitHub, Linear, Notion and the
//! rest of the curated list in `catalogue`.
//!
//! An app is connected as an ordinary MCP server, so everything in
//! `extensions::mcp` applies to it unchanged. Connecting adds three things:
//!
//! * the credentials the owner types go straight into the credential store,
//!   under `mcp.app.<app>.<connection>.<need>`; the server configuration
//!   holds only those references (`SecretRef`), never the values;
//! * the server is limited to the company or employee the owner picked, and
//!   starts untrusted with every tool disabled: nobody can use it until the
//!   owner reviews its tools, approves it for employees and grants
//!   `mcp.<slug>` to the company and the employee;
//! * the tool list the owner looked at is remembered, so tools that write and
//!   that the server adds later are pointed out (see `tools`).
//!
//! Disconnecting removes the server and deletes its credentials.
//!
//! GitHub's tools use the token of the connected GitHub account (see `github`).

pub mod catalogue;
mod github;
mod github_gate;
mod model;
pub mod tools;

pub use github::{GITHUB_APP, GithubUse, GithubUseRepository};

/// The built-in Forgejo entry in the catalogue: connected with a Forgejo
/// account (`repos/forgejo_account.rs`); it gives employees no tools of its own.
pub const FORGEJO_APP: &str = "forgejo";
pub(crate) use github_gate::GithubGate;
pub use model::*;

use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_mcp::{McpServerId, McpTransport, NewMcpServer, TrustLevel};
use aai_security::Actor;
use catalogue::{AppEntry, NeedKind, Support, builtin_catalogue};
use chrono::Utc;
use model::{clean_value, entry, https_setting, secret_ref, transport};
use serde_json::json;
use std::collections::BTreeMap;
use tools::ReviewedTools;

impl AppCore {
    pub(crate) async fn app_connections(&self) -> CoreResult<BTreeMap<String, AppConnection>> {
        Ok(self
            .db
            .settings()
            .get(SETTING_APP_CONNECTIONS)
            .await?
            .unwrap_or_default())
    }

    async fn save_app_connections(&self, all: &BTreeMap<String, AppConnection>) -> CoreResult<()> {
        self.db.settings().set(SETTING_APP_CONNECTIONS, all).await?;
        Ok(())
    }

    /// The catalogue with each app's connection.
    pub async fn apps(&self) -> CoreResult<AppsOverview> {
        let catalogue = builtin_catalogue()?;
        let connections = self.app_connections().await?;
        let mut apps = Vec::with_capacity(catalogue.apps.len());
        for app in &catalogue.apps {
            let connection = match connections.get(&app.id) {
                Some(c) => Some(self.app_connection_view(c).await?),
                None => None,
            };
            apps.push(AppCard {
                signed_in: match app.id.as_str() {
                    GITHUB_APP => self.github_signed_in().await?,
                    FORGEJO_APP => self.forgejo_signed_in().await?,
                    _ => false,
                },
                support: app.support(),
                app: app.clone(),
                connection,
            });
        }
        Ok(AppsOverview {
            checked: catalogue.checked.clone(),
            apps,
        })
    }

    async fn app_connection_view(&self, c: &AppConnection) -> CoreResult<AppConnectionView> {
        let mut view = AppConnectionView {
            app_id: c.app_id.clone(),
            server_id: c.server_id,
            scope: c.scope.clone(),
            git_account: c.git_account,
            connected_at: c.connected_at,
            server_present: false,
            launch: None,
            tools: Vec::new(),
            added_write_tools: Vec::new(),
            needs_review: false,
            workforce: None,
            open_to_employees: false,
            permission: None,
            last_error: None,
        };
        let server = match self.mcp.get_server(c.server_id).await {
            Ok(s) => s,
            Err(aai_mcp::McpError::NotFound { .. }) => return Ok(view),
            Err(e) => return Err(e.into()),
        };
        let workforce = self.mcp.workforce_server(server.id).await?;
        view.server_present = true;
        view.tools = tools::app_tools(&self.mcp.list_tools(Some(server.id)).await?);
        if c.reviewed_once {
            view.added_write_tools = tools::added_write_tools(&c.reviewed_tools, &view.tools);
        }
        view.needs_review = !view.added_write_tools.is_empty();
        view.launch = match server.transport {
            McpTransport::Stdio(_) => Some(self.mcp.launch_status(server.id).await?),
            McpTransport::Http(_) => None,
        };
        view.open_to_employees = workforce.exposable();
        view.workforce = Some(workforce.state);
        view.permission = Some(aai_workforce::mcp_permission(&server.slug));
        view.last_error = server.last_error;
        Ok(view)
    }

    /// Connect an app for one company or employee. Nothing is granted:
    /// employees get its tools only after the owner's later, separate steps.
    pub async fn app_connect(
        &self,
        actor: &Actor,
        mut input: ConnectAppInput,
    ) -> CoreResult<AppConnectionView> {
        let app = entry(&input.app_id)?;
        if app.support() != Support::Supported {
            return Err(CoreError::Invalid(match app.support() {
                Support::OauthNotSupported => {
                    "this app signs you in with the browser, which has not been tried with it yet"
                        .into()
                }
                _ => "this app is part of AmericanAI and is set up on its own page".into(),
            }));
        }
        match &input.scope {
            AppScope::Company { company_id } => {
                self.org.get_company(*company_id).await?;
            }
            AppScope::Employee {
                company_id,
                employee_id,
            } => {
                let e = self.org.get_employee(*employee_id).await?;
                if e.company_id != *company_id {
                    return Err(CoreError::Invalid(
                        "the employee does not work for this company".into(),
                    ));
                }
            }
        }
        if let Some(extra) = input.values.keys().find(|k| app.need(k).is_none()) {
            return Err(CoreError::Invalid(format!(
                "{extra} is not asked for by this app"
            )));
        }
        if let Some(account) = input.git_account {
            if app.id != GITHUB_APP || !input.values.is_empty() {
                return Err(CoreError::Invalid(
                    "only the GitHub app uses a connected account, and then nothing else".into(),
                ));
            }
            let token = self.github_token_for_tools(actor, account).await?;
            input.values.insert(github::GITHUB_NEED.into(), token);
        }
        let mut secrets = BTreeMap::new();
        let mut settings = BTreeMap::new();
        for need in &app.needs {
            match need.kind {
                NeedKind::Oauth => {}
                NeedKind::Setting => {
                    let v = clean_value(&need.label, input.values.get(&need.id))?;
                    https_setting(&need.label, &v)?;
                    settings.insert(need.id.clone(), v);
                }
                NeedKind::ApiToken | NeedKind::BotToken => {
                    let v = clean_value(&need.label, input.values.get(&need.id))?;
                    secrets.insert(need.id.clone(), v);
                }
            }
        }
        if self.app_connections().await?.contains_key(&app.id) {
            return Err(CoreError::Conflict(format!(
                "{} is already connected; disconnect it first",
                app.name
            )));
        }
        let connection = uuid::Uuid::now_v7();
        let refs: BTreeMap<String, String> = secrets
            .keys()
            .map(|need| (need.clone(), secret_ref(&app.id, connection, need)))
            .collect();
        let transport = transport(app, &refs, &settings)?;
        aai_mcp::config::validate(&app.name, &transport)?;
        self.authorise_mcp(
            actor,
            "connect_app",
            json!({
                "app": app.id,
                "scope": input.scope,
                "git_account": input.git_account,
                "provided": app.needs.iter().map(|n| &n.id).collect::<Vec<_>>(),
            }),
        )
        .await?;
        let added = self
            .store_and_add(app, &input.scope, &secrets, &refs, transport)
            .await;
        self.audit_mcp_failure(actor, "connect_app", &added).await;
        let server_id = added?;
        let record = AppConnection {
            app_id: app.id.clone(),
            server_id,
            scope: input.scope,
            git_account: input.git_account,
            secret_refs: refs.into_values().collect(),
            reviewed_tools: ReviewedTools::new(),
            reviewed_once: false,
            connected_by: crate::extensions::mcp::decided_by(actor),
            connected_at: Utc::now(),
        };
        let mut all = self.app_connections().await?;
        all.insert(app.id.clone(), record.clone());
        if let Err(e) = self.save_app_connections(&all).await {
            // Without its record a server on an account's token would not be
            // checked (`github_gate`): take both back.
            self.delete_secrets(&record.secret_refs);
            self.mcp.remove_server(server_id).await?;
            return Err(e);
        }
        self.app_connection_view(&record).await
    }

    /// Store the credentials, then add the server; on failure, take the
    /// credentials back out.
    async fn store_and_add(
        &self,
        app: &AppEntry,
        scope: &AppScope,
        secrets: &BTreeMap<String, String>,
        refs: &BTreeMap<String, String>,
        transport: McpTransport,
    ) -> CoreResult<McpServerId> {
        let mut stored = Vec::new();
        let mut result: CoreResult<McpServerId> = Ok(McpServerId::new());
        for (need, value) in secrets {
            let r = &refs[need];
            if let Err(e) = self.secrets.set(r, value) {
                result = Err(CoreError::Internal(format!(
                    "the credential store did not keep the value: {e}"
                )));
                break;
            }
            stored.push(r.clone());
        }
        if result.is_ok() {
            let mut new = NewMcpServer::new(app.name.clone(), transport, scope.access());
            new.trust = TrustLevel::Untrusted;
            result = self
                .mcp
                .add_server(new)
                .await
                .map(|s| s.id)
                .map_err(CoreError::from);
        }
        if result.is_err() {
            self.delete_secrets(&stored);
        }
        result
    }

    fn delete_secrets(&self, refs: &[String]) -> Vec<String> {
        let mut failed = Vec::new();
        for r in refs {
            if let Err(e) = self.secrets.delete(r) {
                tracing::error!(reference = %r, error = %e, "a connected app's credential could not be deleted");
                failed.push(r.clone());
            }
        }
        failed
    }

    /// Connect to the app's server and read its tool list: the honest test.
    /// A local program must have its launch command approved first.
    pub async fn app_test(&self, actor: &Actor, app_id: &str) -> CoreResult<AppConnectionView> {
        let mut all = self.app_connections().await?;
        let record = all
            .get(app_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound {
                entity: "app connection",
                id: app_id.to_string(),
            })?;
        let launch = self.mcp.launch_status(record.server_id).await?;
        if launch.required && !launch.approved {
            return Err(CoreError::ApprovalRequired(
                "approve the exact command this app starts before testing it".into(),
            ));
        }
        self.mcp_refresh_tools(actor, record.server_id).await?;
        let mut view = self.app_connection_view(&record).await?;
        if !record.reviewed_once {
            // What the owner sees now is the list they reviewed.
            let mut updated = record;
            updated.reviewed_tools = tools::snapshot(&view.tools);
            updated.reviewed_once = true;
            all.insert(app_id.to_string(), updated);
            self.save_app_connections(&all).await?;
            view.added_write_tools.clear();
            view.needs_review = false;
        }
        Ok(view)
    }

    /// The owner has looked at the current tool list, including tools that
    /// write and were added since. Employees still need the server approved
    /// again on the MCP page (its tool list changed).
    pub async fn app_accept_tools(
        &self,
        actor: &Actor,
        app_id: &str,
    ) -> CoreResult<AppConnectionView> {
        let mut all = self.app_connections().await?;
        let mut record = all
            .get(app_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound {
                entity: "app connection",
                id: app_id.to_string(),
            })?;
        let view = self.app_connection_view(&record).await?;
        self.authorise_mcp(
            actor,
            "accept_app_tools",
            json!({ "app": app_id, "server_id": record.server_id.to_string(), "added_write_tools": view.added_write_tools }),
        )
        .await?;
        record.reviewed_tools = tools::snapshot(&view.tools);
        record.reviewed_once = true;
        all.insert(app_id.to_string(), record.clone());
        self.save_app_connections(&all).await?;
        self.app_connection_view(&record).await
    }

    /// Remove the app's server and delete its credentials.
    pub async fn app_disconnect(&self, actor: &Actor, app_id: &str) -> CoreResult<()> {
        let all = self.app_connections().await?;
        let record = all
            .get(app_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound {
                entity: "app connection",
                id: app_id.to_string(),
            })?;
        self.authorise_mcp(
            actor,
            "disconnect_app",
            json!({ "app": app_id, "server_id": record.server_id.to_string() }),
        )
        .await?;
        let done = self.app_forget(app_id).await;
        self.audit_mcp_failure(actor, "disconnect_app", &done).await;
        done
    }

    /// Remove an app's server, credentials and record. Nothing to do when
    /// it is not connected. The caller has authorised it.
    pub(crate) async fn app_forget(&self, app_id: &str) -> CoreResult<()> {
        let mut all = self.app_connections().await?;
        let Some(record) = all.get(app_id).cloned() else {
            return Ok(());
        };
        match self.mcp.remove_server(record.server_id).await {
            Ok(()) | Err(aai_mcp::McpError::NotFound { .. }) => {}
            Err(e) => return Err(e.into()),
        }
        self.refresh_mcp_gates().await;
        let failed = self.delete_secrets(&record.secret_refs);
        if failed.is_empty() {
            all.remove(app_id);
        } else if let Some(r) = all.get_mut(app_id) {
            // Keep the record so another disconnect retries the deletion.
            r.secret_refs = failed.clone();
        }
        self.save_app_connections(&all).await?;
        if failed.is_empty() {
            Ok(())
        } else {
            Err(CoreError::Internal(
                "the server was removed but its credentials could not all be deleted; try again"
                    .into(),
            ))
        }
    }
}
