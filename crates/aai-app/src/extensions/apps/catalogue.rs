//! The curated list of apps (integrations) shown in the Marketplace.
//!
//! The list is data, not code: `crates/aai-app/data/apps.json`. Every entry
//! names a real server its publisher documents, with the URL of its source or
//! documentation and its license. An entry without them is refused, and so is
//! anything that could not be connected as described (a local program with
//! an empty command, a remote server off https, a credential the connection
//! uses but the entry never asks for).

use aai_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// The shipped list.
pub const BUILTIN_CATALOGUE: &str = include_str!("../../../data/apps.json");

/// The languages besides English that a summary may be given in (the app's locales).
pub const SUMMARY_LOCALES: [&str; 7] = ["pl", "sv", "de", "es", "fr", "uk", "pt-BR"];

/// Longest translated summary, in characters: a card shows one or two lines.
const MAX_SUMMARY_CHARS: usize = 300;

/// The only catalogue format this build reads.
pub const CATALOGUE_FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalogue {
    pub format: u32,
    /// When the entries were last checked against their sources (YYYY-MM-DD).
    pub checked: String,
    pub apps: Vec<AppEntry>,
}

/// Who stands behind an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    /// Made by the company behind the service.
    Official,
    /// Made by someone else.
    Community,
    /// Listed by a third party, publisher not checked.
    Unverified,
    /// Part of AmericanAI.
    Builtin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Productivity,
    Documents,
    Design,
    Research,
    Data,
    Automation,
    Coding,
    Hosting,
    Communication,
    Customers,
    Marketing,
    Finance,
    Other,
}

/// What a group of tools can do, as the publisher documents it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Write,
    Destructive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub group: String,
    pub access: Access,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedKind {
    /// A key or token from the service: a secret.
    ApiToken,
    /// A bot's token: a secret.
    BotToken,
    /// Signing in through the service's OAuth page.
    Oauth,
    /// A plain setting such as the address of your instance: not a secret.
    Setting,
}

impl NeedKind {
    pub fn is_secret(self) -> bool {
        matches!(self, Self::ApiToken | Self::BotToken)
    }
}

/// Something the owner has to provide to connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Need {
    pub id: String,
    pub kind: NeedKind,
    pub label: String,
    pub help_url: Option<String>,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RemoteAuth {
    None,
    /// `Authorization: Bearer <need>`.
    Bearer {
        need: String,
    },
    /// OAuth sign-in. Not supported by this build: the entry is shown, not connectable.
    Oauth,
}

/// What a local server needs on this computer to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    /// `npx`, from Node.js.
    Node,
    /// `uvx`, from uv.
    Uv,
    Docker,
    Binary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Connect {
    /// A hosted MCP server reached over HTTPS.
    Remote { url: String, auth: RemoteAuth },
    /// A program started on this computer, after the owner approves its exact command line.
    Local {
        runtime: Runtime,
        command: String,
        args: Vec<String>,
        /// Environment variable -> the need whose value it gets.
        env: BTreeMap<String, String>,
    },
    /// Part of AmericanAI, set up on its own settings page.
    Builtin { settings_path: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub provenance: Provenance,
    pub category: Category,
    /// Chosen for the featured row by whoever curates the list. Not popularity.
    pub featured: bool,
    /// A pinned version, or "hosted" / "built in".
    pub version: String,
    pub summary: String,
    /// `summary` in the other languages of the app, keyed by locale code
    /// ([`SUMMARY_LOCALES`]). Optional: an entry without one shows English.
    /// `description` stays English.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub summaries: BTreeMap<String, String>,
    pub description: String,
    pub website: String,
    pub privacy_url: Option<String>,
    /// The server's source code, or its publisher's documentation for a closed hosted one.
    pub source_url: String,
    pub docs_url: Option<String>,
    pub license: String,
    pub connect: Connect,
    pub needs: Vec<Need>,
    pub capabilities: Vec<Capability>,
    pub example_prompts: Vec<String>,
    /// The honest price: who charges what. Never "free" for a paid service.
    pub price_note: String,
    pub subscription_note: Option<String>,
}

/// Whether this build can connect an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Supported,
    /// The server only accepts OAuth sign-in, which this build does not do yet.
    OauthNotSupported,
    /// Set up elsewhere in AmericanAI.
    Builtin,
}

impl AppEntry {
    pub fn support(&self) -> Support {
        match &self.connect {
            Connect::Remote {
                auth: RemoteAuth::Oauth,
                ..
            } => Support::OauthNotSupported,
            Connect::Builtin { .. } => Support::Builtin,
            _ => Support::Supported,
        }
    }

    pub fn need(&self, id: &str) -> Option<&Need> {
        self.needs.iter().find(|n| n.id == id)
    }

    /// Needs the connection uses (in env or as the bearer token).
    fn used_needs(&self) -> Vec<&str> {
        match &self.connect {
            Connect::Remote {
                auth: RemoteAuth::Bearer { need },
                ..
            } => vec![need.as_str()],
            Connect::Local { env, .. } => env.values().map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }
}

/// Parse and check a catalogue.
pub fn parse_catalogue(json: &str) -> CoreResult<Catalogue> {
    let catalogue: Catalogue = serde_json::from_str(json)
        .map_err(|e| CoreError::Invalid(format!("app catalogue: {e}")))?;
    if catalogue.format != CATALOGUE_FORMAT {
        return Err(CoreError::Invalid(format!(
            "app catalogue format {} is not supported (this build reads {CATALOGUE_FORMAT})",
            catalogue.format
        )));
    }
    let mut ids = BTreeSet::new();
    for app in &catalogue.apps {
        validate(app).map_err(|e| CoreError::Invalid(format!("app {:?}: {e}", app.id)))?;
        if !ids.insert(app.id.as_str()) {
            return Err(CoreError::Invalid(format!(
                "app {:?} is listed twice",
                app.id
            )));
        }
    }
    Ok(catalogue)
}

/// The shipped catalogue, parsed once.
pub fn builtin_catalogue() -> CoreResult<&'static Catalogue> {
    static PARSED: OnceLock<Result<Catalogue, String>> = OnceLock::new();
    PARSED
        .get_or_init(|| parse_catalogue(BUILTIN_CATALOGUE).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| CoreError::Internal(e.clone()))
}

fn validate(app: &AppEntry) -> Result<(), String> {
    let id_ok = !app.id.is_empty()
        && app.id.len() <= 40
        && app
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        return Err("the id must be 1 to 40 of a-z, 0-9 and -".into());
    }
    for (field, value) in [
        ("name", &app.name),
        ("publisher", &app.publisher),
        ("version", &app.version),
        ("summary", &app.summary),
        ("description", &app.description),
        ("license", &app.license),
        ("price_note", &app.price_note),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{field} is empty"));
        }
    }
    for (locale, text) in &app.summaries {
        if !SUMMARY_LOCALES.contains(&locale.as_str()) {
            return Err(format!(
                "summaries: {locale:?} is not a language of the app"
            ));
        }
        if text.trim().is_empty() || text.chars().count() > MAX_SUMMARY_CHARS {
            return Err(format!(
                "summaries.{locale} is empty or longer than {MAX_SUMMARY_CHARS} characters"
            ));
        }
    }
    https(&app.source_url).map_err(|e| format!("source_url: {e}"))?;
    https(&app.website).map_err(|e| format!("website: {e}"))?;
    for (field, url) in [
        ("privacy_url", &app.privacy_url),
        ("docs_url", &app.docs_url),
    ] {
        if let Some(url) = url {
            https(url).map_err(|e| format!("{field}: {e}"))?;
        }
    }
    let mut need_ids = BTreeSet::new();
    for need in &app.needs {
        if need.id.trim().is_empty() || !need_ids.insert(need.id.as_str()) {
            return Err(format!("need {:?} is empty or listed twice", need.id));
        }
        if let Some(url) = &need.help_url {
            https(url).map_err(|e| format!("need {}: help_url: {e}", need.id))?;
        }
    }
    for used in app.used_needs() {
        let need = app
            .need(used)
            .ok_or_else(|| format!("the connection uses {used:?}, which is not in needs"))?;
        if need.kind == NeedKind::Oauth {
            return Err(format!(
                "{used:?} is an OAuth sign-in, not a value to pass on"
            ));
        }
    }
    match &app.connect {
        Connect::Remote { url, auth } => {
            https(url).map_err(|e| format!("connect.url: {e}"))?;
            if let RemoteAuth::Bearer { need } = auth
                && !app.need(need).is_some_and(|n| n.kind.is_secret())
            {
                return Err(format!("the bearer token {need:?} must be a secret need"));
            }
        }
        Connect::Local { command, env, .. } => {
            if command.trim().is_empty() || command.chars().any(char::is_control) {
                return Err("connect.command is empty".into());
            }
            if env.keys().any(|k| k.is_empty() || k.contains(['=', '\0'])) {
                return Err("connect.env has an invalid variable name".into());
            }
        }
        Connect::Builtin { settings_path } => {
            if !settings_path.starts_with('/') {
                return Err("connect.settings_path must be an app path".into());
            }
        }
    }
    if app.capabilities.is_empty() {
        return Err("capabilities is empty: say what an employee could do".into());
    }
    Ok(())
}

fn https(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    if parsed.scheme() != "https" || parsed.host_str().is_none_or(str::is_empty) {
        return Err(format!("{url:?} is not an https address"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "catalogue_tests.rs"]
mod tests;
