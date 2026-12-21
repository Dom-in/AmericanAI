//! What a notification is about, and how each kind is classed.

use serde::{Deserialize, Serialize};

/// The kinds of event the policy knows about. Every source (comms
/// notifications, the digest's attention items, budget incidents, the
/// checkup's missing tools, the emergency stop) is mapped onto these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifyKind {
    // Waiting on the owner.
    ToolApproval,
    /// An automation run is held at a step until the owner answers.
    AutomationApproval,
    Question,
    PlanDecision,
    Review,
    AssistantProposal,
    InboxMessage,
    // Something broke.
    RunFailed,
    RunBlocked,
    RunStalled,
    TaskFailed,
    TaskBlocked,
    BudgetIncident,
    MissingTool,
    UsageLimit,
    AccountProblem,
    // Critical.
    EmergencyStop,
    AllAccountsAuthFailed,
    // Good news, off by default.
    TaskCompleted,
    MilestoneReached,
    // Chatty: never a toast, whatever the preferences say.
    AgentResumed,
    ProviderSwitched,
    Progress,
    SystemNotice,
}

/// How a kind is treated by the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KindClass {
    /// Work is stopped until the owner acts.
    WaitingOnYou,
    /// Something failed or is stuck.
    Problem,
    /// May bypass quiet hours (only if the owner enabled that), and is
    /// never coalesced or rate limited.
    Critical,
    /// Nice to know; off by default.
    Info,
    /// Low-value churn. Never toasts.
    Chatty,
}

impl NotifyKind {
    pub const ALL: [NotifyKind; 24] = [
        Self::ToolApproval,
        Self::AutomationApproval,
        Self::Question,
        Self::PlanDecision,
        Self::Review,
        Self::AssistantProposal,
        Self::InboxMessage,
        Self::RunFailed,
        Self::RunBlocked,
        Self::RunStalled,
        Self::TaskFailed,
        Self::TaskBlocked,
        Self::BudgetIncident,
        Self::MissingTool,
        Self::UsageLimit,
        Self::AccountProblem,
        Self::EmergencyStop,
        Self::AllAccountsAuthFailed,
        Self::TaskCompleted,
        Self::MilestoneReached,
        Self::AgentResumed,
        Self::ProviderSwitched,
        Self::Progress,
        Self::SystemNotice,
    ];

    pub fn class(self) -> KindClass {
        use NotifyKind::*;
        match self {
            ToolApproval | AutomationApproval | Question | PlanDecision | Review
            | AssistantProposal | InboxMessage => KindClass::WaitingOnYou,
            RunFailed | RunBlocked | RunStalled | TaskFailed | TaskBlocked | BudgetIncident
            | MissingTool | UsageLimit | AccountProblem => KindClass::Problem,
            EmergencyStop | AllAccountsAuthFailed => KindClass::Critical,
            TaskCompleted | MilestoneReached => KindClass::Info,
            AgentResumed | ProviderSwitched | Progress | SystemNotice => KindClass::Chatty,
        }
    }

    pub fn is_critical(self) -> bool {
        self.class() == KindClass::Critical
    }

    pub fn is_chatty(self) -> bool {
        self.class() == KindClass::Chatty
    }

    /// The owner has to decide or answer before work goes on: a held tool
    /// call, an employee's question, a plan awaiting approval or answers
    /// (clarifications), a message addressed to the owner. These are the items stale reminders cover.
    pub fn needs_decision(self) -> bool {
        matches!(
            self,
            Self::ToolApproval | Self::Question | Self::PlanDecision | Self::InboxMessage
        )
    }

    /// An approval the owner gives or refuses: a held tool call, an
    /// automation held at a step, a plan awaiting approval. The owner can let
    /// these through quiet hours
    /// ([`crate::NotifyPrefs::approvals_bypass_quiet_hours`]).
    pub fn is_approval(self) -> bool {
        matches!(
            self,
            Self::ToolApproval | Self::AutomationApproval | Self::PlanDecision
        )
    }

    /// Always notified at once, whatever the focus mode: decisions, budget
    /// stops and critical items (the emergency stop and its failures, every
    /// account failing to sign in). Everything else may be batched.
    pub fn is_urgent(self) -> bool {
        self.needs_decision() || self.is_critical() || self == Self::BudgetIncident
    }

    /// The fixed title of a single-item toast.
    pub fn label(self) -> &'static str {
        use NotifyKind::*;
        match self {
            ToolApproval => "Approval needed",
            AutomationApproval => "Automation needs your answer",
            Question => "An employee has a question",
            PlanDecision => "Plan needs a decision",
            Review => "Work ready for review",
            AssistantProposal => "Assistant proposal",
            InboxMessage => "New message",
            RunFailed => "Run failed",
            RunBlocked => "Run blocked",
            RunStalled => "Run stalled",
            TaskFailed => "Task failed",
            TaskBlocked => "Task blocked",
            BudgetIncident => "Budget limit hit",
            MissingTool => "Missing tool",
            UsageLimit => "Usage limit reached",
            AccountProblem => "Account problem",
            EmergencyStop => "Emergency stop triggered",
            AllAccountsAuthFailed => "All accounts failed to sign in",
            TaskCompleted => "Task completed",
            MilestoneReached => "Milestone reached",
            AgentResumed => "Agent resumed",
            ProviderSwitched => "Provider switched",
            Progress => "Progress",
            SystemNotice => "Notice",
        }
    }

    /// The phrase after a count: "3 approvals waiting", "2 runs failed".
    pub fn plural(self) -> &'static str {
        use NotifyKind::*;
        match self {
            ToolApproval => "approvals waiting",
            AutomationApproval => "automations waiting for you",
            Question => "questions waiting",
            PlanDecision => "plans need a decision",
            Review => "reviews waiting",
            AssistantProposal => "assistant proposals",
            InboxMessage => "new messages",
            RunFailed => "runs failed",
            RunBlocked => "runs blocked",
            RunStalled => "runs stalled",
            TaskFailed => "tasks failed",
            TaskBlocked => "tasks blocked",
            BudgetIncident => "budget limits hit",
            MissingTool => "tools missing",
            UsageLimit => "usage limits reached",
            AccountProblem => "account problems",
            EmergencyStop => "emergency stops",
            AllAccountsAuthFailed => "sign-in failures",
            TaskCompleted => "tasks completed",
            MilestoneReached => "milestones reached",
            AgentResumed => "agents resumed",
            ProviderSwitched => "provider switches",
            Progress => "progress updates",
            SystemNotice => "notices",
        }
    }

    /// The phrase after a count of one: "1 approval waiting".
    pub fn singular(self) -> &'static str {
        use NotifyKind::*;
        match self {
            ToolApproval => "approval waiting",
            AutomationApproval => "automation waiting for you",
            Question => "question waiting",
            PlanDecision => "plan needs a decision",
            Review => "review waiting",
            AssistantProposal => "assistant proposal",
            InboxMessage => "new message",
            RunFailed => "run failed",
            RunBlocked => "run blocked",
            RunStalled => "run stalled",
            TaskFailed => "task failed",
            TaskBlocked => "task blocked",
            BudgetIncident => "budget limit hit",
            MissingTool => "tool missing",
            UsageLimit => "usage limit reached",
            AccountProblem => "account problem",
            EmergencyStop => "emergency stop",
            AllAccountsAuthFailed => "sign-in failure",
            TaskCompleted => "task completed",
            MilestoneReached => "milestone reached",
            AgentResumed => "agent resumed",
            ProviderSwitched => "provider switch",
            Progress => "progress update",
            SystemNotice => "notice",
        }
    }

    /// "1 approval waiting", "3 approvals waiting".
    pub fn count_phrase(self, n: u32) -> String {
        if n == 1 {
            format!("1 {}", self.singular())
        } else {
            format!("{n} {}", self.plural())
        }
    }

    /// The body used when an item has no usable title.
    pub fn hint(self) -> &'static str {
        use KindClass::*;
        match self.class() {
            WaitingOnYou => "Open AmericanAI to decide.",
            Problem => "Open AmericanAI to see what went wrong.",
            Critical => "Open AmericanAI now.",
            Info | Chatty => "Open AmericanAI for details.",
        }
    }

    /// Maps an `aai_comms::NotificationKind` (its `as_str` spelling).
    ///
    /// `critical_issue` maps to [`NotifyKind::AccountProblem`]: comms raises
    /// it for unavailable accounts and for the emergency stop alike, so the
    /// app should map `EventKind::EmergencyStop` to
    /// [`NotifyKind::EmergencyStop`] itself rather than through this.
    pub fn from_comms_kind(kind: &str) -> Option<Self> {
        use NotifyKind::*;
        Some(match kind {
            "task_completed" => TaskCompleted,
            "milestone_reached" => MilestoneReached,
            "agent_blocked" => RunBlocked,
            "agent_failed" => RunFailed,
            "approval_needed" => ToolApproval,
            "usage_limit_reached" => UsageLimit,
            "agent_switched_provider" => ProviderSwitched,
            "agent_resumed" => AgentResumed,
            "department_behind" => Progress,
            "critical_issue" => AccountProblem,
            "system_notice" => SystemNotice,
            _ => return None,
        })
    }

    /// Maps an `aai_digest::AttentionKind` (its serde spelling). The digest's
    /// `notification` kind returns `None`: those come through comms.
    pub fn from_attention_kind(kind: &str) -> Option<Self> {
        use NotifyKind::*;
        Some(match kind {
            "tool_approval" => ToolApproval,
            "automation_approval" => AutomationApproval,
            "question" => Question,
            "plan_decision" => PlanDecision,
            "assistant_proposal" => AssistantProposal,
            "inbox_message" => InboxMessage,
            "review" => Review,
            "run_failed" => RunFailed,
            "run_blocked" | "run_waiting_for_resources" => RunBlocked,
            "run_stalled" => RunStalled,
            "task_blocked" => TaskBlocked,
            "task_failed" => TaskFailed,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_lists_every_kind_once() {
        let mut seen = std::collections::BTreeSet::new();
        for k in NotifyKind::ALL {
            assert!(seen.insert(k), "{k:?} listed twice");
            assert!(!k.label().is_empty() && !k.plural().is_empty());
        }
        assert_eq!(seen.len(), NotifyKind::ALL.len());
    }

    #[test]
    fn mappings_cover_the_sources() {
        for s in [
            "task_completed",
            "milestone_reached",
            "agent_blocked",
            "agent_failed",
            "approval_needed",
            "usage_limit_reached",
            "agent_switched_provider",
            "agent_resumed",
            "department_behind",
            "critical_issue",
            "system_notice",
        ] {
            assert!(NotifyKind::from_comms_kind(s).is_some(), "{s}");
        }
        assert_eq!(
            NotifyKind::from_attention_kind("run_waiting_for_resources"),
            Some(NotifyKind::RunBlocked)
        );
        assert_eq!(
            NotifyKind::from_attention_kind("question"),
            Some(NotifyKind::Question)
        );
        assert_eq!(NotifyKind::from_attention_kind("notification"), None);
        assert_eq!(NotifyKind::from_comms_kind("nonsense"), None);
    }
}
