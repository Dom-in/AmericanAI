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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    /// Every action that changes anything needs human approval.
    AlwaysAsk,
    /// Low and medium run automatically; high and critical need approval.
    AskForHighRisk,
    /// Everything except critical runs automatically (within other limits).
    AllowWithinLimits,
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self::AskForHighRisk
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allow,
    RequireApproval,
    Deny,
}

impl ApprovalPolicy {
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
        for p in [ApprovalPolicy::AlwaysAsk, ApprovalPolicy::AskForHighRisk, ApprovalPolicy::AllowWithinLimits] {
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
