//! Job log analysis: cleaning, the failing step's excerpt, error lines and
//! infrastructure failures. Pure; log text is untrusted and is only ever
//! cut, never interpreted.

use crate::model::JobInfo;

/// Markers of failures that are not the code's fault.
const INFRA_MARKERS: &[&str] = &[
    "the runner has received a shutdown signal",
    "lost communication with the server",
    "the hosted runner encountered an error",
    "the hosted runner lost communication",
    "runner lost",
    "no space left on device",
    "unable to find any runner",
    "internal server error occurred",
];

const TIMEOUT_MARKERS: &[&str] = &[
    "has exceeded the maximum execution time",
    "the operation was canceled",
];

/// Generic lines that say a step failed without saying why.
const GENERIC: &[&str] = &[
    "process completed with exit code",
    "the operation was canceled",
    "has exceeded the maximum execution time",
];

const ERROR_NEEDLES: &[&str] = &[
    "##[error]",
    "error[e",
    "error:",
    "panicked at",
    "test result: failed",
    "failed",
    "assertion",
    "fail ",
    "exception",
    "traceback",
];

/// Strip the timestamp prefix, ANSI escapes and control characters of one line.
pub fn clean_line(line: &str) -> String {
    let line = line.trim_end_matches('\r');
    let line = strip_timestamp(line);
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: ESC [ params final-byte
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn strip_timestamp(line: &str) -> &str {
    // `2026-12-18T03:52:47.1234567Z ` as GitHub prefixes every line.
    let b = line.as_bytes();
    if b.len() > 20
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        // Bytes, not `&line[..40]`: byte 40 may fall inside a character.
        && let Some(end) = b[..b.len().min(40)].windows(2).position(|w| w == b"Z ")
    {
        return &line[end + 2..];
    }
    line
}

/// Blocks of the log, one per step (`##[group]Run …` starts a step).
fn steps(lines: &[String]) -> Vec<&[String]> {
    let mut starts: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with("##[group]Run "))
        .map(|(i, _)| i)
        .collect();
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    starts
        .iter()
        .enumerate()
        .map(|(k, &s)| {
            let e = starts.get(k + 1).copied().unwrap_or(lines.len());
            &lines[s..e]
        })
        .filter(|b| !b.is_empty())
        .collect()
}

/// The last `max_bytes` of `block`, on line boundaries.
fn tail(block: &[String], max_bytes: usize) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut size = 0;
    for l in block.iter().rev() {
        if size + l.len() + 1 > max_bytes {
            if kept.is_empty() {
                // One huge line: keep its end.
                let start = l.len().saturating_sub(max_bytes);
                let start = (start..l.len())
                    .find(|i| l.is_char_boundary(*i))
                    .unwrap_or(l.len());
                kept.push(&l[start..]);
            }
            break;
        }
        size += l.len() + 1;
        kept.push(l);
    }
    kept.reverse();
    kept.join("\n")
}

/// Lines that look like errors, de-duplicated, at most `max` of 300 chars each.
pub fn error_lines(lines: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in lines {
        let lower = l.to_ascii_lowercase();
        if !ERROR_NEEDLES.iter().any(|n| lower.contains(n)) || lower.contains(" 0 failed") {
            continue;
        }
        let short = crate::error::truncate(l.trim(), 300);
        if !out.contains(&short) {
            out.push(short);
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

/// Whether the error lines say anything beyond "the step failed".
fn has_specific_errors(errors: &[String]) -> bool {
    errors.iter().any(|e| {
        let lower = e.to_ascii_lowercase();
        !GENERIC.iter().any(|g| lower.contains(g))
    })
}

/// The failing steps' evidence: (step excerpt, error lines) per failing block,
/// last blocks first matched to `failed_steps` in order.
pub struct StepEvidence {
    pub excerpt: String,
    pub errors: Vec<String>,
}

pub fn failing_steps(
    log: &str,
    failed_steps: usize,
    excerpt_bytes: usize,
    max_errors: usize,
) -> Vec<StepEvidence> {
    let lines: Vec<String> = log.lines().map(clean_line).collect();
    let blocks = steps(&lines);
    let mut failing: Vec<&[String]> = blocks
        .iter()
        .copied()
        .filter(|b| b.iter().any(|l| l.contains("##[error]")))
        .collect();
    if failing.is_empty() {
        // No marker (or it was cut off): the end of the log is the best guess.
        failing = blocks.last().copied().into_iter().collect();
    }
    let want = failed_steps.max(1);
    let skip = failing.len().saturating_sub(want);
    failing
        .into_iter()
        .skip(skip)
        .map(|b| StepEvidence {
            excerpt: tail(b, excerpt_bytes),
            errors: error_lines(b, max_errors),
        })
        .collect()
}

/// Why a failed job is the infrastructure's fault, if it is.
pub fn infrastructure_reason(job: &JobInfo, log: Option<&str>) -> Option<String> {
    if !job.has_steps && job.runner_name.is_none() {
        return Some(format!("job '{}' never started on a runner", job.name));
    }
    let lower = log.map(str::to_ascii_lowercase).unwrap_or_default();
    if let Some(m) = INFRA_MARKERS.iter().find(|m| lower.contains(*m)) {
        return Some(format!("job '{}': runner problem ({m})", job.name));
    }
    let timed_out = job.conclusion.as_deref() == Some("timed_out")
        || TIMEOUT_MARKERS.iter().any(|m| lower.contains(m));
    if timed_out {
        let lines: Vec<String> = log.unwrap_or("").lines().map(clean_line).collect();
        if !has_specific_errors(&error_lines(&lines, 50)) {
            return Some(format!(
                "job '{}' timed out without any test output",
                job.name
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_multibyte_character_near_the_timestamp_does_not_panic() {
        // 29-byte timestamp prefix, 10 ASCII bytes, then 'é' straddling byte 40.
        let line = "2026-12-18T03:52:47.1234567Z aaaaaaaaaa\u{e9}b";
        assert_eq!(&line.as_bytes()[39..41], "\u{e9}".as_bytes());
        assert_eq!(strip_timestamp(line), "aaaaaaaaaa\u{e9}b");
        let no_stamp = "2026-12-18T\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}x";
        assert_eq!(strip_timestamp(no_stamp), no_stamp);
    }

    #[test]
    fn cleans_timestamps_and_escapes() {
        assert_eq!(
            clean_line("2026-12-18T03:52:47.1234567Z \u{1b}[31merror\u{1b}[0m: boom\r"),
            "error: boom"
        );
        assert_eq!(clean_line("plain"), "plain");
    }

    #[test]
    fn finds_the_failing_step_and_bounds_it() {
        let mut log = String::from("##[group]Run cargo build\nok\n##[endgroup]\n");
        log.push_str("##[group]Run cargo test\n");
        for i in 0..2000 {
            log.push_str(&format!("test t{i} ... ok\n"));
        }
        log.push_str("thread 'x' panicked at src/lib.rs:1\ntest result: FAILED\n##[error]Process completed with exit code 101.\n");
        log.push_str("##[group]Run actions/cache post\nsaved\n");
        let ev = failing_steps(&log, 1, 1024, 10);
        assert_eq!(ev.len(), 1);
        assert!(ev[0].excerpt.len() <= 1024);
        assert!(ev[0].excerpt.contains("panicked at"));
        assert!(!ev[0].excerpt.contains("cargo build"));
        assert!(ev[0].errors.iter().any(|e| e.contains("panicked")));
    }

    #[test]
    fn timeouts_without_output_are_infrastructure() {
        let job = JobInfo {
            id: 1,
            run_id: 1,
            name: "Windows".into(),
            conclusion: Some("timed_out".into()),
            runner_name: Some("r".into()),
            failed_steps: vec!["Test".into()],
            has_steps: true,
        };
        let quiet =
            "##[group]Run cargo test\nrunning 10 tests\n##[error]The operation was canceled.\n";
        assert!(infrastructure_reason(&job, Some(quiet)).is_some());
        let loud = "##[group]Run cargo test\nthread 'a' panicked at x\n##[error]The operation was canceled.\n";
        assert!(infrastructure_reason(&job, Some(loud)).is_none());
        let lost = "The runner has received a shutdown signal.";
        let failed = JobInfo {
            conclusion: Some("failure".into()),
            ..job
        };
        assert!(infrastructure_reason(&failed, Some(lost)).is_some());
        assert!(infrastructure_reason(&failed, Some("error: x")).is_none());
    }
}
