//! Risk levels and approval policies.
//!
//! These checks run in application code, outside any model. A model's output can
//! request an action, but whether that action runs is decided here.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    /// Read-only: reading docs, searching code, inspecting logs.
    Low,
    /// Reversible changes: editing workspace files, creating branches, builds.
    Medium,
    /// Hard to reverse or outward-facing: installs, deletes, publishing, spending.
    High,
    /// Never automatic: credential access changes, permission escalation, core changes.
    Critical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    /// Every action that changes anything needs human approval.
    AlwaysAsk,
    /// Low and medium run automatically; high and critical need approval.
    #[default]
    AskForHighRisk,
    /// Everything except critical runs automatically (within other limits).
    AllowWithinLimits,
}

/// What happens when tasks about to run in parallel on the same repository
/// are predicted to change the same files (FG-10). Coordination only, not a
/// security boundary: either way a run never deletes, moves or overwrites a
/// file another run holds a lease on without being told so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlapMode {
    /// Warn, and run the overlapping task only after the other one ends.
    #[default]
    Serialize,
    /// Warn, and run both at once.
    Warn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allow,
    RequireApproval,
    Deny,
}

impl ApprovalPolicy {
    /// The one of the two that asks a person more often.
    pub fn stricter(self, other: Self) -> Self {
        let rank = |p| match p {
            Self::AllowWithinLimits => 0,
            Self::AskForHighRisk => 1,
            Self::AlwaysAsk => 2,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }

    /// Decide what happens to an action of the given risk.
    ///
    /// `emergency_stop` overrides everything: while it is engaged nothing above
    /// `Low` runs, and even reads are held for approval so the user stays in control.
    pub fn decide(self, risk: RiskLevel, emergency_stop: bool) -> ApprovalDecision {
        if emergency_stop {
            return ApprovalDecision::Deny;
        }
        match (self, risk) {
            (_, RiskLevel::Critical) => ApprovalDecision::RequireApproval,
            (Self::AlwaysAsk, RiskLevel::Low) => ApprovalDecision::Allow,
            (Self::AlwaysAsk, _) => ApprovalDecision::RequireApproval,
            (Self::AskForHighRisk, RiskLevel::High) => ApprovalDecision::RequireApproval,
            (Self::AskForHighRisk, _) => ApprovalDecision::Allow,
            (Self::AllowWithinLimits, _) => ApprovalDecision::Allow,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ApprovalDecision::*;
    use RiskLevel::*;

    #[test]
    fn critical_always_needs_approval() {
        for p in [
            ApprovalPolicy::AlwaysAsk,
            ApprovalPolicy::AskForHighRisk,
            ApprovalPolicy::AllowWithinLimits,
        ] {
            assert_eq!(p.decide(Critical, false), RequireApproval);
        }
    }

    #[test]
    fn emergency_stop_denies_everything() {
        for r in [Low, Medium, High, Critical] {
            assert_eq!(ApprovalPolicy::AllowWithinLimits.decide(r, true), Deny);
        }
    }

    #[test]
    fn default_policy_asks_only_for_high_risk() {
        let p = ApprovalPolicy::default();
        assert_eq!(p.decide(Low, false), Allow);
        assert_eq!(p.decide(Medium, false), Allow);
        assert_eq!(p.decide(High, false), RequireApproval);
    }

    #[test]
    fn always_ask_allows_only_reads() {
        let p = ApprovalPolicy::AlwaysAsk;
        assert_eq!(p.decide(Low, false), Allow);
        assert_eq!(p.decide(Medium, false), RequireApproval);
    }
}
