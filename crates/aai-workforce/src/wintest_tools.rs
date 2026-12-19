//! Real Windows application testing for employees, through the tool registry.
//!
//! [`aai_wintest`] can launch an application in a kill-on-close Job Object,
//! read its accessibility tree, act on its controls and capture its windows.
//! This module turns that engine into registry tools, so every call passes the
//! same gatekeeper as every other tool (permission, schema, approval policy,
//! emergency stop, audit):
//!
//! | Tool | Risk | What it does |
//! |---|---|---|
//! | `app.launch` | Medium / **High + always held** | Start an application (see below) |
//! | `app.inspect` | Low | Read the UI tree of one of the run's applications (untrusted, fenced) |
//! | `app.act` | Medium | Click / set text / type / press a key / toggle / select ... on one element |
//! | `app.screenshot` | Low | Capture one of the run's application windows as a hashed PNG |
//! | `app.close` | Low | Close one of the run's applications (graceful, then the whole job is killed) |
//! | `test.record_evidence` | Medium | Attach captured screenshots to the employee's own task as a **claim** |
//!
//! # What may be launched
//!
//! * an `.exe` on the company's **owner-approved list** ([`WintestToolset::approve_app`]),
//!   with arguments only when the owner allowed arguments for it, and, when
//!   the owner pinned it, only while the file still has the approved SHA-256: Medium;
//! * an `.exe` **inside the company workspace**, resolved with the
//!   workspace's own path rules (no `..`, no links out): High, and held for a
//!   person on every call. The workspace holds cloned repositories, so the
//!   file may be a committed or downloaded binary rather than a build output;
//! * **anything else** (any other absolute path to an `.exe`): High, and held
//!   for a person on every call whatever the company's approval policy says
//!   ([`aai_tools::Tool::requires_approval`]). The approval request names the
//!   exact file and arguments.
//!
//! The working directory is always the company workspace and the model cannot
//! set environment variables. Only `.exe` files are launched (no scripts,
//! shortcuts or documents that would start some other program).
//!
//! A Job Object contains and limits the process tree; it is **not** a sandbox:
//! the application runs with the user's rights. That is why anything not
//! approved by the owner is held for a person.
//!
//! # What employees can touch
//!
//! Only applications their own run launched (looked up by run id), and only
//! top-level windows of processes inside that application's job. Actions use
//! UI Automation patterns or messages posted to one control's window; the
//! disruptive engine functions (`SendInput`, `SetFocus`) are not offered, so a
//! test never types into whatever window the person is using. Screenshots are
//! of one application window, never the screen.
//!
//! Everything read from the application (window titles, element names,
//! values) is returned as untrusted output, which the registry fences
//! ([`aai_tools::fence_untrusted`]) before the model sees it.
//!
//! # Evidence is a claim
//!
//! Screenshots are written outside the workspace (under the evidence root the
//! application chooses), so file tools cannot alter them, and are pinned by
//! SHA-256. `test.record_evidence` re-checks the hash, links the files to the
//! employee's **own** task (assigned to them) and adds a line to the task's
//! completion report marked `[claimed by employee, not verified]`. It never
//! adds task `Evidence` entries, which are what verification counts: a
//! reviewer or the owner decides whether the claim verifies anything.
//!
//! # Stopping
//!
//! [`WintestToolset::stop_all`] kills every application any employee
//! launched; [`WintestToolset::watch_emergency_stop`] calls it as soon as the
//! application-wide emergency-stop flag is raised (and the registry refuses
//! every new call while the flag is set). [`WintestRunGuard`] closes a run's
//! applications when each activation of the run ends. Per-run limits
//! ([`WintestLimits`]) bound launches, open applications, actions and
//! screenshots so a looping run cannot run away.

use crate::dispatch::RunPreparer;
use aai_core::CoreResult;
use aai_core::id::{CompanyId, RunId};
use aai_runtime::Run;
use aai_storage::Db;
use aai_tasks::TaskService;
use aai_wintest::{LaunchedProcess, WindowHandle};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

mod act;
mod close;
mod evidence;
mod inspect;
mod launch;
mod limits;
mod screenshot;
mod toolset;
mod util;

/// The organisation grant that carries application testing. It is not in
/// the standard tool set: the owner adds it to a company's allowed tools and
/// to the employees (for example QA testers) who should test applications.
pub const APP_TEST_GRANT: &str = "app.test";
/// Registry permission of `app.launch`, `app.inspect`, `app.act`,
/// `app.screenshot` and `app.close`.
pub const APP_CONTROL: &str = "app.control";
/// Registry permission of `test.record_evidence`.
pub const TEST_EVIDENCE: &str = "test.evidence";
/// Settings key holding every company's approved applications.
pub const APPROVED_APPS_KEY: &str = "wintest.approved_apps";

/// The registry permissions [`APP_TEST_GRANT`] carries.
pub const APP_TEST_PERMISSIONS: [&str; 2] = [APP_CONTROL, TEST_EVIDENCE];

/// Bounds that keep one run from running away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WintestLimits {
    /// Applications one run may have open at the same time.
    pub max_open_apps_per_run: usize,
    /// Applications open at the same time across all runs.
    pub max_open_apps_total: usize,
    /// `app.launch` calls one run may make in total.
    pub max_launches_per_run: u32,
    /// `app.inspect` + `app.act` + `app.screenshot` calls one run may make in total.
    pub max_actions_per_run: u32,
    /// Screenshots one run may take in total.
    pub max_screenshots_per_run: u32,
    /// How long `app.launch` waits for the main window.
    pub window_wait: Duration,
    /// How long `app.close` lets the application close before the job is killed.
    pub close_grace: Duration,
}

impl Default for WintestLimits {
    fn default() -> Self {
        Self {
            max_open_apps_per_run: 2,
            max_open_apps_total: 6,
            max_launches_per_run: 10,
            max_actions_per_run: 300,
            max_screenshots_per_run: 60,
            window_wait: Duration::from_secs(15),
            close_grace: Duration::from_secs(3),
        }
    }
}

/// An application the owner approved for a company's employees to launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedApp {
    /// Canonical absolute path of the `.exe`.
    pub path: PathBuf,
    pub label: String,
    /// Whether employees may pass command-line arguments. Without this, a
    /// launch with arguments is treated as unapproved (held for a person).
    #[serde(default)]
    pub allow_args: bool,
    /// When set, the file must still have this SHA-256 (lower-case hex) to launch.
    #[serde(default)]
    pub sha256: Option<String>,
    pub approved_at: DateTime<Utc>,
}

/// An application currently open under an employee's run, for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenApp {
    pub run_id: RunId,
    pub company_id: Option<CompanyId>,
    pub app_id: String,
    pub pid: u32,
    pub program: PathBuf,
}

/// Why a launch is (or is not) allowed without a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    ApprovedList,
    WorkspaceBuild,
    Unapproved,
}

#[derive(Debug, Clone)]
struct LaunchPlan {
    program: PathBuf,
    args: Vec<String>,
    origin: Origin,
    pinned: Option<String>,
    /// Why an approved application is treated as unapproved, if it is.
    note: Option<&'static str>,
}

impl LaunchPlan {
    fn describe(&self) -> String {
        let mut s = format!("launch {}", self.program.display());
        if !self.args.is_empty() {
            s.push_str(&format!(" with arguments {:?}", self.args));
        }
        s.push_str(match self.origin {
            Origin::ApprovedList => " (on the company's approved application list)",
            Origin::WorkspaceBuild => {
                " (a program inside the company workspace: it may come from the repository and would run with the user's full rights)"
            }
            Origin::Unapproved => {
                " (NOT on the company's approved application list: it would run with the user's full rights)"
            }
        });
        if let Some(note) = self.note {
            s.push_str(&format!(" [{note}]"));
        }
        s
    }
}

struct Session {
    id: String,
    program: PathBuf,
    process: LaunchedProcess,
    main: Mutex<Option<WindowHandle>>,
}

#[derive(Debug, Clone)]
struct Captured {
    id: String,
    app_id: String,
    path: PathBuf,
    sha256: String,
    size_bytes: u64,
    label: String,
    width: u32,
    height: u32,
    captured_at: DateTime<Utc>,
}

#[derive(Default)]
struct RunState {
    company: Option<CompanyId>,
    apps: BTreeMap<String, Arc<Session>>,
    launches: u32,
    actions: u32,
    screenshots: u32,
    evidence: BTreeMap<String, Captured>,
}

struct Inner {
    db: Db,
    evidence_root: PathBuf,
    tasks: Option<TaskService>,
    limits: WintestLimits,
    approved: RwLock<HashMap<CompanyId, Vec<ApprovedApp>>>,
    runs: Mutex<HashMap<RunId, RunState>>,
    next_id: AtomicU64,
    /// Incremented by every [`WintestToolset::stop_all`]; a launch that
    /// started before a stop kills what it launched.
    stop_epoch: AtomicU64,
}

/// The application-testing tools and their shared state. Cheap to clone.
#[derive(Clone)]
pub struct WintestToolset {
    inner: Arc<Inner>,
}

// ---- run lifecycle ----------------------------------------------------------------------

/// Closes a run's applications when each activation of the run ends, after
/// the wrapped preparer's own `finished`. Wrap the application's preparer
/// chain with it.
pub struct WintestRunGuard {
    set: WintestToolset,
    inner: Option<Arc<dyn RunPreparer>>,
}

impl WintestRunGuard {
    pub fn new(set: WintestToolset) -> Self {
        Self { set, inner: None }
    }

    /// Run `inner` first in both `prepare` and `finished`.
    pub fn wrapping(mut self, inner: Arc<dyn RunPreparer>) -> Self {
        self.inner = Some(inner);
        self
    }
}

#[async_trait]
impl RunPreparer for WintestRunGuard {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        if let Some(inner) = &self.inner {
            inner.prepare(run).await?;
        }
        Ok(())
    }

    async fn finished(&self, run: &Run) {
        if let Some(inner) = &self.inner {
            inner.finished(run).await;
        }
        let closed = self.set.close_run(run.id).await;
        if closed > 0 {
            tracing::debug!(run = %run.id, apps = closed, "closed the run's applications under test");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::util::{KEYS, is_exe, key_code, plain, safe_name, same_path};
    use super::*;
    use std::path::Path;

    #[test]
    fn keys_map_to_virtual_key_codes() {
        for k in KEYS {
            assert!(key_code(k).is_some(), "{k}");
        }
        assert_eq!(key_code("enter"), Some(0x0D));
        assert_eq!(key_code("f1"), Some(0x70));
        assert_eq!(key_code("f12"), Some(0x7B));
        assert_eq!(key_code("f13"), None);
        assert_eq!(key_code("ctrl"), None);
    }

    #[test]
    fn verbatim_prefixes_are_stripped_and_paths_compare_by_case_on_windows() {
        assert_eq!(
            plain(PathBuf::from(r"\\?\C:\Apps\x.exe")),
            PathBuf::from(r"C:\Apps\x.exe")
        );
        assert_eq!(
            plain(PathBuf::from(r"\\?\UNC\srv\share\x.exe")),
            PathBuf::from(r"\\srv\share\x.exe")
        );
        if cfg!(windows) {
            assert!(same_path(
                Path::new(r"C:\A\X.EXE"),
                Path::new(r"c:\a\x.exe")
            ));
        }
        assert!(is_exe(Path::new("a.EXE")) && !is_exe(Path::new("a.bat")));
        assert_eq!(safe_name("after save!"), "after_save_");
    }
}
