//! Extensions for AI employees: tools of MCP servers and installed skills.
//!
//! Both are third-party and untrusted. Nothing reaches an employee unless
//! the owner approved it here (MCP: launch, each tool, the server's whole
//! tool list for employees; skills: the package) and granted it twice: the
//! company must allow `mcp.<slug>` / `skill.<package>/<name>` and the
//! employee must hold it (see `grants`).
//!
//! MCP tools are registered when the application starts. A server approved
//! for employees later reaches them after a restart; one withdrawn is closed
//! at once (the gate is refreshed on every MCP settings change).

pub mod apps;
pub mod grants;
pub mod mcp;
pub mod mcp_sign_in;
pub mod skill_fetch;
pub mod skill_market;
pub mod skill_moved;
pub mod skill_official;
pub mod skill_tests;
pub mod skill_versions;
pub mod skills;

use crate::AppCore;
use aai_core::EventKind;
use aai_gateway::SecretStore;
use aai_mcp::{SecretLookup, SecretRef};
use aai_workforce::McpRegistration;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Namespace of the credentials an MCP server configuration may name.
/// Provider API keys and every other credential are out of its reach.
pub const MCP_SECRET_PREFIX: &str = "mcp.";

/// MCP secret references resolved from the application's credential store.
pub(crate) struct McpSecrets(pub(crate) Arc<dyn SecretStore>);

impl SecretLookup for McpSecrets {
    fn lookup(&self, reference: &SecretRef) -> Result<Option<String>, String> {
        if !reference.as_str().starts_with(MCP_SECRET_PREFIX) {
            return Err(format!(
                "MCP servers may only use credentials named \"{MCP_SECRET_PREFIX}...\""
            ));
        }
        self.0.get(reference.as_str()).map_err(|e| e.to_string())
    }
}

/// Where installed skill packages live: `<data folder>/skills` next to the
/// company workspaces; for other layouts (tests) inside the workspaces root.
pub(crate) fn skills_dir(workspaces: &Path) -> PathBuf {
    match (workspaces.file_name(), workspaces.parent()) {
        (Some(name), Some(parent)) if name == crate::backups::WORKSPACES_DIR_NAME => {
            parent.join("skills")
        }
        _ => workspaces.join(".skills"),
    }
}

/// Settings key of the MCP token caps (`aai_mcp::TokenSettings`: defaults
/// plus per-server overrides by slug).
pub const SETTING_MCP_TOKENS: &str = "mcp.token_settings";

/// The MCP manager's configuration, with the owner's token caps. A stored
/// value that no longer parses is reported and the defaults are used.
pub(crate) async fn mcp_config(db: &aai_storage::Db) -> aai_core::CoreResult<aai_mcp::McpConfig> {
    let token_settings = match db.settings().get(SETTING_MCP_TOKENS).await {
        Ok(v) => v.unwrap_or_default(),
        Err(aai_storage::StorageError::Json(e)) => {
            tracing::warn!(error = %e, "stored MCP token settings are invalid; using the defaults");
            Default::default()
        }
        Err(e) => return Err(e.into()),
    };
    Ok(aai_mcp::McpConfig {
        token_settings,
        ..Default::default()
    })
}

pub(crate) fn log_registration(report: &McpRegistration) {
    if !report.registered.is_empty() {
        tracing::info!(
            tools = report.registered.len(),
            "MCP tools registered for employees"
        );
    }
    for skipped in &report.skipped {
        tracing::warn!(tool = %skipped.exposed_name, reason = %skipped.reason, "MCP tool not registered");
    }
    for (server, blockers) in &report.servers_withheld {
        tracing::info!(server = %server, blockers = ?blockers, "MCP server not open to employees");
    }
}

impl AppCore {
    /// Keep the MCP gates current: on every MCP settings change, servers no
    /// longer approved for employees stop being offered and are refused.
    pub(crate) fn spawn_mcp_gate_refresh(&self) {
        let mut rx = self.bus.subscribe();
        let tools = self.mcp_tools.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let from_mcp = ev.kind == EventKind::SettingsChanged
                            && ev.payload.get("source").and_then(|s| s.as_str()) == Some("mcp");
                        if from_mcp && let Err(e) = tools.refresh().await {
                            tracing::error!(error = %e, "MCP gates could not be refreshed");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Events were missed: re-read every server's standing.
                        if let Err(e) = tools.refresh().await {
                            tracing::error!(error = %e, "MCP gates could not be refreshed");
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    /// Stop every MCP server process this application started.
    pub async fn shutdown_mcp(&self) {
        self.mcp.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_gateway::MemorySecretStore;

    #[test]
    fn only_mcp_credentials_are_reachable() {
        let store = Arc::new(MemorySecretStore::default());
        store.set("mcp.github", "ghp").unwrap();
        store.set("account.openai", "sk").unwrap();
        let s = McpSecrets(store);
        assert_eq!(
            s.lookup(&SecretRef::new("mcp.github")).unwrap(),
            Some("ghp".into())
        );
        assert!(s.lookup(&SecretRef::new("account.openai")).is_err());
    }

    #[test]
    fn skills_live_next_to_the_workspaces() {
        let data = Path::new("C:/data");
        assert_eq!(skills_dir(&data.join("workspaces")), data.join("skills"));
        assert_eq!(
            skills_dir(Path::new("C:/tmp/ws-1")),
            Path::new("C:/tmp/ws-1").join(".skills")
        );
    }
}
