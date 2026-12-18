//! Turning recorded tool calls into files, commands and checks. Pure
//! functions: they only read what the execution records contain, and say
//! "unknown" whenever the record does not show an outcome.

use crate::model::{
    CheckKind, CheckRecord, CheckVerdict, CommandOutcome, CommandRecord, FileChangeKind,
    FileRecord, ToolCallTally, UnconfirmedCall,
};
use crate::parse::{self, CargoHeadline};
use aai_runtime::{ExecutionStatus, ToolEffect, ToolExecution};

/// Tool ids as registered (`fs.write`), whether the record used the dotted
/// id or a provider-safe `fs_write`.
pub fn canonical_tool(name: &str) -> String {
    const PREFIXES: [&str; 10] = [
        "fs", "shell", "cargo", "git", "task", "memory", "message", "research", "web", "http",
    ];
    if name.contains('.') {
        return name.to_string();
    }
    match name.split_once('_') {
        Some((p, rest)) if PREFIXES.contains(&p) => format!("{p}.{rest}"),
        _ => name.to_string(),
    }
}

pub fn tally(execs: &[ToolExecution]) -> ToolCallTally {
    let mut t = ToolCallTally {
        total: execs.len(),
        ..ToolCallTally::default()
    };
    for e in execs {
        match e.status {
            ExecutionStatus::Succeeded => t.succeeded += 1,
            ExecutionStatus::Failed => t.failed += 1,
            ExecutionStatus::Uncertain => t.uncertain += 1,
            ExecutionStatus::Cancelled => t.cancelled += 1,
            ExecutionStatus::AwaitingApproval => t.awaiting_approval += 1,
            ExecutionStatus::Started => t.started += 1,
        }
    }
    t
}

fn is_command_tool(tool: &str) -> bool {
    tool == "shell.run" || tool.starts_with("cargo.")
}

fn content(e: &ToolExecution) -> Option<&str> {
    e.result.as_ref().map(|r| r.content.as_str())
}

/// What the record says about how the command ended.
fn command_outcome(e: &ToolExecution) -> CommandOutcome {
    let text = content(e).unwrap_or_default();
    match e.status {
        ExecutionStatus::Succeeded => match parse::exit_line(text) {
            Some(Some(code)) => CommandOutcome::Exited { code },
            Some(None) => CommandOutcome::Killed,
            None => CommandOutcome::Unknown,
        },
        ExecutionStatus::Failed if parse::is_rejection(text) => CommandOutcome::NotRun,
        ExecutionStatus::Failed => match parse::error_code(text) {
            Some(code) if parse::is_refusal_code(&code) => CommandOutcome::Refused { code },
            Some(code) => CommandOutcome::Errored { code },
            None => CommandOutcome::Errored {
                code: "error".into(),
            },
        },
        ExecutionStatus::AwaitingApproval => CommandOutcome::NotRun,
        ExecutionStatus::Started | ExecutionStatus::Uncertain | ExecutionStatus::Cancelled => {
            CommandOutcome::Unknown
        }
    }
}

fn command_text(tool: &str, e: &ToolExecution, headline: Option<&CargoHeadline>) -> String {
    if let Some(h) = headline {
        return h.command.clone();
    }
    let a = &e.arguments;
    if tool == "shell.run" {
        if let Some(c) = a.get("command").and_then(|v| v.as_str()) {
            return c.to_string();
        }
        if let Some(p) = a.get("program").and_then(|v| v.as_str()) {
            let args: Vec<&str> = a
                .get("args")
                .and_then(|v| v.as_array())
                .map(|xs| xs.iter().filter_map(|x| x.as_str()).collect())
                .unwrap_or_default();
            return std::iter::once(p).chain(args).collect::<Vec<_>>().join(" ");
        }
    }
    // Not shown by the output: describe the call by its recorded arguments.
    format!("{tool} {}", parse::compact(a, 200))
}

/// Commands run (shell and cargo tools) and the checks among them.
pub fn commands_and_checks(execs: &[ToolExecution]) -> (Vec<CommandRecord>, Vec<CheckRecord>) {
    let mut commands = Vec::new();
    let mut checks = Vec::new();
    for e in execs {
        let tool = canonical_tool(&e.tool);
        if !is_command_tool(&tool) {
            continue;
        }
        let ran = e.status == ExecutionStatus::Succeeded;
        let headline = if ran {
            content(e).and_then(parse::cargo_headline)
        } else {
            None
        };
        let command = command_text(&tool, e, headline.as_ref());
        let outcome = command_outcome(e);
        let duration_ms = e
            .finished_at
            .filter(|_| ran || e.status == ExecutionStatus::Failed)
            .map(|f| (f - e.started_at).num_milliseconds());
        let never_ran = matches!(
            outcome,
            CommandOutcome::NotRun | CommandOutcome::Refused { .. }
        );
        if let Some(kind) = check_kind(&tool, e, &command)
            && !never_ran
        {
            checks.push(check(e, kind, &command, &outcome, headline.as_ref()));
        }
        commands.push(CommandRecord {
            call_id: e.call_id.clone(),
            tool,
            command,
            status: e.status,
            outcome,
            started_at: e.started_at,
            duration_ms,
        });
    }
    (commands, checks)
}

fn check_kind(tool: &str, e: &ToolExecution, command: &str) -> Option<CheckKind> {
    match tool {
        "cargo.test" => Some(CheckKind::Test),
        "cargo.clippy" => Some(CheckKind::Lint),
        "cargo.build" => Some(CheckKind::Build),
        "cargo.fmt" => e
            .arguments
            .get("check")
            .and_then(|v| v.as_bool())
            .filter(|c| *c)
            .map(|_| CheckKind::FormatCheck),
        "shell.run" => parse::classify_command(command),
        _ => None,
    }
}

fn check(
    e: &ToolExecution,
    kind: CheckKind,
    command: &str,
    outcome: &CommandOutcome,
    headline: Option<&CargoHeadline>,
) -> CheckRecord {
    let counts = headline.and_then(|h| h.counts);
    let call = &e.call_id;
    let (verdict, basis) = match outcome {
        CommandOutcome::Exited { code: 0 }
            if kind == CheckKind::Test && counts.is_some_and(|c| c.0 == 0 && c.1 == 0) =>
        {
            (
                CheckVerdict::Unknown,
                format!("exit code 0 in call {call}, but its summary shows no tests ran"),
            )
        }
        CommandOutcome::Exited { code: 0 } => (
            CheckVerdict::Passed,
            format!("exit code 0 recorded in the output of call {call}"),
        ),
        CommandOutcome::Exited { code } => (
            CheckVerdict::Failed,
            format!("exit code {code} recorded in the output of call {call}"),
        ),
        CommandOutcome::Killed => (
            CheckVerdict::Unknown,
            format!("call {call}: the process was killed before it exited"),
        ),
        CommandOutcome::Errored { code } => (
            CheckVerdict::Unknown,
            format!("call {call} did not finish: the tool reported `{code}`"),
        ),
        CommandOutcome::NotRun | CommandOutcome::Refused { .. } | CommandOutcome::Unknown => {
            match headline {
                Some(h) => (
                    if h.passed {
                        CheckVerdict::Passed
                    } else {
                        CheckVerdict::Failed
                    },
                    format!("cargo summary line in the output of call {call}"),
                ),
                None => (
                    CheckVerdict::Unknown,
                    format!("no result recorded for call {call}"),
                ),
            }
        }
    };
    CheckRecord {
        call_id: call.clone(),
        kind,
        command: command.to_string(),
        verdict,
        passed: counts.map(|c| c.0),
        failed: counts.map(|c| c.1),
        ignored: counts.map(|c| c.2),
        basis,
    }
}

/// File changes from succeeded calls, grouped by path in first-seen order.
/// Also returns notes about write calls whose changed files were not kept.
pub fn files(execs: &[ToolExecution]) -> (Vec<FileRecord>, Vec<String>) {
    let mut out: Vec<FileRecord> = Vec::new();
    let mut gaps = Vec::new();
    for e in execs {
        if e.status != ExecutionStatus::Succeeded {
            continue;
        }
        let Some(res) = &e.result else {
            gaps.push(format!(
                "call {} ({}) succeeded but its result was not kept",
                e.call_id, e.tool
            ));
            continue;
        };
        if res.is_error {
            continue;
        }
        let tool = canonical_tool(&e.tool);
        let fm = &res.files_modified;
        if fm.is_empty() {
            if matches!(
                tool.as_str(),
                "fs.write" | "fs.edit" | "fs.delete" | "fs.move"
            ) {
                gaps.push(format!(
                    "call {} ({tool}) succeeded but did not record which files it changed",
                    e.call_id
                ));
            }
            continue;
        }
        let kinds: Vec<FileChangeKind> = match tool.as_str() {
            "fs.write" if res.content.starts_with("created ") => vec![FileChangeKind::Created],
            "fs.write" if res.content.starts_with("overwrote ") => vec![FileChangeKind::Changed],
            "fs.write" => vec![FileChangeKind::Written],
            "fs.edit" => vec![FileChangeKind::Changed],
            "fs.delete" => vec![FileChangeKind::Deleted],
            "fs.move" if fm.len() == 2 => {
                vec![FileChangeKind::MovedAway, FileChangeKind::MovedHere]
            }
            _ => vec![FileChangeKind::Modified],
        };
        for (i, path) in fm.iter().enumerate() {
            let kind = kinds.get(i).or(kinds.last()).copied();
            let kind = kind.unwrap_or(FileChangeKind::Modified);
            let source = format!("{tool} [{}]", e.call_id);
            let key = normalize_path(path);
            match out.iter_mut().find(|f| normalize_path(&f.path) == key) {
                Some(f) => {
                    f.changes.push(kind);
                    f.sources.push(source);
                }
                None => out.push(FileRecord {
                    path: path.clone(),
                    changes: vec![kind],
                    sources: vec![source],
                }),
            }
        }
    }
    (out, gaps)
}

/// Comparable form of a workspace-relative path.
pub fn normalize_path(p: &str) -> String {
    let p = p.trim().replace('\\', "/");
    p.strip_prefix("./").unwrap_or(&p).to_string()
}

/// Calls with side effects whose outcome is not confirmed.
pub fn unconfirmed(execs: &[ToolExecution]) -> Vec<UnconfirmedCall> {
    execs
        .iter()
        .filter(|e| e.effect != ToolEffect::Read)
        .filter(|e| {
            matches!(
                e.status,
                ExecutionStatus::Started
                    | ExecutionStatus::Uncertain
                    | ExecutionStatus::Cancelled
                    | ExecutionStatus::AwaitingApproval
            )
        })
        .map(|e| UnconfirmedCall {
            call_id: e.call_id.clone(),
            tool: canonical_tool(&e.tool),
            status: e.status,
            arguments: parse::compact(&e.arguments, 160),
        })
        .collect()
}
