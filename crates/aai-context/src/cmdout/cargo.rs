//! Cargo build, clippy and test output.
//!
//! Kept: every diagnostic block (errors in full, warnings with their
//! location, code and help), `Finished`/`Running` lines, failing tests with
//! everything they printed, `failures:` lists and `test result:` lines.
//! Removed: status lines such as `Compiling x v1.0` (cargo's own right-aligned
//! format only), progress bars, passing and ignored test lines, `running N
//! tests`, test binaries that ran no tests, std-library backtrace frames, and
//! the per-lint "for further information visit" and `rustc --explain` links.

use super::{Out, keep_always};

/// Cargo's status words, printed right-aligned to 12 columns.
const STATUS: &[&str] = &[
    "Compiling",
    "Checking",
    "Downloaded",
    "Downloading",
    "Fresh",
    "Updating",
    "Locking",
    "Adding",
    "Blocking",
    "Documenting",
    "Building",
    "Scraping",
    "Packaging",
    "Verifying",
    "Archiving",
    "Unpacking",
    "Removing",
];

/// `   Compiling serde v1.0.219`, as cargo prints it (also unindented when
/// followed by a version, as in some CI logs).
fn is_status(line: &str) -> bool {
    let t = line.trim_start();
    let indent = line.len() - t.len();
    STATUS.iter().any(|w| {
        t.strip_prefix(w).is_some_and(|rest| {
            rest.starts_with(' ')
                && (indent + w.len() == 12
                    || (indent == 0
                        && rest.contains(" v")
                        && rest.chars().any(|c| c.is_ascii_digit())))
        })
    })
}

/// `test a::b ... ok`, `test x ... ignored`, nextest `PASS [0.01s] x`.
fn is_passing_test(t: &str) -> bool {
    if let Some(rest) = t.strip_prefix("test ")
        && let Some((_, status)) = rest.rsplit_once(" ... ")
    {
        return status == "ok" || status.starts_with("ignored");
    }
    t.starts_with("PASS [") || t.starts_with("SKIP [")
}

/// `running 12 tests`, `running 1 test`.
fn is_running_count(t: &str) -> bool {
    t.strip_prefix("running ").is_some_and(|r| {
        let mut w = r.split(' ');
        w.next().is_some_and(|n| n.parse::<u64>().is_ok())
            && matches!(w.next(), Some("test" | "tests"))
            && w.next().is_none()
    })
}

fn is_section_header(t: &str) -> bool {
    t.starts_with("Running ") || t.starts_with("Doc-tests ")
}

fn is_empty_result(t: &str) -> bool {
    t.starts_with("test result: ok. 0 passed; 0 failed; 0 ignored;")
}

/// A frame inside the standard library or the test harness, and its
/// `at /rustc/...` location line.
fn is_std_frame(t: &str) -> bool {
    if t.starts_with("at /rustc/") {
        return true;
    }
    let Some((n, sym)) = t.split_once(": ") else {
        return false;
    };
    n.parse::<u32>().is_ok()
        && [
            "std::",
            "core::",
            "alloc::",
            "test::",
            "<std::",
            "<core::",
            "<alloc::",
            "rust_begin_unwind",
            "__rust",
            "__scrt_common_main",
            "BaseThreadInitThunk",
            "RtlUserThreadStart",
            "<unknown>",
        ]
        .iter()
        .any(|p| sym.starts_with(p))
}

fn is_link_noise(t: &str) -> bool {
    t.starts_with("= help: for further information visit https://rust-lang.github.io/rust-clippy/")
        || t.starts_with("For more information about this error, try `rustc --explain")
        || t.starts_with("For more information about an error, try `rustc --explain")
        || t.starts_with("note: run with `RUST_BACKTRACE=1` environment variable")
        || t.starts_with("note: Some details are omitted, run with `RUST_BACKTRACE=full`")
}

/// A section from a `Running`/`Doc-tests` line that ran no test at all:
/// only blank lines, `running 0 tests` and an all-zero result. Returns its
/// length in lines.
fn empty_section(lines: &[String]) -> Option<usize> {
    for (i, l) in lines.iter().enumerate().skip(1) {
        let t = l.trim();
        if t.is_empty() || t == "running 0 tests" {
            continue;
        }
        return is_empty_result(t).then_some(i + 1);
    }
    None
}

pub(super) fn filter(lines: &[String], out: &mut Out) {
    // Inside `---- name stdout ----`: what a failing test printed, kept whole.
    let mut captured = false;
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let t = line.trim();
        i += 1;
        if t.starts_with("---- ") && t.ends_with(" ----") {
            captured = true;
            out.keep(line);
            continue;
        }
        if captured && (t.starts_with("failures:") || t.starts_with("test result:")) {
            captured = false;
        }
        if keep_always(line) {
            out.keep(line);
            continue;
        }
        if is_std_frame(t) {
            out.drop("std backtrace lines");
        } else if is_link_noise(t) {
            out.skip();
        } else if captured {
            out.keep(line);
        } else if is_status(line) {
            out.drop("build progress lines");
        } else if is_passing_test(t) {
            out.drop("passing or ignored tests");
        } else if is_running_count(t) {
            out.skip();
        } else if is_section_header(t)
            && let Some(n) = empty_section(&lines[i - 1..])
        {
            out.drop_n("test binaries with no tests", 1, n);
            i += n - 1;
        } else {
            out.keep(line);
        }
    }
}
