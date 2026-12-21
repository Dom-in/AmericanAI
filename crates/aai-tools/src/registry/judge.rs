//! The gatekeeper's decision about one vetted call.
//!
//! There is one place that decides, [`ToolRegistry::judge`], and two askers:
//! [`ToolRegistry::invoke`] acts on the answer, and [`ToolRegistry::preview`]
//! only tells it, so a screen that says what an employee may do without
//! asking cannot drift from what is enforced.

use super::attempt::Attempt;
use super::grant_gate::{self, GrantStep};
use super::{ToolRegistry, Vetted, net_gate};
use crate::audit::AuditDecision;
use crate::context::ToolContext;
use crate::error::ToolError;
use crate::grants::GrantAction;
use crate::outgoing::Found;
use aai_core::{ApprovalDecision, RiskLevel};
use serde_json::Value;

/// Why the gatekeeper asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    /// The call runs if it may: using a grant is counted and audited.
    Act,
    /// Somebody wants to know. Nothing is used, counted or audited.
    Look,
}

/// What happens to a vetted call.
pub(super) enum Step {
    Run {
        /// The grant that covers it, when the policy alone would have asked
        /// or a grant was found first.
        grant_id: Option<String>,
    },
    Hold {
        /// For the approval card.
        note: Option<String>,
        /// Held by the destructive-command guard, whatever the policy says.
        destructive: bool,
    },
    /// It would send out a secret: a person sees it first, or nobody can and
    /// it is refused.
    HoldSecret(Box<Found>),
    Refuse {
        decision: AuditDecision,
        error: ToolError,
        /// The host is outside the run's package network limit.
        network: bool,
    },
}

fn refused(decision: AuditDecision, error: ToolError) -> Step {
    Step::Refuse {
        decision,
        error,
        network: false,
    }
}

/// What would happen to a call, for a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub answer: PreviewAnswer,
    /// The call's risk, once it is known.
    pub risk: Option<RiskLevel>,
    /// What the call does, once the tool is known.
    pub action: Option<GrantAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewAnswer {
    /// It runs without asking, under this grant if one covers it.
    Alone { grant_id: Option<String> },
    /// It waits for a person.
    Asks {
        why: AskReason,
        note: Option<String>,
    },
    /// It is refused; nobody is asked.
    Never {
        decision: AuditDecision,
        error: String,
        /// The permission the employee would need, if that is why.
        missing: Option<String>,
    },
}

/// Why a person is asked. The first that applies, strictest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskReason {
    /// The destructive-command guard: every time, whatever the settings.
    Destructive,
    /// Critical risk or a deletion the policy holds: every time, no grant
    /// can cover it.
    EveryTime,
    /// The tool itself demands a person.
    Tool,
    /// The company's approval policy.
    Policy,
    /// Something in front of the policy (a job's "ask me first" list, the
    /// network limit of a package).
    Other,
}

impl ToolRegistry {
    /// Decide a vetted call. `risk` is the higher of the tool's and the
    /// call's. The order is part of the rules: the policy and the emergency
    /// stop deny first; a secret that would leave this computer is held next;
    /// destructive calls always wait for a person; hosts
    /// outside a package's network limit are not covered by grants; then
    /// grants; then the policy.
    pub(super) async fn judge(
        &self,
        ctx: &ToolContext,
        vetted: &Vetted,
        risk: RiskLevel,
        args: &Value,
        purpose: Purpose,
    ) -> Step {
        // The tool's own demand for a person can only tighten the policy.
        let decision = match ctx.approval_policy.decide(risk, ctx.emergency_stopped()) {
            ApprovalDecision::Deny => ApprovalDecision::Deny,
            // Destructive calls always ask, whatever the policy allows.
            _ if vetted.destructive.is_some() => ApprovalDecision::RequireApproval,
            ApprovalDecision::Allow if vetted.requires_approval => {
                ApprovalDecision::RequireApproval
            }
            other => other,
        };
        if matches!(decision, ApprovalDecision::Deny) {
            let reason = if ctx.emergency_stopped() {
                "emergency stop is engaged; no tools may run until it is lifted".to_string()
            } else {
                format!("the approval policy does not permit {risk:?}-risk actions")
            };
            return refused(AuditDecision::DeniedPolicy, ToolError::PolicyDenied(reason));
        }

        // What leaves this computer must not carry a credential unseen,
        // whatever the policy, the guard and the grants say. It depends on
        // what is really sent, such as the commits of a push, so somebody who
        // only wants to know has nothing to check yet: the screen says beside
        // its list that such a call waits.
        if purpose == Purpose::Act {
            match self.check_outgoing(ctx, vetted, args).await {
                Ok(None) => {}
                Ok(Some(found)) => return Step::HoldSecret(Box::new(found)),
                Err(error) => return refused(AuditDecision::DeniedPolicy, error),
            }
        }

        // Destructive calls always wait for a person, before the network
        // allowlist and before grants or install pre-approvals are asked: no
        // grant can let one run unseen.
        if let Some(d) = &vetted.destructive {
            if let Some(error) = grant_gate::hard_refused(ctx, vetted, risk, args) {
                return refused(AuditDecision::DeniedPolicy, error);
            }
            // A call outside the network allowlist says so on the same card.
            let note = match net_gate::undeclared(ctx, vetted, args) {
                Some(network) => format!("{}\n{network}", d.card_text()),
                None => d.card_text(),
            };
            return Step::Hold {
                note: Some(note),
                destructive: true,
            };
        }

        // The network allowlist of the run's third-party packages: checked in
        // code, before grants, which never widen it. A person can approve the
        // one call; with nobody to ask it is refused.
        if let Some(error) = net_gate::undeclared(ctx, vetted, args) {
            if let Some(hard) = grant_gate::hard_refused(ctx, vetted, risk, args) {
                return refused(AuditDecision::DeniedPolicy, hard);
            }
            if net_gate::person_can_answer(ctx) {
                return Step::Hold {
                    note: Some(error.to_string()),
                    destructive: false,
                };
            }
            return Step::Refuse {
                decision: AuditDecision::DeniedPermission,
                error,
                network: true,
            };
        }

        // Standing and run grants: checked in code, after vetting, never
        // when the policy or the emergency stop denies.
        let step = self
            .consult_grants(ctx, vetted, risk, args, decision, purpose)
            .await;
        match step {
            GrantStep::Run { grant_id } => Step::Run {
                grant_id: Some(grant_id),
            },
            GrantStep::Refuse(error) => refused(AuditDecision::DeniedPolicy, error),
            GrantStep::Hold { note } => Step::Hold {
                note: Some(note),
                destructive: false,
            },
            GrantStep::Policy { note } => match decision {
                ApprovalDecision::RequireApproval => Step::Hold {
                    note,
                    destructive: false,
                },
                _ => Step::Run { grant_id: None },
            },
        }
    }

    /// What [`Self::invoke`] would do with this call now, for a screen. The
    /// same checks in the same order; nothing runs, no approval is requested,
    /// no grant is used and nothing is written to the audit log. The
    /// answer allows nothing: the call is decided again when it is made.
    pub async fn preview(&self, ctx: &ToolContext, tool: &str, args: &Value) -> Preview {
        let mut attempt = Attempt::new(ctx, tool, args);
        let action = self
            .get(tool)
            .map(|t| GrantAction::for_tool(t.descriptor()));
        let vetted = match self.vet(ctx, tool, args, &mut attempt) {
            Ok(v) => v,
            Err((decision, error)) => {
                return Preview {
                    answer: never(decision, error),
                    risk: None,
                    action,
                };
            }
        };
        let risk = vetted.assessment.risk.max(vetted.tool.descriptor().risk);
        let answer = match self.judge(ctx, &vetted, risk, args, Purpose::Look).await {
            Step::Run { grant_id } => PreviewAnswer::Alone { grant_id },
            Step::Hold { note, destructive } => {
                let policy = ctx.approval_policy.decide(risk, false);
                let why = if destructive {
                    AskReason::Destructive
                } else if risk == RiskLevel::Critical {
                    AskReason::EveryTime
                } else if vetted.requires_approval {
                    AskReason::Tool
                } else if policy != ApprovalDecision::RequireApproval {
                    AskReason::Other
                } else if action == Some(GrantAction::Delete) {
                    AskReason::EveryTime
                } else {
                    AskReason::Policy
                };
                PreviewAnswer::Asks { why, note }
            }
            Step::HoldSecret(found) => PreviewAnswer::Asks {
                why: AskReason::EveryTime,
                note: Some(found.hold.sentence()),
            },
            Step::Refuse {
                decision, error, ..
            } => never(decision, error),
        };
        Preview {
            answer,
            risk: Some(risk),
            action,
        }
    }
}

fn never(decision: AuditDecision, error: ToolError) -> PreviewAnswer {
    let missing = match &error {
        ToolError::PermissionDenied { permission, .. }
        | ToolError::SensitivePath { permission, .. } => Some(permission.clone()),
        _ => None,
    };
    PreviewAnswer::Never {
        decision,
        error: error.to_string(),
        missing,
    }
}
