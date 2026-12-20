//! Which commands are destructive, after wrappers and aliases are followed.

use super::extra::ExtraPattern;
use super::lex::{self, Command, Word};
use super::{DestructiveFinding, DestructiveKind};
use regex::Regex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

mod delete;
mod git;
mod other;
mod shells;

use delete::delete;
use other::other;
use shells::{define_ps_alias, powershell};

/// Wrappers inside wrappers deeper than this are not followed: reported
/// as unreadable instead.
const MAX_DEPTH: usize = 6;

/// What one scan knows besides the command text: aliases defined earlier in
/// the same script (name -> replacement words), git aliases from the
/// repository config, and the owner's extra "always ask" patterns.
#[derive(Default)]
pub(crate) struct Aliases(
    pub(crate) HashMap<String, Vec<String>>,
    pub(crate) HashMap<String, String>,
    pub(crate) Arc<Vec<ExtraPattern>>,
);

fn rx(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("destructive-guard pattern {p:?}: {e}"))
}

/// SQL and migration commands that drop or empty data.
static DROP_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"\bdrop\s+(database|table|schema|collection)\b|\btruncate\s+table\b",
        r"|\bdelete\s+from\s+[^\s;]+\s*;?\s*$|\.dropdatabase\s*\(|\.drop\s*\(\s*\)",
        r"|\bdb:(drop|reset|purge)\b|\bmigrate\s+reset\b|\bmanage\.py\s+flush\b",
    ))
});

/// Library calls that delete a whole tree, inside inline code or PowerShell.
static TREE_DELETE_RX: LazyLock<Regex> = LazyLock::new(|| {
    rx(concat!(
        r"\[(system\.)?io\.directory\]::delete|\bshutil\.rmtree\b|\bremove_dir_all\b",
        r"|\brm(dir)?(sync)?\s*\([^)]*recursive|\brimraf\b|\bdeltree\b",
    ))
});

/// PowerShell operators: a variable followed by one is an expression, not a call.
const OPERATORS: &[&str] = &[
    "=",
    "+=",
    "-=",
    "*=",
    "/=",
    "++",
    "--",
    "in",
    "-eq",
    "-ne",
    "-gt",
    "-ge",
    "-lt",
    "-le",
    "-like",
    "-notlike",
    "-match",
    "-notmatch",
    "-contains",
    "-notcontains",
    "-in",
    "-notin",
    "-is",
    "-isnot",
    "-and",
    "-or",
    "-not",
    "-xor",
    "-replace",
    "-split",
    "-join",
    "-f",
];

fn finding(kind: DestructiveKind, words: &[&str], targets: Vec<String>) -> DestructiveFinding {
    let mut command = words.join(" ");
    if command.chars().count() > 120 {
        command = command.chars().take(120).collect::<String>() + "...";
    }
    DestructiveFinding {
        kind,
        command,
        targets,
        whole_tree: false,
        pattern: None,
    }
}

/// `C:\Windows\System32\CMD.EXE` -> `cmd`; `Remove-Item` -> `remove-item`.
pub(crate) fn program_name(word: &str) -> String {
    let lower = word.to_lowercase();
    if lower == "." {
        // The PowerShell dot-source operator, not a path.
        return lower;
    }
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    let base = base.trim_end_matches(['.', ' ']);
    [".exe", ".cmd", ".bat", ".com", ".ps1"]
        .iter()
        .find_map(|ext| base.strip_suffix(ext))
        .unwrap_or(base)
        .to_string()
}

pub(crate) fn scan_script(
    script: &str,
    depth: usize,
    aliases: &mut Aliases,
    out: &mut Vec<DestructiveFinding>,
) {
    if depth > MAX_DEPTH {
        out.push(finding(
            DestructiveKind::Unreadable,
            &["(nested shells)"],
            vec![],
        ));
        return;
    }
    for command in lex::commands(script) {
        scan_command(&command, depth, aliases, out);
    }
    // POSIX shells run text between backticks as a command; PowerShell
    // reads a backtick as an escape. Both readings are checked.
    let pieces: Vec<&str> = script.split('`').collect();
    if pieces.len() >= 3 {
        for inner in pieces.iter().skip(1).step_by(2).take(pieces.len() / 2) {
            for command in lex::commands(inner) {
                scan_command(&command, depth + 1, aliases, out);
            }
        }
    }
}

fn words_of(c: &Command) -> Vec<&str> {
    c.words.iter().map(|w| w.text.as_str()).collect()
}

fn joined(words: &[Word]) -> String {
    words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn rest(c: &Command, from: usize) -> Command {
    Command {
        words: c.words.get(from..).unwrap_or_default().to_vec(),
        piped: c.piped,
        called: c.called,
    }
}

fn is_assignment(w: &Word) -> bool {
    !w.dynamic
        && w.text.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        })
}

pub(crate) fn scan_command(
    c: &Command,
    depth: usize,
    aliases: &mut Aliases,
    out: &mut Vec<DestructiveFinding>,
) {
    if depth > MAX_DEPTH {
        out.push(finding(
            DestructiveKind::Unreadable,
            &["(nested shells)"],
            vec![],
        ));
        return;
    }
    let skip = c.words.iter().take_while(|w| is_assignment(w)).count();
    let Some(program) = c.words.get(skip) else {
        return;
    };
    let args = &c.words[skip + 1..];
    let all = words_of(c);

    // Data and tree deletions inside strings: SQL, inline code.
    let text = joined(&c.words).to_lowercase();
    if DROP_RX.is_match(&text)
        || args
            .iter()
            .any(|a| DROP_RX.is_match(&a.text.to_lowercase()))
    {
        let targets = args
            .iter()
            .map(|a| a.text.clone())
            .filter(|a| {
                [".db", ".sqlite", ".sqlite3"]
                    .iter()
                    .any(|e| a.to_lowercase().ends_with(e))
            })
            .collect();
        out.push(finding(DestructiveKind::DropData, &all, targets));
    }
    if TREE_DELETE_RX.is_match(&text) {
        out.push(finding(DestructiveKind::RecursiveDelete, &all, vec![]));
    }
    if text.contains("[scriptblock]::create") {
        out.push(finding(DestructiveKind::Unreadable, &all, vec![]));
    }

    if program.dynamic || program.text == "$()" {
        let second = args.first().map(|a| a.text.to_lowercase());
        let expression = second.as_deref().is_some_and(|s| OPERATORS.contains(&s));
        if expression {
            // `$x = Remove-Item ...` runs what is on the right.
            if second.as_deref() == Some("=") {
                scan_command(&rest(c, skip + 2), depth + 1, aliases, out);
            }
        } else if c.called
            || !args.is_empty()
            || program.text == "$()"
            || program.text.to_lowercase().ends_with(".delete")
        {
            // Run, given arguments, or a `$dir.Delete` method: what it is
            // cannot be read here.
            out.push(finding(DestructiveKind::Unreadable, &all, vec![]));
        }
        return;
    }
    if program.text == "()" {
        if !args.is_empty() {
            out.push(finding(DestructiveKind::Unreadable, &all, vec![]));
        }
        return;
    }
    let name = program_name(&program.text);
    let lower: Vec<String> = args.iter().map(|a| a.text.to_lowercase()).collect();
    if let Some(p) = aliases.2.iter().find(|p| p.matches(&name, &lower)) {
        let mut f = finding(DestructiveKind::OwnerPattern, &all, vec![]);
        f.pattern = Some(p.text.clone());
        out.push(f);
    }
    if let Some(expansion) = aliases.0.get(&name).cloned() {
        let mut words: Vec<Word> = expansion
            .into_iter()
            .map(|text| Word {
                text,
                dynamic: false,
            })
            .collect();
        words.extend(args.iter().cloned());
        let expanded = Command { words, ..c.clone() };
        // An alias of itself is not followed again.
        aliases.0.remove(&name);
        scan_command(&expanded, depth + 1, aliases, out);
        return;
    }
    match name.as_str() {
        "set-alias" | "sal" | "new-alias" | "nal" => define_ps_alias(&lower, args, aliases),
        "alias" => {
            for a in args {
                if let Some((n, v)) = a.text.split_once('=') {
                    aliases.0.insert(
                        program_name(n),
                        v.split_whitespace().map(str::to_string).collect(),
                    );
                }
            }
        }
        "doskey" => {
            // `doskey name=command words $*`: the macro is the rest of the line.
            if let Some(pos) = args.iter().position(|a| a.text.contains('=')) {
                let (n, first) = args[pos].text.split_once('=').unwrap_or_default();
                let words = std::iter::once(first.to_string())
                    .chain(args[pos + 1..].iter().map(|a| a.text.clone()))
                    .filter(|w| !w.is_empty() && !w.starts_with("$*"))
                    .collect();
                aliases.0.insert(program_name(n), words);
            }
        }
        "sudo" | "doas" | "nohup" | "nice" | "time" | "command" | "builtin" | "exec" | "call"
        | "stdbuf" | "ionice" | "env" | "timeout" | "watch" | "busybox" | "wsl" | "runas"
        | "chroot" => {
            let mut i = skip + 1;
            while let Some(w) = c.words.get(i) {
                let t = w.text.to_lowercase();
                let value_flag = matches!(
                    t.as_str(),
                    "-n" | "-u" | "-g" | "-c" | "-d" | "--user" | "-e"
                );
                if t.starts_with('-') || t.starts_with('/') && name == "runas" || is_assignment(w) {
                    i += if value_flag && t != "-e" { 2 } else { 1 };
                } else if name == "timeout"
                    && t.chars().next().is_some_and(|ch| ch.is_ascii_digit())
                {
                    i += 1;
                } else {
                    break;
                }
            }
            scan_command(&rest(c, i), depth + 1, aliases, out);
        }
        "xargs" => {
            let i = skip + 1 + lower.iter().take_while(|a| a.starts_with('-')).count();
            let mut inner = rest(c, i);
            inner.piped = true;
            scan_command(&inner, depth + 1, aliases, out);
        }
        "cmd" => {
            if let Some(pos) = lower
                .iter()
                .position(|a| matches!(a.as_str(), "/c" | "/k" | "/r"))
            {
                scan_script(&joined(&args[pos + 1..]), depth + 1, aliases, out);
            }
        }
        "powershell" | "pwsh" | "powershell_ise" => {
            powershell(&all, args, &lower, depth, aliases, out)
        }
        "bash" | "sh" | "zsh" | "dash" | "ksh" | "fish" | "ash" => {
            let pos = lower
                .iter()
                .position(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c'));
            if let Some(script) = pos.and_then(|p| args.get(p + 1)) {
                scan_script(&script.text, depth + 1, aliases, out);
            }
        }
        "iex" | "invoke-expression" => {
            let code: Vec<Word> = args
                .iter()
                .filter(|a| !a.text.eq_ignore_ascii_case("-command"))
                .cloned()
                .collect();
            if code.iter().any(|a| a.dynamic) || c.piped {
                out.push(finding(DestructiveKind::Unreadable, &all, vec![]));
            } else {
                scan_script(&joined(&code), depth + 1, aliases, out);
            }
        }
        "start-process" | "saps" | "start" => {
            let code: Vec<Word> = args
                .iter()
                .filter(|a| {
                    let t = a.text.to_lowercase();
                    let switch = t.starts_with('/') && t.len() <= 6 && !t.contains([' ', ',']);
                    !(switch
                        || t.is_empty()
                        || t.starts_with("-filepath")
                        || t.starts_with("-argumentlist")
                        || t.starts_with("-wait")
                        || t.starts_with("-nonewwindow")
                        || t.starts_with("-verb"))
                })
                .cloned()
                .collect();
            scan_script(&joined(&code).replace(',', " "), depth + 1, aliases, out);
        }
        "." => {
            if args.first().is_some_and(|a| a.dynamic) {
                out.push(finding(DestructiveKind::Unreadable, &all, vec![]));
            } else {
                scan_command(&rest(c, skip + 1), depth + 1, aliases, out);
            }
        }
        "rm" | "rmdir" | "rd" | "del" | "erase" | "remove-item" | "ri" => {
            delete(&name, c, args, &lower, &all, out);
        }
        "git" => git::rules(c, args, &all, depth, aliases, out),
        _ => other(&name, args, &lower, &all, out),
    }
}
