//! Line numbers for workflow jobs and steps. The YAML parser does not report
//! positions, so the source text is scanned for `jobs:` children and their
//! `run:` / `uses:` keys, skipping the bodies of block scalars (`run: |`), and
//! matched to parsed steps in document order.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyKind {
    Run,
    Uses,
}

#[derive(Debug, Default)]
pub(crate) struct JobLines {
    pub line: u32,
    pub keys: Vec<(KeyKind, u32)>,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn n(i: usize) -> u32 {
    u32::try_from(i + 1).unwrap_or(u32::MAX)
}

/// `key: value` at the start of `rest` (after any `- `), as (key, value, key column).
fn key_value(line: &str) -> Option<(&str, &str, usize)> {
    let mut col = indent(line);
    let mut rest = line.trim_start();
    while let Some(r) = rest.strip_prefix("- ") {
        col += 2 + (r.len() - r.trim_start().len());
        rest = r.trim_start();
    }
    let (key, value) = rest.split_once(':')?;
    let key = key.trim().trim_matches(['"', '\'']);
    if key.is_empty() || key.contains(' ') || !(value.is_empty() || value.starts_with(' ')) {
        return None;
    }
    Some((key, value.trim(), col))
}

fn starts_block_scalar(value: &str) -> bool {
    let v = value.split(" #").next().unwrap_or("").trim();
    let mut chars = v.chars();
    matches!(chars.next(), Some('|' | '>'))
        && chars.all(|c| matches!(c, '-' | '+') || c.is_ascii_digit())
}

/// Line of every job under `jobs:` and its `run:` / `uses:` keys, by job id.
pub(crate) fn scan(text: &str) -> HashMap<String, JobLines> {
    let mut jobs: HashMap<String, JobLines> = HashMap::new();
    let mut in_jobs: Option<usize> = None; // indent of `jobs:`
    let mut job_indent: Option<usize> = None;
    let mut current: Option<String> = None;
    let mut block: Option<usize> = None; // key column of an open block scalar

    for (i, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(col) = block {
            if trimmed.is_empty() || indent(line) > col {
                continue;
            }
            block = None;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value, col)) = key_value(line) else {
            continue;
        };
        if starts_block_scalar(value) {
            block = Some(col);
        }
        let ind = indent(line);
        if ind == 0 {
            in_jobs = (key == "jobs").then_some(0);
            job_indent = None;
            current = None;
            continue;
        }
        if in_jobs.is_none() {
            continue;
        }
        let child = *job_indent.get_or_insert(ind);
        if ind == child && !line.trim_start().starts_with('-') {
            current = Some(key.to_string());
            jobs.entry(key.to_string()).or_default().line = n(i);
            continue;
        }
        if let Some(job) = &current {
            let kind = match key {
                "run" => Some(KeyKind::Run),
                "uses" => Some(KeyKind::Uses),
                _ => None,
            };
            if let Some(kind) = kind {
                jobs.entry(job.clone()).or_default().keys.push((kind, n(i)));
            }
        }
    }
    jobs
}

/// Hands out the lines of one job's keys in order, per kind.
pub(crate) struct Cursor<'a> {
    keys: &'a [(KeyKind, u32)],
    next_run: usize,
    next_uses: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(job: Option<&'a JobLines>) -> Self {
        Self {
            keys: job.map(|j| j.keys.as_slice()).unwrap_or(&[]),
            next_run: 0,
            next_uses: 0,
        }
    }

    pub fn take(&mut self, kind: KeyKind) -> Option<u32> {
        let pos = match kind {
            KeyKind::Run => &mut self.next_run,
            KeyKind::Uses => &mut self.next_uses,
        };
        let found = self
            .keys
            .iter()
            .enumerate()
            .skip(*pos)
            .find(|(_, (k, _))| *k == kind);
        let (idx, (_, line)) = found?;
        *pos = idx + 1;
        Some(*line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_jobs_and_keys_skipping_block_scalars() {
        let yml = "name: CI\non: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - name: x\n        run: |\n          echo run: not a key\n          uses: neither\n      - run: cargo test\n  b:\n    steps:\n      - run: >-\n          cargo clippy\n";
        let jobs = scan(yml);
        let a = &jobs["a"];
        assert_eq!(a.line, 4);
        assert_eq!(
            a.keys,
            vec![(KeyKind::Uses, 7), (KeyKind::Run, 9), (KeyKind::Run, 12)]
        );
        let mut c = Cursor::new(Some(a));
        assert_eq!(c.take(KeyKind::Run), Some(9));
        assert_eq!(c.take(KeyKind::Uses), Some(7));
        assert_eq!(c.take(KeyKind::Run), Some(12));
        assert_eq!(c.take(KeyKind::Run), None);
        assert_eq!(jobs["b"].keys, vec![(KeyKind::Run, 15)]);
    }
}
