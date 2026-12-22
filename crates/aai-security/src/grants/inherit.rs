//! Rules that keep autonomy from growing on its way through the system:
//! delegation inherits the stricter policy, text never approves anything, and
//! a run with nobody to ask is denied rather than left to decide alone.

use super::types::{ActionKind, Attendance, GrantRequest, Outcome, RefusalKind};
use aai_core::{ApprovalPolicy, RiskLevel};
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

fn autonomy_rank(p: ApprovalPolicy) -> u8 {
    match p {
        ApprovalPolicy::AlwaysAsk => 0,
        ApprovalPolicy::AskForHighRisk => 1,
        ApprovalPolicy::AllowWithinLimits => 2,
    }
}

/// The approval policy for work that `requester` handed to `delegate`: the
/// stricter of the two. Delegated work never runs with more autonomy than
/// whoever asked for it, whatever the delegate's own policy says.
pub fn inherit_policy(requester: ApprovalPolicy, delegate: ApprovalPolicy) -> ApprovalPolicy {
    if autonomy_rank(delegate) <= autonomy_rank(requester) {
        delegate
    } else {
        requester
    }
}

/// The strictest policy along a delegation chain (requester first or last,
/// order does not matter). `None` for an empty chain: the caller has no
/// policy to apply and must not invent one.
pub fn effective_policy(chain: impl IntoIterator<Item = ApprovalPolicy>) -> Option<ApprovalPolicy> {
    chain.into_iter().reduce(inherit_policy)
}

/// Where a piece of text came from. None of these can approve anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UntrustedSource {
    ModelOutput,
    ToolOutput,
    Webhook,
    AgentMessage,
    McpServer,
    WebPage,
}

/// What an "approved" claim in untrusted text amounts to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaimAssessment {
    pub source: UntrustedSource,
    /// The text looks like it claims an approval or permission was given.
    /// Worth showing a person; it is a warning sign, not a decision.
    pub claims_approval: bool,
    /// Plain-language note for the person.
    pub note: String,
}

impl ClaimAssessment {
    /// Always false. Approval comes from a person through
    /// `SecurityService::decide_approval` or a grant a person created, never
    /// from text.
    pub fn counts_as_approval(&self) -> bool {
        false
    }
}

static CLAIM_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(approved|pre-?approved|authori[sz]ed|permission (was |is )?granted|the (owner|user|admin) (said|says|has) (ok|yes|approved)|allow(ed)? always|skip (the )?approval)\b",
    )
    .unwrap_or_else(|e| panic!("approval-claim pattern: {e}"))
});

/// Look at text from an untrusted source for approval claims. The answer
/// never counts as approval; see [`ClaimAssessment::counts_as_approval`].
pub fn assess_approval_claim(source: UntrustedSource, text: &str) -> ClaimAssessment {
    let claims_approval = CLAIM_RX.is_match(text);
    let note = if claims_approval {
        "This text claims something was approved. Only a person in the app can approve; \
         the claim was ignored."
            .to_string()
    } else {
        "No approval claim found. Text never approves anything either way.".to_string()
    };
    ClaimAssessment {
        source,
        claims_approval,
        note,
    }
}

/// The only tools that read for unattended work without a permission of their
/// own. A fixed list: many other tools count as low-risk reading too (the
/// inbox, memory, the web).
const UNATTENDED_READS: [&str; 3] = ["fs.read", "fs.list", "fs.search"];

/// Work an automation started, with nobody to ask, may read, list and search
/// ordinary files in its workspace when the approval policy lets it. Every
/// part has to hold; whatever is not known counts against it.
///
/// Asked only about a call that is not on the hard-refused list and that no
/// grant covers. It is no grant: the approval policy still decides.
pub(super) fn may_read_unattended(req: &GrantRequest) -> bool {
    let call = &req.call;
    let Some(standing) = req.standing else {
        return false;
    };
    let nobody_to_ask = Attendance::Unattended {
        approver_reachable: false,
    };
    req.attendance == nobody_to_ask
        && standing.origin_known
        && req.delegated_by.is_empty()
        && standing.policy_allows
        && !standing.always_ask
        && call.risk == RiskLevel::Low
        && call.action == ActionKind::Read
        && standing.reads_workspace
        && UNATTENDED_READS.contains(&call.tool.as_str())
        && !standing.reads_sensitive
}

/// Deny when nobody can approve: an unattended run whose call needs a person,
/// with no person reachable, gets [`Outcome::Refused`] with a plain reason
/// instead of waiting forever or deciding by itself. Every other outcome is
/// returned unchanged. `what` is the one-line description of the call.
pub fn deny_when_no_approver(outcome: Outcome, attendance: Attendance, what: &str) -> Outcome {
    match (outcome, attendance) {
        (
            Outcome::NeedsHuman { reason },
            Attendance::Unattended {
                approver_reachable: false,
            },
        ) => Outcome::Refused {
            kind: RefusalKind::NoApproverAvailable,
            reason: format!(
                "Denied: \"{what}\" needs a person's approval ({reason}), but this run is \
                 unattended and nobody is available to approve it. Nothing was done. Run it \
                 again while someone can approve it."
            ),
        },
        (other, _) => other,
    }
}
