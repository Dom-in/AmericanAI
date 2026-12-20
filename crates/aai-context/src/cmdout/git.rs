//! Git output.
//!
//! - status: the `(use "git ..." to ...)` hint lines go; branch, ahead/behind
//!   and every file line stay.
//! - diff / show: `index`, `---` and `+++` header lines go (the `diff --git`
//!   line names both paths; `new file`, `deleted file`, `rename` and mode
//!   lines stay); every `+`/`-` line and hunk header stays; long runs of
//!   unchanged context keep one line next to each change.
//! - log: blank lines go, hashes shorten to 12 characters, message lines
//!   lose their 4-space indent.
//! - push / pull / fetch / clone: object counting and transfer progress go;
//!   ref updates, rejections and `remote:` messages stay.

use super::{CommandKind, Out, keep_always};

/// The tool layer's own section lines, never diff lines.
fn is_wrapper(t: &str) -> bool {
    t == "--- stdout ---" || t == "--- stderr ---"
}

fn is_hint(t: &str) -> bool {
    (t.starts_with("(use \"git ") || t.starts_with("(commit or discard")) && t.ends_with(')')
}

const PROGRESS: &[&str] = &[
    "Enumerating objects:",
    "Counting objects:",
    "Compressing objects:",
    "Writing objects:",
    "Receiving objects:",
    "Resolving deltas:",
    "Unpacking objects:",
    "Delta compression using up to",
    "Total ",
    "Updating files:",
    "Checking out files:",
    "Filtering content:",
];

fn is_progress(t: &str) -> bool {
    let t = t.strip_prefix("remote: ").unwrap_or(t);
    PROGRESS.iter().any(|p| t.starts_with(p))
}

pub(super) fn filter(kind: CommandKind, lines: &[String], out: &mut Out) {
    match kind {
        CommandKind::GitDiff => diff(lines, out),
        CommandKind::GitLog => log(lines, out),
        _ => {
            for line in lines {
                let t = line.trim();
                if keep_always(line) {
                    out.keep(line);
                } else if kind == CommandKind::GitStatus && is_hint(t) {
                    out.skip();
                } else if kind == CommandKind::GitRemote && (is_progress(t) || t == "remote:") {
                    out.drop("transfer progress lines");
                } else {
                    out.keep(line);
                }
            }
        }
    }
}

fn log(lines: &[String], out: &mut Out) {
    for line in lines {
        if line.trim().is_empty() {
            out.skip();
        } else if let Some(rest) = line.strip_prefix("commit ")
            && rest.len() >= 40
            && rest.as_bytes()[..40].iter().all(u8::is_ascii_hexdigit)
        {
            out.keep(&format!("commit {}{}", &rest[..12], &rest[40..]));
        } else if let Some(msg) = line.strip_prefix("    ") {
            out.keep(msg);
        } else {
            out.keep(line);
        }
    }
}

#[derive(PartialEq)]
enum State {
    Other,
    /// After `diff --git`, before the first hunk.
    Header,
    Hunk,
}

/// Unchanged lines waiting to be written.
struct Context<'a> {
    lines: Vec<&'a str>,
    /// The line before the run was a change.
    after_change: bool,
}

impl Context<'_> {
    fn flush(&mut self, before_change: bool, out: &mut Out) {
        let n = self.lines.len();
        let head = usize::from(self.after_change).min(n);
        let tail = usize::from(before_change).min(n - head);
        let middle = &self.lines[head..n - tail];
        let bytes: usize = middle.iter().map(|l| l.len() + 1).sum();
        // Only when the marker is clearly shorter than what it replaces.
        if middle.len() >= 2 && bytes > 48 {
            for l in &self.lines[..head] {
                out.keep(l);
            }
            out.drop_n("unchanged lines", middle.len(), middle.len());
            for l in &self.lines[n - tail..] {
                out.keep(l);
            }
        } else {
            for l in &self.lines {
                out.keep(l);
            }
        }
        self.lines.clear();
    }
}

fn diff(lines: &[String], out: &mut Out) {
    let mut state = State::Other;
    let mut ctx = Context {
        lines: Vec::new(),
        after_change: false,
    };
    for line in lines {
        let t = line.as_str();
        if t.starts_with("diff --git ") {
            ctx.flush(false, out);
            state = State::Header;
            out.keep(line);
            continue;
        }
        match state {
            State::Header if is_wrapper(t.trim()) => {
                state = State::Other;
                out.keep(line);
            }
            State::Header
                if t.starts_with("index ") || t.starts_with("--- ") || t.starts_with("+++ ") =>
            {
                out.skip();
            }
            State::Header if t.starts_with("@@") => {
                state = State::Hunk;
                ctx.after_change = false;
                out.keep(line);
            }
            State::Hunk if t.starts_with(' ') || t.is_empty() => ctx.lines.push(t),
            State::Hunk if (t.starts_with(['+', '-', '\\'])) && !is_wrapper(t.trim()) => {
                ctx.flush(true, out);
                ctx.after_change = true;
                out.keep(line);
            }
            State::Hunk if t.starts_with("@@") => {
                ctx.flush(false, out);
                ctx.after_change = false;
                out.keep(line);
            }
            State::Hunk => {
                ctx.flush(false, out);
                state = State::Other;
                out.keep(line);
            }
            _ => out.keep(line),
        }
    }
    ctx.flush(false, out);
}
