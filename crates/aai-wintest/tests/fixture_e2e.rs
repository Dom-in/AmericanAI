//! End-to-end tests against the real fixture application
//! (`aai-wintest-fixture`, built from this crate).
//!
//! Desktop-safety rules these tests follow:
//! * they launch only the fixture, always inside a kill-on-close Job Object;
//! * they act only on the fixture's own window, through UI Automation
//!   patterns or messages posted to that window - never global input;
//! * the fixture window is shown without activation, has no taskbar button,
//!   and every test asserts it did not become the foreground window;
//! * they run one at a time, so at most one small window is visible.
#![cfg(all(windows, not(aai_wintest_stub)))]

use aai_storage::Db;
use aai_wintest::capture::{self, Image};
use aai_wintest::evidence::{EvidenceKind, RunStatus, StepOutcome, TestKind};
use aai_wintest::input::{self, MouseButton};
use aai_wintest::logs::{self, ErrorPatterns, ErrorScanner, LogQuery};
use aai_wintest::monitor::{ResourceSampler, sample_once};
use aai_wintest::process::{ExitKind, HARNESS_KILL_EXIT_CODE, process_is_running};
use aai_wintest::runner::execute;
use aai_wintest::uia::{self, ActionVia, SnapshotLimits, ToggleState, UiPattern};
use aai_wintest::window::{self, WindowQuery};
use aai_wintest::{
    BugSeverity, BugStatus, CancelFlag, EvidenceStore, LaunchSpec, LaunchedProcess, Rect,
    RunContext, RunFilter, ScenarioRunner, Selector, StepAction, TestRun, TestScenario, TestStep,
    WinTestError, WindowHandle,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One fixture window on screen at a time.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const TITLE: &str = "AAI WinTest Fixture (automated test)";

fn fixture_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_aai-wintest-fixture"))
}

fn fixture(log: &Path, extra: &[&str]) -> LaunchSpec {
    LaunchSpec::new(fixture_exe())
        .args([
            "--no-taskbar",
            "--max-lifetime-secs",
            "60",
            "--title",
            TITLE,
            "--log",
        ])
        .args([log.to_string_lossy().into_owned()])
        .args(extra.iter().copied())
        .start_in_background(true)
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).unwrap()
}

/// Poll a condition for up to ten seconds (generous: the machine may be busy).
fn eventually<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = probe() {
            return v;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn label_text(window: WindowHandle) -> String {
    uia::read_text(window, &sel("#104")).unwrap()
}

fn assert_gone(pid: u32) {
    eventually(&format!("process {pid} to be gone"), || {
        (!process_is_running(pid).unwrap()).then_some(())
    });
}

fn assert_not_foreground(window: WindowHandle) {
    let info = window::info(window).unwrap();
    assert!(
        !info.foreground,
        "the fixture window took the foreground; tests must not steal focus"
    );
}

fn step(name: &str, action: StepAction) -> TestStep {
    TestStep::new(name, action)
}

fn png_dimensions(path: &Path) -> (u32, u32) {
    let image = Image::from_png(&std::fs::read(path).unwrap()).unwrap();
    (image.width(), image.height())
}

// --------------------------------------------------------------- direct API

#[test]
fn drives_the_fixture_through_ui_automation_end_to_end() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("fixture.log");

    let app = LaunchedProcess::launch(&fixture(&log, &[]).capture_output(true)).unwrap();
    let pid = app.pid();
    let main = app.wait_for_main_window(Duration::from_secs(10)).unwrap();
    assert_eq!(main.pid, pid);
    assert_eq!(main.title, TITLE);
    assert_eq!(main.class_name, "AaiWintestFixture");
    assert!(main.visible && !main.minimized && !main.owned);
    assert!(
        main.bounds.width() >= 300 && main.bounds.height() >= 150,
        "{:?}",
        main.bounds
    );
    assert!(main.client_bounds.width() > 0 && main.client_bounds.width() <= main.bounds.width());
    assert!(main.dpi >= 96);
    let w = main.handle;

    // Window queries find it by pid, title and class.
    let by_title =
        window::find(&WindowQuery::for_pid(pid).title_contains("wintest fixture")).unwrap();
    assert_eq!(
        by_title.iter().map(|i| i.handle).collect::<Vec<_>>(),
        vec![w]
    );
    let by_class = window::wait_for(
        &WindowQuery::default().class_name("AaiWintestFixture"),
        Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(by_class.handle, w);
    assert!(
        window::list_top_level()
            .unwrap()
            .iter()
            .any(|i| i.handle == w)
    );

    // The accessibility tree is real and serialisable.
    let snapshot = uia::snapshot(w, &SnapshotLimits::default()).unwrap();
    let outline = snapshot.to_outline();
    println!("{outline}");
    assert_eq!(snapshot.root.element.control_type, "Window");
    assert!(!snapshot.truncated);
    for expected in [
        "Edit",
        "Button \"Copy\" #102",
        "CheckBox \"Uppercase\" #103",
        "#104",
    ] {
        assert!(
            outline.contains(expected),
            "outline lacks {expected}:\n{outline}"
        );
    }
    assert!(
        serde_json::to_string(&snapshot)
            .unwrap()
            .contains("\"automation_id\":\"102\"")
    );
    let shallow = uia::snapshot(
        w,
        &SnapshotLimits {
            max_depth: 0,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        shallow.truncated && shallow.root.children.is_empty() && shallow.root.children_truncated
    );
    let capped = uia::snapshot(
        w,
        &SnapshotLimits {
            max_nodes: 2,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(capped.truncated);
    assert_eq!(capped.node_count, 2);

    // Find elements by automation id, type and name.
    let edit = uia::find_first(w, &sel("#101")).unwrap();
    assert_eq!(edit.control_type, "Edit");
    assert!(edit.enabled && edit.supports(UiPattern::Value));
    assert!(edit.native_window.is_some());
    assert!(!edit.bounds.is_empty());
    let button = uia::find_first(w, &sel("Button[name=\"Copy\"]")).unwrap();
    assert_eq!(button.automation_id, "102");
    assert!(button.supports(UiPattern::Invoke));
    assert!(uia::exists(w, &Selector::name("Uppercase")).unwrap());
    assert!(!uia::exists(w, &sel("#999")).unwrap());
    assert!(matches!(
        uia::find_first(w, &sel("#999")),
        Err(WinTestError::NotFound(_))
    ));
    assert_eq!(label_text(w), "(nothing copied yet)");

    // Value pattern -> Invoke pattern -> the label shows the text.
    // (Classic Win32 controls are driven by their own message so that the
    // window stays in the background; the element is still found through UIA.)
    assert_eq!(edit.framework, "Win32");
    assert_eq!(
        (edit.class_name.as_str(), button.class_name.as_str()),
        ("Edit", "Button")
    );
    assert_eq!(
        uia::set_value(w, &sel("#101"), "hello fixture")
            .unwrap()
            .via,
        ActionVia::WindowMessage
    );
    assert_eq!(
        uia::find_first(w, &sel("#101")).unwrap().value.as_deref(),
        Some("hello fixture")
    );
    assert_not_foreground(w);
    assert_eq!(
        uia::invoke(w, &sel("Button[name=Copy]")).unwrap().via,
        ActionVia::WindowMessage
    );
    eventually("the label to show the copied text", || {
        (label_text(w) == "hello fixture").then_some(())
    });

    // Toggle pattern changes real behaviour: the copy is now upper-cased.
    let checkbox = sel("CheckBox");
    assert_eq!(
        uia::find_first(w, &checkbox).unwrap().toggle_state,
        Some(ToggleState::Off)
    );
    assert_eq!(
        uia::set_checked(w, &checkbox, true).unwrap().map(|a| a.via),
        Some(ActionVia::WindowMessage)
    );
    eventually("the checkbox to be checked", || {
        (uia::find_first(w, &checkbox).unwrap().toggle_state == Some(ToggleState::On)).then_some(())
    });
    assert!(
        uia::set_checked(w, &checkbox, true).unwrap().is_none(),
        "already checked: no second toggle"
    );
    assert_not_foreground(w);
    assert_eq!(
        uia::find_first(w, &checkbox).unwrap().toggle_state,
        Some(ToggleState::On)
    );
    uia::invoke(w, &sel("#102")).unwrap();
    eventually("the label to show upper-case text", || {
        (label_text(w) == "HELLO FIXTURE").then_some(())
    });

    // A pattern the element does not have is a typed error.
    assert!(matches!(
        uia::invoke(w, &sel("#104")),
        Err(WinTestError::PatternUnsupported {
            pattern: "invoke",
            ..
        })
    ));
    assert!(matches!(
        uia::expand(w, &sel("#102")),
        Err(WinTestError::PatternUnsupported { .. })
    ));

    // Screenshot of the (non-foreground) window.
    let shot = capture::capture_window(w).unwrap();
    let bounds = window::info(w).unwrap().bounds;
    assert_eq!(
        (shot.width() as i32, shot.height() as i32),
        (bounds.width(), bounds.height())
    );
    assert!(
        shot.distinct_colors(16) >= 3,
        "a real window is not a single flat colour"
    );
    let png = shot.to_png().unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 500);
    let saved = shot
        .save_png(&dir.path().join("evidence").join("window.png"))
        .unwrap();
    assert_eq!(png_dimensions(&saved.path), (shot.width(), shot.height()));
    let region = capture::capture_window_region(w, Rect::new(0, 0, 40, 30)).unwrap();
    assert_eq!((region.width(), region.height()), (40, 30));
    // Capturing twice with no change in between gives (nearly) the same picture.
    let again = capture::capture_window(w).unwrap();
    let same = capture::diff(&shot, &again, 8);
    assert!(same.percent_different < 1.0, "{same:?}");
    // After a visible change the diff reports where.
    uia::set_value(
        w,
        &sel("#101"),
        "something much longer than before, to repaint",
    )
    .unwrap();
    let changed = eventually("the window to repaint", || {
        let (report, picture) = capture::diff_image(&shot, &capture::capture_window(w).unwrap(), 8);
        (report.different_pixels > 0).then_some((report, picture))
    });
    let area = changed.0.changed_area.unwrap();
    assert!(area.width() > 0 && area.width() <= bounds.width());
    assert!(changed.1.to_png().unwrap().len() > 100);

    // The application's own log and stdout.
    let collected = logs::collect(&LogQuery::new([log.to_string_lossy().into_owned()])).unwrap();
    let text = collected[0].text();
    assert!(text.contains("INFO fixture started"), "{text}");
    assert!(
        text.contains("INFO copied: hello fixture") && text.contains("INFO copied: HELLO FIXTURE"),
        "{text}"
    );
    assert!(
        ErrorScanner::new(&ErrorPatterns::default())
            .unwrap()
            .scan(&collected)
            .is_empty()
    );
    eventually("stdout to be captured", || {
        app.stdout()
            .contains(&format!("fixture ready pid={pid}"))
            .then_some(())
    });
    eventually("stderr to be captured", || {
        app.stderr()
            .contains("diagnostics go to stderr")
            .then_some(())
    });

    assert_not_foreground(w);
    assert!(app.is_running().unwrap());
    assert!(app.child_pids().unwrap().is_empty());

    // Graceful close: WM_CLOSE, clean exit, not a crash.
    let exit = app.close_gracefully(Duration::from_secs(5)).unwrap();
    assert_eq!(exit.code, 0);
    assert_eq!(exit.kind, ExitKind::Clean);
    assert!(exit.terminated_by_harness && !exit.crashed());
    assert!(matches!(window::info(w), Err(WinTestError::NotFound(_))));
    assert!(matches!(
        uia::snapshot(w, &SnapshotLimits::default()),
        Err(WinTestError::NotFound(_))
    ));
    let closing =
        logs::collect(&LogQuery::new([log.to_string_lossy().into_owned()]).last_lines(2)).unwrap();
    assert!(
        closing[0].text().contains("close requested")
            && closing[0].text().contains("fixture exiting")
    );
    assert_gone(pid);
}

#[test]
fn posted_window_messages_drive_controls_without_real_input() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let app = LaunchedProcess::launch(&fixture(&dir.path().join("f.log"), &[])).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;

    let edit = uia::find_first(w, &sel("#101")).unwrap();
    input::post_text(edit.native_window.unwrap(), "typed by message").unwrap();
    eventually("the posted characters to arrive", || {
        (uia::find_first(w, &sel("#101")).unwrap().value.as_deref() == Some("typed by message"))
            .then_some(())
    });
    // A posted key press reaches the control too: Backspace removes the last character.
    input::post_key(edit.native_window.unwrap(), input::vk::BACKSPACE).unwrap();
    eventually("the posted Backspace to take effect", || {
        (uia::find_first(w, &sel("#101")).unwrap().value.as_deref() == Some("typed by messag"))
            .then_some(())
    });

    uia::invoke(w, &sel("#102")).unwrap();
    eventually("the typed text to be copied", || {
        (label_text(w) == "typed by messag").then_some(())
    });

    assert_not_foreground(w);
    // Stale handles are an error, not a silent no-op.
    let exit = app.kill().unwrap();
    assert_eq!(exit.code, HARNESS_KILL_EXIT_CODE);
    assert!(exit.terminated_by_harness && !exit.crashed());
    eventually("the window to be destroyed", || {
        window::info(w).is_err().then_some(())
    });
    assert!(input::post_text(edit.native_window.unwrap(), "x").is_err());
    assert_gone(app.pid());
}

#[test]
fn the_crash_flag_is_detected_as_a_crash() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("crash.log");
    let started = chrono::Utc::now();
    let app = LaunchedProcess::launch(&fixture(&log, &["--crash-on-click"])).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;
    uia::set_value(w, &sel("#101"), "boom").unwrap();
    // The application dies while handling the click, so the call itself may
    // report an error; either way the process must end with code 3.
    let _may_fail_mid_call = uia::invoke(w, &sel("#102"));
    let exit = app
        .wait_exit(Duration::from_secs(10))
        .unwrap()
        .expect("the fixture should have exited");
    assert_eq!(exit.code, 3);
    assert_eq!(exit.kind, ExitKind::NonZero);
    assert!(!exit.terminated_by_harness);
    assert!(exit.crashed());
    assert!(!app.is_running().unwrap());
    // Waiting for a window of a dead process fails fast with the exit code.
    assert!(matches!(
        app.wait_for_main_window(Duration::from_secs(5)),
        Err(WinTestError::ProcessExited { code: 3 })
    ));

    // The log shows the fatal line, and the crash evidence combines sources.
    let collected =
        logs::collect(&LogQuery::new([log.to_string_lossy().into_owned()]).since(started)).unwrap();
    let findings = ErrorScanner::new(&ErrorPatterns::default())
        .unwrap()
        .scan(&collected);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(findings[0].text.contains("FATAL crash requested"));
    let evidence = logs::find_crash_evidence(
        &logs::CrashQuery {
            exe_name: "aai-wintest-fixture.exe".into(),
            since: started,
            dump_dirs: vec![dir.path().to_path_buf()],
        },
        Some(exit),
    )
    .unwrap();
    assert!(evidence.crashed());
    assert!(evidence.dump_files.is_empty());
    assert_gone(app.pid());
}

#[test]
fn the_application_event_log_can_be_queried_for_crash_records() {
    // Read-only query; an executable that never existed has no records.
    let since = chrono::Utc::now() - chrono::Duration::hours(24);
    match logs::crash_events("aai-wintest-no-such-application-7f3a.exe", since) {
        Ok(events) => assert!(events.is_empty(), "{events:?}"),
        Err(e) => panic!("the Application event log should be readable by a normal user: {e}"),
    }
    assert!(matches!(
        logs::crash_events(" ", since),
        Err(WinTestError::Invalid(_))
    ));
}

#[test]
fn a_panicking_test_leaks_no_process_and_children_die_with_the_job() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let spec = fixture(&dir.path().join("p.log"), &["--spawn-child"]);
    let (report, pids) = std::sync::mpsc::channel::<(u32, Vec<u32>)>();

    let doomed = std::thread::spawn(move || {
        let app = LaunchedProcess::launch(&spec).unwrap();
        app.wait_for_main_window(Duration::from_secs(10)).unwrap();
        let children = eventually("the child process to appear in the job", || {
            let c = app.child_pids().unwrap();
            (!c.is_empty()).then_some(c)
        });
        report.send((app.pid(), children)).unwrap();
        panic!("simulated test failure while the application is running");
    });
    assert!(doomed.join().is_err(), "the thread was meant to panic");

    let (root, children) = pids.recv().unwrap();
    assert_eq!(children.len(), 1);
    assert_ne!(children[0], root);
    assert_gone(root);
    assert_gone(children[0]);
}

#[test]
fn resource_counters_are_read_from_the_real_process() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let mut spec = fixture(&dir.path().join("m.log"), &[]);
    // Limits are applied to the job; generous enough not to interfere.
    spec.limits.memory_bytes = Some(512 * 1024 * 1024);
    spec.limits.cpu_percent = Some(50);
    let app = LaunchedProcess::launch(&spec).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;

    let once = sample_once(app.pid()).unwrap();
    assert!(
        once.working_set_bytes > 500_000 && once.private_bytes > 100_000,
        "{once:?}"
    );
    assert!(
        once.thread_count >= 1 && once.handle_count >= 10,
        "{once:?}"
    );
    assert_eq!(
        once.cpu_percent, None,
        "one reading cannot give a CPU percentage"
    );

    let sampler = ResourceSampler::start(app.pid(), Duration::from_millis(50)).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    let series = sampler.stop().unwrap();
    assert_eq!(series.ended_early, None);
    assert!(series.samples.len() >= 2, "{series:#?}");
    assert_eq!(series.summary.sample_count, series.samples.len());
    // Stopping does not wait out a long interval.
    let slow = ResourceSampler::start(app.pid(), Duration::from_secs(30)).unwrap();
    let stopping = Instant::now();
    assert!(slow.stop().unwrap().samples.len() <= 2);
    assert!(
        stopping.elapsed() < Duration::from_secs(5),
        "stop must not wait out the interval"
    );
    let cpu = series.summary.cpu_percent.unwrap();
    assert!(
        (0.0..=100.0).contains(&cpu.min) && cpu.min <= cpu.avg && cpu.avg <= cpu.max,
        "{cpu:?}"
    );
    assert!(
        cpu.avg < 50.0,
        "an idle window should not be burning CPU: {cpu:?}"
    );
    let ws = series.summary.working_set_bytes.unwrap();
    assert!(ws.min > 500_000.0 && ws.max >= ws.min);

    // Sampling a process that goes away ends the series and says why.
    let sampler = ResourceSampler::start(app.pid(), Duration::from_millis(20)).unwrap();
    assert_not_foreground(w);
    app.kill().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let ended = sampler.stop().unwrap();
    assert!(
        ended
            .ended_early
            .as_deref()
            .is_some_and(|why| why.contains("exited")),
        "{ended:?}"
    );
    assert!(matches!(
        sample_once(app.pid()),
        Err(WinTestError::ProcessExited { .. })
    ));
    assert_gone(app.pid());
}

#[test]
fn launch_failures_and_bad_windows_are_reported_as_errors() {
    let missing = LaunchSpec::new("C:/definitely/not/here/aai-missing.exe");
    assert!(matches!(
        LaunchedProcess::launch(&missing),
        Err(WinTestError::Io(_))
    ));
    let bogus = WindowHandle(0x7FFF_FFF0);
    assert!(matches!(
        window::info(bogus),
        Err(WinTestError::NotFound(_))
    ));
    assert!(matches!(
        uia::find_all(bogus, &sel("Button")),
        Err(WinTestError::NotFound(_))
    ));
    assert!(matches!(
        capture::capture_window(bogus),
        Err(WinTestError::NotFound(_))
    ));
    assert!(!process_is_running(0x7FFF_FFF0).unwrap());
    assert!(process_is_running(std::process::id()).unwrap());
    assert!(matches!(
        window::wait_for(
            &WindowQuery::default().class_name("AaiNoSuchWindowClass"),
            Duration::from_millis(150)
        ),
        Err(WinTestError::Timeout { .. })
    ));
}

#[test]
fn a_screen_region_can_be_captured() {
    // Reads an 8x8 patch of the screen into memory; nothing is saved.
    let patch = capture::capture_screen_region(Rect::new(0, 0, 8, 8)).unwrap();
    assert_eq!((patch.width(), patch.height()), (8, 8));
    assert!(
        patch
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[3] == 255)
    );
    assert!(capture::capture_screen_region(Rect::new(5, 5, 5, 9)).is_err());
}

// ---------------------------------------------------------- scenario runner

async fn runner(evidence: &Path) -> ScenarioRunner {
    let db = Db::open_in_memory().await.unwrap();
    ScenarioRunner::new(EvidenceStore::new(&db), evidence)
}

/// The scenario an agent would author, as JSON.
fn copy_scenario_json(log: &Path, expected_label: &str, extra_args: &[&str]) -> String {
    let mut args = vec![
        "--no-taskbar",
        "--max-lifetime-secs",
        "60",
        "--title",
        TITLE,
        "--log",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    args.push(log.to_string_lossy().into_owned());
    args.extend(extra_args.iter().map(|s| s.to_string()));
    serde_json::json!({
        "name": "Copy button copies the input to the label",
        "description": "Types into the edit box, presses Copy and checks the label.",
        "application": { "program": fixture_exe(), "args": args, "capture_output": true, "start_in_background": true },
        "preconditions": ["The fixture is built"],
        "log_globs": [log.to_string_lossy()],
        "default_step_timeout_ms": 8000,
        "overall_timeout_ms": 30000,
        "steps": [
            { "name": "start the app", "action": "launch" },
            { "name": "main window appears", "action": "wait_for_window", "title_contains": "WinTest Fixture" },
            { "name": "copy button is there", "action": "find_element", "selector": "Button[name=Copy]" },
            { "name": "copy button is enabled", "action": "assert_enabled", "selector": "#102", "enabled": true },
            { "name": "type the text", "action": "set_value", "selector": "#101", "value": "scenario text" },
            { "name": "press copy", "action": "invoke", "selector": "Button[name=Copy]" },
            { "name": "label shows the text", "action": "assert_text_equals", "selector": "#104", "text": expected_label,
              "expected": "the label repeats exactly what was typed", "timeout_ms": 1500 },
            { "name": "label mentions scenario", "action": "assert_text_contains", "selector": "#104", "text": "scenario" },
            { "name": "picture of the result", "action": "screenshot", "label": "after copy" },
            { "name": "measure while idle", "action": "measure", "duration_ms": 300, "interval_ms": 50 },
            { "name": "read the log", "action": "collect_logs", "globs": [], "last_lines": 50 },
            { "name": "no errors logged", "action": "assert_no_errors_in_logs", "globs": [] },
            { "name": "close the app", "action": "close", "grace_ms": 3000 }
        ]
    })
    .to_string()
}

fn outcomes(run: &TestRun) -> Vec<StepOutcome> {
    run.steps.iter().map(|s| s.outcome).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runner_executes_a_json_scenario_and_records_real_evidence() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("app.log");
    let scenario =
        TestScenario::from_json(&copy_scenario_json(&log, "scenario text", &[])).unwrap();
    let runner = runner(&dir.path().join("evidence")).await;
    let context = RunContext {
        task_id: Some(aai_core::id::TaskId::new()),
        tester: Some(aai_core::id::EmployeeId::new()),
        project_id: None,
        app_version: Some("0.1.0-test".into()),
    };

    let (run, bug) = runner
        .run_and_report(&scenario, context.clone())
        .await
        .unwrap();
    assert_eq!(
        run.status,
        RunStatus::Passed,
        "{}\n{:#?}",
        run.summary,
        run.steps
    );
    assert!(bug.is_none());
    assert_eq!(run.kind(), TestKind::RealExecution);
    assert!(run.is_real_execution());
    assert!(outcomes(&run).iter().all(|o| *o == StepOutcome::Passed));
    assert_eq!(run.steps.len(), 13);
    assert_eq!(run.task_id, context.task_id);
    assert_eq!(run.tester, context.tester);
    assert_eq!(run.scenario_id, Some(scenario.id));
    assert!(run.finished_at > run.started_at);
    assert!(
        run.summary.starts_with("All 13 steps passed."),
        "{}",
        run.summary
    );

    // Environment: real OS version, hashed machine name, supplied app version.
    assert!(
        run.environment.os_version.starts_with("Windows 1"),
        "{}",
        run.environment.os_version
    );
    assert_eq!(run.environment.machine_id_hash.len(), 16);
    assert!(run.environment.display_width.unwrap() >= 640);
    assert_eq!(run.environment.app_version.as_deref(), Some("0.1.0-test"));

    // Expected vs actual per step.
    assert_eq!(
        run.steps[6].expected,
        "the label repeats exactly what was typed"
    );
    assert_eq!(run.steps[6].actual, "\"scenario text\"");
    assert!(
        run.steps[12].actual.contains("closed with exit code 0x0"),
        "{}",
        run.steps[12].actual
    );

    // Screenshot evidence: a real PNG with the window's dimensions, hash intact.
    let shot = run
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Screenshot)
        .unwrap();
    assert_eq!(run.steps[8].evidence, vec![shot.id]);
    assert_eq!(shot.step_index, Some(8));
    let (width, height) = png_dimensions(&shot.path);
    assert!(width >= 300 && height >= 150, "{width}x{height}");
    assert!(
        run.steps[8]
            .actual
            .contains(&format!("{width}x{height} PNG")),
        "{}",
        run.steps[8].actual
    );
    assert!(shot.size_bytes > 500 && shot.verify().unwrap());
    assert!(
        shot.path
            .starts_with(dir.path().join("evidence").join(run.id.to_string()))
    );

    // Logs: collected by the step and again at the end; stdout captured.
    let step_log = run.evidence_by_id(run.steps[10].evidence[0]).unwrap();
    assert_eq!(step_log.kind, EvidenceKind::Log);
    assert!(
        std::fs::read_to_string(&step_log.path)
            .unwrap()
            .contains("INFO copied: scenario text")
    );
    let final_log = run
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Log && e.step_index.is_none())
        .unwrap();
    assert!(
        std::fs::read_to_string(&final_log.path)
            .unwrap()
            .contains("fixture exiting")
    );
    let stdout = run
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Output && e.label == "stdout")
        .unwrap();
    assert!(
        std::fs::read_to_string(&stdout.path)
            .unwrap()
            .contains("fixture ready")
    );
    for e in &run.evidence {
        assert!(e.verify().unwrap(), "{e:?}");
    }

    // Measurements: real numbers for resources, an explicit "not measured" for FPS.
    let measured = |name: &str| run.measurements.iter().find(|m| m.name == name).unwrap();
    assert!(measured("working_set_max").value.unwrap() > 500_000.0);
    assert!((0.0..=100.0).contains(&measured("cpu_percent_avg").value.unwrap()));
    assert!(measured("thread_count_max").value.unwrap() >= 1.0);
    let fps = measured("fps_average");
    assert_eq!(
        fps.value, None,
        "nothing measures frames here, so no number may be reported"
    );
    assert!(
        fps.detail
            .as_deref()
            .unwrap()
            .contains("no frame-time source")
    );
    assert!(
        run.steps[9].actual.contains("frame rate not measured"),
        "{}",
        run.steps[9].actual
    );

    // The process is gone and its exit was the harness's close request.
    let exit = run.exit.clone().unwrap();
    assert_eq!(exit.code, 0);
    assert!(!exit.crashed());

    // Persisted exactly as returned, and findable by task.
    let stored = runner.store().get_run(run.id).await.unwrap().unwrap();
    assert_eq!(stored.kind(), TestKind::RealExecution);
    assert_eq!(stored.steps, run.steps);
    assert_eq!(stored.evidence.len(), run.evidence.len());
    assert_eq!(stored.measurements.len(), run.measurements.len());
    let for_task = runner
        .store()
        .list_runs(&RunFilter {
            task_id: context.task_id,
            kind: Some(TestKind::RealExecution),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(for_task.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_scenario_files_a_bug_with_a_screenshot_and_a_retest_verifies_it() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("app.log");
    let runner = runner(&dir.path().join("evidence")).await;

    // The scenario expects a label the application does not produce.
    let wrong =
        TestScenario::from_json(&copy_scenario_json(&log, "something else entirely", &[])).unwrap();
    let (run, bug) = runner
        .run_and_report(&wrong, RunContext::default())
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Failed, "{}", run.summary);
    assert_eq!(run.kind(), TestKind::RealExecution);
    let failed = run.first_failure().unwrap();
    assert_eq!(failed.index, 6);
    assert_eq!(failed.outcome, StepOutcome::Failed);
    assert_eq!(failed.actual, "\"scenario text\"");
    assert!(
        failed
            .error
            .as_deref()
            .unwrap()
            .contains("something else entirely")
    );
    assert!(
        failed.duration_ms >= 1400,
        "the assertion keeps polling until its timeout: {} ms",
        failed.duration_ms
    );
    assert!(
        outcomes(&run)[..6]
            .iter()
            .all(|o| *o == StepOutcome::Passed)
    );
    assert!(
        outcomes(&run)[7..]
            .iter()
            .all(|o| *o == StepOutcome::Skipped)
    );
    // The application was still torn down and its logs collected.
    let exit = run.exit.clone().unwrap();
    assert!(exit.terminated_by_harness && !exit.crashed());
    assert!(
        run.evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::Log && e.step_index.is_none())
    );

    // Automatic failure screenshot, attached to the failing step.
    assert_eq!(failed.evidence.len(), 1);
    let shot = run.evidence_by_id(failed.evidence[0]).unwrap();
    assert_eq!(shot.kind, EvidenceKind::Screenshot);
    let (width, height) = png_dimensions(&shot.path);
    assert!(width >= 300 && height >= 150);

    // The bug report is built from what was executed.
    let bug = bug.expect("a failed run files a bug");
    assert_eq!(bug.run_id, run.id);
    assert_eq!(bug.found_by, TestKind::RealExecution);
    assert_eq!(bug.severity, BugSeverity::Medium);
    assert_eq!(bug.status, BugStatus::Open);
    assert_eq!(
        bug.steps_to_reproduce.len(),
        7,
        "{:#?}",
        bug.steps_to_reproduce
    );
    assert!(bug.steps_to_reproduce[4].contains("Enter \"scenario text\" into element #101"));
    assert_eq!(bug.expected, "the label repeats exactly what was typed");
    assert!(bug.actual.contains("scenario text"));
    assert_eq!(
        bug.evidence[0], shot.id,
        "the failure screenshot leads the evidence"
    );
    assert_eq!(
        runner.store().get_bug(bug.id).await.unwrap().unwrap().title,
        bug.title
    );

    // Re-test with the corrected expectation: a real passing run verifies the bug.
    let fixed = TestScenario::from_json(&copy_scenario_json(&log, "scenario text", &[])).unwrap();
    let (retest, bug_after) = runner
        .retest(bug.id, &fixed, RunContext::default())
        .await
        .unwrap();
    assert_eq!(retest.status, RunStatus::Passed, "{}", retest.summary);
    assert_eq!(bug_after.status, BugStatus::Verified);
    let history = runner.store().retests(bug.id).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].run_id, retest.id);
    // ...and re-testing with the still-wrong scenario reopens it.
    let (again, reopened) = runner
        .retest(bug.id, &wrong, RunContext::default())
        .await
        .unwrap();
    assert_eq!(again.status, RunStatus::Failed);
    assert_eq!(reopened.status, BugStatus::Reopened);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runner_reports_a_crash_and_error_lines_in_logs() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let runner = runner(&dir.path().join("evidence")).await;

    // Crash on click: the label never updates because the process is gone.
    let crash_log = dir.path().join("crash.log");
    let crashing = TestScenario::from_json(&copy_scenario_json(
        &crash_log,
        "scenario text",
        &["--crash-on-click"],
    ))
    .unwrap();
    let (run, bug) = runner
        .run_and_report(&crashing, RunContext::default())
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Failed, "{}", run.summary);
    let exit = run.exit.clone().unwrap();
    assert_eq!(exit.code, 3);
    assert!(exit.crashed());
    assert!(
        run.summary
            .contains("The application crashed (exit code 0x3)"),
        "{}",
        run.summary
    );
    let failed = run.first_failure().unwrap();
    assert!(
        failed.index == 5 || failed.index == 6,
        "the invoke or the following assertion fails: {failed:?}"
    );
    assert!(
        failed.actual.contains("no longer running")
            || failed.error.as_deref().unwrap().contains("exited"),
        "{failed:?}"
    );
    assert!(
        failed.duration_ms < 4000,
        "a dead application is detected without waiting out the 8 s timeout"
    );
    let bug = bug.unwrap();
    assert_eq!(bug.severity, BugSeverity::Critical);
    // The final log collection still happened and holds the fatal line.
    let final_log = run
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Log && e.step_index.is_none())
        .unwrap();
    assert!(
        std::fs::read_to_string(&final_log.path)
            .unwrap()
            .contains("FATAL crash requested")
    );

    // An exit that the scenario expects is not a crash.
    let expected_exit = TestScenario::new(
        "exits with 3 when asked",
        fixture(&dir.path().join("exit.log"), &["--crash-on-click"]),
    )
    .step(step("start", StepAction::Launch))
    .step(
        step(
            "press copy",
            StepAction::Invoke {
                selector: sel("#102"),
            },
        )
        .continue_on_failure(),
    )
    .step(step(
        "exits",
        StepAction::WaitForExit {
            expect_code: Some(3),
        },
    ));
    let run = runner
        .run(&expected_exit, RunContext::default())
        .await
        .unwrap();
    assert_eq!(
        run.steps[2].outcome,
        StepOutcome::Passed,
        "{:#?}",
        run.steps
    );
    assert_eq!(run.steps[2].actual, "exited with code 0x3");
    let wrong_code = TestScenario::new(
        "expects 7",
        fixture(&dir.path().join("exit7.log"), &["--crash-on-click"]),
    )
    .step(step("start", StepAction::Launch))
    .step(
        step(
            "press copy",
            StepAction::Invoke {
                selector: sel("#102"),
            },
        )
        .continue_on_failure(),
    )
    .step(step(
        "exits",
        StepAction::WaitForExit {
            expect_code: Some(7),
        },
    ));
    let run = runner
        .run(&wrong_code, RunContext::default())
        .await
        .unwrap();
    assert_eq!(run.steps[2].outcome, StepOutcome::Failed);
    assert_eq!(
        run.steps[2].actual,
        "exit code 0x3; the application is no longer running (exit code 0x3)"
    );

    // --log-error: the UI works, but the log check fails the run.
    let error_log = dir.path().join("error.log");
    let noisy = TestScenario::from_json(&copy_scenario_json(
        &error_log,
        "scenario text",
        &["--log-error"],
    ))
    .unwrap();
    let (run, bug) = runner
        .run_and_report(&noisy, RunContext::default())
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Failed, "{}", run.summary);
    let failed = run.first_failure().unwrap();
    assert_eq!(failed.name, "no errors logged");
    assert!(
        failed.actual.contains("1 error line(s)")
            && failed
                .actual
                .contains("ERROR simulated failure while copying"),
        "{}",
        failed.actual
    );
    assert!(
        failed.evidence.len() >= 2,
        "the offending log and a failure screenshot: {:?}",
        failed.evidence
    );
    assert_eq!(run.steps[12].outcome, StepOutcome::Skipped);
    assert!(!run.exit.clone().unwrap().crashed());
    assert_eq!(bug.unwrap().severity, BugSeverity::Medium);
}

#[tokio::test(flavor = "multi_thread")]
async fn timeouts_cancellation_and_harness_errors_end_runs_cleanly() {
    let _one = ONE_AT_A_TIME.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let runner = runner(&dir.path().join("evidence")).await;
    let app = |name: &str| fixture(&dir.path().join(format!("{name}.log")), &[]);

    // Per-step timeout: a missing element fails after its own timeout only.
    let missing = TestScenario::new("missing element", app("missing"))
        .step(step("start", StepAction::Launch))
        .step(step(
            "window",
            StepAction::WaitForWindow {
                title_contains: None,
                class_name: None,
            },
        ))
        .step(
            step(
                "find the unicorn",
                StepAction::FindElement {
                    selector: sel("#unicorn"),
                },
            )
            .timeout_ms(400),
        )
        .step(step(
            "never reached",
            StepAction::Screenshot {
                label: "never".into(),
            },
        ));
    let started = Instant::now();
    let run = runner.run(&missing, RunContext::default()).await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(
        outcomes(&run),
        [
            StepOutcome::Passed,
            StepOutcome::Passed,
            StepOutcome::Failed,
            StepOutcome::Skipped
        ]
    );
    assert_eq!(run.steps[2].actual, "no such element");
    assert!(
        (400..5000).contains(&run.steps[2].duration_ms),
        "{} ms",
        run.steps[2].duration_ms
    );
    assert_eq!(run.steps[2].evidence.len(), 1, "failure screenshot");
    assert_eq!(run.exit.clone().unwrap().code, HARNESS_KILL_EXIT_CODE);

    // Overall timeout cuts a long wait short.
    let mut slow = TestScenario::new("overall timeout", app("slow"))
        .step(step("start", StepAction::Launch))
        .step(step("wait far too long", StepAction::Wait { ms: 60_000 }))
        .step(step("never reached", StepAction::Close { grace_ms: 1000 }));
    slow.overall_timeout_ms = 700;
    let started = Instant::now();
    let run = runner.run(&slow, RunContext::default()).await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        outcomes(&run),
        [
            StepOutcome::Passed,
            StepOutcome::Failed,
            StepOutcome::Skipped
        ]
    );

    // Emergency stop: raised from another task while a step is waiting.
    let waiting = TestScenario::new("cancelled", app("cancel"))
        .step(step("start", StepAction::Launch))
        .step(step(
            "window",
            StepAction::WaitForWindow {
                title_contains: None,
                class_name: None,
            },
        ))
        .step(step("wait", StepAction::Wait { ms: 60_000 }))
        .step(step("never reached", StepAction::Close { grace_ms: 1000 }));
    let cancel = runner.cancel_flag();
    let stopper = tokio::task::spawn_blocking(move || {
        // Raise the flag once the application is up and the run is in its long wait.
        eventually("the fixture window", || {
            window::find(&WindowQuery::default().title_contains(TITLE))
                .unwrap()
                .pop()
        });
        std::thread::sleep(Duration::from_millis(700));
        cancel.cancel();
    });
    let started = Instant::now();
    let run = runner.run(&waiting, RunContext::default()).await.unwrap();
    stopper.await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(run.status, RunStatus::Aborted, "{}", run.summary);
    assert_eq!(
        outcomes(&run),
        [
            StepOutcome::Passed,
            StepOutcome::Passed,
            StepOutcome::Skipped,
            StepOutcome::Skipped
        ]
    );
    assert!(run.exit.clone().unwrap().terminated_by_harness);
    assert!(
        aai_wintest::BugReport::from_run(&run).is_err(),
        "an aborted run is not a bug"
    );
    // A runner whose flag is already raised executes nothing at all.
    let run = runner.run(&waiting, RunContext::default()).await.unwrap();
    assert_eq!(run.status, RunStatus::Aborted);
    assert!(run.steps.iter().all(|s| s.outcome == StepOutcome::Skipped));
    assert!(run.exit.is_none(), "nothing was launched");

    // A harness problem (the executable does not exist) is an Error, not a Failed test.
    let fresh = ScenarioRunner::new(runner.store().clone(), dir.path().join("evidence"));
    let broken = TestScenario::new(
        "no such exe",
        LaunchSpec::new(dir.path().join("missing.exe")),
    )
    .step(step("start", StepAction::Launch))
    .step(step(
        "window",
        StepAction::WaitForWindow {
            title_contains: None,
            class_name: None,
        },
    ));
    let (run, bug) = fresh
        .run_and_report(&broken, RunContext::default())
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::Error);
    assert_eq!(outcomes(&run), [StepOutcome::Error, StepOutcome::Skipped]);
    assert_eq!(bug.unwrap().severity, BugSeverity::High);

    // `execute` without a store produces the same kind of run.
    let quick = TestScenario::new("quick", app("quick"))
        .step(step("start", StepAction::Launch))
        .step(step(
            "label",
            StepAction::AssertTextEquals {
                selector: sel("#104"),
                text: "(nothing copied yet)".into(),
            },
        ))
        .step(step("close", StepAction::Close { grace_ms: 3000 }));
    let evidence_root = dir.path().join("direct");
    let run = tokio::task::spawn_blocking(move || {
        execute(
            &quick,
            &RunContext::default(),
            &evidence_root,
            &CancelFlag::new(),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(run.status, RunStatus::Passed, "{}", run.summary);
    assert!(run.is_real_execution());
}

// ------------------------------------------------------ disruptive, not run

#[test]
#[ignore = "SendInput moves the real mouse pointer and brings a window to the foreground; run only on a dedicated test machine"]
fn real_mouse_input_clicks_the_copy_button() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let app = LaunchedProcess::launch(&fixture(&dir.path().join("i.log"), &[])).unwrap();
    let w = app.wait_for_main_window(Duration::from_secs(10)).unwrap();
    uia::set_value(w.handle, &sel("#101"), "clicked for real").unwrap();
    let button = uia::find_first(w.handle, &sel("#102")).unwrap();
    let (x, y) = button.bounds.center();
    input::send_click(
        w.handle,
        x - w.client_bounds.left,
        y - w.client_bounds.top,
        MouseButton::Left,
    )
    .unwrap();
    eventually("the real click to copy the text", || {
        (label_text(w.handle) == "clicked for real").then_some(())
    });
}

#[test]
#[ignore = "a posted click makes the button take the focus, which activates the fixture window"]
fn a_posted_mouse_click_presses_the_copy_button() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let app = LaunchedProcess::launch(&fixture(&dir.path().join("c.log"), &[])).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;
    uia::set_value(w, &sel("#101"), "posted click").unwrap();
    let button = uia::find_first(w, &sel("#102")).unwrap();
    input::post_click(button.native_window.unwrap(), 10, 10, MouseButton::Left).unwrap();
    eventually("the posted click to copy the text", || {
        (label_text(w) == "posted click").then_some(())
    });
}

#[test]
#[ignore = "SendInput types on the real keyboard into the foreground window; run only on a dedicated test machine"]
fn real_keyboard_input_types_into_the_focused_edit_box() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let app = LaunchedProcess::launch(&fixture(&dir.path().join("k.log"), &[])).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;
    uia::set_focus(w, &sel("#101")).unwrap();
    input::send_text(w, "typed for real").unwrap();
    input::send_key(w, input::vk::TAB).unwrap();
    eventually("the typed text", || {
        (uia::find_first(w, &sel("#101")).unwrap().value.as_deref() == Some("typed for real"))
            .then_some(())
    });
}

#[test]
#[ignore = "UIA SetFocus brings the target window to the foreground, taking focus from the person using the machine"]
fn set_focus_focuses_the_edit_box() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let app = LaunchedProcess::launch(&fixture(&dir.path().join("s.log"), &[])).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;
    let focused = uia::set_focus(w, &sel("#101")).unwrap();
    assert!(focused.element.focusable);
}

#[test]
#[ignore = "the UIA proxies for classic Win32 controls bring the application to the foreground before acting"]
fn uia_patterns_drive_classic_win32_controls() {
    let _one = ONE_AT_A_TIME.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let app = LaunchedProcess::launch(&fixture(&dir.path().join("u.log"), &[])).unwrap();
    let w = app
        .wait_for_main_window(Duration::from_secs(10))
        .unwrap()
        .handle;
    assert_eq!(
        uia::set_value_pattern(w, &sel("#101"), "by pattern")
            .unwrap()
            .via,
        ActionVia::UiaPattern
    );
    assert_eq!(
        uia::toggle_pattern(w, &sel("#103")).unwrap().via,
        ActionVia::UiaPattern
    );
    assert_eq!(
        uia::invoke_pattern(w, &sel("#102")).unwrap().via,
        ActionVia::UiaPattern
    );
    eventually("the label to show the upper-cased text", || {
        (label_text(w) == "BY PATTERN").then_some(())
    });
}
