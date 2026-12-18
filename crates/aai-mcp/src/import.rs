//! Importing the common `mcpServers` JSON configuration.
//!
//! Users already have server lists in the shape popularised by Claude Desktop
//! (`{"mcpServers": {name: {command, args, env}}}`) and its relatives (VS Code
//! `{"servers": ...}`, entries with `url`/`headers`). Those files routinely
//! contain credentials, either as `${VAR}` references or pasted in clear.
//!
//! Importing never puts a credential into a server configuration:
//! * `${VAR}`, `${env:VAR}` and `${input:id}` become secret references;
//! * literal values of secret-looking environment variables, and all literal
//!   header values, are lifted out into [`ImportedSecret`]s for the
//!   application to move into its credential store, and replaced by references.

use crate::config::{
    AccessScope, HttpConfig, McpTransport, NewMcpServer, StdioConfig, TrustLevel, validate,
};
use crate::error::{McpError, McpResult};
use crate::namespace::{slugify, unique_slug};
use crate::policy::ToolPolicyDefaults;
use crate::sanitize::sanitize_line;
use crate::secrets::{SecretRef, SecretTemplate, TemplatePart};
use crate::transport::env::is_sensitive_env_name;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

/// Largest configuration document accepted.
const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_SERVERS: usize = 100;

/// A secret value found in clear in an imported configuration. `Debug` never prints it.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    /// The value itself, for handing to the credential store.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

/// A credential lifted out of an imported configuration. The application
/// must store `value` under `reference`; this crate does not keep it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSecret {
    pub reference: SecretRef,
    pub value: SecretValue,
    /// Where it was found, e.g. `github: env GITHUB_TOKEN`.
    pub origin: String,
}

/// A reference the configuration needs but gave no value for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredSecret {
    pub reference: SecretRef,
    /// Where it is used and what it was called in the configuration.
    pub origin: String,
}

/// How imported servers are set up.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportOptions {
    pub scope: AccessScope,
    pub trust: TrustLevel,
    pub tool_defaults: ToolPolicyDefaults,
}

impl ImportOptions {
    pub fn new(scope: AccessScope) -> Self {
        Self {
            scope,
            trust: TrustLevel::default(),
            tool_defaults: ToolPolicyDefaults::default(),
        }
    }
}

/// One server read from a configuration, with the slug its secret references were built on.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedServer {
    pub slug: String,
    pub server: NewMcpServer,
}

/// The outcome of reading a configuration document. Nothing has been persisted yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedImport {
    pub servers: Vec<ParsedServer>,
    pub secrets_found: Vec<ImportedSecret>,
    pub secrets_required: Vec<RequiredSecret>,
    /// Entries skipped and things the user should know, in plain language.
    pub warnings: Vec<String>,
}

/// Editor variables that are not secrets and that this application cannot expand.
const EDITOR_VARIABLES: &[&str] = &[
    "workspaceFolder",
    "workspaceFolderBasename",
    "workspaceRoot",
    "userHome",
    "cwd",
    "file",
    "pathSeparator",
    "/",
];

struct Context<'a> {
    slug: &'a str,
    name: &'a str,
    out: &'a mut ParsedImport,
}

impl Context<'_> {
    fn reference(&self, key: &str) -> SecretRef {
        SecretRef::new(format!("mcp/{}/{key}", self.slug))
    }

    fn require(&mut self, key: &str, place: &str, written: &str) -> SecretRef {
        let reference = self.reference(key);
        if !self
            .out
            .secrets_required
            .iter()
            .any(|r| r.reference == reference)
            && !self
                .out
                .secrets_found
                .iter()
                .any(|s| s.reference == reference)
        {
            self.out.secrets_required.push(RequiredSecret {
                reference: reference.clone(),
                origin: format!("{}: {place} (written as {written})", self.name),
            });
        }
        reference
    }

    fn lift(&mut self, key: &str, place: &str, value: &str) -> SecretTemplate {
        let reference = self.reference(key);
        self.out
            .secrets_required
            .retain(|r| r.reference != reference);
        self.out.secrets_found.push(ImportedSecret {
            reference: reference.clone(),
            value: SecretValue(value.to_string()),
            origin: format!("{}: {place}", self.name),
        });
        SecretTemplate(vec![TemplatePart::Secret { reference }])
    }

    fn warn(&mut self, text: String) {
        self.out.warnings.push(format!("{}: {text}", self.name));
    }

    /// Turn a configuration string into a recipe, replacing `${...}` references.
    fn template(&mut self, text: &str, place: &str) -> SecretTemplate {
        let mut parts: Vec<TemplatePart> = Vec::new();
        let mut literal = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("${") {
            let Some(length) = rest[start + 2..].find('}') else {
                break;
            };
            let inner = &rest[start + 2..start + 2 + length];
            let written = &rest[start..start + 2 + length + 1];
            literal.push_str(&rest[..start]);
            rest = &rest[start + 2 + length + 1..];

            let (variable, default) = match inner.split_once(":-") {
                Some((variable, default)) => (variable, Some(default)),
                None => (inner, None),
            };
            let variable = variable
                .strip_prefix("env:")
                .or_else(|| variable.strip_prefix("input:"))
                .unwrap_or(variable);
            let is_identifier = !variable.is_empty()
                && variable
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
            if EDITOR_VARIABLES.contains(&inner) {
                self.warn(format!(
                    "{place} uses the editor variable {written}, which is not expanded here"
                ));
                literal.push_str(written);
            } else if is_identifier {
                if default.is_some() {
                    self.warn(format!("{place}: the default in {written} was dropped; store a value for the secret instead"));
                }
                if !literal.is_empty() {
                    parts.push(TemplatePart::Text {
                        text: std::mem::take(&mut literal),
                    });
                }
                let reference = self.require(variable, place, written);
                parts.push(TemplatePart::Secret { reference });
            } else {
                literal.push_str(written);
            }
        }
        literal.push_str(rest);
        if !literal.is_empty() || parts.is_empty() {
            parts.push(TemplatePart::Text { text: literal });
        }
        SecretTemplate(parts)
    }
}

/// Heuristic for values that are credentials even though nothing says so.
fn looks_like_credential(value: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "gho_",
        "ghs_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "xapp-",
        "AKIA",
        "AIza",
        "Bearer ",
        "Basic ",
    ];
    if PREFIXES.iter().any(|p| value.starts_with(p)) {
        return true;
    }
    let token_like = value.len() >= 32
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '='));
    token_like
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| c.is_ascii_alphabetic())
}

fn string_map(value: Option<&Value>) -> Vec<(String, String)> {
    let Some(Value::Object(map)) = value else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some((k.clone(), s.clone())),
            Value::Number(n) => Some((k.clone(), n.to_string())),
            Value::Bool(b) => Some((k.clone(), b.to_string())),
            _ => None,
        })
        .collect()
}

fn parse_entry(entry: &Map<String, Value>, ctx: &mut Context<'_>) -> Result<McpTransport, String> {
    let url = ["url", "serverUrl", "httpUrl"]
        .iter()
        .find_map(|k| entry.get(*k))
        .and_then(Value::as_str);
    let kind = entry
        .get("type")
        .or_else(|| entry.get("transport"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();

    if let Some(command) = entry.get("command").and_then(Value::as_str) {
        if command.contains("${") {
            return Err(
                "the command itself contains a variable reference, which is not supported".into(),
            );
        }
        let mut config = StdioConfig::new(command, Vec::<SecretTemplate>::new());
        if let Some(Value::Array(args)) = entry.get("args") {
            for (index, arg) in args.iter().enumerate() {
                let text = match arg {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    _ => return Err(format!("argument {index} is not a string")),
                };
                if !text.contains("${") && looks_like_credential(&text) {
                    ctx.warn(format!("argument {index} looks like a credential and is stored in the configuration; prefer an environment secret"));
                }
                config
                    .args
                    .push(ctx.template(&text, &format!("argument {index}")));
            }
        }
        for (name, value) in string_map(entry.get("env")) {
            let place = format!("env {name}");
            let template = if value.contains("${") {
                ctx.template(&value, &place)
            } else if !value.is_empty()
                && (is_sensitive_env_name(&name) || looks_like_credential(&value))
            {
                ctx.lift(&name, &place, &value)
            } else {
                SecretTemplate::plain(value)
            };
            config.env.insert(name, template);
        }
        if let Some(cwd) = entry.get("cwd").and_then(Value::as_str) {
            config.working_dir = Some(cwd.into());
        }
        return Ok(McpTransport::Stdio(config));
    }

    if let Some(url) = url {
        if url.contains("${") {
            return Err("the URL contains a variable reference, which is not supported".into());
        }
        if kind == "sse" {
            ctx.warn("configured for the deprecated HTTP+SSE transport; it is imported as Streamable HTTP and will only work if the server also speaks that".into());
        }
        let mut config = HttpConfig::new(url);
        for (name, value) in string_map(entry.get("headers")) {
            let place = format!("header {name}");
            let template = if value.contains("${") {
                ctx.template(&value, &place)
            } else {
                ctx.lift(&format!("header/{name}"), &place, &value)
            };
            config.headers.insert(name, template);
        }
        return Ok(McpTransport::Http(config));
    }
    Err("entry has neither a command nor a url".into())
}

fn server_map(root: &Value) -> Option<&Map<String, Value>> {
    let object = root.as_object()?;
    for key in ["mcpServers", "servers"] {
        if let Some(Value::Object(map)) = object.get(key) {
            return Some(map);
        }
    }
    if let Some(Value::Object(map)) = object.get("mcp").and_then(|m| m.get("servers")) {
        return Some(map);
    }
    // A bare map of servers, as sometimes pasted without the wrapper.
    let bare = !object.is_empty()
        && object.values().all(|v| {
            v.as_object()
                .is_some_and(|o| o.contains_key("command") || o.contains_key("url"))
        });
    bare.then_some(object)
}

/// Read a configuration document. `taken_slugs` are slugs already in use, so
/// the secret references generated here are unique to each new server.
pub fn parse_mcp_config(
    json: &str,
    options: &ImportOptions,
    taken_slugs: &HashSet<String>,
) -> McpResult<ParsedImport> {
    if json.len() > MAX_CONFIG_BYTES {
        return Err(McpError::Invalid("configuration is too large".into()));
    }
    let root: Value = serde_json::from_str(json)
        .map_err(|e| McpError::Invalid(format!("configuration is not valid JSON: {e}")))?;
    let servers = server_map(&root).ok_or_else(|| {
        McpError::Invalid("no \"mcpServers\" (or \"servers\") object found".into())
    })?;

    let mut out = ParsedImport::default();
    let mut taken = taken_slugs.clone();
    // Sorted, so the same document always produces the same slugs.
    let ordered: BTreeMap<&String, &Value> = servers.iter().collect();
    for (raw_name, entry) in ordered {
        let name = sanitize_line(raw_name, 100);
        if out.servers.len() >= MAX_SERVERS {
            out.warnings.push(format!(
                "more than {MAX_SERVERS} servers; the rest were skipped"
            ));
            break;
        }
        let Some(entry) = entry.as_object() else {
            out.warnings
                .push(format!("{name}: skipped, entry is not an object"));
            continue;
        };
        if name.is_empty() {
            out.warnings
                .push("skipped a server with an empty name".into());
            continue;
        }
        let slug = unique_slug(&slugify(&name), &taken);
        let before = (out.secrets_found.len(), out.secrets_required.len());
        let parsed = parse_entry(
            entry,
            &mut Context {
                slug: &slug,
                name: &name,
                out: &mut out,
            },
        );
        let transport =
            match parsed.and_then(|t| validate(&name, &t).map(|()| t).map_err(|e| e.to_string())) {
                Ok(transport) => transport,
                Err(reason) => {
                    // Nothing of a skipped entry is kept, including its secrets.
                    out.secrets_found.truncate(before.0);
                    out.secrets_required.truncate(before.1);
                    out.warnings.push(format!("{name}: skipped, {reason}"));
                    continue;
                }
            };
        let enabled = !entry
            .get("disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        taken.insert(slug.clone());
        out.servers.push(ParsedServer {
            slug,
            server: NewMcpServer {
                name,
                transport,
                scope: options.scope.clone(),
                trust: options.trust,
                enabled,
                tool_defaults: options.tool_defaults,
            },
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import(json: &str) -> ParsedImport {
        parse_mcp_config(
            json,
            &ImportOptions::new(AccessScope::everyone()),
            &HashSet::new(),
        )
        .unwrap()
    }

    const DESKTOP: &str = r#"{
      "mcpServers": {
        "github": {
          "command": "npx",
          "args": ["-y", "@modelcontextprotocol/server-github", "--user=${GH_USER}"],
          "env": {
            "GITHUB_PERSONAL_ACCESS_TOKEN": "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "API_BASE": "${env:GH_API_BASE}",
            "LOG_LEVEL": "debug"
          }
        },
        "filesystem": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "C:\\Users\\me\\Documents"]},
        "remote": {"type": "http", "url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer ${REMOTE_TOKEN}", "X-Api-Key": "literal-key-value"}},
        "broken": {"args": []},
        "insecure": {"url": "http://example.com/mcp"}
      }
    }"#;

    #[test]
    fn claude_desktop_shape_is_imported() {
        let parsed = import(DESKTOP);
        let names: Vec<&str> = parsed
            .servers
            .iter()
            .map(|s| s.server.name.as_str())
            .collect();
        assert_eq!(names, ["filesystem", "github", "remote"]);
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.starts_with("broken: skipped"))
        );
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.starts_with("insecure: skipped") && w.contains("https"))
        );
        let McpTransport::Stdio(fs) = &parsed.servers[0].server.transport else {
            panic!("stdio expected")
        };
        assert_eq!(fs.command, "npx");
        assert_eq!(
            fs.args[2],
            SecretTemplate::plain("C:\\Users\\me\\Documents")
        );
    }

    #[test]
    fn secrets_become_references_and_values_never_stay_in_the_configuration() {
        let parsed = import(DESKTOP);
        let stored =
            serde_json::to_string(&parsed.servers.iter().map(|s| &s.server).collect::<Vec<_>>())
                .unwrap();
        assert!(!stored.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
        assert!(!stored.contains("literal-key-value"));

        let github = &parsed.servers[1];
        let McpTransport::Stdio(config) = &github.server.transport else {
            panic!("stdio expected")
        };
        assert_eq!(
            config.env["GITHUB_PERSONAL_ACCESS_TOKEN"],
            SecretTemplate::secret("mcp/github/GITHUB_PERSONAL_ACCESS_TOKEN")
        );
        assert_eq!(
            config.env["API_BASE"],
            SecretTemplate::secret("mcp/github/GH_API_BASE")
        );
        assert_eq!(config.env["LOG_LEVEL"], SecretTemplate::plain("debug"));
        assert_eq!(
            config.args[2].display(),
            "--user=${secret:mcp/github/GH_USER}"
        );

        let McpTransport::Http(remote) = &parsed.servers[2].server.transport else {
            panic!("http expected")
        };
        assert_eq!(
            remote.headers["Authorization"].display(),
            "Bearer ${secret:mcp/remote/REMOTE_TOKEN}"
        );
        assert_eq!(
            remote.headers["X-Api-Key"],
            SecretTemplate::secret("mcp/remote/header/X-Api-Key")
        );

        // Literal credentials are handed back for the credential store, references without values are listed.
        let found: Vec<(&str, &str)> = parsed
            .secrets_found
            .iter()
            .map(|s| (s.reference.as_str(), s.value.expose()))
            .collect();
        assert!(found.contains(&(
            "mcp/github/GITHUB_PERSONAL_ACCESS_TOKEN",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
        )));
        assert!(found.contains(&("mcp/remote/header/X-Api-Key", "literal-key-value")));
        let required: Vec<&str> = parsed
            .secrets_required
            .iter()
            .map(|r| r.reference.as_str())
            .collect();
        assert_eq!(
            required,
            [
                "mcp/github/GH_USER",
                "mcp/github/GH_API_BASE",
                "mcp/remote/REMOTE_TOKEN"
            ]
        );
        assert!(!format!("{:?}", parsed.secrets_found).contains("ghp_"));
    }

    #[test]
    fn vs_code_shape_inputs_and_defaults_are_understood() {
        let parsed = import(
            r#"{"servers": {
                "Perplexity": {"type": "stdio", "command": "npx", "args": ["-y", "server-perplexity-ask"], "env": {"PERPLEXITY_API_KEY": "${input:perplexity-key}"}},
                "Local": {"command": "${workspaceFolder}/run", "args": []},
                "Paths": {"command": "node", "args": ["${workspaceFolder}/server.js", "${PORT:-3000}"]},
                "Old": {"type": "sse", "url": "https://old.example.com/sse", "disabled": true}
            }}"#,
        );
        let names: Vec<&str> = parsed
            .servers
            .iter()
            .map(|s| s.server.name.as_str())
            .collect();
        assert_eq!(names, ["Old", "Paths", "Perplexity"]);
        assert!(!parsed.servers[0].server.enabled);
        assert!(parsed.warnings.iter().any(|w| w.contains("HTTP+SSE")));
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.starts_with("Local: skipped"))
        );
        assert!(
            parsed
                .warnings
                .iter()
                .any(|w| w.contains("editor variable"))
        );
        assert!(parsed.warnings.iter().any(|w| w.contains("default")));
        let McpTransport::Stdio(paths) = &parsed.servers[1].server.transport else {
            panic!("stdio expected")
        };
        assert_eq!(
            paths.args[0],
            SecretTemplate::plain("${workspaceFolder}/server.js")
        );
        assert_eq!(paths.args[1], SecretTemplate::secret("mcp/paths/PORT"));
        let McpTransport::Stdio(perplexity) = &parsed.servers[2].server.transport else {
            panic!("stdio expected")
        };
        assert_eq!(
            perplexity.env["PERPLEXITY_API_KEY"],
            SecretTemplate::secret("mcp/perplexity/perplexity-key")
        );
    }

    #[test]
    fn slugs_avoid_existing_servers_so_references_do_not_collide() {
        let taken: HashSet<String> = ["github".to_string()].into();
        let parsed = parse_mcp_config(
            r#"{"mcpServers": {"GitHub": {"command": "x", "env": {"TOKEN": "${T}"}}}}"#,
            &ImportOptions::new(AccessScope::nobody()),
            &taken,
        )
        .unwrap();
        assert_eq!(parsed.servers[0].slug, "github-2");
        assert_eq!(
            parsed.secrets_required[0].reference.as_str(),
            "mcp/github-2/T"
        );
    }

    #[test]
    fn unusable_documents_are_rejected() {
        let options = ImportOptions::new(AccessScope::everyone());
        for bad in ["not json", "[]", "{}", r#"{"mcpServers": []}"#] {
            assert!(
                parse_mcp_config(bad, &options, &HashSet::new()).is_err(),
                "{bad}"
            );
        }
        // A bare map of servers is accepted.
        assert_eq!(import(r#"{"a": {"command": "x"}}"#).servers.len(), 1);
    }
}
