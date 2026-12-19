//! Hook for "the right model for the position": every fallback candidate
//! passes through a [`CandidateFilter`] before it can be chosen for an
//! employee. A staffing policy can reject weak models for senior roles.
//!
//! When the filter rejects every option that was otherwise usable, the router
//! answers with [`super::NoEligibleOption`] ("no eligible option, waiting for
//! the owner") instead of quietly using a model the filter refused.

use crate::selection::Candidate;
use aai_core::id::EmployeeId;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// The filter's verdict on one candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Eligibility {
    Eligible,
    NotEligible { reasons: Vec<String> },
}

/// Decides whether `employee` may work on `candidate`. Errors are not
/// swallowed: a filter that cannot decide returns `Err` and the choice fails.
#[async_trait]
pub trait CandidateFilter: Send + Sync {
    async fn check(
        &self,
        employee: EmployeeId,
        candidate: &Candidate,
    ) -> Result<Eligibility, String>;
}

/// The default: every candidate the router considers usable is eligible.
#[derive(Debug, Clone, Copy, Default)]
pub struct AllowAll;

#[async_trait]
impl CandidateFilter for AllowAll {
    async fn check(&self, _: EmployeeId, _: &Candidate) -> Result<Eligibility, String> {
        Ok(Eligibility::Eligible)
    }
}
