//! How many tests passed, read from the summary lines test tools print.
//!
//! Only lines in a known tool's own form count. When no line has one, or the
//! output holds the summaries of two different tools, the counts are not
//! known: `None`, never a guess.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TestCounts {
    pub passed: u32,
    pub failed: u32,
    pub skipped: u32,
}

impl TestCounts {
    fn add(&mut self, o: Self) {
        self.passed = self.passed.saturating_add(o.passed);
        self.failed = self.failed.saturating_add(o.failed);
        self.skipped = self.skipped.saturating_add(o.skipped);
    }

    fn put(&mut self, word: &str, n: u32) -> bool {
        match word {
            "passed" | "pass" | "passing" => self.passed = self.passed.saturating_add(n),
            "failed" | "fail" | "failing" | "failures" | "errors" | "error" => {
                self.failed = self.failed.saturating_add(n)
            }
            "skipped" | "ignored" | "pending" | "todo" => {
                self.skipped = self.skipped.saturating_add(n)
            }
            _ => return false,
        }
        true
    }
}

type Reader = fn(&[&str]) -> Option<TestCounts>;

/// The counts in a complete output. (Cut output may miss a summary: do not
/// ask.)
pub fn read_counts(output: &str) -> Option<TestCounts> {
    let lines: Vec<&str> = output.lines().map(str::trim).collect();
    let readers: [Reader; 9] = [
        libtest, nextest, vitest, jest, pytest, unittest, dotnet, maven, word_lines,
    ];
    let mut found = readers.iter().filter_map(|r| r(&lines));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Adds up every line `read` understands.
fn sum(lines: &[&str], read: impl Fn(&str) -> Option<TestCounts>) -> Option<TestCounts> {
    let mut total = None::<TestCounts>;
    for c in lines.iter().filter_map(|l| read(l)) {
        total.get_or_insert_default().add(c);
    }
    total
}

/// `9 passed<sep>1 failed<sep>...`; at least one known word, and every part a number and a word.
fn number_word(list: &str, sep: char) -> Option<TestCounts> {
    let mut c = TestCounts::default();
    let mut any = false;
    for part in list.split(sep).map(str::trim).filter(|p| !p.is_empty()) {
        let (n, word) = part.split_once(' ')?;
        let n = n.parse().ok()?;
        any |= c.put(word.trim(), n);
    }
    any.then_some(c)
}

/// `test result: ok. 5 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s`
fn libtest(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let rest = l.strip_prefix("test result: ")?;
        let (_, list) = rest.split_once(". ")?;
        let list = list.split("; finished in").next()?;
        number_word(list, ';')
    })
}

/// `Summary [   0.5s] 10 tests run: 9 passed, 1 failed, 2 skipped`
fn nextest(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let rest = l.strip_prefix("Summary [")?;
        let (before, list) = rest.split_once(" run: ")?;
        before.contains("test").then_some(())?;
        // `9 passed (1 slow)`
        let list: Vec<&str> = list
            .split(", ")
            .map(|p| p.split(" (").next().unwrap_or(p))
            .collect();
        number_word(&list.join(","), ',')
    })
}

/// `Tests  1 failed | 9 passed | 2 skipped (12)`
fn vitest(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let rest = l.strip_prefix("Tests  ")?;
        let (list, total) = rest.rsplit_once(" (")?;
        total.strip_suffix(')')?.parse::<u32>().ok()?;
        number_word(list, '|')
    })
}

/// `Tests:       1 failed, 2 skipped, 9 passed, 12 total`
fn jest(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let list = l.strip_prefix("Tests:")?.trim();
        let list = list
            .strip_suffix(" total")?
            .rsplit_once(',')
            .map_or("", |x| x.0);
        number_word(list, ',')
    })
}

/// `===== 3 passed, 1 failed, 2 warnings in 0.12s =====` or, with `-q`, without the bars.
fn pytest(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let l = l.trim_matches('=').trim();
        let (list, time) = l.rsplit_once(" in ")?;
        let secs = time.split(' ').next()?.strip_suffix('s')?;
        secs.parse::<f64>().ok()?;
        if list == "no tests ran" {
            return Some(TestCounts::default());
        }
        number_word(list, ',')
    })
}

/// `Ran 5 tests in 0.001s`, then `OK (skipped=1)` or `FAILED (failures=1, errors=2)`.
fn unittest(lines: &[&str]) -> Option<TestCounts> {
    let mut total = None::<TestCounts>;
    let mut ran = None::<u32>;
    for l in lines {
        if let Some(rest) = l.strip_prefix("Ran ") {
            ran = rest
                .contains(" in ")
                .then(|| rest.split(' ').next().and_then(|n| n.parse().ok()))
                .flatten();
            continue;
        }
        if ran.is_none() || !(l.starts_with("OK") || l.starts_with("FAILED (")) {
            continue;
        }
        let mut c = TestCounts::default();
        if let Some((_, list)) = l.split_once('(') {
            for part in list.trim_end_matches(')').split(", ") {
                if let Some((word, n)) = part.split_once('=') {
                    c.put(word, n.parse().ok()?);
                }
            }
        }
        c.passed = ran
            .take()?
            .checked_sub(c.failed.saturating_add(c.skipped))?;
        total.get_or_insert_default().add(c);
    }
    total
}

/// `Passed!  - Failed:     0, Passed:    10, Skipped:     0, Total:    10, Duration: ...`
fn dotnet(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let rest = l
            .strip_prefix("Passed!")
            .or_else(|| l.strip_prefix("Failed!"))?;
        labelled(rest.trim().strip_prefix("- ")?, &["Failed"], "Passed")
    })
}

/// `Tests run: 5, Failures: 0, Errors: 0, Skipped: 0`: the total per module,
/// not the lines per class, which add the time.
fn maven(lines: &[&str]) -> Option<TestCounts> {
    sum(lines, |l| {
        let at = l.find("Tests run: ")?;
        if l.contains("Time elapsed") {
            return None;
        }
        let mut c = labelled(&l[at..], &["Failures", "Errors"], "Tests run")?;
        c.passed = c.passed.checked_sub(c.failed.saturating_add(c.skipped))?;
        Some(c)
    })
}

/// `Name: number` pairs separated by commas.
fn labelled(list: &str, failed: &[&str], passed: &str) -> Option<TestCounts> {
    let mut c = TestCounts::default();
    let mut seen = false;
    for part in list.split(',') {
        let Some((name, n)) = part.trim().split_once(':') else {
            continue;
        };
        let Ok(n) = n.trim().parse::<u32>() else {
            continue;
        };
        if name == passed {
            c.passed = n;
            seen = true;
        } else if failed.contains(&name) {
            c.failed = c.failed.saturating_add(n);
        } else if name == "Skipped" {
            c.skipped = n;
        }
    }
    seen.then_some(c)
}

/// Mocha (`5 passing (10ms)`, `1 failing`), Playwright (`5 passed (3.2s)`,
/// `1 failed`) and Node (`# pass 5`, `# fail 0`): one count per line.
fn word_lines(lines: &[&str]) -> Option<TestCounts> {
    let mut c = TestCounts::default();
    // The line with the passed tests is what tells the form.
    let mut told = 0;
    for l in lines {
        if let Some(rest) = l.strip_prefix("# ").or_else(|| l.strip_prefix("\u{2139} ")) {
            if let Some((word, n)) = rest.split_once(' ')
                && let Ok(n) = n.parse()
                && matches!(word, "pass" | "fail" | "skipped" | "todo")
            {
                c.put(word, n);
                told += u32::from(word == "pass");
            }
            continue;
        }
        let Some((n, rest)) = l.split_once(' ') else {
            continue;
        };
        let Ok(n) = n.parse() else { continue };
        let (word, time) = match rest.split_once(" (") {
            Some((w, t)) => (w, t.ends_with(')')),
            None => (rest, false),
        };
        match word {
            "passing" | "passed" if time => {
                c.put(word, n);
                told += 1;
            }
            "failing" | "pending" | "failed" | "skipped" if !time => {
                c.put(word, n);
            }
            _ => {}
        }
    }
    // Two such lines are two runs printed together: which failed belongs to
    // which is unclear, but the sums still hold.
    (told > 0).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(passed: u32, failed: u32, skipped: u32) -> Option<TestCounts> {
        Some(TestCounts {
            passed,
            failed,
            skipped,
        })
    }

    #[test]
    fn each_tools_summary_is_read() {
        for (out, want) in [
            (
                "running 5 tests\ntest result: ok. 5 passed; 0 failed; 1 ignored; 0 measured; 3 filtered out; finished in 0.00s\n\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.20s",
                counts(6, 2, 1),
            ),
            (
                "     Summary [   0.512s] 10 tests run: 9 passed (1 slow), 1 failed, 2 skipped",
                counts(9, 1, 2),
            ),
            (
                " Test Files  1 failed | 3 passed (4)\n      Tests  1 failed | 9 passed | 2 skipped (12)\n",
                counts(9, 1, 2),
            ),
            (
                "Test Suites: 1 failed, 1 total\nTests:       1 failed, 2 skipped, 9 passed, 12 total",
                counts(9, 1, 2),
            ),
            (
                "===== 1 failed, 3 passed, 2 skipped, 1 warning in 0.12s =====",
                counts(3, 1, 2),
            ),
            ("3 passed in 0.01s", counts(3, 0, 0)),
            ("===== no tests ran in 0.01s =====", counts(0, 0, 0)),
            (
                "Ran 5 tests in 0.001s\n\nFAILED (failures=1, errors=1, skipped=1)",
                counts(2, 2, 1),
            ),
            ("Ran 5 tests in 0.001s\n\nOK", counts(5, 0, 0)),
            (
                "Passed!  - Failed:     0, Passed:    10, Skipped:     1, Total:    11, Duration: 5 ms - a.dll (net9.0)",
                counts(10, 0, 1),
            ),
            (
                "[INFO] Tests run: 2, Failures: 0, Errors: 0, Skipped: 0, Time elapsed: 0.1 s -- in A\n[INFO] Tests run: 5, Failures: 1, Errors: 0, Skipped: 1",
                counts(3, 1, 1),
            ),
            (
                "  5 passing (10ms)\n  1 failing\n  2 pending",
                counts(5, 1, 2),
            ),
            (
                "  1 failed\n    a.spec.ts:3\n  5 passed (3.2s)",
                counts(5, 1, 0),
            ),
            (
                "# tests 3\n# pass 2\n# fail 1\n# skipped 0",
                counts(2, 1, 0),
            ),
        ] {
            assert_eq!(read_counts(out), want, "{out}");
        }
    }

    #[test]
    fn nothing_is_guessed() {
        for out in [
            "",
            "ok  \tgithub.com/a/b\t0.01s",
            "all 5 tests passed",
            "5 passed",
            // Two tools in one output.
            "3 passed in 0.01s\nTests:       9 passed, 9 total",
        ] {
            assert_eq!(read_counts(out), None, "{out}");
        }
    }
}
