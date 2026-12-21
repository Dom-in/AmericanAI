//! `ExternalAgentSpec`: how to run one vendor CLI. Owner-configured data,
//! never model-generated. Validation runs in code before every use.

use crate::auth::AuthConfig;
use crate::error::{ExtAgentError, ExtResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The only placeholders an argument template may contain.
pub const PLACEHOLDER_PROMPT_FILE: &str = "{prompt_file}";
pub const PLACEHOLDER_WORKTREE: &str = "{worktree}";
pub const PLACEHOLDER_MODEL: &str = "{model}";
const PLACEHOLDERS: &[&str] = &[
    PLACEHOLDER_PROMPT_FILE,
    PLACEHOLDER_WORKTREE,
    PLACEHOLDER_MODEL,
];

pub const MIN_TIMEOUT_SECS: u64 = 5;
pub const MAX_TIMEOUT_SECS: u64 = 24 * 60 * 60;
pub const MIN_OUTPUT_BYTES: u64 = 1024;
pub const MAX_OUTPUT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ARGS: usize = 64;
const MAX_ARG_LEN: usize = 4096;
const MAX_ENV_NAMES: usize = 32;

/// Variables that switch a CLI's approvals off; never passed through.
/// `COPILOT_ALLOW_ALL`: GitHub Copilot CLI grants every permission and loads
/// repository hooks.
pub const DENIED_ENV_NAMES: &[&str] = &["COPILOT_ALLOW_ALL"];

/// How the CLI's stdout is read. A closed set: each variant has a parser in
/// [`crate::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    /// Everything on stdout is the assistant's answer.
    PlainText,
    /// One JSON object per line, read with generic field heuristics.
    JsonLines,
    /// Claude Code `claude -p --output-format stream-json --verbose`. (The
    /// Agent SDK is never used with a subscription; only the owner's own
    /// unmodified `claude` binary is.)
    ClaudeStreamJson,
    /// Gemini CLI `--output-format stream-json`.
    GeminiStreamJson,
    /// The open Agent Client Protocol on stdin and stdout (see [`crate::acp`]).
    AgentClientProtocol,
}

/// Whether AmericanAI may run the CLI unattended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStyle {
    /// Whole tasks, headless (`claude -p`, `agy -p`, ...).
    #[default]
    Headless,
    /// No headless mode, or the terms allow only the owner driving it
    /// (Freebuff): AmericanAI only opens a visible terminal in the worktree.
    VisibleTerminalOnly,
}

/// Shown with the API-key mode and on the first-use approval card.
pub const API_KEY_EXPOSURE_WARNING: &str = "In API-key mode the key is in the CLI's environment. \
     The CLI's own shell tools inherit it, so the AI driving the CLI could read it (for example \
     by printing its environment). AmericanAI checks the output and the change set for the key, \
     but cannot stop it being sent elsewhere. Use a key with a spending limit, only for this CLI, \
     and rotate it if a run reports it leaked.";

/// Shown for executables that are not a known vendor CLI.
pub const CUSTOM_CLI_WARNING: &str = "This is not a known vendor CLI: its arguments are checked \
     only against the list of never-allowed flags, not against a vendor allowlist.";

/// How the prompt reaches the CLI. Never on the command line itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptDelivery {
    /// The template passes `{prompt_file}` (a path) and stdin is closed.
    FileArgument,
    /// The prompt file is connected to stdin (read-only), then EOF.
    Stdin,
    /// Sent as a message of the Agent Client Protocol.
    Protocol,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalAgentSpec {
    /// Stable owner-chosen id: lowercase letters, digits, `-` and `_`.
    pub id: String,
    /// For owner and settings only; elsewhere use [`Self::app_name`].
    pub display_name: String,
    /// A bare program name found on PATH (`claude`, `gemini`), or an
    /// absolute path the owner chose. Never a relative path.
    pub executable: String,
    /// Fixed argument list. Placeholders: `{prompt_file}`, `{worktree}`,
    /// `{model}`; no other braces. Passed to the program without a shell.
    pub args: Vec<String>,
    pub prompt_delivery: PromptDelivery,
    pub output_format: OutputFormat,
    /// Names of extra environment variables passed through from the app's
    /// environment. Secret-looking names are refused: keys travel only
    /// through the ApiKey auth mode.
    #[serde(default)]
    pub env_passthrough: Vec<String>,
    pub timeout_secs: u64,
    pub max_output_bytes: u64,
    /// Arguments that print the version (`--version`). No placeholders.
    #[serde(default = "default_version_args")]
    pub version_args: Vec<String>,
    /// Used for `{model}` when the launch does not choose one.
    #[serde(default)]
    pub default_model: Option<String>,
    pub auth: AuthConfig,
    #[serde(default)]
    pub run_style: RunStyle,
    /// Concurrent runs allowed per login or key (default 1). More than one on
    /// a vendor subscription needs `concurrency_warning_acknowledged`.
    #[serde(default = "one")]
    pub max_concurrent_runs: u32,
    /// The owner read the warning that parallel runs on one subscription may
    /// exceed the vendor's "ordinary, individual usage".
    #[serde(default)]
    pub concurrency_warning_acknowledged: bool,
    /// Specs sharing one login or key share one concurrency cap. Defaults to the id.
    #[serde(default)]
    pub concurrency_group: Option<String>,
    /// The owner accepted [`CUSTOM_CLI_WARNING`]; required for executables
    /// that are not a known vendor CLI.
    #[serde(default)]
    pub custom_cli_acknowledged: bool,
    /// The owner accepted [`API_KEY_EXPOSURE_WARNING`]; required for API-key mode.
    #[serde(default)]
    pub api_key_exposure_acknowledged: bool,
    /// Shown in settings: which of the vendor's own sandbox/permission flags
    /// this template uses and why.
    #[serde(default)]
    pub sandbox_notes: String,
    /// A further account of the same vendor app ([`crate::accounts`]): the id
    /// of the app's own entry. Left out of the JSON otherwise, so the digests
    /// (and approvals) of existing specs stay as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_of: Option<String>,
    /// The settings folder of a further account. Filled in by the store from
    /// the id, never stored and never accepted from a caller.
    #[serde(skip)]
    pub account_dir: Option<PathBuf>,
}

fn one() -> u32 {
    1
}

fn default_version_args() -> Vec<String> {
    vec!["--version".into()]
}

fn invalid(msg: impl Into<String>) -> ExtAgentError {
    ExtAgentError::InvalidSpec(msg.into())
}

impl ExternalAgentSpec {
    /// What messages, approvals and records of a company's work call this
    /// agent. A further account goes by its app there: what the owner called
    /// it is private, and people of that company read these texts.
    pub fn app_name(&self) -> &str {
        if self.account_of.is_none() {
            return &self.display_name;
        }
        crate::accounts::profile_of(self).map_or("this agent", |p| p.app)
    }

    /// Check every rule. Called on save and again before every launch.
    pub fn validate(&self) -> ExtResult<()> {
        validate_id(&self.id)?;
        if self.display_name.trim().is_empty() || self.display_name.len() > 128 {
            return Err(invalid("display name must be 1-128 characters"));
        }
        validate_executable(&self.executable)?;
        validate_template(&self.args, true, "args")?;
        validate_template(&self.version_args, false, "version_args")?;
        crate::argcheck::check_args(&self.executable, &self.args, "args")?;
        crate::argcheck::check_denied(&self.version_args, "version_args")?;
        if let Some(login) = &self.auth.login {
            crate::argcheck::check_denied(&login.args, "login.args")?;
        }
        if let Some(status) = &self.auth.status {
            crate::argcheck::check_denied(&status.args, "status.args")?;
        }
        if !crate::argcheck::is_known_vendor(&self.executable) && !self.custom_cli_acknowledged {
            return Err(invalid(format!(
                "{} is not a known vendor CLI; the owner must acknowledge: {CUSTOM_CLI_WARNING}",
                self.executable
            )));
        }
        if self.auth.mode == crate::auth::AuthMode::ApiKey && !self.api_key_exposure_acknowledged {
            return Err(invalid(format!(
                "API-key mode needs the owner to acknowledge: {API_KEY_EXPOSURE_WARNING}"
            )));
        }
        if !(1..=16).contains(&self.max_concurrent_runs) {
            return Err(invalid("max concurrent runs must be 1-16"));
        }
        if self.max_concurrent_runs > 1
            && self.auth.mode == crate::auth::AuthMode::VendorLogin
            && !self.concurrency_warning_acknowledged
        {
            return Err(invalid(
                "more than one concurrent run on a vendor subscription needs the owner to acknowledge the warning",
            ));
        }
        if self.run_style == RunStyle::Headless
            && self.prompt_delivery == PromptDelivery::FileArgument
            && !self
                .args
                .iter()
                .any(|a| a.contains(PLACEHOLDER_PROMPT_FILE))
        {
            return Err(invalid(
                "prompt delivery is file_argument but no argument contains {prompt_file}",
            ));
        }
        let speaks_acp = self.output_format == OutputFormat::AgentClientProtocol;
        if speaks_acp != (self.prompt_delivery == PromptDelivery::Protocol) {
            return Err(invalid(
                "the Agent Client Protocol carries both the task and the output; set both or neither",
            ));
        }
        if speaks_acp
            && self
                .args
                .iter()
                .any(|a| a.contains(PLACEHOLDER_PROMPT_FILE))
        {
            return Err(invalid(
                "the task is sent over the Agent Client Protocol; remove {prompt_file} from the arguments",
            ));
        }
        if self.env_passthrough.len() > MAX_ENV_NAMES {
            return Err(invalid(format!(
                "at most {MAX_ENV_NAMES} pass-through variables"
            )));
        }
        for name in &self.env_passthrough {
            validate_env_name(name)?;
            if DENIED_ENV_NAMES
                .iter()
                .any(|d| d.eq_ignore_ascii_case(name))
            {
                return Err(invalid(format!(
                    "{name} switches off the CLI's own approvals; never passed"
                )));
            }
            if aai_tools::process::is_secret_env_name(name) {
                return Err(invalid(format!(
                    "{name} looks like a secret; pass keys through the API key auth mode instead"
                )));
            }
        }
        if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&self.timeout_secs) {
            return Err(invalid(format!(
                "timeout must be {MIN_TIMEOUT_SECS}..={MAX_TIMEOUT_SECS} seconds"
            )));
        }
        if !(MIN_OUTPUT_BYTES..=MAX_OUTPUT_BYTES).contains(&self.max_output_bytes) {
            return Err(invalid(format!(
                "max output must be {MIN_OUTPUT_BYTES}..={MAX_OUTPUT_BYTES} bytes"
            )));
        }
        if let Some(m) = &self.default_model {
            validate_model(m)?;
        }
        self.auth.validate(&self.env_passthrough)?;
        crate::accounts::check(self)?;
        Ok(())
    }

    /// Whether the CLI may load hooks, MCP servers or permission rules from
    /// the repository. Assumed for every CLI (launchers such as `node
    /// cli.js` or renamed copies cannot be told apart) except Claude Code
    /// with `--bare`, which documents that it loads none.
    pub fn runs_repo_config(&self) -> bool {
        !(crate::argcheck::is_claude(&self.executable) && self.args.iter().any(|a| a == "--bare"))
    }

    /// Key of the concurrency cap this spec counts against.
    pub fn concurrency_key(&self) -> &str {
        self.concurrency_group.as_deref().unwrap_or(&self.id)
    }

    /// Whether the template needs a model name.
    pub fn needs_model(&self) -> bool {
        self.args.iter().any(|a| a.contains(PLACEHOLDER_MODEL))
    }

    /// SHA-256 of the whole spec. An owner approval is bound to this digest,
    /// so any change to the spec needs a new approval.
    pub fn digest(&self) -> ExtResult<String> {
        let bytes = serde_json::to_vec(self)?;
        Ok(hex::encode(Sha256::digest(&bytes)))
    }

    /// The argument list with placeholders filled in.
    pub fn render_args(
        &self,
        prompt_file: &Path,
        worktree: &Path,
        model: Option<&str>,
    ) -> ExtResult<Vec<OsString>> {
        let model = model.or(self.default_model.as_deref());
        if let Some(m) = model {
            validate_model(m)?;
        }
        let prompt_file = path_str(prompt_file)?;
        let worktree = path_str(worktree)?;
        self.args
            .iter()
            .map(|arg| {
                let mut out = arg.replace(PLACEHOLDER_PROMPT_FILE, prompt_file);
                out = out.replace(PLACEHOLDER_WORKTREE, worktree);
                if out.contains(PLACEHOLDER_MODEL) {
                    let m = model.ok_or_else(|| {
                        invalid("the template uses {model} but no model was chosen")
                    })?;
                    out = out.replace(PLACEHOLDER_MODEL, m);
                }
                Ok(OsString::from(out))
            })
            .collect()
    }
}

fn path_str(p: &Path) -> ExtResult<&str> {
    p.to_str()
        .ok_or_else(|| ExtAgentError::refused(p, "path is not valid Unicode"))
}

fn validate_id(id: &str) -> ExtResult<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(invalid(
            "id must be 1-64 characters of lowercase letters, digits, '-' or '_'",
        ))
    }
}

fn validate_executable(exe: &str) -> ExtResult<()> {
    if exe.trim().is_empty() || exe.contains('\0') || exe.len() > 1024 {
        return Err(invalid(
            "executable must be a program name or absolute path",
        ));
    }
    let has_separator = exe.contains(['/', '\\']) || exe.contains(':');
    if has_separator && !Path::new(exe).is_absolute() {
        return Err(invalid(
            "executable must be a bare program name on PATH or an absolute path, never relative",
        ));
    }
    Ok(())
}

/// Every argument is a literal with, at most, whole known placeholders.
pub(crate) fn validate_template(
    args: &[String],
    placeholders_allowed: bool,
    field: &str,
) -> ExtResult<()> {
    if args.len() > MAX_ARGS {
        return Err(invalid(format!("{field}: at most {MAX_ARGS} arguments")));
    }
    for arg in args {
        if arg.len() > MAX_ARG_LEN || arg.contains('\0') {
            return Err(invalid(format!(
                "{field}: argument too long or contains NUL"
            )));
        }
        let mut rest = arg.clone();
        if placeholders_allowed {
            for p in PLACEHOLDERS {
                rest = rest.replace(p, "");
            }
        }
        if rest.contains(['{', '}']) {
            return Err(invalid(format!(
                "{field}: {arg:?} contains braces that are not one of {{prompt_file}}, {{worktree}}, {{model}}{}",
                if placeholders_allowed {
                    ""
                } else {
                    " (no placeholders allowed here)"
                }
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_env_name(name: &str) -> ExtResult<()> {
    let mut chars = name.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    if first_ok && name.len() <= 128 && chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(())
    } else {
        Err(invalid(format!(
            "{name:?} is not a valid environment variable name"
        )))
    }
}

/// Model names are short identifiers; never something that looks like a flag.
pub fn validate_model(model: &str) -> ExtResult<()> {
    let ok = !model.is_empty()
        && model.len() <= 128
        && !model.starts_with('-')
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@'));
    if ok {
        Ok(())
    } else {
        Err(invalid(format!(
            "{model:?} is not an acceptable model name"
        )))
    }
}
