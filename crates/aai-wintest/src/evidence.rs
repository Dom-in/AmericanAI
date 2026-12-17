//! The test-evidence model: what was run, how, on what, and what proves it.
//!
//! # Real execution cannot be claimed, only earned
//!
//! Every [`TestRun`] carries a [`TestKind`]. `RealExecution` means the
//! application was actually launched and driven, and **only this crate's
//! scenario runner can produce it**:
//!
//! * `TestRun`'s fields are private and it has no public constructor that
//!   accepts a `TestKind`;
//! * the only public constructor, [`TestRun::non_execution`], takes a
//!   [`DeclaredKind`], which has no real-execution variant;
//! * `TestRun` implements `Serialize` but deliberately **not** `Deserialize`,
//!   so JSON cannot be turned into a run of any kind;
//! * a run is immutable once built (read access only, through `Deref`), so a
//!   genuine failed run cannot be edited into a passed one.
//!
//! ```compile_fail
//! // No struct literal: the fields are private.
//! use aai_wintest::evidence::{TestKind, TestRun, TestRunData};
//! fn forge(data: TestRunData) -> TestRun {
//!     TestRun { kind: TestKind::RealExecution, data }
//! }
//! ```
//!
//! ```compile_fail
//! // No deserialisation: `TestRun` does not implement `Deserialize`.
//! let forged: aai_wintest::evidence::TestRun =
//!     serde_json::from_str(r#"{"kind":"real_execution"}"#).unwrap();
//! ```
//!
//! ```compile_fail
//! // No mutation: there is no `DerefMut`.
//! fn flip(run: &mut aai_wintest::evidence::TestRun) {
//!     run.status = aai_wintest::evidence::RunStatus::Passed;
//! }
//! ```
//!
//! ```compile_fail
//! // The declared kinds do not include real execution.
//! let k = aai_wintest::evidence::DeclaredKind::RealExecution;
//! ```
//!
//! ```compile_fail
//! // The crate-internal constructor is not reachable from outside.
//! fn forge(data: aai_wintest::evidence::TestRunData) -> aai_wintest::evidence::TestRun {
//!     aai_wintest::evidence::TestRun::real_execution(data)
//! }
//! ```

use crate::error::{Result, WinTestError};
use crate::process::ExitInfo;
use crate::scenario::{EvidenceId, ScenarioId, StepAction, TestRunId};
use crate::sys;
use aai_core::id::{EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// How the result was obtained. See the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestKind {
    /// The application was launched and driven by the scenario runner.
    RealExecution,
    /// Someone read the code and reasoned about it. Nothing was run.
    CodeAnalysis,
    /// The behaviour was simulated or mocked. The real application was not run.
    Simulated,
}

impl TestKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RealExecution => "real_execution",
            Self::CodeAnalysis => "code_analysis",
            Self::Simulated => "simulated",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [Self::RealExecution, Self::CodeAnalysis, Self::Simulated]
            .into_iter()
            .find(|k| k.as_str() == s)
    }
}

/// The kinds a caller may declare for a result it produced itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredKind {
    CodeAnalysis,
    Simulated,
}

impl From<DeclaredKind> for TestKind {
    fn from(k: DeclaredKind) -> Self {
        match k {
            DeclaredKind::CodeAnalysis => TestKind::CodeAnalysis,
            DeclaredKind::Simulated => TestKind::Simulated,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Every step passed and the application did not crash.
    Passed,
    /// The application did not behave as expected.
    Failed,
    /// The harness could not carry out the test; says nothing about the application.
    Error,
    /// Stopped by the emergency-stop flag.
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepOutcome {
    Passed,
    Failed,
    Error,
    /// Not executed because an earlier step ended the run.
    Skipped,
}

pub(crate) fn enum_str<T: Serialize>(v: &T) -> Result<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(WinTestError::Invalid(format!(
            "expected a string-valued enum, got {other}"
        ))),
    }
}

pub(crate) fn enum_parse<T: serde::de::DeserializeOwned>(s: String) -> Result<T> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepResult {
    pub index: usize,
    pub name: String,
    pub action: StepAction,
    pub expected: String,
    /// What was actually observed.
    pub actual: String,
    pub outcome: StepOutcome,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Evidence files produced by this step (screenshots, logs).
    #[serde(default)]
    pub evidence: Vec<EvidenceId>,
}

/// One measured quantity. `value: None` means **not measured** - `detail`
/// says why - and must never be shown as zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_index: Option<usize>,
    pub name: String,
    pub value: Option<f64>,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Measurement {
    pub fn measured(name: impl Into<String>, value: f64, unit: impl Into<String>) -> Self {
        Self {
            step_index: None,
            name: name.into(),
            value: Some(value),
            unit: unit.into(),
            detail: None,
        }
    }

    pub fn not_measured(
        name: impl Into<String>,
        unit: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            step_index: None,
            name: name.into(),
            value: None,
            unit: unit.into(),
            detail: Some(reason.into()),
        }
    }

    pub fn at_step(mut self, index: usize) -> Self {
        self.step_index = Some(index);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    Screenshot,
    Log,
    /// Captured stdout / stderr of the application.
    Output,
    /// A visual-difference image.
    Diff,
    Other,
}

/// A file attached to a run, pinned by its SHA-256 so later tampering or
/// replacement is detectable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceFile {
    pub id: EvidenceId,
    pub kind: EvidenceKind,
    pub label: String,
    pub path: PathBuf,
    /// Lower-case hex SHA-256 of the file contents.
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_index: Option<usize>,
    pub created_at: DateTime<Utc>,
}

/// Lower-case hex SHA-256 and size of a file, streamed.
pub fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let ctx = |e| WinTestError::io(path.display(), e);
    let mut file = std::fs::File::open(path).map_err(ctx)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(ctx)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((hex(&hasher.finalize()), size))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl EvidenceFile {
    /// Register an existing file as evidence, hashing it now.
    pub fn from_path(
        kind: EvidenceKind,
        label: impl Into<String>,
        path: &Path,
        step_index: Option<usize>,
    ) -> Result<Self> {
        let (sha256, size_bytes) = sha256_file(path)?;
        Ok(Self {
            id: EvidenceId::new(),
            kind,
            label: label.into(),
            path: path.to_path_buf(),
            sha256,
            size_bytes,
            step_index,
            created_at: aai_core::now(),
        })
    }

    /// Whether the file on disk is still byte-for-byte what was recorded.
    pub fn verify(&self) -> Result<bool> {
        let (sha256, size) = sha256_file(&self.path)?;
        Ok(sha256 == self.sha256 && size == self.size_bytes)
    }
}

/// Where the test ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub os_version: String,
    /// First 16 hex digits of SHA-256 of the machine name: enough to tell
    /// machines apart across runs without storing the name itself.
    pub machine_id_hash: String,
    /// Primary display resolution in physical pixels, when known.
    pub display_width: Option<u32>,
    pub display_height: Option<u32>,
    /// Version of the application under test **as supplied by the caller**;
    /// it is recorded, not verified.
    pub app_version: Option<String>,
}

pub(crate) fn machine_id_hash(machine_name: &str) -> String {
    hex(&Sha256::digest(
        machine_name.trim().to_lowercase().as_bytes(),
    ))[..16]
        .to_string()
}

impl Environment {
    /// Describe the machine this process is running on.
    pub fn detect(app_version: Option<String>) -> Self {
        let name = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_default();
        let screen = sys::screen_size();
        Self {
            os_version: sys::os_version(),
            machine_id_hash: if name.is_empty() {
                "unknown".into()
            } else {
                machine_id_hash(&name)
            },
            display_width: screen.map(|s| s.0),
            display_height: screen.map(|s| s.1),
            app_version,
        }
    }
}

/// Everything recorded about a run except how it was obtained.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestRunData {
    pub id: TestRunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario_id: Option<ScenarioId>,
    pub scenario_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<TaskId>,
    /// The employee (AI tester) that ran the test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tester: Option<EmployeeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    pub environment: Environment,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub status: RunStatus,
    /// One-paragraph outcome for activity feeds and reports.
    pub summary: String,
    #[serde(default)]
    pub steps: Vec<StepResult>,
    #[serde(default)]
    pub measurements: Vec<Measurement>,
    #[serde(default)]
    pub evidence: Vec<EvidenceFile>,
    /// How the application's process ended, when one was launched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<ExitInfo>,
}

/// A recorded test result together with the way it was obtained.
///
/// Read fields directly (`run.status`, `run.steps`) through `Deref`. The value
/// cannot be modified or deserialised; see the module documentation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TestRun {
    kind: TestKind,
    #[serde(flatten)]
    data: TestRunData,
}

impl std::ops::Deref for TestRun {
    type Target = TestRunData;
    fn deref(&self) -> &TestRunData {
        &self.data
    }
}

impl TestRun {
    /// Record a result that did **not** come from running the application: a
    /// code review or a simulation. The record is labelled as such forever.
    pub fn non_execution(kind: DeclaredKind, data: TestRunData) -> Self {
        Self {
            kind: kind.into(),
            data,
        }
    }

    /// Only the scenario runner calls this, after really driving the application.
    pub(crate) fn real_execution(data: TestRunData) -> Self {
        Self {
            kind: TestKind::RealExecution,
            data,
        }
    }

    /// Only the store calls this, with the kind it persisted earlier.
    pub(crate) fn restored(kind: TestKind, data: TestRunData) -> Self {
        Self { kind, data }
    }

    pub fn kind(&self) -> TestKind {
        self.kind
    }

    /// True only for results produced by launching and driving the application.
    pub fn is_real_execution(&self) -> bool {
        self.kind == TestKind::RealExecution
    }

    pub fn passed(&self) -> bool {
        self.data.status == RunStatus::Passed
    }

    pub fn data(&self) -> &TestRunData {
        &self.data
    }

    /// The first step that failed or errored.
    pub fn first_failure(&self) -> Option<&StepResult> {
        self.data
            .steps
            .iter()
            .find(|s| matches!(s.outcome, StepOutcome::Failed | StepOutcome::Error))
    }

    pub fn evidence_by_id(&self, id: EvidenceId) -> Option<&EvidenceFile> {
        self.data.evidence.iter().find(|e| e.id == id)
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    pub fn environment() -> Environment {
        Environment {
            os_version: "Windows 10.0.26100".into(),
            machine_id_hash: machine_id_hash("TEST-PC"),
            display_width: Some(1920),
            display_height: Some(1080),
            app_version: Some("1.2.3".into()),
        }
    }

    pub fn step(index: usize, outcome: StepOutcome) -> StepResult {
        StepResult {
            index,
            name: format!("step {index}"),
            action: StepAction::Wait { ms: 1 },
            expected: "1 ms pass".into(),
            actual: "waited".into(),
            outcome,
            duration_ms: 1,
            error: (outcome == StepOutcome::Failed).then(|| "expected x, but found y".into()),
            evidence: vec![],
        }
    }

    pub fn data(status: RunStatus) -> TestRunData {
        let now = aai_core::now();
        TestRunData {
            id: TestRunId::new(),
            scenario_id: Some(ScenarioId::new()),
            scenario_name: "sample".into(),
            task_id: Some(TaskId::new()),
            tester: Some(EmployeeId::new()),
            project_id: None,
            environment: environment(),
            started_at: now,
            finished_at: now,
            status,
            summary: "summary".into(),
            steps: vec![step(0, StepOutcome::Passed)],
            measurements: vec![],
            evidence: vec![],
            exit: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[test]
    fn a_declared_kind_can_never_become_real_execution() {
        for declared in [DeclaredKind::CodeAnalysis, DeclaredKind::Simulated] {
            let run = TestRun::non_execution(declared, data(RunStatus::Passed));
            assert_ne!(run.kind(), TestKind::RealExecution);
            assert!(!run.is_real_execution());
        }
        // The declared-kind vocabulary itself has no way to say "real".
        assert!(serde_json::from_str::<DeclaredKind>("\"real_execution\"").is_err());
        assert_eq!(
            serde_json::from_str::<DeclaredKind>("\"simulated\"").unwrap(),
            DeclaredKind::Simulated
        );
    }

    #[test]
    fn json_claiming_real_execution_does_not_upgrade_a_run() {
        // The data half is deserialisable (it carries no kind); a "kind" key
        // smuggled into it is simply not part of the data.
        let honest = TestRun::non_execution(DeclaredKind::CodeAnalysis, data(RunStatus::Passed));
        let mut json = serde_json::to_value(&honest).unwrap();
        assert_eq!(json["kind"], "code_analysis");
        json["kind"] = "real_execution".into();
        let smuggled: TestRunData = serde_json::from_value(json).unwrap();
        let rebuilt = TestRun::non_execution(DeclaredKind::CodeAnalysis, smuggled);
        assert_eq!(rebuilt.kind(), TestKind::CodeAnalysis);
        assert_eq!(
            serde_json::to_value(&rebuilt).unwrap()["kind"],
            "code_analysis"
        );
    }

    #[test]
    fn kind_strings_round_trip_and_reject_unknown_values() {
        for k in [
            TestKind::RealExecution,
            TestKind::CodeAnalysis,
            TestKind::Simulated,
        ] {
            assert_eq!(TestKind::parse(k.as_str()), Some(k));
            assert_eq!(enum_str(&k).unwrap(), k.as_str());
        }
        assert_eq!(TestKind::parse("REAL"), None);
    }

    #[test]
    fn evidence_files_are_hashed_and_tampering_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.txt");
        std::fs::write(&path, b"abc").unwrap();
        let ev = EvidenceFile::from_path(EvidenceKind::Log, "app log", &path, Some(2)).unwrap();
        assert_eq!(
            ev.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(ev.size_bytes, 3);
        assert!(ev.verify().unwrap());
        std::fs::write(&path, b"abd").unwrap();
        assert!(!ev.verify().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(
            ev.verify().is_err(),
            "a missing evidence file is an error, not a silent mismatch"
        );
    }

    #[test]
    fn the_machine_name_is_hashed_not_stored() {
        let h = machine_id_hash("My-Desktop");
        assert_eq!(h.len(), 16);
        assert_eq!(h, machine_id_hash("  my-desktop "));
        assert_ne!(h, machine_id_hash("other"));
        assert!(!h.to_lowercase().contains("desktop"));
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            let env = Environment::detect(Some("9.9".into()));
            assert_eq!(env.machine_id_hash, machine_id_hash(&name));
            assert!(!serde_json::to_string(&env).unwrap().contains(&name));
            assert_eq!(env.app_version.as_deref(), Some("9.9"));
        }
    }

    #[test]
    fn first_failure_and_not_measured_values() {
        let mut d = data(RunStatus::Failed);
        d.steps = vec![
            step(0, StepOutcome::Passed),
            step(1, StepOutcome::Failed),
            step(2, StepOutcome::Skipped),
        ];
        let run = TestRun::non_execution(DeclaredKind::Simulated, d);
        assert_eq!(run.first_failure().unwrap().index, 1);
        assert!(!run.passed());
        let m = Measurement::not_measured("fps_average", "fps", "no frame-time source");
        let json = serde_json::to_value(&m).unwrap();
        assert!(
            json["value"].is_null(),
            "not measured must serialise as null, never 0"
        );
    }
}
