//! Starting points for the owner's required products, from
//! `docs/integrations/MUST_SUPPORT.md` (research of 2026-12-18). The owner
//! reviews and saves a preset; it is then ordinary owner-configured data.
//!
//! Flags marked "unconfirmed" below were not confirmed by the vendor's docs
//! for prompt delivery on stdin; check with `--help` of the installed
//! version before the first approval. No preset passes an auto-approve flag.
//! Presets in API-key mode are not valid until the owner acknowledges
//! [`crate::spec::API_KEY_EXPOSURE_WARNING`]; the Claude subscription preset
//! loads repository hooks and MCP config, so it runs only in repositories
//! the owner marked trusted.
//! DeepSeek has no CLI of its own: it is reached through the Claude Code
//! runtime in API-key mode with DeepSeek's Anthropic-compatible endpoint,
//! which is gateway work (see WIRING.md), not a preset here.

use crate::auth::{Allowance, ApiKeyConfig, AuthConfig, AuthMode, LoginCommand, StatusCheck};
use crate::spec::{ExternalAgentSpec, OutputFormat, PromptDelivery, RunStyle};

const TERMS: &str = "docs/integrations/MUST_SUPPORT.md";

fn base(
    id: &str,
    name: &str,
    exe: &str,
    args: &[&str],
    delivery: PromptDelivery,
    format: OutputFormat,
    auth: AuthConfig,
) -> ExternalAgentSpec {
    ExternalAgentSpec {
        id: id.into(),
        display_name: name.into(),
        executable: exe.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        prompt_delivery: delivery,
        output_format: format,
        env_passthrough: vec![],
        timeout_secs: 60 * 60,
        max_output_bytes: 8 * 1024 * 1024,
        version_args: vec!["--version".into()],
        default_model: None,
        auth,
        run_style: RunStyle::Headless,
        max_concurrent_runs: 1,
        concurrency_warning_acknowledged: false,
        concurrency_group: None,
        custom_cli_acknowledged: false,
        api_key_exposure_acknowledged: false,
        sandbox_notes: String::new(),
        account_of: None,
        account_dir: None,
    }
}

fn not_allowed(reason: &str) -> Allowance {
    Allowance::NotAllowed {
        reason: reason.into(),
    }
}

fn unclear(reason: &str) -> Allowance {
    Allowance::Unclear {
        reason: reason.into(),
    }
}

fn key(var: &str, secret_ref: &str) -> Option<ApiKeyConfig> {
    Some(ApiKeyConfig {
        env_var: var.into(),
        secret_ref: secret_ref.into(),
    })
}

/// Claude Code with the owner's own subscription: the owner's unmodified
/// `claude`, signed in by the owner. `claude -p` reads the task from stdin.
/// Without `--bare` it runs the repository's hooks and MCP servers, so it is
/// launched only in repositories the owner marked trusted.
pub fn claude_code_subscription() -> ExternalAgentSpec {
    let mut s = base(
        "claude-code",
        "Claude Code (your subscription)",
        "claude",
        &[
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "dontAsk",
        ],
        PromptDelivery::Stdin,
        OutputFormat::ClaudeStreamJson,
        AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: Allowance::Allowed,
            terms_source: format!("{TERMS} (Claude)"),
            login: Some(LoginCommand {
                args: vec!["auth".into(), "login".into()],
                instructions: "Claude Code opens Anthropic's website in your browser. Sign in \
                               there, then close this window."
                    .into(),
            }),
            // Official status command; its exit code when signed out is unconfirmed,
            // so the marker below is what decides.
            status: Some(StatusCheck {
                args: vec!["auth".into(), "status".into(), "--text".into()],
                signed_in_exit_codes: vec![0],
                signed_in_marker: None,
                signed_out_marker: Some("Not logged in".into()),
                timeout_secs: 20,
            }),
            key: key("ANTHROPIC_API_KEY", "extagent.claude-code"),
        },
    );
    s.concurrency_group = Some("claude-subscription".into());
    // Shown and part of the digest the owner approved, so it stays as saved
    // agents have it. The file rules are added to each launch (`files`).
    s.sandbox_notes = "--permission-mode dontAsk: anything not pre-allowed is denied, never \
                       auto-approved. Add --allowedTools from the employee's grants and \
                       --permission-prompt-tool once RivoBot serves the approval MCP tool."
        .into();
    s
}

/// Claude Code with a RivoBot-held key: `--bare` (no claude.ai login,
/// no repository hooks), key via ANTHROPIC_API_KEY.
pub fn claude_code_api_key() -> ExternalAgentSpec {
    let mut s = claude_code_subscription();
    s.id = "claude-code-key".into();
    s.display_name = "Claude Code (API key)".into();
    s.args.insert(1, "--bare".into());
    s.auth.mode = AuthMode::ApiKey;
    s.auth.login = None;
    s.auth.status = None;
    s.concurrency_group = Some("claude-api-key".into());
    s
}

/// Gemini CLI: Google sign-in for the CLI has ended; API key (or a Code
/// Assist licence configured in the CLI itself) only.
pub fn gemini_cli() -> ExternalAgentSpec {
    let mut s = base(
        "gemini-cli",
        "Gemini CLI (API key)",
        "gemini",
        &["--output-format", "stream-json"],
        // Unconfirmed: the task is read from stdin when it is not a terminal.
        PromptDelivery::Stdin,
        OutputFormat::GeminiStreamJson,
        AuthConfig {
            mode: AuthMode::ApiKey,
            vendor_login: not_allowed(
                "Google sign-in for Gemini CLI has ended; use an API key or a Code Assist licence",
            ),
            api_key: Allowance::Allowed,
            terms_source: format!("{TERMS} (Gemini)"),
            login: None,
            status: None,
            key: key("GEMINI_API_KEY", "extagent.gemini-cli"),
        },
    );
    s.sandbox_notes = "Default approval mode; never --yolo or --approval-mode yolo.".into();
    s
}

/// Antigravity CLI with the owner's Google account: whole tasks through
/// `agy -p`, never as a per-turn model proxy.
pub fn antigravity() -> ExternalAgentSpec {
    let mut s = base(
        "antigravity",
        "Antigravity (your Google account)",
        "agy",
        &["-p", "--output-format", "stream-json"],
        // Unconfirmed: whether `agy -p` reads the task from stdin.
        PromptDelivery::Stdin,
        OutputFormat::JsonLines,
        AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: not_allowed(
                "Antigravity takes a Gemini key in its own settings (modelProvider: gemini); \
                 RivoBot does not inject it",
            ),
            terms_source: format!("{TERMS} (Antigravity)"),
            login: Some(LoginCommand {
                // antigravity.google/docs/install, checked 2026-12-20.
                args: vec!["login".into()],
                instructions: "Antigravity opens Google's website in your browser. Sign in \
                               there, then close this window."
                    .into(),
            }),
            // Documented: exit code 0 when signed in, 1 when not.
            status: Some(StatusCheck {
                args: vec!["login".into(), "--status".into()],
                signed_in_exit_codes: vec![0],
                signed_in_marker: None,
                signed_out_marker: None,
                timeout_secs: 20,
            }),
            key: None,
        },
    );
    s.concurrency_group = Some("antigravity-account".into());
    s.sandbox_notes = "Scoped permissions.allow rules in Antigravity's settings.json; never \
                       --dangerously-skip-permissions."
        .into();
    s
}

/// Freebuff has no headless mode: only "Open in Freebuff", a visible
/// terminal in the worktree that the owner drives.
pub fn freebuff() -> ExternalAgentSpec {
    let mut s = base(
        "freebuff",
        "Freebuff (open in terminal)",
        "freebuff",
        &["--cwd", "{worktree}"],
        PromptDelivery::Stdin,
        OutputFormat::PlainText,
        AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: not_allowed("Freebuff has no API-key mode"),
            terms_source: format!("{TERMS} (Freebuff)"),
            login: None,
            status: None,
            key: None,
        },
    );
    s.run_style = RunStyle::VisibleTerminalOnly;
    s.sandbox_notes = "No unattended or scripted use; the owner drives the terminal.".into();
    s
}

/// Mistral Vibe: API key only until Mistral confirms the subscription route.
pub fn mistral_vibe() -> ExternalAgentSpec {
    let mut s = base(
        "mistral-vibe",
        "Mistral Vibe (API key)",
        "vibe",
        &[
            "--prompt-file",
            "{prompt_file}",
            "--output",
            "text",
            "--approval-policy",
            "accept-edits",
        ],
        PromptDelivery::FileArgument,
        OutputFormat::PlainText,
        AuthConfig {
            mode: AuthMode::ApiKey,
            vendor_login: unclear(
                "Mistral has not confirmed that another app may launch a signed-in Vibe",
            ),
            api_key: Allowance::Allowed,
            terms_source: format!("{TERMS} (Mistral)"),
            login: None,
            status: None,
            key: key("MISTRAL_API_KEY", "extagent.mistral-vibe"),
        },
    );
    s.sandbox_notes = "--approval-policy accept-edits: other tool calls are denied; never \
                       --auto-approve."
        .into();
    s
}

/// Meta Muse Code: API key only until Meta confirms the subscription route.
pub fn muse_code() -> ExternalAgentSpec {
    let mut s = base(
        "muse-code",
        "Muse Code (API key)",
        "muse",
        &["exec", "--json"],
        // Unconfirmed: whether `muse exec` reads the task from stdin.
        PromptDelivery::Stdin,
        OutputFormat::JsonLines,
        AuthConfig {
            mode: AuthMode::ApiKey,
            vendor_login: unclear(
                "Meta has not confirmed that another app may launch a signed-in Muse Code",
            ),
            api_key: Allowance::Allowed,
            terms_source: format!("{TERMS} (Muse Spark)"),
            login: None,
            status: None,
            key: key("META_API_KEY", "extagent.muse-code"),
        },
    );
    s.sandbox_notes = "Default approvals with the sandbox on; never --yolo.".into();
    s
}

/// GitHub Copilot CLI with the owner's own GitHub Copilot account (Copilot
/// Free included). This is account (subscription) access: requests count
/// against the owner's Copilot plan, not an API key RivoBot holds.
///
/// Flags from docs.github.com ("GitHub Copilot CLI command reference",
/// "Running GitHub Copilot CLI programmatically", checked 2026-12-18). The
/// documented non-interactive forms are `copilot -p "<prompt>"` and a prompt
/// piped to `copilot` on stdin. The prompt never goes on the command line
/// here, so the task is piped on stdin and `-p` is not passed (piped input
/// is ignored when `-p` is given). Unconfirmed: that a regular file on stdin
/// counts as "piped"; check with the installed version before the first
/// approval. `-s` prints only the agent's answer as text; the JSONL event
/// schema of `--output-format json` is not documented, so it is not used.
///
/// Sign-in is the vendor's own `copilot login` (browser or device code).
/// Copilot keeps its token in the OS credential store (or a file under its
/// own config folder); RivoBot never reads either, and the GitHub token
/// variables (`COPILOT_GITHUB_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN`) are never
/// passed through. No sign-in status command is documented, so the
/// connection state is "unknown" until a run reports a sign-in problem.
pub fn copilot_cli() -> ExternalAgentSpec {
    let mut s = base(
        "copilot-cli",
        "GitHub Copilot CLI (your Copilot account, not API)",
        "copilot",
        &["-s", "--no-color", "--no-ask-user", "--no-auto-update"],
        PromptDelivery::Stdin,
        OutputFormat::PlainText,
        AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: not_allowed(
                "GitHub Copilot CLI has no API-key mode: a GitHub token is still your Copilot \
                 account's access, and RivoBot does not hold or inject GitHub tokens; sign \
                 in with copilot login",
            ),
            terms_source: format!("{TERMS} (GitHub Copilot)"),
            login: Some(LoginCommand {
                args: vec!["login".into()],
                instructions: "A browser opens on github.com (or a device code is shown). Sign \
                               in with the GitHub account that has Copilot (Free, Pro, Pro+, \
                               Business or Enterprise), then close this window."
                    .into(),
            }),
            // No documented status command: a sign-in error in a run means signed out.
            status: None,
            key: None,
        },
    );
    s.concurrency_group = Some("copilot-account".into());
    s.sandbox_notes = "A task is started with --allow-tool=write, and only for an employee the \
                       owner allowed to change files. In a non-interactive run Copilot denies \
                       every other request that needs approval, and its own rules decide which \
                       folders it may write in. Never --allow-all, \
                       --allow-all-tools, --allow-all-paths, --yolo, --assisted-approval or \
                       --trust-folder. --no-auto-update keeps the detected version the one \
                       that runs."
        .into();
    s
}

/// The id of every preset, in the order of [`all`].
pub const KEYS: &[&str] = &[
    "claude-code",
    "claude-code-key",
    "gemini-cli",
    "antigravity",
    "freebuff",
    "mistral-vibe",
    "muse-code",
    "copilot-cli",
];

/// The stable key of the preset `spec` is, while it still carries the
/// preset's own name, so the screens can show that name in the owner's
/// language. `None` for a further account, a custom app or a preset the
/// owner renamed: then the saved name is shown as it is.
pub fn preset_key(spec: &ExternalAgentSpec) -> Option<&'static str> {
    if spec.account_of.is_some() {
        return None;
    }
    let key = KEYS.iter().copied().find(|k| *k == spec.id)?;
    all()
        .iter()
        .any(|p| p.id == key && p.display_name == spec.display_name)
        .then_some(key)
}

/// Every preset, for the Agents tab's "Add external agent" list.
pub fn all() -> Vec<ExternalAgentSpec> {
    vec![
        claude_code_subscription(),
        claude_code_api_key(),
        gemini_cli(),
        antigravity(),
        freebuff(),
        mistral_vibe(),
        muse_code(),
        copilot_cli(),
    ]
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn every_preset_has_its_key() {
        let ids: Vec<String> = all().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, KEYS);
        for p in all() {
            assert_eq!(preset_key(&p), Some(p.id.as_str()));
        }
    }

    #[test]
    fn a_renamed_preset_or_a_further_account_has_no_key() {
        let mut renamed = antigravity();
        renamed.display_name = "My Antigravity".into();
        assert_eq!(preset_key(&renamed), None);
        let mut account = claude_code_subscription();
        account.account_of = Some("claude-code".into());
        assert_eq!(preset_key(&account), None);
        let mut custom = gemini_cli();
        custom.id = "my-gemini".into();
        assert_eq!(preset_key(&custom), None);
    }
}
