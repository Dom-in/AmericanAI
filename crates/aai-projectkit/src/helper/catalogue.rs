//! The programs AmericanAI may offer to install or update: fixed data,
//! reviewed by a person. Nothing here comes from a model, a page or a
//! repository. The project tools are the ones of [`crate::install`]; what is
//! said there (package, publisher, page) is not repeated here.
//!
//! winget does the work, from its official `winget` source. It checks the
//! downloaded file's SHA-256 against the package manifest and stops on a
//! mismatch. The ids, the download hosts, the signers and which app updates
//! itself were checked on 2026-12-20 and 2026-12-21 against
//! microsoft/winget-pkgs and the publishers' own documentation.

use super::{HelperAction, Scope};
use crate::install::{DOTNET_SDK_8, GIT, InstallRecipe, NODE_LTS, PWSH, RUST, command_sha256};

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
    /// Offered for install here. The project tools are not: a project that
    /// needs one asks for it (see [`crate::install`]).
    pub install_here: bool,
    /// Its installer asks Windows for administrator permission by itself, so
    /// a copy installed for everyone can be updated without AmericanAI (or
    /// winget) running as administrator.
    pub elevates_itself: bool,
    /// Who signs the installer, as Windows names them in that question, when
    /// it was checked. It can differ from the publisher.
    pub signer: Option<&'static str>,
    /// Its version is the newest of the `--list-sdks` lines that start with
    /// this, instead of what `--version` says.
    pub sdk_line: Option<&'static str>,
}

/// A project tool, updated here when it is on this computer.
const fn tool(
    r: &InstallRecipe,
    program: &'static str,
    download_host: &'static str,
    terms_url: &'static str,
    signer: Option<&'static str>,
) -> HelperApp {
    HelperApp {
        id: r.prereq_id,
        name: r.name,
        publisher: r.publisher,
        program,
        package: r.package,
        download_host,
        official_url: r.fallback_url,
        terms_url,
        ask_user_scope: false,
        left_out: &[],
        may_ask_admin: false,
        install_here: false,
        elevates_itself: true,
        signer,
        sdk_line: None,
    }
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
        install_here: true,
        elevates_itself: false,
        signer: None,
        sdk_line: None,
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
        install_here: true,
        elevates_itself: false,
        signer: None,
        sdk_line: None,
    },
    HelperApp {
        ask_user_scope: true,
        may_ask_admin: true,
        install_here: true,
        ..tool(
            &GIT,
            "git",
            "github.com",
            "https://github.com/git-for-windows/git/blob/HEAD/COPYING",
            Some("Johannes Schindelin"),
        )
    },
    tool(
        &NODE_LTS,
        "node",
        "nodejs.org",
        "https://github.com/nodejs/node/blob/HEAD/LICENSE",
        Some("OpenJS Foundation"),
    ),
    // The package is rustup. It leaves the installed compilers alone.
    HelperApp {
        name: "Rust (rustup)",
        elevates_itself: false,
        ..tool(
            &RUST,
            "rustup",
            "static.rust-lang.org",
            "https://github.com/rust-lang/rustup/blob/HEAD/LICENSE-MIT",
            None,
        )
    },
    tool(
        &PWSH,
        "pwsh",
        "download.microsoft.com",
        "https://github.com/PowerShell/PowerShell/blob/HEAD/LICENSE.txt",
        None,
    ),
    HelperApp {
        sdk_line: Some("8."),
        ..tool(
            &DOTNET_SDK_8,
            "dotnet",
            "download.microsoft.com",
            "https://dotnet.microsoft.com/dotnet_library_license.htm",
            Some(".NET"),
        )
    },
];

pub fn helper_app(id: &str) -> Option<&'static HelperApp> {
    HELPER_APPS.iter().find(|a| a.id == id)
}

impl HelperApp {
    /// winget's arguments for an install or update the owner agreed to.
    ///
    /// A copy installed for everyone is updated without `--silent`: with it,
    /// winget runs MSI packages with no window at all, and Windows then fails
    /// the installer instead of asking the owner for permission. What is left
    /// is the installer's small progress window, and Windows' own question.
    pub fn args(&self, action: HelperAction, scope: Scope) -> Vec<String> {
        let verb = match action {
            HelperAction::Install => "install",
            HelperAction::Update => "upgrade",
        };
        let mut v = vec![verb, "--id", self.package, "-e", "--source", "winget"];
        match scope {
            Scope::Everyone => v.extend(["--scope", "machine"]),
            Scope::User if self.ask_user_scope => v.extend(["--scope", "user"]),
            Scope::User => {}
        }
        if !self.left_out.is_empty() {
            v.push("--skip-dependencies");
        }
        if scope == Scope::User {
            v.push("--silent");
        }
        v.extend([
            "--disable-interactivity",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ]);
        v.into_iter().map(str::to_string).collect()
    }

    /// The command line as shown to the owner.
    pub fn command(&self, action: HelperAction, scope: Scope) -> String {
        format!("winget {}", self.args(action, scope).join(" "))
    }

    /// What the owner agrees to: this command and these terms. The screen
    /// sends it back, so an agreement to anything else is refused.
    pub fn consent(&self, action: HelperAction, scope: Scope) -> String {
        command_sha256(&format!(
            "{}\n{}",
            self.command(action, scope),
            self.terms_url
        ))
    }

    /// The arguments that make the program say its version.
    pub(super) fn own_version_args(&self) -> Vec<String> {
        let arg = if self.sdk_line.is_some() {
            "--list-sdks"
        } else {
            "--version"
        };
        vec![arg.to_string()]
    }

    /// winget's arguments for "is this package installed in this scope".
    /// Reads only; the exit code is the answer.
    pub(super) fn installed_args(&self, scope: Scope) -> Vec<String> {
        [
            "list",
            "--id",
            self.package,
            "-e",
            "--source",
            "winget",
            "--scope",
            match scope {
                Scope::Everyone => "machine",
                Scope::User => "user",
            },
            "--disable-interactivity",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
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
