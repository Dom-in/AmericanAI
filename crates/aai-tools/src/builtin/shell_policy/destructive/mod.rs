//! The destructive-command guard (FG-03).
//!
//! Some commands do damage that is hard or impossible to take back: deleting
//! a folder tree or many files at once, `git reset --hard`, `git clean -f`,
//! force-pushing, dropping a database or table, formatting a disk,
//! uninstalling software. These
//! always ask a person, even when a standing or run grant would otherwise let
//! the call run (see the gatekeeper, `registry/destructive_gate.rs`), and the
//! approval card says what would be destroyed.
//!
//! # How a command is read
//!
//! The command line is lexed ([`lex`]) the way the shells would read it:
//! quotes and escapes are removed and the text is cut into commands at
//! separators and brackets, so `r"m" -rf`, ``r`m``, `r^m`, `\rm`, `;rm` and
//! `$(...)` bodies are all seen as the commands they are. Each command is
//! then followed through wrappers (`sudo`, `env`, `xargs`, `cmd /c`,
//! `powershell -Command`, `-EncodedCommand`, `bash -c`, `Invoke-Expression`
//! of a literal string...) and through aliases defined earlier in the same
//! script (`Set-Alias`, `alias x=...`, `doskey`).
//!
//! When the program that would run cannot be known from the text (a
//! variable or expression in command position, `Invoke-Expression` of a
//! variable, an `-EncodedCommand` that does not decode), the guard does not
//! guess: it reports [`DestructiveKind::Unreadable`], which asks too.
//!
//! # Limits
//!
//! A script file the command runs (`./cleanup.ps1`, `-File x.ps1`) is not
//! opened; nor is code run through an interpreter's own file argument. Those
//! are already high risk under the shell policy. git aliases are read from
//! the repository's own config ([`gitconfig`]); the global `~/.gitconfig`
//! and included files are not.
//!
//! # Owner additions
//!
//! The owner may add patterns that always ask ([`extra`]). They can only
//! add to the rules above; nothing here can be switched off. This guard is about the
//! obvious and the disguised forms of the commands above, not a sandbox.

use serde::Serialize;

pub mod extra;
pub mod gitconfig;
mod lex;
mod rules;

pub use extra::{ExtraPattern, GuardExtras, PatternError, parse_patterns};
pub use lex::{Command, Word, commands};
use std::collections::HashMap;
use std::sync::Arc;

/// What kind of damage a command can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DestructiveKind {
    /// Deletes a folder and everything in it (`rm -rf`, `Remove-Item
    /// -Recurse`, `rmdir /s`, `git rm -r`, `rimraf`).
    RecursiveDelete,
    /// Deletes many files at once (wildcards, `find -delete`, piped input,
    /// `robocopy /mir`).
    ManyFiles,
    /// Throws away uncommitted work (`git reset --hard`, `git checkout -f`,
    /// `git checkout .`, `git restore`).
    DiscardChanges,
    /// Deletes untracked files (`git clean -f`, `-fdx`).
    CleanUntracked,
    /// Overwrites or deletes history on a remote (`git push --force`, `+ref`,
    /// `--mirror`, `--delete`).
    ForcePush,
    /// Drops or empties a database or table.
    DropData,
    /// Formats, wipes or repartitions a disk.
    Format,
    /// Uninstalls software through a package manager (`winget uninstall`,
    /// `choco uninstall`, `scoop uninstall`, `apt purge`).
    Uninstall,
    /// What would run cannot be read from the text.
    Unreadable,
    /// Matches one of the owner's extra "always ask" patterns.
    OwnerPattern,
}

impl DestructiveKind {
    /// Plain-language description for the approval card.
    pub fn describe(self) -> &'static str {
        match self {
            Self::RecursiveDelete => "deletes a folder and everything in it",
            Self::ManyFiles => "deletes many files at once",
            Self::DiscardChanges => "throws away uncommitted changes",
            Self::CleanUntracked => "deletes untracked files",
            Self::ForcePush => "overwrites or deletes history on a remote repository",
            Self::DropData => "drops or empties a database or table",
            Self::Format => "formats, wipes or repartitions a disk",
            Self::Uninstall => "uninstalls software from this computer",
            Self::Unreadable => "runs a command that cannot be read before it runs",
            Self::OwnerPattern => "matches a command you asked to always be asked about",
        }
    }

    /// Every kind the built-in rules report, for the settings screen.
    pub const BUILT_IN: [DestructiveKind; 9] = [
        Self::RecursiveDelete,
        Self::ManyFiles,
        Self::DiscardChanges,
        Self::CleanUntracked,
        Self::ForcePush,
        Self::DropData,
        Self::Format,
        Self::Uninstall,
        Self::Unreadable,
    ];
}

/// One destructive command found in a call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DestructiveFinding {
    pub kind: DestructiveKind,
    /// The command as it was read (program and words), shortened.
    pub command: String,
    /// The paths it names, as written (relative to the working folder).
    pub targets: Vec<String>,
    /// It acts on the whole working tree rather than on named paths
    /// (`git reset --hard`, `git clean`).
    pub whole_tree: bool,
    /// The owner's pattern it matched ([`DestructiveKind::OwnerPattern`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

impl DestructiveFinding {
    /// One line for the approval card.
    pub fn summary(&self) -> String {
        let mut s = format!("`{}` {}", self.command, self.kind.describe());
        if let Some(p) = &self.pattern {
            s.push_str(&format!(" (`{p}`)"));
        }
        if self.whole_tree {
            s.push_str(" (the whole working folder)");
        } else if !self.targets.is_empty() {
            s.push_str(&format!(" ({})", self.targets.join(", ")));
        }
        s
    }
}

/// What a scan knows besides the command text.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// git aliases from the repository config ([`gitconfig::repo_aliases`]).
    pub git_aliases: HashMap<String, String>,
    /// The owner's extra patterns.
    pub extra: Arc<Vec<ExtraPattern>>,
}

impl Context {
    fn scan_state(&self) -> rules::Aliases {
        rules::Aliases(HashMap::new(), self.git_aliases.clone(), self.extra.clone())
    }
}

/// Destructive commands in a script given to the shell.
pub fn in_script(script: &str) -> Vec<DestructiveFinding> {
    in_script_with(script, &Context::default())
}

/// [`in_script`] with repository git aliases and the owner's patterns.
pub fn in_script_with(script: &str, cx: &Context) -> Vec<DestructiveFinding> {
    let mut out = Vec::new();
    rules::scan_script(script, 0, &mut cx.scan_state(), &mut out);
    dedupe(out)
}

/// Destructive commands in a direct `program` + `args` invocation (no shell).
pub fn in_direct(program: &str, args: &[String]) -> Vec<DestructiveFinding> {
    in_direct_with(program, args, &Context::default())
}

/// [`in_direct`] with repository git aliases and the owner's patterns.
pub fn in_direct_with(program: &str, args: &[String], cx: &Context) -> Vec<DestructiveFinding> {
    let words: Vec<Word> = std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(|w| Word {
            text: w.to_string(),
            dynamic: false,
        })
        .collect();
    let mut out = Vec::new();
    let command = Command {
        words,
        ..Command::default()
    };
    rules::scan_command(&command, 0, &mut cx.scan_state(), &mut out);
    dedupe(out)
}

fn dedupe(findings: Vec<DestructiveFinding>) -> Vec<DestructiveFinding> {
    let mut out: Vec<DestructiveFinding> = Vec::new();
    for f in findings {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

#[cfg(test)]
mod tests;
