//! Evidence checks: the rule that a task is complete only when proven complete.
//!
//! Pure functions over a task's spec and result; the service calls them as the
//! gate on the `Completed` transition and progress reporting uses them to tell
//! verified completions from unverified ones.

use crate::model::{TaskResult, TaskSpec};
use serde::{Deserialize, Serialize};

/// Why an acceptance criterion does not count as verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionProblem {
    /// Nothing in the result speaks to this criterion.
    NoEvidence,
    /// At least one piece of evidence for this criterion did not pass.
    /// Superseded evidence must be removed from the result, not outvoted.
    FailingEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnverifiedCriterion {
    pub index: usize,
    pub criterion: String,
    pub problem: CriterionProblem,
}

impl std::fmt::Display for UnverifiedCriterion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let why = match self.problem {
            CriterionProblem::NoEvidence => "no evidence",
            CriterionProblem::FailingEvidence => "failing evidence",
        };
        write!(f, "#{} \"{}\" ({why})", self.index, self.criterion)
    }
}

/// The acceptance criteria that are not yet proven. A criterion is verified
/// when it has at least one passing piece of evidence and none that failed.
pub fn unverified_criteria(
    spec: &TaskSpec,
    result: Option<&TaskResult>,
) -> Vec<UnverifiedCriterion> {
    spec.acceptance_criteria
        .iter()
        .enumerate()
        .filter_map(|(index, criterion)| {
            let mut passing = false;
            let mut failing = false;
            for e in result
                .iter()
                .flat_map(|r| r.evidence.iter())
                .filter(|e| e.criterion_index == Some(index))
            {
                if e.passed {
                    passing = true;
                } else {
                    failing = true;
                }
            }
            let problem = if failing {
                CriterionProblem::FailingEvidence
            } else if !passing {
                CriterionProblem::NoEvidence
            } else {
                return None;
            };
            Some(UnverifiedCriterion {
                index,
                criterion: criterion.clone(),
                problem,
            })
        })
        .collect()
}

/// Whether the outcome is backed by proof: every acceptance criterion is
/// verified, no evidence failed, and there is at least one passing piece of
/// evidence. A task without criteria and without evidence is *not* verified,
/// even though it is allowed to complete.
pub fn is_verified(spec: &TaskSpec, result: Option<&TaskResult>) -> bool {
    let Some(result) = result else { return false };
    result.evidence.iter().any(|e| e.passed)
        && result.evidence.iter().all(|e| e.passed)
        && unverified_criteria(spec, Some(result)).is_empty()
}

/// Structural problems that make a result unusable for this spec:
/// evidence pointing at criteria that do not exist.
pub fn result_shape_errors(spec: &TaskSpec, result: &TaskResult) -> Vec<String> {
    let n = spec.acceptance_criteria.len();
    result
        .evidence
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match e.criterion_index {
            Some(idx) if idx >= n => Some(format!(
                "evidence #{i} refers to acceptance criterion #{idx}, but the task has {n}"
            )),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Evidence, EvidenceKind};

    fn ev(idx: Option<usize>, passed: bool) -> Evidence {
        Evidence {
            criterion_index: idx,
            kind: EvidenceKind::Test,
            description: "t".into(),
            passed,
            verified_by: None,
            reference: None,
        }
    }

    fn spec(n: usize) -> TaskSpec {
        TaskSpec {
            acceptance_criteria: (0..n).map(|i| format!("criterion {i}")).collect(),
            ..Default::default()
        }
    }

    fn result(evidence: Vec<Evidence>) -> TaskResult {
        TaskResult {
            evidence,
            ..Default::default()
        }
    }

    #[test]
    fn missing_result_leaves_every_criterion_unverified() {
        let u = unverified_criteria(&spec(2), None);
        assert_eq!(u.len(), 2);
        assert!(u.iter().all(|c| c.problem == CriterionProblem::NoEvidence));
    }

    #[test]
    fn each_criterion_needs_its_own_passing_evidence() {
        let r = result(vec![ev(Some(0), true), ev(None, true)]);
        let u = unverified_criteria(&spec(2), Some(&r));
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].index, 1);
        assert_eq!(u[0].criterion, "criterion 1");
        assert!(!is_verified(&spec(2), Some(&r)));
    }

    #[test]
    fn failing_evidence_is_not_outvoted_by_passing_evidence() {
        let r = result(vec![ev(Some(0), true), ev(Some(0), false)]);
        let u = unverified_criteria(&spec(1), Some(&r));
        assert_eq!(u[0].problem, CriterionProblem::FailingEvidence);
    }

    #[test]
    fn fully_evidenced_task_is_verified() {
        let r = result(vec![ev(Some(0), true), ev(Some(1), true)]);
        assert!(unverified_criteria(&spec(2), Some(&r)).is_empty());
        assert!(is_verified(&spec(2), Some(&r)));
    }

    #[test]
    fn no_criteria_and_no_evidence_is_unverified() {
        assert!(!is_verified(&spec(0), None));
        assert!(!is_verified(&spec(0), Some(&result(vec![]))));
        assert!(is_verified(&spec(0), Some(&result(vec![ev(None, true)]))));
        assert!(!is_verified(
            &spec(0),
            Some(&result(vec![ev(None, true), ev(None, false)]))
        ));
    }

    #[test]
    fn out_of_range_evidence_is_reported() {
        let errs = result_shape_errors(
            &spec(1),
            &result(vec![ev(Some(0), true), ev(Some(3), true)]),
        );
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("#3"));
    }
}
