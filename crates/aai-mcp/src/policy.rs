//! The user's policy for external tools.
//!
//! Policy is decided by the user. Nothing a server says about its own tools
//! (annotations such as `readOnlyHint`) changes it; those hints are kept for
//! display only.

use aai_core::RiskLevel;
use serde::{Deserialize, Serialize};

/// What a tool can affect, as judged by the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideEffectClass {
    /// Not yet judged; treated as the most cautious class.
    #[default]
    Unknown,
    /// Observes only.
    ReadOnly,
    /// Changes state on this machine.
    LocalWrite,
    /// Changes state in an outside system (issues, messages, purchases).
    ExternalWrite,
    /// Deletes or overwrites in a way that is hard to undo.
    Destructive,
}

/// Policy applied to a server's tools when they are first discovered. New
/// tools are always disabled, whatever these defaults say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPolicyDefaults {
    pub risk: RiskLevel,
    pub side_effect: SideEffectClass,
    pub requires_approval: bool,
}

impl Default for ToolPolicyDefaults {
    fn default() -> Self {
        Self {
            risk: RiskLevel::High,
            side_effect: SideEffectClass::Unknown,
            requires_approval: true,
        }
    }
}

/// The user's policy for one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPolicy {
    pub enabled: bool,
    pub risk: RiskLevel,
    pub side_effect: SideEffectClass,
    /// Every call must carry a human approval bound to its arguments.
    pub requires_approval: bool,
}

impl ToolPolicy {
    /// Policy of a newly discovered tool: disabled, with the server's defaults.
    pub fn for_new_tool(defaults: ToolPolicyDefaults) -> Self {
        Self {
            enabled: false,
            risk: defaults.risk,
            side_effect: defaults.side_effect,
            requires_approval: defaults.requires_approval,
        }
    }
}

/// Changes to a tool's policy; `None` leaves a field as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPolicyPatch {
    pub enabled: Option<bool>,
    pub risk: Option<RiskLevel>,
    pub side_effect: Option<SideEffectClass>,
    pub requires_approval: Option<bool>,
}

/// Where a tool stands in the review process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    /// Never reviewed by the user.
    PendingReview,
    /// The current definition is the one the user approved.
    Approved,
    /// The server changed the definition after approval (possible rug pull).
    DefinitionChanged,
}

/// Hints a server gave about its own tool. Untrusted: shown to the user while
/// reviewing, never used to decide anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerHints {
    pub read_only: Option<bool>,
    pub destructive: Option<bool>,
    pub idempotent: Option<bool>,
    pub open_world: Option<bool>,
}

impl ServerHints {
    pub fn from_annotations(annotations: Option<&serde_json::Value>) -> Self {
        let flag = |key: &str| {
            annotations
                .and_then(|a| a.get(key))
                .and_then(serde_json::Value::as_bool)
        };
        Self {
            read_only: flag("readOnlyHint"),
            destructive: flag("destructiveHint"),
            idempotent: flag("idempotentHint"),
            open_world: flag("openWorldHint"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tools_are_disabled_high_risk_and_need_approval() {
        let policy = ToolPolicy::for_new_tool(ToolPolicyDefaults::default());
        assert!(!policy.enabled);
        assert_eq!(policy.risk, RiskLevel::High);
        assert!(policy.requires_approval);
        assert_eq!(policy.side_effect, SideEffectClass::Unknown);
    }

    #[test]
    fn defaults_cannot_enable_a_new_tool() {
        let lenient = ToolPolicyDefaults {
            risk: RiskLevel::Low,
            side_effect: SideEffectClass::ReadOnly,
            requires_approval: false,
        };
        assert!(!ToolPolicy::for_new_tool(lenient).enabled);
    }

    #[test]
    fn hints_are_parsed_for_display() {
        let hints = ServerHints::from_annotations(Some(
            &serde_json::json!({"readOnlyHint": true, "destructiveHint": "yes"}),
        ));
        assert_eq!(hints.read_only, Some(true));
        assert_eq!(hints.destructive, None);
    }
}
