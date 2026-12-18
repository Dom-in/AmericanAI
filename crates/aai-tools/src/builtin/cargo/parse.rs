//! Summaries parsed from cargo, rustc and rustfmt output.

/// Totals parsed from `cargo test` output.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TestSummary {
    pub passed: u64,
    pub failed: u64,
    pub ignored: u64,
    pub failed_tests: Vec<String>,
}

pub(crate) fn parse_test_output(text: &str) -> TestSummary {
    let mut summary = TestSummary::default();
    let count_before = |line: &str, label: &str| -> u64 {
        line.split(';')
            .filter_map(|part| part.trim().strip_suffix(label).map(str::trim))
            .filter_map(|n| n.rsplit(' ').next().and_then(|n| n.parse::<u64>().ok()))
            .next()
            .unwrap_or(0)
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("test result:") {
            summary.passed += count_before(line, " passed");
            summary.failed += count_before(line, " failed");
            summary.ignored += count_before(line, " ignored");
        } else if let Some(rest) = line.strip_prefix("test ")
            && let Some(name) = rest.strip_suffix(" ... FAILED")
        {
            summary.failed_tests.push(name.to_string());
        }
    }
    summary
}

/// (errors, warnings) counted from rustc/clippy diagnostics.
pub(crate) fn parse_diagnostics(text: &str) -> (u64, u64) {
    let mut errors = 0;
    let mut warnings = 0;
    for line in text.lines() {
        let line = line.trim_start();
        let is = |kind: &str| {
            line.strip_prefix(kind)
                .is_some_and(|rest| rest.starts_with(": ") || rest.starts_with('['))
        };
        // Cargo's own roll-up lines repeat what was already counted.
        let roll_up = line.contains("could not compile")
            || line.contains("aborting due to")
            || line.contains(" generated ");
        if roll_up {
            continue;
        }
        if is("error") {
            errors += 1;
        } else if is("warning") {
            warnings += 1;
        }
    }
    (errors, warnings)
}

/// File named by a rustfmt `Diff in <file>:<line>:` (or older `Diff in <file> at line <n>:`) header.
fn unformatted_file(rest: &str) -> &str {
    let rest = rest.trim().trim_end_matches(':');
    match rest.split_once(" at line ") {
        Some((file, _)) => file,
        None => match rest.rsplit_once(':') {
            Some((file, line)) if line.chars().all(|c| c.is_ascii_digit()) => file,
            _ => rest,
        },
    }
}

/// Number of files `cargo fmt --check` reported as unformatted.
pub(crate) fn parse_fmt_check(text: &str) -> u64 {
    let mut files: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix("Diff in "))
        .map(unformatted_file)
        .collect();
    files.sort_unstable();
    files.dedup();
    files.len() as u64
}
