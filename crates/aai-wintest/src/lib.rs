//! AmericanAI real-application testing on Windows.
//!
//! QA employees must test the **running** application, not read its source
//! and declare it working. This crate is what makes that possible and
//! verifiable:
//!
//! | Module | What it does |
//! |---|---|
//! | [`process`] | Launch an application in a kill-on-close Job Object, watch for exit/crash, close it |
//! | [`window`] | Enumerate and find top-level windows (physical pixels, DPI-correct) |
//! | [`uia`] + [`selector`] | Read the accessibility tree; act through UI Automation patterns |
//! | [`input`] | Fallback keyboard/mouse input for applications without accessibility |
//! | [`capture`] | Window screenshots (PNG), region capture, pixel diff |
//! | [`monitor`] | CPU / memory / handle / thread sampling, frame-rate sources, TCP reachability |
//! | [`logs`] | Collect log files, scan for errors, find crash evidence |
//! | [`scenario`] | Serialisable test scenarios made of typed steps |
//! | [`runner`] | Execute a scenario against the real application |
//! | [`evidence`], [`bug`], [`store`] | Test runs, evidence files, bug reports, persistence |
//!
//! The central rule is in [`evidence`]: a result is labelled
//! [`TestKind::RealExecution`] only when [`ScenarioRunner`] actually launched
//! and drove the application. A code review or a simulation can be recorded,
//! but can never be presented as a real test.
//!
//! The crate compiles on every platform; off Windows every operation that
//! needs the operating system returns [`WinTestError::Unsupported`].
//!
//! # Limits
//!
//! * Elevated (administrator) applications cannot be inspected or driven from
//!   a non-elevated host (UIPI). Do not run the host elevated to work around it.
//! * UAC prompts, the lock screen and Ctrl+Alt+Del live on the secure desktop
//!   and are unreachable by design.
//! * Exclusive-fullscreen games cannot be captured; run them windowed or
//!   borderless. Kernel anti-cheat may block input, capture and inspection.
//! * A Job Object contains and limits a process tree. It is not a sandbox.

// Off Windows the platform layer is a stub, so helpers that only the real
// implementation calls (selector matching, tree limits...) are unused there.
#![cfg_attr(not(all(windows, not(aai_wintest_stub))), allow(dead_code))]

pub mod bug;
pub mod capture;
pub mod error;
pub mod evidence;
pub mod input;
mod launch_env;
pub mod logs;
pub mod monitor;
pub mod process;
pub mod runner;
pub mod scenario;
pub mod selector;
pub mod store;
mod sys;
pub mod types;
pub mod uia;
pub mod window;

pub use bug::{BugReport, BugSeverity, BugStatus, Retest, RetestOutcome};
pub use error::{Result, WinTestError};
pub use evidence::{
    DeclaredKind, Environment, EvidenceFile, EvidenceKind, Measurement, RunStatus, StepOutcome,
    StepResult, TestKind, TestRun, TestRunData,
};
pub use process::{ExitInfo, ExitKind, JobLimits, LaunchSpec, LaunchedProcess};
pub use runner::{RunContext, ScenarioRunner};
pub use scenario::{BugId, EvidenceId, ScenarioId, StepAction, TestRunId, TestScenario, TestStep};
pub use selector::Selector;
pub use store::{EvidenceStore, RunFilter};
pub use types::{CancelFlag, Rect, WindowHandle};
pub use uia::{SnapshotLimits, UiElement, UiNode, UiPattern, UiSnapshot};
pub use window::{WindowInfo, WindowQuery};
