//! Test scenarios: a serialisable description of what to do to a real
//! application and what must be observed. An agent authors these as JSON; the
//! [`crate::runner::ScenarioRunner`] executes them.

use crate::error::{Result, WinTestError};
use crate::logs::ErrorPatterns;
use crate::process::LaunchSpec;
use crate::selector::Selector;
use aai_core::id::ProjectId;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! test_id {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Generate a fresh, time-ordered id.
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    )*};
}

test_id!(
    /// Identifies a stored [`TestScenario`].
    ScenarioId,
    /// Identifies one [`crate::evidence::TestRun`].
    TestRunId,
    /// Identifies one attached evidence file.
    EvidenceId,
    /// Identifies a [`crate::bug::BugReport`].
    BugId,
);

fn default_step_timeout_ms() -> u64 {
    5_000
}

fn default_overall_timeout_ms() -> u64 {
    120_000
}

fn default_close_grace_ms() -> u64 {
    3_000
}

fn default_measure_interval_ms() -> u64 {
    250
}

/// One typed action against the application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum StepAction {
    /// Start the scenario's application inside a kill-on-close Job Object.
    Launch,
    /// Wait for a window of the application. With no filter: its main window.
    /// The window found becomes the target of the following UI steps.
    WaitForWindow {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title_contains: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class_name: Option<String>,
    },
    /// Wait until an element exists.
    FindElement {
        selector: Selector,
    },
    /// Press / activate an element (UIA Invoke pattern).
    Invoke {
        selector: Selector,
    },
    /// Replace an element's value (UIA Value pattern).
    SetValue {
        selector: Selector,
        value: String,
    },
    /// Flip a toggle (UIA Toggle pattern).
    Toggle {
        selector: Selector,
    },
    /// Make a checkbox checked or unchecked, toggling only if needed.
    SetChecked {
        selector: Selector,
        checked: bool,
    },
    /// Select an item (UIA SelectionItem pattern).
    Select {
        selector: Selector,
    },
    Expand {
        selector: Selector,
    },
    Collapse {
        selector: Selector,
    },
    AssertExists {
        selector: Selector,
    },
    /// The element's text (value, else name) equals `text` exactly.
    AssertTextEquals {
        selector: Selector,
        text: String,
    },
    AssertTextContains {
        selector: Selector,
        text: String,
    },
    AssertEnabled {
        selector: Selector,
        enabled: bool,
    },
    /// Capture the target window and attach the PNG as evidence. `label`
    /// names the picture (and its file).
    Screenshot {
        label: String,
    },
    Wait {
        ms: u64,
    },
    /// Read log files and attach them as evidence.
    CollectLogs {
        globs: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_lines: Option<usize>,
    },
    /// Fail if the log files contain lines matching the error patterns.
    AssertNoErrorsInLogs {
        globs: Vec<String>,
        /// `None` uses [`ErrorPatterns::default`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patterns: Option<ErrorPatterns>,
    },
    /// Sample CPU, memory, handles and threads of the application for a while.
    Measure {
        duration_ms: u64,
        #[serde(default = "default_measure_interval_ms")]
        interval_ms: u64,
        /// A frame-time log the application writes (one frame time in ms per
        /// line). Without it the frame rate is recorded as "not measured".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame_time_log: Option<PathBuf>,
    },
    /// Wait for the application to end on its own. With `expect_code`, any
    /// other exit code fails the step; a passing step marks the exit as
    /// expected, so it is not reported as a crash.
    WaitForExit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect_code: Option<u32>,
    },
    /// Ask the application to close, then kill it after `grace_ms`.
    Close {
        #[serde(default = "default_close_grace_ms")]
        grace_ms: u64,
    },
}

impl StepAction {
    /// The expected result, in words, when the scenario author gave none.
    pub fn default_expectation(&self) -> String {
        match self {
            Self::Launch => "the application starts".into(),
            Self::WaitForWindow {
                title_contains,
                class_name,
            } => match (title_contains, class_name) {
                (None, None) => "the application's main window appears".into(),
                (t, c) => format!(
                    "a window appears{}{}",
                    t.as_ref()
                        .map(|t| format!(" with a title containing {t:?}"))
                        .unwrap_or_default(),
                    c.as_ref()
                        .map(|c| format!(" of class {c:?}"))
                        .unwrap_or_default()
                ),
            },
            Self::FindElement { selector } | Self::AssertExists { selector } => {
                format!("element {selector} exists")
            }
            Self::Invoke { selector } => format!("element {selector} can be invoked"),
            Self::SetValue { selector, value } => {
                format!("element {selector} accepts the value {value:?}")
            }
            Self::Toggle { selector } => format!("element {selector} can be toggled"),
            Self::SetChecked { selector, checked } => {
                format!(
                    "element {selector} becomes {}",
                    if *checked { "checked" } else { "unchecked" }
                )
            }
            Self::Select { selector } => format!("element {selector} can be selected"),
            Self::Expand { selector } => format!("element {selector} expands"),
            Self::Collapse { selector } => format!("element {selector} collapses"),
            Self::AssertTextEquals { selector, text } => {
                format!("element {selector} shows the text {text:?}")
            }
            Self::AssertTextContains { selector, text } => {
                format!("element {selector} shows text containing {text:?}")
            }
            Self::AssertEnabled { selector, enabled } => {
                format!(
                    "element {selector} is {}",
                    if *enabled { "enabled" } else { "disabled" }
                )
            }
            Self::Screenshot { .. } => "the window can be captured".into(),
            Self::Wait { ms } => format!("{ms} ms pass"),
            Self::CollectLogs { .. } => "the log files can be read".into(),
            Self::AssertNoErrorsInLogs { .. } => "the logs contain no error lines".into(),
            Self::Measure { duration_ms, .. } => {
                format!("the application keeps running for {duration_ms} ms while it is measured")
            }
            Self::WaitForExit {
                expect_code: Some(code),
            } => format!("the application exits with code {code}"),
            Self::WaitForExit { expect_code: None } => "the application exits".into(),
            Self::Close { .. } => "the application closes".into(),
        }
    }

    /// Short imperative description, used in bug-report reproduction steps.
    pub fn describe(&self) -> String {
        match self {
            Self::Launch => "Launch the application".into(),
            Self::WaitForWindow { .. } => "Wait for the application window".into(),
            Self::FindElement { selector } => format!("Locate element {selector}"),
            Self::Invoke { selector } => format!("Activate element {selector}"),
            Self::SetValue { selector, value } => {
                format!("Enter {value:?} into element {selector}")
            }
            Self::Toggle { selector } => format!("Toggle element {selector}"),
            Self::SetChecked { selector, checked } => {
                format!(
                    "{} element {selector}",
                    if *checked { "Check" } else { "Uncheck" }
                )
            }
            Self::Select { selector } => format!("Select element {selector}"),
            Self::Expand { selector } => format!("Expand element {selector}"),
            Self::Collapse { selector } => format!("Collapse element {selector}"),
            Self::AssertExists { selector } => format!("Check that element {selector} exists"),
            Self::AssertTextEquals { selector, text } => {
                format!("Check that element {selector} shows {text:?}")
            }
            Self::AssertTextContains { selector, text } => {
                format!("Check that element {selector} contains {text:?}")
            }
            Self::AssertEnabled { selector, enabled } => {
                format!(
                    "Check that element {selector} is {}",
                    if *enabled { "enabled" } else { "disabled" }
                )
            }
            Self::Screenshot { label } => format!("Take screenshot {label:?}"),
            Self::Wait { ms } => format!("Wait {ms} ms"),
            Self::CollectLogs { .. } => "Collect the application logs".into(),
            Self::AssertNoErrorsInLogs { .. } => "Check the application logs for errors".into(),
            Self::Measure { duration_ms, .. } => {
                format!("Measure resource usage for {duration_ms} ms")
            }
            Self::WaitForExit { .. } => "Wait for the application to exit".into(),
            Self::Close { .. } => "Close the application".into(),
        }
    }

    /// Extra time the step legitimately needs on top of its timeout.
    pub(crate) fn built_in_duration_ms(&self) -> u64 {
        match self {
            Self::Wait { ms } => *ms,
            Self::Measure { duration_ms, .. } => *duration_ms,
            Self::Close { grace_ms } => *grace_ms,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestStep {
    /// What the step is for, in the author's words.
    pub name: String,
    #[serde(flatten)]
    pub action: StepAction,
    /// Expected result in words; defaults to a description of the action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// Overrides the scenario's `default_step_timeout_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Keep executing later steps when this one fails (the run still fails).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continue_on_failure: bool,
}

impl TestStep {
    pub fn new(name: impl Into<String>, action: StepAction) -> Self {
        Self {
            name: name.into(),
            action,
            expected: None,
            timeout_ms: None,
            continue_on_failure: false,
        }
    }

    pub fn expecting(mut self, expected: impl Into<String>) -> Self {
        self.expected = Some(expected.into());
        self
    }

    pub fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }

    pub fn continue_on_failure(mut self) -> Self {
        self.continue_on_failure = true;
        self
    }

    pub fn expectation(&self) -> String {
        self.expected
            .clone()
            .unwrap_or_else(|| self.action.default_expectation())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestScenario {
    #[serde(default)]
    pub id: ScenarioId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// The application under test: executable, arguments, working directory,
    /// environment, optional job limits.
    pub application: LaunchSpec,
    /// What must be true before the run, in words (recorded, not executed).
    #[serde(default)]
    pub preconditions: Vec<String>,
    pub steps: Vec<TestStep>,
    /// Log files collected and attached at the end of every run, pass or fail.
    #[serde(default)]
    pub log_globs: Vec<String>,
    #[serde(default = "default_step_timeout_ms")]
    pub default_step_timeout_ms: u64,
    /// The whole run is cut off after this long.
    #[serde(default = "default_overall_timeout_ms")]
    pub overall_timeout_ms: u64,
}

impl TestScenario {
    pub fn new(name: impl Into<String>, application: LaunchSpec) -> Self {
        Self {
            id: ScenarioId::new(),
            name: name.into(),
            description: String::new(),
            project_id: None,
            application,
            preconditions: Vec::new(),
            steps: Vec::new(),
            log_globs: Vec::new(),
            default_step_timeout_ms: default_step_timeout_ms(),
            overall_timeout_ms: default_overall_timeout_ms(),
        }
    }

    pub fn step(mut self, step: TestStep) -> Self {
        self.steps.push(step);
        self
    }

    pub fn from_json(json: &str) -> Result<Self> {
        let scenario: Self = serde_json::from_str(json)
            .map_err(|e| WinTestError::Invalid(format!("scenario JSON: {e}")))?;
        scenario.validate()?;
        Ok(scenario)
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Structural checks that do not need the application: catches authoring
    /// mistakes before anything is launched.
    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| {
            Err(WinTestError::Invalid(format!(
                "scenario {:?}: {m}",
                self.name
            )))
        };
        if self.name.trim().is_empty() {
            return bad("the name is empty".into());
        }
        if self.application.program.as_os_str().is_empty() {
            return bad("no application program is given".into());
        }
        if self.steps.is_empty() {
            return bad("there are no steps".into());
        }
        if self.default_step_timeout_ms == 0 || self.overall_timeout_ms == 0 {
            return bad("timeouts must be greater than zero".into());
        }
        let mut launched = false;
        for (i, step) in self.steps.iter().enumerate() {
            let n = i + 1;
            if step.timeout_ms == Some(0) {
                return bad(format!("step {n} has a zero timeout"));
            }
            let needs_application = !matches!(
                step.action,
                StepAction::Launch
                    | StepAction::Wait { .. }
                    | StepAction::CollectLogs { .. }
                    | StepAction::AssertNoErrorsInLogs { .. }
            );
            if step.action == StepAction::Launch {
                if launched {
                    return bad(format!("step {n} launches the application a second time"));
                }
                launched = true;
            } else if needs_application && !launched {
                return bad(format!(
                    "step {n} ({}) needs the application, but no launch step precedes it",
                    step.name
                ));
            }
            if let StepAction::Measure {
                duration_ms,
                interval_ms,
                ..
            } = &step.action
                && (*duration_ms == 0 || *interval_ms == 0)
            {
                return bad(format!("step {n} measures for zero time"));
            }
            if let StepAction::CollectLogs { globs, .. }
            | StepAction::AssertNoErrorsInLogs { globs, .. } = &step.action
                && globs.is_empty()
                && self.log_globs.is_empty()
            {
                return bad(format!(
                    "step {n} reads logs, but neither the step nor the scenario names any log files"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(s: &str) -> Selector {
        Selector::parse(s).unwrap()
    }

    fn sample() -> TestScenario {
        TestScenario::new(
            "copy text",
            LaunchSpec::new("C:/apps/demo.exe").args(["--flag"]),
        )
        .step(TestStep::new("start", StepAction::Launch))
        .step(TestStep::new(
            "type",
            StepAction::SetValue {
                selector: sel("#101"),
                value: "hi".into(),
            },
        ))
        .step(
            TestStep::new(
                "press",
                StepAction::Invoke {
                    selector: sel("Button[name=Copy]"),
                },
            )
            .timeout_ms(1500),
        )
        .step(
            TestStep::new(
                "check",
                StepAction::AssertTextEquals {
                    selector: sel("#104"),
                    text: "hi".into(),
                },
            )
            .expecting("the label shows what was typed"),
        )
        .step(TestStep::new("bye", StepAction::Close { grace_ms: 1000 }))
    }

    #[test]
    fn scenarios_round_trip_through_json() {
        let s = sample();
        let json = s.to_json().unwrap();
        assert_eq!(TestScenario::from_json(&json).unwrap(), s);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["steps"][1]["action"], "set_value");
        assert_eq!(v["steps"][1]["selector"], "#101");
        assert_eq!(v["steps"][2]["timeout_ms"], 1500);
    }

    #[test]
    fn an_agent_can_author_a_minimal_scenario_by_hand() {
        let json = r##"{
            "name": "smoke",
            "application": { "program": "C:/apps/demo.exe" },
            "steps": [
                { "name": "start", "action": "launch" },
                { "name": "window", "action": "wait_for_window", "title_contains": "Demo" },
                { "name": "ok is there", "action": "assert_exists", "selector": "Button[name=OK]" },
                { "name": "measure", "action": "measure", "duration_ms": 500 },
                { "name": "close", "action": "close" }
            ]
        }"##;
        let s = TestScenario::from_json(json).unwrap();
        assert_eq!(s.steps.len(), 5);
        assert_eq!(s.default_step_timeout_ms, 5_000);
        assert_eq!(s.steps[4].action, StepAction::Close { grace_ms: 3_000 });
        assert_eq!(
            s.steps[3].action,
            StepAction::Measure {
                duration_ms: 500,
                interval_ms: 250,
                frame_time_log: None
            }
        );
    }

    #[test]
    fn validation_catches_authoring_mistakes() {
        let app = || LaunchSpec::new("x.exe");
        let invalid = |s: TestScenario| matches!(s.validate(), Err(WinTestError::Invalid(_)));
        assert!(invalid(TestScenario::new("empty", app())));
        assert!(invalid(
            TestScenario::new(" ", app()).step(TestStep::new("s", StepAction::Launch))
        ));
        assert!(invalid(
            TestScenario::new("no program", LaunchSpec::default())
                .step(TestStep::new("s", StepAction::Launch))
        ));
        assert!(invalid(TestScenario::new("ui before launch", app()).step(
            TestStep::new(
                "s",
                StepAction::Invoke {
                    selector: sel("#1")
                }
            )
        )));
        assert!(invalid(
            TestScenario::new("twice", app())
                .step(TestStep::new("a", StepAction::Launch))
                .step(TestStep::new("b", StepAction::Launch))
        ));
        assert!(invalid(
            TestScenario::new("no logs named", app())
                .step(TestStep::new("a", StepAction::Launch))
                .step(TestStep::new(
                    "b",
                    StepAction::AssertNoErrorsInLogs {
                        globs: vec![],
                        patterns: None
                    }
                ))
        ));
        assert!(invalid(
            TestScenario::new("zero timeout", app())
                .step(TestStep::new("a", StepAction::Launch).timeout_ms(0))
        ));
        // A malformed selector is rejected while parsing the JSON.
        let bad_selector = r#"{"name":"x","application":{"program":"x.exe"},"steps":[{"name":"a","action":"launch"},{"name":"b","action":"invoke","selector":"[oops"}]}"#;
        assert!(invalid_json(bad_selector));
        assert!(sample().validate().is_ok());
    }

    fn invalid_json(json: &str) -> bool {
        matches!(TestScenario::from_json(json), Err(WinTestError::Invalid(_)))
    }

    #[test]
    fn expectations_default_to_a_description_of_the_action() {
        let s = sample();
        assert_eq!(s.steps[3].expectation(), "the label shows what was typed");
        assert_eq!(
            s.steps[2].expectation(),
            "element Button[name=Copy] can be invoked"
        );
        assert_eq!(
            s.steps[1].action.describe(),
            "Enter \"hi\" into element #101"
        );
    }
}
