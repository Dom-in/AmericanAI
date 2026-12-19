//! Command-output filters: build, test and git output made short before it
//! reaches the model.
//!
//! Only lines that carry no information for the model are removed: build
//! progress ("Compiling x"), passing test lines, git transfer progress, git
//! hint lines, redundant diff headers, std-library backtrace frames. Every
//! error line, every warning with its `-->` location, every failing test
//! with its captured output and panic message, and every `test result:`
//! summary is kept. Runs of removed lines leave a short `[N ... omitted]`
//! marker, and the result ends with a note on how to read the unfiltered
//! output (the runtime keeps it in the run store).
//!
//! Filtering works on whole lines of the tool result as the model would see
//! it, including the untrusted-content fence the tool layer put around it.
//! The fence lines are kept as they are, and the filtered body is defused
//! again, so removing or cleaning lines can never form a working fence tag.

mod cargo;
mod git;

use crate::fence::{SUMMARY_TAG, UNTRUSTED_TAG, defuse_tags};
use crate::truncate::{
    FETCH_TOOL_NAME, FetchHandle, OutputLimits, Truncated, ceil_boundary, floor_boundary,
    truncate_output,
};
use serde_json::Value;

/// What kind of command produced an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    /// `cargo build`, `check`, `clippy`, `doc`, `run`.
    CargoBuild,
    /// `cargo test`, `cargo nextest`.
    CargoTest,
    GitStatus,
    /// `git diff` and `git show`.
    GitDiff,
    GitLog,
    /// `git push`, `pull`, `fetch`, `clone`.
    GitRemote,
}

/// The filtered text of one output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filtered {
    pub text: String,
    /// Lines removed or folded into a marker.
    pub omitted_lines: usize,
    pub original_bytes: usize,
}

/// Tools that run a command line given in `command` or `program` + `args`.
fn is_shell_tool(tool: &str) -> bool {
    let t = tool.to_ascii_lowercase();
    t.starts_with("shell") || t.contains("bash") || t.contains("powershell") || t == "run_command"
}

/// The command behind a call of `tool` with `args`, when it is one we filter.
pub fn detect_command(tool: &str, args: &Value) -> Option<CommandKind> {
    match tool {
        "cargo_build" | "cargo_clippy" => return Some(CommandKind::CargoBuild),
        "cargo_test" => return Some(CommandKind::CargoTest),
        _ => {}
    }
    if !is_shell_tool(tool) {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    if let Some(c) = args["command"].as_str() {
        words.extend(c.split_whitespace().map(str::to_owned));
    } else if let Some(p) = args["program"].as_str() {
        words.push(p.to_owned());
        if let Some(a) = args["args"].as_array() {
            words.extend(a.iter().filter_map(Value::as_str).map(str::to_owned));
        }
    }
    detect_words(&words)
}

/// `cargo.exe`, `"C:\x\git"` and `/usr/bin/git` all name the program.
fn program_name(word: &str) -> String {
    let w = word.trim_matches(|c| matches!(c, '"' | '\'' | '&' | '(' | ')' | ';'));
    let base = w
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(w)
        .to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_owned()
}

fn detect_words(words: &[String]) -> Option<CommandKind> {
    for (i, w) in words.iter().enumerate() {
        let rest = &words[i + 1..];
        match program_name(w).as_str() {
            "cargo" => {
                let sub = rest.iter().find(|a| !a.starts_with(['-', '+']))?;
                return match sub.as_str() {
                    "build" | "b" | "check" | "c" | "clippy" | "doc" | "run" | "r" => {
                        Some(CommandKind::CargoBuild)
                    }
                    "test" | "t" | "nextest" => Some(CommandKind::CargoTest),
                    _ => None,
                };
            }
            "git" => {
                let mut j = 0;
                while j < rest.len() && rest[j].starts_with('-') {
                    // Options that take the next word as their value.
                    j += if matches!(rest[j].as_str(), "-C" | "-c") {
                        2
                    } else {
                        1
                    };
                }
                return match rest.get(j)?.as_str() {
                    "status" => Some(CommandKind::GitStatus),
                    "diff" | "show" => Some(CommandKind::GitDiff),
                    "log" => Some(CommandKind::GitLog),
                    "push" | "pull" | "fetch" | "clone" => Some(CommandKind::GitRemote),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    None
}

/// Lines no rule may remove: errors, warnings and their locations, test
/// failures and summaries, and the untrusted-content fence.
pub(crate) fn keep_always(line: &str) -> bool {
    let t = line.trim_start();
    let lower = t.to_ascii_lowercase();
    lower.starts_with("error")
        || lower.starts_with("warning")
        || lower.starts_with("fatal")
        || t.starts_with("-->")
        || t.contains("panicked at")
        || t.contains("FAILED")
        || t.starts_with("failures:")
        || t.starts_with("test result:")
        || lower.contains(UNTRUSTED_TAG)
        || lower.contains(SUMMARY_TAG)
}

/// Collects kept lines; runs of removed lines of one kind become a marker.
#[derive(Default)]
pub(crate) struct Out {
    lines: Vec<String>,
    pending: Option<(&'static str, usize)>,
    omitted: usize,
    /// Keep every blank line (diffs, where a blank line is content).
    pub(crate) keep_blanks: bool,
}

impl Out {
    pub(crate) fn keep(&mut self, line: &str) {
        self.flush();
        // One blank line is enough.
        if !self.keep_blanks
            && line.trim().is_empty()
            && self.lines.last().is_some_and(|l| l.trim().is_empty())
        {
            self.omitted += 1;
            return;
        }
        self.lines.push(line.to_owned());
    }

    /// Removes `lines` lines, counted as `units` of `what` in the marker.
    pub(crate) fn drop_n(&mut self, what: &'static str, units: usize, lines: usize) {
        self.omitted += lines;
        match &mut self.pending {
            Some((w, n)) if *w == what => *n += units,
            _ => {
                self.flush();
                self.pending = Some((what, units));
            }
        }
    }

    pub(crate) fn drop(&mut self, what: &'static str) {
        self.drop_n(what, 1, 1);
    }

    /// Removes a redundant line without a marker.
    pub(crate) fn skip(&mut self) {
        self.omitted += 1;
    }

    fn flush(&mut self) {
        if let Some((what, n)) = self.pending.take() {
            self.lines.push(format!("[{n} {what} omitted]"));
        }
    }

    fn finish(mut self) -> (Vec<String>, usize) {
        self.flush();
        (self.lines, self.omitted)
    }
}

/// Removes ANSI escape sequences (colour codes) and keeps only what a
/// terminal would show after the last carriage return (progress bars).
fn clean(line: &str) -> String {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let line = line.rsplit('\r').next().unwrap_or(line);
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                // Parameters, then one final byte in 0x40..=0x7e.
                for d in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&d) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `content` with the noise of a `kind` command removed.
pub fn filter_command_output(kind: CommandKind, content: &str) -> Filtered {
    let raw: Vec<&str> = content.split('\n').collect();
    let open = format!("<{UNTRUSTED_TAG}>");
    let close = format!("</{UNTRUSTED_TAG}>");
    // The tool layer's own fence: the first opening and the last closing line.
    let start = raw.iter().position(|l| l.trim_end() == open);
    let end = raw.iter().rposition(|l| l.trim_end() == close);
    let (before, body, after) = match (start, end) {
        (Some(s), Some(e)) if s < e => (&raw[..=s], &raw[s + 1..e], &raw[e..]),
        _ => (&raw[..0], &raw[..], &raw[raw.len()..]),
    };
    let cleaned: Vec<String> = body.iter().map(|l| clean(l)).collect();
    let mut out = Out {
        keep_blanks: kind == CommandKind::GitDiff,
        ..Out::default()
    };
    match kind {
        CommandKind::CargoBuild | CommandKind::CargoTest => cargo::filter(&cleaned, &mut out),
        _ => git::filter(kind, &cleaned, &mut out),
    }
    let (lines, omitted_lines) = out.finish();
    let body = defuse_tags(&lines.join("\n"), &[UNTRUSTED_TAG, SUMMARY_TAG]);
    let mut text = before.join("\n");
    if !before.is_empty() {
        text.push('\n');
    }
    text.push_str(&body);
    if !after.is_empty() {
        text.push('\n');
        text.push_str(&after.join("\n"));
    }
    Filtered {
        text,
        omitted_lines,
        original_bytes: content.len(),
    }
}

fn filter_note(id: &str, f: &Filtered) -> String {
    format!(
        "\n[Command output filtered: {} lines of progress and passing output removed; every error, warning and failure line is kept. Unfiltered output ({} bytes): call {FETCH_TOOL_NAME} with id \"{id}\" and offset 0.]",
        f.omitted_lines, f.original_bytes
    )
}

/// The tool result to send: command output filtered (when the call is a
/// command we know) and then held to the tool's byte limit. Outputs of
/// other tools, and outputs the filter cannot shorten, go through
/// [`truncate_output`] unchanged.
pub fn shape_tool_output(
    tool: &str,
    args: &Value,
    id: &str,
    content: &str,
    limits: &OutputLimits,
) -> Truncated {
    let Some(kind) = detect_command(tool, args) else {
        return truncate_output(tool, id, content, limits);
    };
    let f = filter_command_output(kind, content);
    let note = filter_note(id, &f);
    if f.omitted_lines == 0 || f.text.len() + note.len() >= content.len() {
        return truncate_output(tool, id, content, limits);
    }
    let max = limits.for_tool(tool).max_bytes;
    let handle = Some(FetchHandle {
        id: id.to_owned(),
        offset: 0,
        total_bytes: content.len(),
    });
    let mut text = if f.text.len() + note.len() <= max {
        f.text.clone()
    } else {
        // Still too long: head and tail of the filtered text. Offsets into
        // it would not match the stored output, so the marker points at the
        // unfiltered output instead.
        let gap = "\n[... part of the filtered output omitted here to fit the limit; see the note at the end ...]\n";
        let budget = max.saturating_sub(note.len() + gap.len());
        let head = floor_boundary(&f.text, budget * 60 / 100);
        let tail = ceil_boundary(&f.text, f.text.len() - (budget - head)).max(head);
        format!("{}{gap}{}", &f.text[..head], &f.text[tail..])
    };
    text.push_str(&note);
    Truncated {
        text,
        original_bytes: content.len(),
        handle,
        structured: false,
    }
}

#[cfg(test)]
mod tests;
