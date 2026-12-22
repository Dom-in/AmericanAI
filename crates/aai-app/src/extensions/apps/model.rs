//! The data of connected apps and the pure steps of connecting one: no
//! credential value is ever part of what is stored.

use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_git::GitAccountId;
use aai_mcp::{
    AccessScope, HttpAuth, HttpConfig, LaunchStatus, McpServerId, McpTransport, SecretRef,
    SecretTemplate, StdioConfig, WorkforceState,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

use super::catalogue::{AppEntry, Connect, RemoteAuth, Support, builtin_catalogue};
use super::tools::{AppTool, ReviewedTools};

/// Settings key of the connections (app id -> [`AppConnection`]).
pub const SETTING_APP_CONNECTIONS: &str = "apps.connections";

const MAX_VALUE: usize = 4096;

/// Who a connected app is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AppScope {
    Company {
        company_id: CompanyId,
    },
    Employee {
        company_id: CompanyId,
        employee_id: EmployeeId,
    },
}

impl AppScope {
    pub(super) fn access(&self) -> AccessScope {
        match self {
            Self::Company { company_id } => AccessScope::company(company_id.to_string()),
            Self::Employee { employee_id, .. } => AccessScope::employee(employee_id.to_string()),
        }
    }
}

/// What the owner submits to connect an app. `values` holds credentials:
/// it is never logged, stored in configuration or echoed back.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectAppInput {
    pub app_id: String,
    pub scope: AppScope,
    /// GitHub only: use the token of this connected account instead of `values`.
    #[serde(default)]
    pub git_account: Option<GitAccountId>,
    /// Need id -> what the owner typed.
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

impl fmt::Debug for ConnectAppInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectAppInput")
            .field("app_id", &self.app_id)
            .field("scope", &self.scope)
            .field("git_account", &self.git_account)
            .field("values", &self.values.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// A connection as persisted. No secret values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConnection {
    pub app_id: String,
    pub server_id: McpServerId,
    pub scope: AppScope,
    /// The GitHub account whose token the tools use. `None`: a token of their own.
    #[serde(default)]
    pub git_account: Option<GitAccountId>,
    /// Credential-store names this connection owns; deleted on disconnect.
    pub secret_refs: Vec<String>,
    /// The tool list the owner last looked at. Empty until the first test.
    #[serde(default)]
    pub reviewed_tools: ReviewedTools,
    #[serde(default)]
    pub reviewed_once: bool,
    pub connected_by: String,
    pub connected_at: DateTime<Utc>,
}

/// A connection with where it stands now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppConnectionView {
    pub app_id: String,
    pub server_id: McpServerId,
    pub scope: AppScope,
    pub git_account: Option<GitAccountId>,
    pub connected_at: DateTime<Utc>,
    /// False when the server was removed on the MCP page; disconnect to clean up.
    pub server_present: bool,
    /// For a local program: the exact command and whether the owner approved it.
    pub launch: Option<LaunchStatus>,
    pub tools: Vec<AppTool>,
    /// Tools that write and that the owner has not looked at yet.
    pub added_write_tools: Vec<String>,
    pub needs_review: bool,
    pub workforce: Option<WorkforceState>,
    /// Whether employees can use it now (approved, trusted, tools enabled).
    /// Grants to the company and the employee are needed on top.
    pub open_to_employees: bool,
    /// `mcp.<slug>`: the grant employees need.
    pub permission: Option<String>,
    pub last_error: Option<String>,
}

/// One catalogue entry, with its connection if it has one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppCard {
    pub app: AppEntry,
    pub support: Support,
    /// The app's account is connected (GitHub), with or without tools for employees.
    pub signed_in: bool,
    pub connection: Option<AppConnectionView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AppsOverview {
    /// When the curated list was last checked against its sources.
    pub checked: String,
    pub apps: Vec<AppCard>,
}

pub(super) fn entry(app_id: &str) -> CoreResult<&'static AppEntry> {
    builtin_catalogue()?
        .apps
        .iter()
        .find(|a| a.id == app_id)
        .ok_or_else(|| CoreError::NotFound {
            entity: "app",
            id: app_id.to_string(),
        })
}

pub(super) fn secret_ref(app_id: &str, connection: uuid::Uuid, need: &str) -> String {
    format!(
        "{}app.{app_id}.{connection}.{need}",
        crate::extensions::MCP_SECRET_PREFIX
    )
}

/// The server's transport, with credentials as references only.
pub(super) fn transport(
    app: &AppEntry,
    refs: &BTreeMap<String, String>,
    settings: &BTreeMap<String, String>,
) -> CoreResult<McpTransport> {
    let template = |need: &str| -> CoreResult<SecretTemplate> {
        if let Some(r) = refs.get(need) {
            Ok(SecretTemplate::secret(r.clone()))
        } else if let Some(v) = settings.get(need) {
            Ok(SecretTemplate::plain(v.clone()))
        } else {
            Err(CoreError::Invalid(format!("{need} is missing")))
        }
    };
    match &app.connect {
        Connect::Remote { url, auth } => {
            let mut config = HttpConfig::new(url.clone());
            match auth {
                RemoteAuth::None => {}
                RemoteAuth::Bearer { need } => {
                    let r = refs
                        .get(need)
                        .ok_or_else(|| CoreError::Invalid(format!("{need} is missing")))?;
                    config.auth = HttpAuth::Bearer {
                        token: SecretRef::new(r.clone()),
                    };
                }
                RemoteAuth::Oauth => {
                    return Err(CoreError::Invalid(
                        "this app needs OAuth sign-in, which is not supported yet".into(),
                    ));
                }
            }
            Ok(McpTransport::Http(config))
        }
        Connect::Local {
            command, args, env, ..
        } => {
            let mut config = StdioConfig::new(command.clone(), args.iter().map(String::as_str));
            for (var, need) in env {
                config.env.insert(var.clone(), template(need)?);
            }
            Ok(McpTransport::Stdio(config))
        }
        Connect::Builtin { .. } => Err(CoreError::Invalid(
            "this app is part of AmericanAI and is set up on its own page".into(),
        )),
    }
}

pub(super) fn clean_value(label: &str, value: Option<&String>) -> CoreResult<String> {
    let v = value.map(|v| v.trim()).unwrap_or_default();
    if v.is_empty() {
        return Err(CoreError::Invalid(format!("{label} is needed")));
    }
    if v.len() > MAX_VALUE || v.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!("{label} is not a valid value")));
    }
    Ok(v.to_string())
}

/// A setting is an instance address (the only kind the catalogue uses). It
/// is stored in the configuration in plain text, so it must not carry a
/// credential; it must be https, or http on this computer.
pub(super) fn https_setting(label: &str, value: &str) -> CoreResult<()> {
    let refuse = || {
        CoreError::Invalid(format!(
            "{label} must be an https address (http only on this computer), without a user name or password"
        ))
    };
    let url = reqwest::Url::parse(value).map_err(|_| refuse())?;
    let host = url.host_str().unwrap_or_default();
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    let scheme_ok = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    if !scheme_ok || host.is_empty() || !url.username().is_empty() || url.password().is_some() {
        return Err(refuse());
    }
    Ok(())
}
