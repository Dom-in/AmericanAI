//! The critique pass: a second model's findings about a valid plan, measured
//! against the fixed checklist in [`crate::prompts::CRITIQUE_CHECKLIST`].
//! Findings inform the reviewer; they never change a plan by themselves.

use crate::prompts::CRITIQUE_CHECKLIST;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    Info,
    Warning,
    Blocker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Accept,
    Revise,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    /// Id of the checklist item the finding belongs to.
    pub check: String,
    pub severity: FindingSeverity,
    #[serde(default)]
    pub task_keys: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Critique {
    #[serde(default)]
    pub findings: Vec<Finding>,
    pub verdict: Verdict,
}

impl Critique {
    pub fn blockers(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|f| f.severity == FindingSeverity::Blocker)
    }

    /// Shape errors beyond what the type system catches: unknown checklist
    /// ids, findings about tasks that do not exist, empty messages, and a
    /// verdict that contradicts the findings.
    pub(crate) fn problems(&self, task_keys: &[&str]) -> Vec<String> {
        let mut out = Vec::new();
        for (i, f) in self.findings.iter().enumerate() {
            if !CRITIQUE_CHECKLIST.iter().any(|(id, _)| *id == f.check) {
                out.push(format!(
                    "finding #{}: '{}' is not a checklist item",
                    i + 1,
                    f.check
                ));
            }
            if f.message.trim().is_empty() {
                out.push(format!("finding #{}: the message is empty", i + 1));
            }
            for k in &f.task_keys {
                if !task_keys.contains(&k.as_str()) {
                    out.push(format!(
                        "finding #{}: task '{k}' does not exist in the plan",
                        i + 1
                    ));
                }
            }
        }
        if self.verdict == Verdict::Accept && self.blockers().next().is_some() {
            out.push("verdict is \"accept\" although a finding is a blocker".to_string());
        }
        out
    }
}

/// What became of the critique pass for one revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CritiqueOutcome {
    /// The critique pass is switched off in the configuration.
    NotRequested,
    Completed {
        critique: Critique,
        /// Model id the provider reported.
        model: Option<String>,
    },
    /// The pass ran and produced nothing usable. The plan itself is
    /// unaffected: it had already passed validation.
    Unavailable { reason: String },
    /// The pass was not run for this revision to save a model call: the plan
    /// still has blocking open questions, so it is not the final draft yet.
    /// It runs on the revision that answers them.
    Skipped { reason: String },
}

impl CritiqueOutcome {
    pub fn critique(&self) -> Option<&Critique> {
        match self {
            CritiqueOutcome::Completed { critique, .. } => Some(critique),
            _ => None,
        }
    }
}
