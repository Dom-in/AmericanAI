//! Persisted server configuration.

use crate::error::{McpError, McpResult};
use crate::hash::hash_json;
use crate::policy::ToolPolicyDefaults;
use crate::secrets::{SecretRef, SecretTemplate};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use uuid::Uuid;

/// Identifier of a configured MCP server (UUIDv7, like the core ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct McpServerId(pub Uuid);

impl McpServerId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for McpServerId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for McpServerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for McpServerId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

/// Which parent environment variables a stdio server inherits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvInherit {
    /// Only the short allowlist a program needs to start (PATH, SystemRoot, TEMP, ...).
    #[default]
    Minimal,
    /// Everything except variables whose names look like secrets.
    AllExceptSensitive,
}

/// How to start a local server process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StdioConfig {
    /// Program name (looked up on PATH) or path.
    pub command: String,
    #[serde(default)]
    pub args: Vec<SecretTemplate>,
    /// Variables set for the server. Values are recipes, never secret values.
    #[serde(default)]
    pub env: BTreeMap<String, SecretTemplate>,
    #[serde(default)]
    pub working_dir: Option<PathBuf>,
    #[serde(default)]
    pub env_inherit: EnvInherit,
    /// Parent variables explicitly granted to the server even if their names look sensitive.
    #[serde(default)]
    pub env_passthrough: Vec<String>,
}

impl StdioConfig {
    pub fn new(
        command: impl Into<String>,
        args: impl IntoIterator<Item = impl Into<SecretTemplate>>,
    ) -> Self {
        Self {
            command: command.into(),
            args: args.into_iter().map(Into::into).collect(),
            env: BTreeMap::new(),
            working_dir: None,
            env_inherit: EnvInherit::default(),
            env_passthrough: Vec::new(),
        }
    }

    /// Hash of everything that determines what gets executed. A launch
    /// approval is valid only for the spec hash it was given for.
    pub fn launch_spec_hash(&self) -> McpResult<String> {
        let value = serde_json::to_value(self)
            .map_err(|e| McpError::Invalid(format!("launch spec: {e}")))?;
        Ok(hash_json(&value))
    }

    /// The command line as the user should see it when approving, secrets shown as references.
    pub fn display_command(&self) -> String {
        let mut parts = vec![self.command.clone()];
        parts.extend(self.args.iter().map(SecretTemplate::display));
        parts.join(" ")
    }
}

/// Authentication for a remote server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HttpAuth {
    #[default]
    None,
    /// `Authorization: Bearer <secret>`.
    Bearer { token: SecretRef },
}

/// A remote server reached over Streamable HTTP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpConfig {
    /// The MCP endpoint. `https`, or `http` for loopback hosts only.
    pub url: String,
    /// Extra request headers. Values are recipes, never secret values.
    #[serde(default)]
    pub headers: BTreeMap<String, SecretTemplate>,
    #[serde(default)]
    pub auth: HttpAuth,
}

impl HttpConfig {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: BTreeMap::new(),
            auth: HttpAuth::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpTransport {
    Stdio(StdioConfig),
    Http(HttpConfig),
}

impl McpTransport {
    /// Every secret reference the transport needs resolved.
    pub fn secret_refs(&self) -> Vec<SecretRef> {
        let mut refs: Vec<SecretRef> = match self {
            Self::Stdio(c) => c
                .args
                .iter()
                .chain(c.env.values())
                .flat_map(SecretTemplate::secret_refs)
                .cloned()
                .collect(),
            Self::Http(c) => {
                let mut refs: Vec<SecretRef> = c
                    .headers
                    .values()
                    .flat_map(SecretTemplate::secret_refs)
                    .cloned()
                    .collect();
                if let HttpAuth::Bearer { token } = &c.auth {
                    refs.push(token.clone());
                }
                refs
            }
        };
        refs.sort();
        refs.dedup();
        refs
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Stdio(_) => "stdio",
            Self::Http(_) => "http",
        }
    }
}

/// Who may use a server. Ids are opaque to this crate.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessScope {
    /// Every company and employee.
    #[serde(default)]
    pub everyone: bool,
    #[serde(default)]
    pub companies: Vec<String>,
    #[serde(default)]
    pub employees: Vec<String>,
}

impl AccessScope {
    pub fn everyone() -> Self {
        Self {
            everyone: true,
            ..Self::default()
        }
    }
    /// Nobody: the server is configured but unusable until a scope is granted.
    pub fn nobody() -> Self {
        Self::default()
    }
    pub fn company(id: impl Into<String>) -> Self {
        Self {
            companies: vec![id.into()],
            ..Self::default()
        }
    }
    pub fn employee(id: impl Into<String>) -> Self {
        Self {
            employees: vec![id.into()],
            ..Self::default()
        }
    }

    pub fn permits(&self, caller: &CallScope) -> bool {
        self.everyone
            || caller
                .employee_id
                .as_ref()
                .is_some_and(|e| self.employees.contains(e))
            || caller
                .company_id
                .as_ref()
                .is_some_and(|c| self.companies.contains(c))
    }
}

/// On whose behalf a tool list is requested or a call is made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallScope {
    pub company_id: Option<String>,
    pub employee_id: Option<String>,
    /// Task or run the call belongs to; recorded in the audit trail only.
    pub task_ref: Option<String>,
}

impl CallScope {
    pub fn employee(company_id: impl Into<String>, employee_id: impl Into<String>) -> Self {
        Self {
            company_id: Some(company_id.into()),
            employee_id: Some(employee_id.into()),
            task_ref: None,
        }
    }
    pub fn with_task(mut self, task_ref: impl Into<String>) -> Self {
        self.task_ref = Some(task_ref.into());
        self
    }
}

/// How much the user trusts a server. Trust never enables a tool, never lowers
/// a risk level and never waives launch approval or rug-pull detection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    /// Every call needs approval regardless of tool policy; descriptions shown to models are cut shortest.
    #[default]
    Untrusted,
    /// Per-tool policy decides whether a call needs approval.
    Standard,
    /// As `Standard`, with longer descriptions and the server's usage instructions made available.
    Trusted,
}

impl TrustLevel {
    /// Maximum length of a tool description shown to a model.
    pub fn description_limit(self) -> usize {
        match self {
            Self::Untrusted => 512,
            Self::Standard => 2048,
            Self::Trusted => 8192,
        }
    }
}

/// A configured server as persisted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServer {
    pub id: McpServerId,
    pub name: String,
    /// Namespace segment of the server's tools: `mcp.<slug>.<tool>`. Unique, assigned on creation.
    pub slug: String,
    pub transport: McpTransport,
    pub enabled: bool,
    pub scope: AccessScope,
    pub trust: TrustLevel,
    /// Policy given to tools when they are first discovered (they still start disabled).
    pub tool_defaults: ToolPolicyDefaults,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_connected_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
}

/// Input for creating a server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewMcpServer {
    pub name: String,
    pub transport: McpTransport,
    pub scope: AccessScope,
    #[serde(default)]
    pub trust: TrustLevel,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub tool_defaults: ToolPolicyDefaults,
}

fn default_true() -> bool {
    true
}

impl NewMcpServer {
    pub fn new(name: impl Into<String>, transport: McpTransport, scope: AccessScope) -> Self {
        Self {
            name: name.into(),
            transport,
            scope,
            trust: TrustLevel::default(),
            enabled: true,
            tool_defaults: ToolPolicyDefaults::default(),
        }
    }
}

/// Changes to a server; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct McpServerPatch {
    pub name: Option<String>,
    pub transport: Option<McpTransport>,
    pub enabled: Option<bool>,
    pub scope: Option<AccessScope>,
    pub trust: Option<TrustLevel>,
    pub tool_defaults: Option<ToolPolicyDefaults>,
}

const MAX_NAME: usize = 100;
const MAX_ARGS: usize = 256;
const MAX_ENV: usize = 256;
const MAX_HEADERS: usize = 64;

/// Reject configurations that could not work or would be unsafe to act on.
pub fn validate(name: &str, transport: &McpTransport) -> McpResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_NAME
        || trimmed.chars().any(char::is_control)
    {
        return Err(McpError::Invalid(format!(
            "server name must be 1 to {MAX_NAME} printable characters"
        )));
    }
    match transport {
        McpTransport::Stdio(c) => {
            if c.command.trim().is_empty() || c.command.chars().any(char::is_control) {
                return Err(McpError::Invalid("stdio command must not be empty".into()));
            }
            if c.args.len() > MAX_ARGS || c.env.len() > MAX_ENV {
                return Err(McpError::Invalid(
                    "too many arguments or environment variables".into(),
                ));
            }
            for name in c.env.keys().chain(c.env_passthrough.iter()) {
                if name.is_empty()
                    || name.contains(['=', '\0'])
                    || name.chars().any(char::is_control)
                {
                    return Err(McpError::Invalid(format!(
                        "invalid environment variable name {name:?}"
                    )));
                }
            }
            Ok(())
        }
        McpTransport::Http(c) => {
            let url = reqwest::Url::parse(&c.url)
                .map_err(|e| McpError::Invalid(format!("server URL: {e}")))?;
            let host = url.host_str().unwrap_or_default();
            let loopback = host.eq_ignore_ascii_case("localhost")
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback());
            match url.scheme() {
                "https" => {}
                "http" if loopback => {}
                "http" => {
                    return Err(McpError::Invalid(
                        "plain http is only allowed for loopback servers; use https".into(),
                    ));
                }
                other => {
                    return Err(McpError::Invalid(format!(
                        "unsupported URL scheme {other:?}"
                    )));
                }
            }
            if !url.username().is_empty() || url.password().is_some() {
                return Err(McpError::Invalid(
                    "credentials must not be embedded in the URL; use a secret reference".into(),
                ));
            }
            if c.headers.len() > MAX_HEADERS {
                return Err(McpError::Invalid("too many headers".into()));
            }
            for name in c.headers.keys() {
                if reqwest::header::HeaderName::from_bytes(name.as_bytes()).is_err() {
                    return Err(McpError::Invalid(format!("invalid header name {name:?}")));
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_spec_hash_changes_with_command_args_env_and_cwd() {
        let base = StdioConfig::new("npx", ["-y", "server"]);
        let h0 = base.launch_spec_hash().unwrap();
        assert_eq!(h0, base.clone().launch_spec_hash().unwrap());

        let mut other = base.clone();
        other.args.push("--flag".into());
        assert_ne!(h0, other.launch_spec_hash().unwrap());

        let mut other = base.clone();
        other.command = "node".into();
        assert_ne!(h0, other.launch_spec_hash().unwrap());

        let mut other = base.clone();
        other
            .env
            .insert("TOKEN".into(), SecretTemplate::secret("gh"));
        assert_ne!(h0, other.launch_spec_hash().unwrap());

        let mut other = base.clone();
        other.working_dir = Some("C:/elsewhere".into());
        assert_ne!(h0, other.launch_spec_hash().unwrap());

        let mut other = base;
        other.env_passthrough.push("AWS_SECRET_ACCESS_KEY".into());
        assert_ne!(h0, other.launch_spec_hash().unwrap());
    }

    #[test]
    fn scope_matches_company_or_employee() {
        let caller = CallScope::employee("c1", "e1");
        assert!(AccessScope::everyone().permits(&caller));
        assert!(AccessScope::company("c1").permits(&caller));
        assert!(AccessScope::employee("e1").permits(&caller));
        assert!(!AccessScope::company("c2").permits(&caller));
        assert!(!AccessScope::nobody().permits(&caller));
        assert!(!AccessScope::company("c1").permits(&CallScope::default()));
    }

    #[test]
    fn http_urls_must_be_https_unless_loopback() {
        let http = |url: &str| McpTransport::Http(HttpConfig::new(url));
        assert!(validate("s", &http("https://example.com/mcp")).is_ok());
        assert!(validate("s", &http("http://127.0.0.1:8080/mcp")).is_ok());
        assert!(validate("s", &http("http://localhost/mcp")).is_ok());
        assert!(validate("s", &http("http://example.com/mcp")).is_err());
        assert!(validate("s", &http("ftp://example.com/mcp")).is_err());
        assert!(validate("s", &http("https://user:pw@example.com/mcp")).is_err());
        assert!(validate("", &http("https://example.com/mcp")).is_err());
    }

    #[test]
    fn transport_lists_the_secrets_it_needs() {
        let mut stdio = StdioConfig::new("srv", [SecretTemplate::secret("b")]);
        stdio.env.insert("X".into(), SecretTemplate::secret("a"));
        stdio.env.insert("Y".into(), SecretTemplate::secret("a"));
        assert_eq!(
            McpTransport::Stdio(stdio).secret_refs(),
            vec![SecretRef::new("a"), SecretRef::new("b")]
        );
    }
}
