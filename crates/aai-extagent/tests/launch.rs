//! The launcher: timeout, cancellation of the whole tree, output cap,
//! stdin delivery, and the usage-limit watcher.

mod support;

use aai_extagent::*;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::FAKE;

fn plan(args: &[&str], cwd: &Path, timeout: Duration) -> LaunchPlan {
    LaunchPlan {
        program: FAKE.into(),
        args: args.iter().map(OsString::from).collect(),
        cwd: cwd.to_path_buf(),
        env: ["PATH", "SYSTEMROOT", "TEMP"]
            .iter()
            .filter_map(|n| std::env::var_os(n).map(|v| ((*n).into(), v)))
            .collect(),
        stdin: StdinSource::Null,
        timeout,
        max_stdout_bytes: 1024 * 1024,
        max_stderr_bytes: 64 * 1024,
    }
}

#[tokio::test]
async fn timeout_kills_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let out = launch(
        &plan(&["sleep"], dir.path(), Duration::from_millis(700)),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(out.exit, ExitKind::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(30));
}

fn size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

#[tokio::test]
async fn cancellation_kills_grandchildren() {
    let dir = tempfile::tempdir().unwrap();
    let beat = dir.path().join("beat.txt");
    let cancel = CancellationToken::new();
    let p = plan(
        &["spawn-child", beat.to_str().unwrap()],
        dir.path(),
        Duration::from_secs(60),
    );
    let c2 = cancel.clone();
    let task = tokio::spawn(async move { launch(&p, &c2).await });
    // Wait until the grandchild is beating.
    let deadline = Instant::now() + Duration::from_secs(20);
    while size(&beat) < 3 {
        assert!(Instant::now() < deadline, "grandchild never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    cancel.cancel();
    let result = task.await.unwrap();
    assert!(
        matches!(result, Err(ExtAgentError::Cancelled)),
        "{result:?}"
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    let a = size(&beat);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(a, size(&beat), "the grandchild survived cancellation");
}

#[tokio::test]
async fn oversized_output_is_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plan(&["big", "4000000"], dir.path(), Duration::from_secs(60));
    p.max_stdout_bytes = 64 * 1024;
    let out = launch(&p, &CancellationToken::new()).await.unwrap();
    assert!(out.success());
    assert!(out.stdout_truncated);
    assert!(out.stdout.len() < 70 * 1024, "{}", out.stdout.len());
    assert!(out.stdout.contains("bytes of output omitted"));
}

#[tokio::test]
async fn prompt_can_arrive_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("p.md");
    std::fs::write(&file, "do the thing").unwrap();
    let mut p = plan(&["stdin"], dir.path(), Duration::from_secs(30));
    p.stdin = StdinSource::File(file);
    let out = launch(&p, &CancellationToken::new()).await.unwrap();
    assert!(
        out.stdout.contains("stdin was: do the thing"),
        "{}",
        out.stdout
    );
}

#[tokio::test]
async fn usage_limit_stops_the_run_instead_of_retrying() {
    let dir = tempfile::tempdir().unwrap();
    let p = plan(&["limit"], dir.path(), Duration::from_secs(60));
    let watch: LineWatch = Arc::new(|line: &str| {
        aai_extagent::parse::limit_in_line(OutputFormat::ClaudeStreamJson, line)
            .map(|n| n.describe("Claude"))
    });
    let started = Instant::now();
    let out = launch_watched(&p, &CancellationToken::new(), Some(watch))
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(30));
    match out.exit {
        ExitKind::Stopped { reason } => {
            assert!(
                reason.contains("limit reached until 2026-12-18T15:00:00Z"),
                "{reason}"
            );
        }
        other => panic!("expected a stop, got {other:?}"),
    }
}
