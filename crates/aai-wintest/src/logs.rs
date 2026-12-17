//! Application logs and crash evidence.
//!
//! Collecting is bounded (per-file byte cap read from the end of the file,
//! last-N-lines, file count) because logs become prompt input and evidence
//! attachments. Scanning uses a configurable pattern set. Crash evidence comes
//! from three independent places: the process exit code, the Windows
//! Application event log (Application Error / Application Hang / Windows Error
//! Reporting records naming the executable) and dump files in configured
//! directories.

use crate::error::{Result, WinTestError};
use crate::process::ExitInfo;
use crate::sys;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Which log files to read and how much of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogQuery {
    /// Path globs, e.g. `C:\app\logs\*.log` or `logs/**/*.txt`.
    pub globs: Vec<String>,
    /// At most this many bytes are read from the **end** of each file.
    #[serde(default = "default_max_bytes")]
    pub max_bytes_per_file: u64,
    /// Keep only the last N lines of each file.
    #[serde(default)]
    pub last_lines: Option<usize>,
    /// Ignore files not modified since this instant, and lines that carry an
    /// earlier leading RFC 3339 timestamp. Lines without a timestamp belong to
    /// the timestamped line before them.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
    /// Stop after this many files (most recently modified first).
    #[serde(default = "default_max_files")]
    pub max_files: usize,
}

fn default_max_bytes() -> u64 {
    1024 * 1024
}

fn default_max_files() -> usize {
    20
}

impl LogQuery {
    pub fn new<I, S>(globs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            globs: globs.into_iter().map(Into::into).collect(),
            max_bytes_per_file: default_max_bytes(),
            last_lines: None,
            since: None,
            max_files: default_max_files(),
        }
    }

    pub fn last_lines(mut self, n: usize) -> Self {
        self.last_lines = Some(n);
        self
    }

    pub fn since(mut self, t: DateTime<Utc>) -> Self {
        self.since = Some(t);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectedLog {
    pub path: PathBuf,
    /// Size of the file on disk.
    pub size_bytes: u64,
    pub modified: Option<DateTime<Utc>>,
    /// Earlier content was left out (byte cap, line cap or `since`).
    pub truncated: bool,
    pub lines: Vec<String>,
}

impl CollectedLog {
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

fn leading_timestamp(line: &str) -> Option<DateTime<Utc>> {
    let token = line
        .split_whitespace()
        .next()?
        .trim_matches(|c| matches!(c, '[' | ']'));
    DateTime::parse_from_rfc3339(token)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn read_tail(path: &Path, max_bytes: u64) -> Result<(Vec<u8>, u64, bool)> {
    let ctx = |e| WinTestError::io(path.display(), e);
    let mut file = std::fs::File::open(path).map_err(ctx)?;
    let size = file.metadata().map_err(ctx)?.len();
    let cut = size > max_bytes;
    if cut {
        file.seek(SeekFrom::Start(size - max_bytes)).map_err(ctx)?;
    }
    let mut bytes = Vec::new();
    file.take(max_bytes).read_to_end(&mut bytes).map_err(ctx)?;
    Ok((bytes, size, cut))
}

fn select_lines(text: &str, cut_at_start: bool, q: &LogQuery) -> (Vec<String>, bool) {
    let mut truncated = cut_at_start;
    let mut lines: Vec<&str> = text.lines().collect();
    if cut_at_start && !lines.is_empty() {
        // The byte cap almost certainly landed mid-line.
        lines.remove(0);
    }
    if let Some(since) = q.since {
        let mut keep = true;
        let before = lines.len();
        lines.retain(|l| {
            if let Some(t) = leading_timestamp(l) {
                keep = t >= since;
            }
            keep
        });
        truncated |= lines.len() != before;
    }
    if let Some(n) = q.last_lines
        && lines.len() > n
    {
        lines.drain(..lines.len() - n);
        truncated = true;
    }
    (lines.into_iter().map(str::to_string).collect(), truncated)
}

/// Read the files matching the query. A glob that matches nothing is not an
/// error (the application may simply not have logged); an invalid glob or an
/// unreadable matching file is.
pub fn collect(query: &LogQuery) -> Result<Vec<CollectedLog>> {
    let mut files: Vec<(PathBuf, Option<DateTime<Utc>>)> = Vec::new();
    for pattern in &query.globs {
        let paths = glob::glob(pattern)
            .map_err(|e| WinTestError::Invalid(format!("log glob {pattern:?}: {e}")))?;
        for entry in paths {
            let path = entry.map_err(|e| WinTestError::Io(format!("log glob {pattern:?}: {e}")))?;
            if !path.is_file() || files.iter().any(|(p, _)| *p == path) {
                continue;
            }
            let modified = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .map_err(|e| WinTestError::io(path.display(), e))?;
            files.push((path, Some(DateTime::<Utc>::from(modified))));
        }
    }
    if let Some(since) = query.since {
        // One second of slack: file times can be coarser than the clock.
        let floor = since - chrono::Duration::seconds(1);
        files.retain(|(_, m)| m.is_none_or(|m| m >= floor));
    }
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    files.truncate(query.max_files);

    let mut out = Vec::with_capacity(files.len());
    for (path, modified) in files {
        let (bytes, size_bytes, cut) = read_tail(&path, query.max_bytes_per_file)?;
        let (lines, truncated) = select_lines(&String::from_utf8_lossy(&bytes), cut, query);
        out.push(CollectedLog {
            path,
            size_bytes,
            modified,
            truncated,
            lines,
        });
    }
    Ok(out)
}

/// Regular expressions that mark a log line as a problem, and ones that
/// excuse it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPatterns {
    pub patterns: Vec<String>,
    /// A line matching any of these is never reported.
    #[serde(default)]
    pub ignore: Vec<String>,
}

impl Default for ErrorPatterns {
    fn default() -> Self {
        Self {
            patterns: [
                r"(?i)\b(error|fatal|critical)\b",
                r"(?i)\bpanic(ked)?\b",
                // No leading word boundary: `NullReferenceException`, `IOException`.
                r"(?i)exception\b",
                r"(?i)\b(traceback|stack trace|assertion failed|access violation|segmentation fault)\b",
            ]
            .map(String::from)
            .to_vec(),
            ignore: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogFinding {
    pub path: PathBuf,
    /// 1-based position within the collected lines (not the file, when the
    /// collection was truncated).
    pub line: usize,
    /// The pattern that matched.
    pub pattern: String,
    pub text: String,
}

/// A compiled [`ErrorPatterns`].
#[derive(Debug, Clone)]
pub struct ErrorScanner {
    patterns: Vec<Regex>,
    ignore: Vec<Regex>,
}

impl ErrorScanner {
    pub fn new(set: &ErrorPatterns) -> Result<Self> {
        let compile = |list: &[String]| {
            list.iter()
                .map(|p| {
                    Regex::new(p)
                        .map_err(|e| WinTestError::Invalid(format!("log pattern {p:?}: {e}")))
                })
                .collect::<Result<Vec<_>>>()
        };
        Ok(Self {
            patterns: compile(&set.patterns)?,
            ignore: compile(&set.ignore)?,
        })
    }

    /// The pattern a line trips, if any.
    pub fn check_line(&self, line: &str) -> Option<&str> {
        if self.ignore.iter().any(|r| r.is_match(line)) {
            return None;
        }
        self.patterns
            .iter()
            .find(|r| r.is_match(line))
            .map(Regex::as_str)
    }

    pub fn scan(&self, logs: &[CollectedLog]) -> Vec<LogFinding> {
        let mut findings = Vec::new();
        for log in logs {
            for (i, line) in log.lines.iter().enumerate() {
                if let Some(pattern) = self.check_line(line) {
                    findings.push(LogFinding {
                        path: log.path.clone(),
                        line: i + 1,
                        pattern: pattern.to_string(),
                        text: line.clone(),
                    });
                }
            }
        }
        findings
    }
}

// --------------------------------------------------------------------- crashes

/// One record from the Windows Application event log about a crash or hang.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashEvent {
    pub provider: String,
    pub event_id: u32,
    pub time: Option<DateTime<Utc>>,
    /// The record's data strings (faulting application, module, exception code...).
    pub data: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EventLogCheck {
    /// The log was read; `events` are the records naming the executable.
    Read { events: Vec<CrashEvent> },
    /// The log could not be read, so absence of events proves nothing.
    Unreadable { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DumpFile {
    pub path: PathBuf,
    pub size_bytes: u64,
    pub modified: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashQuery {
    /// Executable file name, e.g. `game.exe`.
    pub exe_name: String,
    /// Only evidence created at or after this instant counts.
    pub since: DateTime<Utc>,
    /// Directories searched (non-recursively) for `*.dmp` / `*.mdmp` files.
    #[serde(default)]
    pub dump_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashEvidence {
    pub exit: Option<ExitInfo>,
    pub event_log: EventLogCheck,
    pub dump_files: Vec<DumpFile>,
}

impl CrashEvidence {
    /// Any of the three sources shows a crash.
    pub fn crashed(&self) -> bool {
        self.exit.as_ref().is_some_and(ExitInfo::crashed)
            || matches!(&self.event_log, EventLogCheck::Read { events } if !events.is_empty())
            || !self.dump_files.is_empty()
    }
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn attr<'a>(xml: &'a str, element: &str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{element}"))?;
    let tag = &xml[start..start + xml[start..].find('>')?];
    let rest = &tag[tag.find(&format!("{name}="))? + name.len() + 1..];
    let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let rest = &rest[1..];
    Some(&rest[..rest.find(quote)?])
}

fn element_texts(xml: &str, element: &str) -> Vec<String> {
    let (open, close) = (format!("<{element}"), format!("</{element}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        rest = &rest[start + open.len()..];
        // `<Data>` and `<Data Name='x'>` both count; `<Database>` does not.
        if !rest.starts_with(['>', ' ', '/']) {
            continue;
        }
        let Some(tag_end) = rest.find('>') else { break };
        if rest[..tag_end].ends_with('/') {
            rest = &rest[tag_end + 1..];
            continue;
        }
        let body = &rest[tag_end + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push(xml_unescape(&body[..end]));
        rest = &body[end + close.len()..];
    }
    out
}

/// Extract the fields this crate uses from an event rendered as XML.
pub(crate) fn parse_event_xml(xml: &str) -> CrashEvent {
    CrashEvent {
        provider: attr(xml, "Provider", "Name")
            .map(xml_unescape)
            .unwrap_or_default(),
        event_id: element_texts(xml, "EventID")
            .first()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0),
        time: attr(xml, "TimeCreated", "SystemTime")
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc)),
        data: element_texts(xml, "Data")
            .into_iter()
            .filter(|d| !d.trim().is_empty())
            .collect(),
    }
}

fn mentions(event: &CrashEvent, exe_name: &str) -> bool {
    let needle = exe_name.to_lowercase();
    event
        .data
        .iter()
        .any(|d| d.to_lowercase().contains(&needle))
}

/// Crash and hang records for `exe_name` written to the Application event log
/// since `since`. Errors if the log cannot be read.
pub fn crash_events(exe_name: &str, since: DateTime<Utc>) -> Result<Vec<CrashEvent>> {
    if exe_name.trim().is_empty() {
        return Err(WinTestError::Invalid("exe_name must not be empty".into()));
    }
    let xml = sys::read_crash_event_xml(since)?;
    Ok(xml
        .iter()
        .map(|x| parse_event_xml(x))
        .filter(|e| mentions(e, exe_name))
        .collect())
}

fn dump_files(dirs: &[PathBuf], since: DateTime<Utc>) -> Result<Vec<DumpFile>> {
    let mut out = Vec::new();
    for dir in dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            // A dump directory that was never created holds no dumps.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(WinTestError::io(dir.display(), e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| WinTestError::io(dir.display(), e))?;
            let path = entry.path();
            let is_dump = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("dmp") || e.eq_ignore_ascii_case("mdmp"));
            if !is_dump {
                continue;
            }
            let meta = entry
                .metadata()
                .map_err(|e| WinTestError::io(path.display(), e))?;
            let modified = DateTime::<Utc>::from(
                meta.modified()
                    .map_err(|e| WinTestError::io(path.display(), e))?,
            );
            if meta.is_file() && modified >= since {
                out.push(DumpFile {
                    path,
                    size_bytes: meta.len(),
                    modified,
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Gather crash evidence for one run of an application. An unreadable event
/// log is recorded in the result instead of failing the whole check.
pub fn find_crash_evidence(query: &CrashQuery, exit: Option<ExitInfo>) -> Result<CrashEvidence> {
    let event_log = match crash_events(&query.exe_name, query.since) {
        Ok(events) => EventLogCheck::Read { events },
        Err(e @ WinTestError::Invalid(_)) => return Err(e),
        Err(e) => EventLogCheck::Unreadable {
            reason: e.to_string(),
        },
    };
    Ok(CrashEvidence {
        exit,
        event_log,
        dump_files: dump_files(&query.dump_dirs, query.since)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    fn glob_in(dir: &Path, pattern: &str) -> String {
        dir.join(pattern).to_string_lossy().into_owned()
    }

    #[test]
    fn collects_by_glob_and_keeps_the_last_lines() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "app.log", "one\ntwo\nthree\nfour\n");
        write(dir.path(), "notes.txt", "ignored\n");
        let logs = collect(&LogQuery::new([glob_in(dir.path(), "*.log")]).last_lines(2)).unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].lines, ["three", "four"]);
        assert!(logs[0].truncated);
        assert_eq!(logs[0].size_bytes, 19);
        assert!(
            collect(&LogQuery::new([glob_in(dir.path(), "*.nothing")]))
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            collect(&LogQuery::new(["[".to_string()])),
            Err(WinTestError::Invalid(_))
        ));
    }

    #[test]
    fn byte_cap_reads_the_tail_and_drops_the_partial_first_line() {
        let dir = tempfile::tempdir().unwrap();
        let body: String = (0..100).map(|i| format!("line {i:03}\n")).collect();
        write(dir.path(), "big.log", &body);
        let mut q = LogQuery::new([glob_in(dir.path(), "big.log")]);
        q.max_bytes_per_file = 25; // two full lines (9 bytes each) plus a fragment
        let logs = collect(&q).unwrap();
        assert_eq!(logs[0].lines, ["line 098", "line 099"]);
        assert!(logs[0].truncated);
        assert_eq!(logs[0].size_bytes, 900);
    }

    #[test]
    fn since_filters_timestamped_lines_and_keeps_their_continuations() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "t.log",
            "2026-01-01T10:00:00Z INFO old\n  old continuation\n2026-01-01T12:00:00Z ERROR new\n  at frame 1\n[2026-01-01T12:00:01+00:00] INFO newer\n",
        );
        let since = "2026-01-01T11:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let logs = collect(&LogQuery::new([glob_in(dir.path(), "t.log")]).since(since)).unwrap();
        assert_eq!(logs[0].lines.len(), 3);
        assert!(logs[0].lines[0].contains("ERROR new"));
        assert_eq!(logs[0].lines[1], "  at frame 1");
        assert!(logs[0].truncated);
        // A file last modified before `since` is skipped entirely.
        let future = Utc::now() + chrono::Duration::hours(1);
        assert!(
            collect(&LogQuery::new([glob_in(dir.path(), "t.log")]).since(future))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn default_patterns_find_errors_panics_and_exceptions() {
        let log = CollectedLog {
            path: "x.log".into(),
            size_bytes: 0,
            modified: None,
            truncated: false,
            lines: [
                "INFO started",
                "ERROR could not open file",
                "thread 'main' panicked at src/main.rs:3",
                "System.NullReferenceException: Object reference",
                "INFO errors=0 terror mirror",
                "Unhandled exception at 0x00007FF",
            ]
            .map(String::from)
            .to_vec(),
        };
        let scanner = ErrorScanner::new(&ErrorPatterns::default()).unwrap();
        let found = scanner.scan(&[log]);
        assert_eq!(
            found.iter().map(|f| f.line).collect::<Vec<_>>(),
            [2, 3, 4, 6]
        );
        assert!(found[0].pattern.contains("error"));
    }

    #[test]
    fn custom_and_ignore_patterns_are_honoured_and_validated() {
        let set = ErrorPatterns {
            patterns: vec![r"^E/".into(), r"(?i)error".into()],
            ignore: vec!["known flaky".into()],
        };
        let scanner = ErrorScanner::new(&set).unwrap();
        assert_eq!(scanner.check_line("E/ boom"), Some("^E/"));
        assert_eq!(scanner.check_line("Error: known flaky thing"), None);
        assert_eq!(scanner.check_line("all fine"), None);
        let bad = ErrorPatterns {
            patterns: vec!["(".into()],
            ignore: vec![],
        };
        assert!(matches!(
            ErrorScanner::new(&bad),
            Err(WinTestError::Invalid(_))
        ));
    }

    const EVENT_XML: &str = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Application Error'/><EventID Qualifiers='0'>1000</EventID><TimeCreated SystemTime='2026-03-04T05:06:07.1234567Z'/><Channel>Application</Channel></System><EventData><Data>Game.exe</Data><Data>1.0.0.0</Data><Data Name='Module'>ntdll.dll</Data><Data>c0000005</Data><Data/><Data>C:\\Games\\A &amp; B\\Game.exe</Data></EventData></Event>";

    #[test]
    fn parses_rendered_event_xml() {
        let e = parse_event_xml(EVENT_XML);
        assert_eq!(e.provider, "Application Error");
        assert_eq!(e.event_id, 1000);
        assert_eq!(
            e.time.unwrap().to_rfc3339(),
            "2026-03-04T05:06:07.123456700+00:00"
        );
        assert_eq!(
            e.data,
            [
                "Game.exe",
                "1.0.0.0",
                "ntdll.dll",
                "c0000005",
                "C:\\Games\\A & B\\Game.exe"
            ]
        );
        assert!(mentions(&e, "game.EXE"));
        assert!(!mentions(&e, "other.exe"));
    }

    #[test]
    fn crash_evidence_combines_exit_code_events_and_dumps() {
        let dir = tempfile::tempdir().unwrap();
        let since = Utc::now() - chrono::Duration::minutes(1);
        let clean = CrashEvidence {
            exit: Some(ExitInfo::classify(0, false)),
            event_log: EventLogCheck::Read { events: vec![] },
            dump_files: dump_files(
                &[dir.path().to_path_buf(), dir.path().join("missing")],
                since,
            )
            .unwrap(),
        };
        assert!(!clean.crashed());
        assert!(
            CrashEvidence {
                exit: Some(ExitInfo::classify(3, false)),
                ..clean.clone()
            }
            .crashed()
        );
        assert!(
            !CrashEvidence {
                exit: Some(ExitInfo::classify(3, true)),
                ..clean.clone()
            }
            .crashed()
        );
        // An unreadable log is not evidence of a crash - nor of its absence.
        let unreadable = CrashEvidence {
            event_log: EventLogCheck::Unreadable {
                reason: "denied".into(),
            },
            ..clean.clone()
        };
        assert!(!unreadable.crashed());

        write(dir.path(), "app.exe.1234.dmp", "MDMP");
        write(dir.path(), "readme.txt", "no");
        let dumps = dump_files(&[dir.path().to_path_buf()], since).unwrap();
        assert_eq!(dumps.len(), 1);
        assert_eq!(dumps[0].size_bytes, 4);
        assert!(
            CrashEvidence {
                dump_files: dumps,
                ..clean
            }
            .crashed()
        );
        // Dumps older than the run are someone else's crash.
        assert!(
            dump_files(
                &[dir.path().to_path_buf()],
                Utc::now() + chrono::Duration::hours(1)
            )
            .unwrap()
            .is_empty()
        );
    }
}
