//! What a vendor CLI may do with files during a task, decided here and not in
//! the saved spec.
//!
//! The owner allows an employee to change files ([`PERM_CHANGE_FILES`]); the
//! gate checks that before anything starts. This module turns the yes into the
//! CLI's own documented switches, and into nothing more: reading and changing
//! files in the work folder, no commands, no web, no MCP servers, no hooks.
//!
//! Claude Code (code.claude.com/docs, checked 2026-12-21):
//!
//! * `--permission-mode dontAsk` (in the preset) denies every call that would
//!   ask. Edits would ask, so without a rule nothing can be written.
//! * `--allowedTools "Edit(./**)"` is that rule. "`Edit` rules apply to all
//!   built-in tools that edit files", so it covers `Write`; `./` is the
//!   current directory. Through a link a rule counts "only when both the
//!   requested path and the file it resolves to match".
//! * `permissions.block{Writes,Reads}OutsideWorkingDirectories` make the file
//!   tools refuse other places in every mode; [`CLAUDE_MIN_VERSION`] has both.
//! * `--restricted` takes command tools and the web away, confines the file
//!   tools and loads only managed settings and `--settings`, so neither the
//!   owner's own settings nor the repository's can widen any of this.
//! * `--tools` names the only built-in tools left; `--strict-mcp-config`
//!   without a config starts no MCP server.
//! * In this mode writes to `.git`, `.claude`, `.mcp.json` and the like are
//!   denied by Claude Code itself. The deny rules repeat it for every path
//!   this app treats as agent configuration.
//!
//! What an organisation's administrator installed cannot be switched off.

use crate::argcheck::is_claude;
use crate::diff::{INSTRUCTION_FILES, REPO_CONFIG_PATHS};
use crate::paths::PRIVATE_DIR;
use crate::spec::{ExternalAgentSpec, OutputFormat};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;

/// The employee may change files. The same permission as for AmericanAI's own
/// tools, limited by the company's allowed tools.
pub const PERM_CHANGE_FILES: &str = aai_tools::perm::FS_WRITE;

/// The first Claude Code with both hard limits on the working directory.
pub const CLAUDE_MIN_VERSION: (u64, u64, u64) = (2, 1, 314);

/// What is known about a CLI changing files when nobody is there to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileWork {
    /// This app sets and checks the limits: the work folder and nothing else.
    Limited,
    /// The vendor documents that it changes files in its working folder; the
    /// limits are the vendor's own.
    OwnRules,
    /// The vendor documents that edits are refused when nobody can be asked.
    Refused,
    /// Not documented, or never confirmed.
    Unknown,
}

fn is(spec: &ExternalAgentSpec, name: &str) -> bool {
    Path::new(&spec.executable)
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name))
}

pub fn file_work(spec: &ExternalAgentSpec) -> FileWork {
    if spec.output_format == OutputFormat::AgentClientProtocol {
        FileWork::Unknown
    } else if is_claude(&spec.executable) {
        FileWork::Limited
    } else if is(spec, "copilot") || is(spec, "vibe") || is(spec, "agy") {
        // Copilot: `--allow-tool=write`, see `limits`. Vibe: `accept-edits`
        // "auto-approves file edits", outside the folder it asks, which is a
        // no here. Antigravity: "workspace file edits... run automatically".
        FileWork::OwnRules
    } else if is(spec, "gemini") {
        // "ask_user [...] In non-interactive mode, this is treated as deny."
        // `auto_edit` would allow edits, but no limit to the folder is
        // documented, so it is not passed.
        FileWork::Refused
    } else {
        FileWork::Unknown
    }
}

/// Added to a launch: flags, variables, a settings file and a sentence for
/// the agent about what it can do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Limits {
    pub args: Vec<&'static str>,
    pub env: &'static [(&'static str, &'static str)],
    /// Content of the file passed with `--settings`.
    pub settings: Option<String>,
    pub briefing: &'static str,
}

const CLAUDE_ARGS: &[&str] = &[
    "--restricted",
    "--strict-mcp-config",
    "--tools",
    "Read,Edit,Write,Glob,Grep",
    "--allowedTools",
    "Edit(./**)",
];

/// Its notes for later sessions are kept outside the work folder: off.
const CLAUDE_ENV: &[(&str, &str)] = &[
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
    ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
];

const CLAUDE_BRIEFING: &str = "\n\nYou can read and change files in the current folder and \
     nowhere else. You cannot run commands or tests, and you cannot use the web. If the work \
     needs any of that, do what you can and say plainly in your last message what was not run.";

/// `own_folder`: a folder this app made, where instruction files for agents
/// are never kept either.
pub(crate) fn limits(spec: &ExternalAgentSpec, own_folder: bool) -> Limits {
    if file_work(spec) == FileWork::Limited {
        return Limits {
            args: CLAUDE_ARGS.to_vec(),
            env: CLAUDE_ENV,
            settings: Some(claude_settings(own_folder)),
            briefing: CLAUDE_BRIEFING,
        };
    }
    // docs.github.com "Copilot CLI programmatic reference": requests that need
    // approval are denied without it. Its own path check stays on, because
    // `--allow-all-paths` is never passed.
    if is(spec, "copilot") && !spec.args.iter().any(|a| a.starts_with("--allow-tool")) {
        return Limits {
            args: vec!["--allow-tool=write"],
            ..Limits::default()
        };
    }
    Limits::default()
}

fn claude_settings(own_folder: bool) -> String {
    // A deny rule without a leading slash matches at any depth.
    let mut deny = Vec::new();
    // `.git` is a file in a worktree and a folder elsewhere. The private
    // folder holds these settings and the prompt.
    let folders = [".git/".to_string(), format!("{PRIVATE_DIR}/")];
    let config = REPO_CONFIG_PATHS.iter().map(|p| (*p).to_string());
    for path in folders.into_iter().chain(config) {
        match path.strip_suffix('/') {
            Some(dir) => deny.extend([format!("Edit({dir})"), format!("Edit({dir}/**)")]),
            None => deny.push(format!("Edit({path})")),
        }
    }
    if own_folder {
        for name in INSTRUCTION_FILES {
            let usual = name.trim_end_matches(".md").to_ascii_uppercase();
            deny.extend([format!("Edit({name})"), format!("Edit({usual}.md)")]);
        }
    }
    json!({
        "disableAllHooks": true,
        "disableClaudeAiConnectors": true,
        "permissions": {
            "blockWritesOutsideWorkingDirectories": true,
            "blockReadsOutsideWorkingDirectories": true,
            "deny": deny,
        },
    })
    .to_string()
}

/// The saved arguments without the tool rules in them: which tools a run may
/// use is decided here.
pub(crate) fn without_tool_rules(spec: &ExternalAgentSpec) -> ExternalAgentSpec {
    const RULES: [&str; 2] = ["--allowedTools", "--allowed-tools"];
    let mut spec = spec.clone();
    if file_work(&spec) != FileWork::Limited {
        return spec;
    }
    let mut skip = false;
    spec.args.retain(|a| {
        if std::mem::take(&mut skip) {
            return false;
        }
        skip = RULES.contains(&a.as_str());
        !skip && !RULES.iter().any(|r| a.starts_with(&format!("{r}=")))
    });
    spec
}

/// `Some(version found)` when the installed CLI is too old, or does not say
/// its version, for the limits it would be given.
pub(crate) fn too_old(spec: &ExternalAgentSpec, version: Option<&str>) -> Option<String> {
    if file_work(spec) != FileWork::Limited {
        return None;
    }
    let found = version.and_then(parse_version);
    (found.is_none_or(|v| v < (CLAUDE_MIN_VERSION, true)))
        .then(|| version.unwrap_or("not reported").to_string())
}

/// The first `1.2.3` in the text, and whether it is a release: a pre-release
/// (`1.2.3-beta`) sorts before its release.
fn parse_version(text: &str) -> Option<((u64, u64, u64), bool)> {
    text.split_whitespace().find_map(|word| {
        let mut parts = word.trim_start_matches('v').splitn(3, '.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let last = parts.next()?;
        let digits = last
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(last.len());
        let release = !last[digits..].starts_with('-');
        Some(((major, minor, last[..digits].parse().ok()?), release))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn claude_gets_file_tools_only_and_the_hard_limits() {
        let l = limits(&presets::claude_code_subscription(), false);
        let has = |flag: &str, value: &str| l.args.windows(2).any(|w| w == [flag, value]);
        assert!(has("--tools", "Read,Edit,Write,Glob,Grep"));
        assert!(has("--allowedTools", "Edit(./**)"));
        assert!(l.args.contains(&"--restricted") && l.args.contains(&"--strict-mcp-config"));
        let s: serde_json::Value = serde_json::from_str(&l.settings.unwrap()).unwrap();
        let p = &s["permissions"];
        assert_eq!(p["blockWritesOutsideWorkingDirectories"], true);
        assert_eq!(p["blockReadsOutsideWorkingDirectories"], true);
        assert_eq!(s["disableAllHooks"], true);
        assert!(p.get("allow").is_none());
        let denies = |rule: &str| p["deny"].as_array().unwrap().iter().any(|r| r == rule);
        assert!(denies("Edit(.git/**)") && denies("Edit(.claude/**)") && denies("Edit(.mcp.json)"));
        // A repository's own CLAUDE.md is its content; in our folders it is not.
        assert!(!denies("Edit(CLAUDE.md)"));
        let own = limits(&presets::claude_code_api_key(), true);
        assert!(own.settings.unwrap().contains("Edit(CLAUDE.md)"));
    }

    #[test]
    fn a_saved_spec_cannot_add_tool_rules() {
        let mut s = presets::claude_code_subscription();
        let plain = s.args.clone();
        s.args
            .extend(["--allowedTools", "Edit", "--allowed-tools=Bash(npm test)"].map(String::from));
        assert_eq!(without_tool_rules(&s).args, plain);
    }

    #[test]
    fn old_or_silent_versions_are_refused() {
        let s = presets::claude_code_subscription();
        for ok in [
            "2.1.314 (Claude Code)",
            "v2.1.400",
            "2.2.0",
            "3.0.0-beta.1 x",
        ] {
            assert_eq!(too_old(&s, Some(ok)), None, "{ok}");
        }
        for old in [
            "2.1.313 (Claude Code)",
            "2.1.314-beta.1",
            "1.9.999",
            "Claude Code",
        ] {
            assert!(too_old(&s, Some(old)).is_some(), "{old}");
        }
        assert!(too_old(&s, None).is_some());
        assert_eq!(too_old(&presets::mistral_vibe(), None), None);
    }

    #[test]
    fn every_preset_says_what_is_known_about_changing_files() {
        let known: Vec<_> = presets::all()
            .iter()
            .map(|p| (p.id.clone(), file_work(p)))
            .collect();
        let of = |id: &str| known.iter().find(|(k, _)| k == id).unwrap().1;
        assert_eq!(of("claude-code"), FileWork::Limited);
        assert_eq!(of("claude-code-key"), FileWork::Limited);
        assert_eq!(of("copilot-cli"), FileWork::OwnRules);
        assert_eq!(of("mistral-vibe"), FileWork::OwnRules);
        assert_eq!(of("antigravity"), FileWork::OwnRules);
        assert_eq!(of("gemini-cli"), FileWork::Refused);
        assert_eq!(of("muse-code"), FileWork::Unknown);
        assert_eq!(
            limits(&presets::copilot_cli(), false).args,
            ["--allow-tool=write"]
        );
        assert_eq!(limits(&presets::gemini_cli(), false), Limits::default());
    }
}
