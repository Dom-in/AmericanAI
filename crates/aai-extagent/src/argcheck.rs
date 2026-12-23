//! Which arguments a spec may pass to a known vendor CLI: an allowlist per
//! vendor, keyed by the executable's file stem. Anything not listed is
//! refused, so no auto-approve, permission-widening or config-loading flag
//! can slip in (`-y`, `--yolo`, `--allowedTools Bash`, `--mcp-config`, ...).
//!
//! An executable that is not a known vendor CLI is a *custom* CLI: the spec
//! must say `custom_cli_acknowledged`, its arguments are only checked
//! against [`DENIED_TOKENS`], and the first-use approval says so plainly.

use crate::error::{ExtAgentError, ExtResult};
use crate::spec::{PLACEHOLDER_MODEL, PLACEHOLDER_PROMPT_FILE, PLACEHOLDER_WORKTREE};
use std::path::Path;

/// What may follow a flag.
#[derive(Debug, Clone, Copy)]
enum Value {
    /// The flag takes no value.
    Bare,
    OneOf(&'static [&'static str]),
    /// A positive integer or decimal.
    Number,
    /// `{model}` or a model-like identifier.
    Model,
    /// `{prompt_file}` only.
    PromptFile,
    /// `{worktree}` only.
    WorktreePath,
    /// A short identifier: `[A-Za-z0-9_.:-]`.
    Ident,
    /// Claude Code tool rules, each specific (see [`safe_tool_rule`]).
    ToolRules,
    /// GitHub Copilot CLI allow rules, each specific (see [`safe_copilot_rule`]).
    CopilotAllowRules,
    /// GitHub Copilot CLI deny rules: any well-formed `kind` or `kind(arg)`,
    /// since a deny rule only narrows what the CLI may do.
    CopilotDenyRules,
}

type Flags = &'static [(&'static str, Value)];

const CLAUDE: Flags = &[
    ("-p", Value::Bare),
    ("--print", Value::Bare),
    ("--bare", Value::Bare),
    ("--verbose", Value::Bare),
    ("--include-partial-messages", Value::Bare),
    (
        "--output-format",
        Value::OneOf(&["text", "json", "stream-json"]),
    ),
    // Never acceptEdits, auto or bypassPermissions.
    (
        "--permission-mode",
        Value::OneOf(&["dontAsk", "default", "plan"]),
    ),
    ("--model", Value::Model),
    ("--max-turns", Value::Number),
    ("--max-budget-usd", Value::Number),
    ("--allowedTools", Value::ToolRules),
    ("--allowed-tools", Value::ToolRules),
    ("--disallowedTools", Value::Ident),
    ("--disallowed-tools", Value::Ident),
    ("--resume", Value::Ident),
];

const GEMINI: Flags = &[
    (
        "--output-format",
        Value::OneOf(&["text", "json", "stream-json"]),
    ),
    ("-m", Value::Model),
    ("--model", Value::Model),
    ("--approval-mode", Value::OneOf(&["default"])),
    ("--sandbox", Value::Bare),
];

const ANTIGRAVITY: Flags = &[
    ("-p", Value::Bare),
    (
        "--output-format",
        Value::OneOf(&["text", "json", "stream-json"]),
    ),
    ("--model", Value::Model),
    ("--effort", Value::Ident),
    ("--print-timeout", Value::Number),
    ("--sandbox", Value::Bare),
];

const VIBE: Flags = &[
    ("-p", Value::Bare),
    ("--prompt-file", Value::PromptFile),
    ("--output", Value::OneOf(&["text", "json", "streaming"])),
    ("--approval-policy", Value::OneOf(&["ask", "accept-edits"])),
    ("--max-turns", Value::Number),
    ("--max-price", Value::Number),
    ("--time-limit", Value::Number),
];

const MUSE: Flags = &[
    ("exec", Value::Bare),
    ("--json", Value::Bare),
    ("--max-model-steps", Value::Number),
    ("--session-id", Value::Ident),
];

/// GitHub Copilot CLI (`copilot`), from docs.github.com "GitHub Copilot CLI
/// command reference" and "programmatic reference" (checked 2026-12-18).
/// Never `--allow-all`, `--allow-all-tools`, `--allow-all-paths`,
/// `--allow-all-urls`, `--yolo`, `--assisted-approval` (a model approves),
/// `--trust-folder` (loads repository hooks and MCP servers), `--add-dir`,
/// `--allow-url` or `-p` (the prompt would sit on the command line; the task
/// is piped on stdin instead).
const COPILOT: Flags = &[
    ("-s", Value::Bare),
    ("--silent", Value::Bare),
    ("--no-color", Value::Bare),
    ("--no-ask-user", Value::Bare),
    ("--no-auto-update", Value::Bare),
    ("--no-custom-instructions", Value::Bare),
    ("--disable-builtin-mcps", Value::Bare),
    ("--output-format", Value::OneOf(&["text", "json"])),
    ("--log-level", Value::OneOf(&["none", "error", "warning"])),
    ("--model", Value::Model),
    ("--allow-tool", Value::CopilotAllowRules),
    ("--deny-tool", Value::CopilotDenyRules),
];

const FREEBUFF: Flags = &[("--cwd", Value::WorktreePath), ("--continue", Value::Bare)];

/// Known vendor CLIs by executable stem, with the company that makes each.
const VENDORS: &[(&str, &str, Flags)] = &[
    ("claude", "Anthropic", CLAUDE),
    ("gemini", "Google", GEMINI),
    ("agy", "Google", ANTIGRAVITY),
    ("vibe", "Mistral", VIBE),
    ("muse", "Meta", MUSE),
    ("freebuff", "Codebuff", FREEBUFF),
    ("copilot", "GitHub", COPILOT),
];

/// Never passed to any CLI, custom ones included (compared lowercase, as a
/// whole token or as the value after `=`).
pub const DENIED_TOKENS: &[&str] = &[
    "-y",
    "--yolo",
    "yolo",
    "--auto-approve",
    "auto-approve",
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "bypasspermissions",
    "acceptedits",
    "--full-auto",
    "--dangerously-bypass-approvals-and-sandbox",
    "danger-full-access",
    "--disable-approval",
    "--mcp-config",
    "--settings",
    "--add-dir",
    // GitHub Copilot CLI: blanket permissions, a model approving tool calls,
    // and trusting the repository's hooks and MCP servers.
    "--allow-all",
    "--allow-all-tools",
    "--allow-all-paths",
    "--allow-all-urls",
    "--assisted-approval",
    "--trust-folder",
];

/// The vendor allowlist for an executable, if it is a known vendor CLI.
fn vendor_flags(executable: &str) -> Option<Flags> {
    let stem = Path::new(executable)
        .file_stem()?
        .to_string_lossy()
        .to_ascii_lowercase();
    VENDORS.iter().find(|(s, ..)| *s == stem).map(|(.., f)| *f)
}

/// The company that makes `executable`, when it is one of the known vendor
/// CLIs by name. `None` for anything else: a program started through another
/// (`npx`, `node`, `cmd`, `wsl`), a renamed copy, a custom CLI. Whoever it
/// really runs cannot be told from here.
pub fn vendor_of_program(executable: &str) -> Option<&'static str> {
    let stem = Path::new(executable)
        .file_stem()?
        .to_string_lossy()
        .to_ascii_lowercase();
    VENDORS
        .iter()
        .find(|(s, ..)| *s == stem)
        .map(|(_, v, _)| *v)
}

/// Whether `executable` is one of the known vendor CLIs.
pub fn is_known_vendor(executable: &str) -> bool {
    vendor_flags(executable).is_some()
}

fn refuse(msg: String) -> ExtAgentError {
    ExtAgentError::InvalidSpec(msg)
}

/// Refuse any [`DENIED_TOKENS`] (login and status commands, custom CLIs).
pub fn check_denied(args: &[String], field: &str) -> ExtResult<()> {
    for arg in args {
        let lower = arg.to_ascii_lowercase();
        let (flag, value) = lower.split_once('=').unwrap_or((lower.as_str(), ""));
        if DENIED_TOKENS.contains(&flag) || DENIED_TOKENS.contains(&value) {
            return Err(refuse(format!(
                "{field}: {arg:?} switches off the CLI's own approvals or loads outside config; never passed"
            )));
        }
    }
    Ok(())
}

/// Check a run template against the vendor allowlist (or, for custom CLIs,
/// only the deny list). `field` names the template in messages.
pub fn check_args(executable: &str, args: &[String], field: &str) -> ExtResult<()> {
    check_denied(args, field)?;
    let Some(flags) = vendor_flags(executable) else {
        return Ok(());
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with('-') => (n, Some(v)),
            _ => (arg.as_str(), None),
        };
        let Some((_, rule)) = flags.iter().find(|(f, _)| *f == name) else {
            return Err(refuse(format!(
                "{field}: {arg:?} is not on the allowlist for {executable}"
            )));
        };
        let value = match (rule, inline) {
            (Value::Bare, None) => None,
            (Value::Bare, Some(_)) => {
                return Err(refuse(format!("{field}: {name} takes no value")));
            }
            (_, Some(v)) => Some(v),
            (_, None) => {
                i += 1;
                Some(
                    args.get(i)
                        .map(String::as_str)
                        .ok_or_else(|| refuse(format!("{field}: {name} needs a value")))?,
                )
            }
        };
        if let Some(v) = value
            && !value_ok(*rule, v)
        {
            return Err(refuse(format!(
                "{field}: {v:?} is not an allowed value for {name}"
            )));
        }
        i += 1;
    }
    Ok(())
}

fn ident(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 128
        && !v.starts_with('-')
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

fn value_ok(rule: Value, v: &str) -> bool {
    match rule {
        Value::Bare => false,
        Value::OneOf(options) => options.contains(&v),
        Value::Number => !v.is_empty() && v.len() <= 12 && v.parse::<f64>().is_ok_and(|n| n > 0.0),
        Value::Model => {
            v == PLACEHOLDER_MODEL || (ident(v) || crate::spec::validate_model(v).is_ok())
        }
        Value::PromptFile => v == PLACEHOLDER_PROMPT_FILE,
        Value::WorktreePath => v == PLACEHOLDER_WORKTREE,
        Value::Ident => ident(v),
        Value::ToolRules => {
            let rules = split_rules(v);
            !rules.is_empty() && rules.iter().all(|r| safe_tool_rule(r))
        }
        Value::CopilotAllowRules => {
            let rules = split_rules(v);
            !rules.is_empty() && rules.iter().all(|r| safe_copilot_rule(r))
        }
        Value::CopilotDenyRules => {
            let rules = split_rules(v);
            !rules.is_empty() && rules.iter().all(|r| copilot_rule_parts(r).is_some())
        }
    }
}

/// Split a rule list on commas and whitespace outside parentheses.
fn split_rules(v: &str) -> Vec<String> {
    let mut rules = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for c in v.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (c == ',' || c.is_whitespace()) {
            if !current.is_empty() {
                rules.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        rules.push(current);
    }
    if depth != 0 {
        // Unbalanced: make the whole value fail.
        return vec![String::new()];
    }
    rules
}

/// Built-in Claude Code tools that stay inside the working folder.
const SAFE_TOOLS: &[&str] = &[
    "Read",
    "Grep",
    "Glob",
    "LS",
    "Edit",
    "MultiEdit",
    "Write",
    "NotebookEdit",
    "TodoWrite",
];

/// A pre-approved tool rule must be specific: a safe built-in tool, or
/// `Bash(<command> ...)` naming a command (never `Bash`, `Bash(*)` or a
/// rule starting with a wildcard).
fn safe_tool_rule(rule: &str) -> bool {
    if SAFE_TOOLS.contains(&rule) {
        return true;
    }
    let Some(inner) = rule.strip_prefix("Bash(").and_then(|r| r.strip_suffix(')')) else {
        return false;
    };
    let first = inner.split_whitespace().next().unwrap_or("");
    !first.is_empty()
        && first
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !inner.contains(['&', '|', ';', '`', '$', '>', '<'])
}

/// `kind` or `kind(arg)` of a Copilot permission pattern, if well formed.
fn copilot_rule_parts(rule: &str) -> Option<(&str, Option<&str>)> {
    let (kind, arg) = match rule.split_once('(') {
        Some((k, rest)) => (k, Some(rest.strip_suffix(')')?)),
        None => (rule, None),
    };
    let kind_ok = !kind.is_empty()
        && !kind.starts_with('-')
        && kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    let arg_ok = arg.is_none_or(|a| !a.is_empty() && !a.contains(['(', ')', '\n', '\r', '\0']));
    (kind_ok && arg_ok).then_some((kind, arg))
}

/// A pre-approved Copilot rule must be specific:
///
/// * `read`, `write`, or either scoped to a relative path inside the working
///   folder (Copilot itself refuses paths outside it while
///   `--allow-all-paths` is off, and that flag is never passed);
/// * `shell(<command>)` or `shell(<command>:*)` naming one command, with no
///   shell operators (never bare `shell` or `shell(*)`).
///
/// `url`, `memory` and MCP server rules are not pre-approved.
fn safe_copilot_rule(rule: &str) -> bool {
    let Some((kind, arg)) = copilot_rule_parts(rule) else {
        return false;
    };
    match (kind, arg) {
        ("read" | "write", None) => true,
        ("read" | "write", Some(path)) => {
            !path.starts_with(['/', '\\', '~'])
                && !path.contains(':')
                && !path.split(['/', '\\']).any(|part| part == "..")
                && path
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '*'))
        }
        ("shell", Some(cmd)) => {
            let first = cmd.split_whitespace().next().unwrap_or("");
            let first = first.strip_suffix(":*").unwrap_or(first);
            !first.is_empty()
                && first
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                && !cmd.contains(['&', '|', ';', '`', '$', '>', '<'])
        }
        _ => false,
    }
}

/// Whether `executable` is Claude Code (by file stem).
pub fn is_claude(executable: &str) -> bool {
    Path::new(executable)
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("claude"))
}
