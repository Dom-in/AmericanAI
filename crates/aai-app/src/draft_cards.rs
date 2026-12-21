//! Draft cards: changing the outgoing text of a held call while approving it.
//!
//! A pull request description, a comment or a message often needs two words
//! fixed, not a refusal. The owner edits the text on the approval card and
//! approves; that approval covers exactly the edited text.
//!
//! * Only arguments the tool declares as outgoing text can change
//!   ([`aai_tools::Tool::outgoing_text`]), never where the text goes.
//! * The edited call is checked again like a new one
//!   ([`aai_tools::ToolRegistry::recheck_edited`]): the employee's current
//!   permissions, the schema, the risk, the company's policy, the hard-refused
//!   list and the emergency stop. If it is refused, nothing is decided and the
//!   request keeps waiting.
//! * The decision then takes the usual path: `aai-security` authorises the
//!   human for the edited call's risk and records it, with the digests before
//!   and after, and the call runs once. The employee is told what was used.
//! * What the employee had written is kept (`tool_approval_edits`).
//!
//! Nothing here is registered as a tool, so an agent cannot reach it.

use crate::AppCore;
use crate::review_inbox::{SeenStore, approval_key};
use crate::work::ApprovalOutcome;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, ApproverRequirement, HeldAction, Resource, Verdict};
use aai_tools::{
    ApprovalId, ApprovalRequest, ApprovalStatus, DraftField, EditedCall, ToolError, ToolResult,
    args_digest, draft_fields,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most requests asked about in one [`AppCore::draft_edits`] call.
const MAX_EDITS: usize = 100;
/// How much of an edited text the employee is shown again.
const MAX_ECHO_CHARS: usize = 4_000;

/// The text of a held call that the owner may change before it is sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftCard {
    pub approval_id: ApprovalId,
    /// Digest of the request as shown. Pass it back when approving.
    pub digest: String,
    /// Empty when the call has no outgoing text, or is already decided.
    pub fields: Vec<DraftField>,
}

/// The owner's decision: approve, with these texts in place.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DraftApproval {
    /// [`DraftCard::digest`] of what was on screen.
    pub digest: String,
    /// New text by argument name; arguments left out stay as they are.
    pub texts: BTreeMap<String, String>,
    /// The review inbox's fingerprint, when decided there.
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// One text before and after.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TextChange {
    pub name: String,
    pub before: String,
    pub after: String,
}

/// What the owner changed in a request that was approved.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftEdit {
    pub approval_id: ApprovalId,
    pub edited_at: DateTime<Utc>,
    pub changes: Vec<TextChange>,
}

impl AppCore {
    /// The editable text of a held call.
    pub async fn draft_card(&self, actor: &Actor, id: ApprovalId) -> CoreResult<DraftCard> {
        let request = self.held_request(id).await?;
        self.security
            .require(actor, Action::ApprovalView, &approval_resource(&request))
            .await?;
        let fields = match self.tools.get(&request.tool) {
            // A call held because of a secret is stored without it: it goes
            // out as it is, or not at all.
            Some(tool)
                if request.status == ApprovalStatus::Pending && request.outgoing.is_none() =>
            {
                draft_fields(tool.as_ref(), &request.arguments)
            }
            _ => Vec::new(),
        };
        Ok(DraftCard {
            approval_id: id,
            digest: request.args_digest,
            fields,
        })
    }

    /// Text before and after for those of `ids` that were edited. Requests of
    /// companies the actor may not see are left out.
    pub async fn draft_edits(
        &self,
        actor: &Actor,
        ids: &[ApprovalId],
    ) -> CoreResult<Vec<DraftEdit>> {
        if ids.len() > MAX_EDITS {
            return Err(CoreError::Invalid(format!(
                "at most {MAX_EDITS} requests at a time"
            )));
        }
        let mut out = Vec::new();
        for id in ids {
            let Some(edit) = self.tools.approvals().edit_of(*id).await? else {
                continue;
            };
            let request = self.held_request(*id).await?;
            let visible = self
                .security
                .authorize(actor, Action::ApprovalView, &approval_resource(&request))
                .await?
                .is_allowed();
            if !visible {
                continue;
            }
            let text = |args: &serde_json::Value, name: &str| {
                args[name].as_str().unwrap_or_default().to_string()
            };
            out.push(DraftEdit {
                approval_id: *id,
                edited_at: edit.edited_at,
                changes: edit
                    .fields
                    .iter()
                    .map(|name| TextChange {
                        name: name.clone(),
                        before: text(&edit.original_arguments, name),
                        after: text(&request.arguments, name),
                    })
                    .collect(),
            });
        }
        Ok(out)
    }

    /// Approve a held call with edited text and run it once. Human only,
    /// checked like [`AppCore::approve_tool_call`]. Refused, with the request
    /// still waiting, when the request is not the one shown, when the edit
    /// touches anything but outgoing text, or when the edited call would not
    /// be allowed.
    pub async fn approve_with_edits(
        &self,
        actor: &Actor,
        id: ApprovalId,
        approval: DraftApproval,
    ) -> CoreResult<ApprovalOutcome> {
        self.ensure_running()?;
        let request = self.held_request(id).await?;
        self.security
            .require(actor, Action::ApprovalView, &approval_resource(&request))
            .await?;
        if request.status != ApprovalStatus::Pending {
            return Err(CoreError::Conflict(
                "this request was already decided".into(),
            ));
        }
        self.refuse_left_requester(&request).await?;
        let key = approval_key(id);
        let current = match &approval.fingerprint {
            Some(seen) => self.review_inbox_fingerprint(&key).await? == *seen,
            None => true,
        };
        if !current || request.args_digest != approval.digest {
            return Err(CoreError::Conflict(
                "this item changed after you reviewed it; look at it again before deciding".into(),
            ));
        }

        let ctx = self.approved_context(&request).await?;
        let edited = self
            .tools
            .recheck_edited(&ctx, &request, &approval.texts)
            .await
            .map_err(|refused| refusal(&refused))?;

        let held = HeldAction {
            kind: "tool_call".into(),
            id: id.to_string(),
            company: request.company_id,
            risk: edited.risk,
            requires: ApproverRequirement::ByRisk,
            requested_by: Some(request.employee_id),
            summary: format!(
                "{} (text edited before approval: {}; arguments sha256 {} -> {})",
                edited.summary,
                edited.fields.join(", "),
                request.args_digest,
                args_digest(&edited.arguments),
            ),
        };
        let note = approval.note.as_deref();
        let decision = self
            .security
            .decide_approval(actor, &held, Verdict::Approve, note)
            .await?;
        let decided_by = decision.decided_by();
        let applied = self
            .tools
            .approvals()
            .approve_edited(id, &approval.digest, &edited, &decided_by, note)
            .await;
        let approved = match applied {
            Ok(approved) => approved,
            Err(e) => {
                if let Err(audit) = self
                    .security
                    .record_approval_not_applied(decision, &e.to_string())
                    .await
                {
                    tracing::error!(error = %audit, approval = %id, "could not record that a decision was not applied");
                }
                return Err(e.into());
            }
        };
        // Not counted towards a standing-grant suggestion: what the employee
        // asked for was not accepted as it was.
        let outcome = self
            .run_approved(approved, &decided_by, Some(told_employee(&edited)))
            .await?;
        // The decision stands and the call has run; a leftover "seen" mark
        // of a decided item is harmless.
        if let Err(e) = SeenStore::new(self.db.pool().clone()).forget(&key).await {
            tracing::warn!(error = %e, approval = %id, "could not clear the seen mark of a decided request");
        }
        Ok(outcome)
    }

    async fn held_request(&self, id: ApprovalId) -> CoreResult<ApprovalRequest> {
        self.tools
            .approvals()
            .get(id)
            .await?
            .ok_or_else(|| CoreError::NotFound {
                entity: "approval request",
                id: id.to_string(),
            })
    }
}

fn approval_resource(request: &ApprovalRequest) -> Resource {
    Resource::Approval {
        company: request.company_id,
        id: Some(request.id.to_string()),
    }
}

fn refusal(refused: &ToolResult) -> CoreError {
    let (code, why) = refused
        .error
        .as_ref()
        .map_or(("", "it was refused"), |e| (&*e.code, &*e.message));
    if code == ToolError::InvalidArguments(String::new()).code() {
        CoreError::Invalid(why.to_string())
    } else {
        CoreError::PermissionDenied(format!(
            "the edited request is not allowed, and nothing was sent: {why}"
        ))
    }
}

/// Goes in front of the call's result, so the employee does not go on
/// believing that its own wording was used.
fn told_employee(edited: &EditedCall) -> String {
    let mut out =
        String::from("The owner changed the text of this call before approving it. Text used:\n");
    for name in &edited.fields {
        let text = edited.arguments[name.as_str()].as_str().unwrap_or_default();
        let mut shown: String = text.chars().take(MAX_ECHO_CHARS).collect();
        if shown.len() < text.len() {
            shown.push_str("\n[cut here; the full text was used]");
        }
        out.push_str(&format!("{name}:\n{shown}\n"));
    }
    out.push_str("\nResult of the call:\n");
    out
}
