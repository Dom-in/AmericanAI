//! A launched application must not see the app's own secrets (N16).
#![cfg(all(windows, not(aai_wintest_stub)))]

use aai_wintest::{LaunchSpec, LaunchedProcess};
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn launched_program_does_not_inherit_secret_variables() {
    // SAFETY: this test binary has only this one test, so no other thread
    // reads or writes the environment while it runs.
    unsafe {
        std::env::set_var("AAI_WINTEST_FAKE_API_KEY", "sk-should-not-leak");
        std::env::set_var("AAI_WINTEST_HARMLESS", "also-not-passed");
    }
    let root = std::env::var("SystemRoot").expect("SystemRoot is set on Windows");
    let cmd = PathBuf::from(root).join("System32").join("cmd.exe");
    let mut spec = LaunchSpec::new(cmd)
        .args(["/d", "/c", "set"])
        .capture_output(true);
    spec.env
        .insert("AAI_WINTEST_EXPLICIT".into(), "given".into());

    let process = LaunchedProcess::launch(&spec).expect("launch cmd.exe");
    let exit = process
        .wait_exit(Duration::from_secs(30))
        .expect("wait for cmd.exe");
    assert!(exit.is_some(), "cmd.exe did not exit");
    // The reader threads may still be draining the pipe right after exit.
    let mut out = process.stdout();
    for _ in 0..50 {
        if out.contains("AAI_WINTEST_EXPLICIT") {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        out = process.stdout();
    }

    assert!(out.contains("AAI_WINTEST_EXPLICIT=given"), "output: {out}");
    assert!(!out.contains("sk-should-not-leak"), "secret leaked: {out}");
    assert!(!out.contains("AAI_WINTEST_HARMLESS"), "output: {out}");
    assert!(out.to_lowercase().contains("systemroot="), "output: {out}");
}
