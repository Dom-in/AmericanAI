//! The helper apps AmericanAI may offer to install: fixed data, reviewed by
//! a person. Nothing here comes from a model, a page or a repository.
//!
//! Every app is installed by winget from its official `winget` source. winget
//! checks the downloaded file's SHA-256 against the package manifest and
//! stops on a mismatch. The ids, the download hosts and which app updates
//! itself were checked on 2026-12-20 against microsoft/winget-pkgs and the
//! publishers' own documentation.

use super::HelperAction;
use crate::install::command_sha256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelperApp {
    pub id: &'static str,
    pub name: &'static str,
    pub publisher: &'static str,
    /// The command it adds, looked up on PATH.
    pub program: &'static str,
    /// winget package id.
    pub package: &'static str,
    /// The host the package manifest downloads from.
    pub download_host: &'static str,
    /// The publisher's own page about installing it.
    pub official_url: &'static str,
    /// The terms the owner accepts by installing it.
    pub terms_url: &'static str,
    /// The manifest has a per-user installer that must be asked for.
    /// winget installs portable packages per user without being asked.
    pub ask_user_scope: bool,
    /// Packages the manifest would pull in, left out on purpose: the
    /// Visual C++ runtime needs administrator rights. The owner is told.
    pub left_out: &'static [&'static str],
    /// The publisher's installer may itself ask Windows for administrator
    /// permission. AmericanAI never does.
    pub may_ask_admin: bool,
}

pub const HELPER_APPS: &[HelperApp] = &[
    HelperApp {
        id: "claude-code",
        name: "Claude Code",
        publisher: "Anthropic",
        program: "claude",
        package: "Anthropic.ClaudeCode",
        download_host: "downloads.claude.ai",
        official_url: "https://code.claude.com/docs/en/setup",
        terms_url: "https://code.claude.com/docs/en/legal-and-compliance",
        ask_user_scope: false,
        left_out: &[],
        may_ask_admin: false,
    },
    HelperApp {
        id: "codex",
        name: "Codex CLI",
        publisher: "OpenAI",
        program: "codex",
        package: "OpenAI.Codex",
        download_host: "github.com",
        official_url: "https://developers.openai.com/codex/cli",
        terms_url: "https://github.com/openai/codex/blob/HEAD/LICENSE",
        ask_user_scope: false,
        left_out: &["ripgrep", "Microsoft Visual C++ runtime"],
        may_ask_admin: false,
    },
    HelperApp {
        id: "git",
        name: "Git",
        publisher: "The Git Development Community",
        program: "git",
        package: "Git.Git",
        download_host: "github.com",
        official_url: "https://git-scm.com/downloads/win",
        terms_url: "https://github.com/git-for-windows/git/blob/HEAD/COPYING",
        ask_user_scope: true,
        left_out: &[],
        may_ask_admin: true,
    },
];

pub fn helper_app(id: &str) -> Option<&'static HelperApp> {
    HELPER_APPS.iter().find(|a| a.id == id)
}

impl HelperApp {
    /// winget's arguments for an install or update the owner agreed to.
    pub fn args(&self, action: HelperAction) -> Vec<String> {
        let verb = match action {
            HelperAction::Install => "install",
            HelperAction::Update => "upgrade",
        };
        let mut v = vec![verb, "--id", self.package, "-e", "--source", "winget"];
        if self.ask_user_scope {
            v.extend(["--scope", "user"]);
        }
        if !self.left_out.is_empty() {
            v.push("--skip-dependencies");
        }
        v.extend([
            "--silent",
            "--disable-interactivity",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ]);
        v.into_iter().map(str::to_string).collect()
    }

    /// The command line as shown to the owner.
    pub fn command(&self, action: HelperAction) -> String {
        format!("winget {}", self.args(action).join(" "))
    }

    /// What the owner agrees to: this command and these terms. The screen
    /// sends it back, so an agreement to anything else is refused.
    pub fn consent(&self, action: HelperAction) -> String {
        command_sha256(&format!("{}\n{}", self.command(action), self.terms_url))
    }

    /// winget's arguments for "which versions are published". Reads only.
    pub(super) fn versions_args(&self) -> Vec<String> {
        [
            "show",
            "--id",
            self.package,
            "-e",
            "--source",
            "winget",
            "--versions",
            "--disable-interactivity",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}
