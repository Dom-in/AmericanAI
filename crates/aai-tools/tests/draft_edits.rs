//! Approving a held call with edited outgoing text: only declared text can
//! change, the edited call is checked again, the approval covers exactly the
//! edited text, and the original is kept.

#[path = "common/mod.rs"]
mod common;

use aai_core::RiskLevel;
use aai_tools::{
    ApprovalId, ApprovalRequest, ApprovalStatus, AuditDecision, CallAssessment, Effect,
    ExecEnvironment, ResourceLimits, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput,
    ToolStatus, args_digest, draft_fields,
};
use async_trait::async_trait;
use common::Fixture;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PERM: &str = "test.post";

/// Posts a comment somewhere; remembers what it was really given.
struct Post {
    descriptor: ToolDescriptor,
    sent: Arc<Mutex<Vec<Value>>>,
}

impl Post {
    fn new() -> (Self, Arc<Mutex<Vec<Value>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let descriptor = ToolDescriptor {
            id: "test.post".into(),
            name: "Post".into(),
            description: "posts a comment".into(),
            input_schema: json!({"type": "object", "required": ["to", "body"], "additionalProperties": false, "properties": {
                "to": {"type": "string"},
                "body": {"type": "string", "maxLength": 60}
            }}),
            output_description: "ok".into(),
            permission: PERM.into(),
            environment: ExecEnvironment::Workspace,
            timeout: Duration::from_secs(1),
            limits: ResourceLimits::default(),
            risk: RiskLevel::High,
            effect: Effect::External,
            version: "1".into(),
        };
        (
            Self {
                descriptor,
                sent: Arc::clone(&sent),
            },
            sent,
        )
    }
}

#[async_trait]
impl Tool for Post {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn outgoing_text(&self) -> Vec<String> {
        vec!["body".into()]
    }

    /// Text that mentions everyone is riskier and needs a further permission.
    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let body = args["body"].as_str().unwrap_or_default();
        let everyone = body.contains("@all");
        Ok(CallAssessment {
            risk: if body.contains("urgent") {
                RiskLevel::Critical
            } else {
                RiskLevel::High
            },
            extra_permissions: if everyone {
                vec!["test.everyone".into()]
            } else {
                vec![]
            },
            summary: format!("post: {body}"),
        })
    }

    async fn execute(&self, _ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        self.sent.lock().unwrap().push(args);
        Ok(ToolOutput::text("posted"))
    }
}

struct Held {
    f: Fixture,
    ctx: ToolContext,
    request: ApprovalRequest,
    sent: Arc<Mutex<Vec<Value>>>,
}

async fn held() -> Held {
    let mut f = Fixture::new().await;
    let (post, sent) = Post::new();
    f.registry.register(post).unwrap();
    let ctx = f.ctx(&[PERM]);
    let result = f
        .registry
        .invoke(
            &ctx,
            "test.post",
            json!({"to": "issue 7", "body": "teh fix"}),
        )
        .await;
    assert_eq!(result.status, ToolStatus::ApprovalPending);
    let id = result.approval_id.unwrap();
    let request = f.registry.approvals().get(id).await.unwrap().unwrap();
    Held {
        f,
        ctx,
        request,
        sent,
    }
}

fn texts(name: &str, text: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(name.to_string(), text.to_string())])
}

impl Held {
    async fn refused(&self, ctx: &ToolContext, t: BTreeMap<String, String>) -> String {
        let refused = self
            .f
            .registry
            .recheck_edited(ctx, &self.request, &t)
            .await
            .expect_err("the edit must be refused");
        // Nothing was decided, and nothing ran.
        assert_eq!(self.stored().await, self.request);
        assert!(self.sent.lock().unwrap().is_empty());
        refused.error.unwrap().code
    }

    async fn stored(&self) -> ApprovalRequest {
        self.f
            .registry
            .approvals()
            .get(self.request.id)
            .await
            .unwrap()
            .unwrap()
    }
}

#[tokio::test]
async fn the_approval_covers_exactly_the_edited_text_and_the_original_is_kept() {
    let h = held().await;
    let tool = h.f.registry.get("test.post").unwrap();
    let fields = draft_fields(tool.as_ref(), &h.request.arguments);
    assert_eq!(fields.len(), 1);
    assert_eq!((&*fields[0].name, &*fields[0].text), ("body", "teh fix"));

    let edited =
        h.f.registry
            .recheck_edited(&h.ctx, &h.request, &texts("body", "the fix"))
            .await
            .unwrap();
    assert_eq!(
        edited.arguments,
        json!({"to": "issue 7", "body": "the fix"})
    );
    assert_eq!(edited.summary, "post: the fix");
    // Checking decided nothing.
    assert_eq!(h.stored().await, h.request);

    let store = h.f.registry.approvals();
    let approved = store
        .approve_edited(
            h.request.id,
            &h.request.args_digest,
            &edited,
            "user:1",
            None,
        )
        .await
        .unwrap();
    assert_eq!(approved.status, ApprovalStatus::Approved);
    assert_eq!(approved.args_digest, args_digest(&edited.arguments));

    let ran = h.f.registry.invoke_approved(&h.ctx, h.request.id).await;
    assert!(ran.is_success(), "{ran:?}");
    let again = h.f.registry.invoke_approved(&h.ctx, h.request.id).await;
    assert_eq!(again.status, ToolStatus::Denied);
    assert_eq!(
        *h.sent.lock().unwrap(),
        vec![json!({"to": "issue 7", "body": "the fix"})],
        "sent once, as edited"
    );

    let kept = store.edit_of(h.request.id).await.unwrap().unwrap();
    assert_eq!(kept.original_arguments, h.request.arguments);
    assert_eq!(kept.original_digest, h.request.args_digest);
    assert_eq!(kept.edited_digest, approved.args_digest);
    assert_eq!(kept.fields, ["body"]);
    assert_eq!(kept.edited_by, "user:1");
    assert!(store.edit_of(ApprovalId::new()).await.unwrap().is_none());
}

#[tokio::test]
async fn only_declared_text_can_change_and_it_must_really_change() {
    let h = held().await;
    for t in [
        texts("to", "issue 8"),
        texts("cc", "everyone"),
        texts("body", "  \n"),
        texts("body", "teh fix"),
        BTreeMap::new(),
        // Against the tool's schema.
        texts("body", &"x".repeat(61)),
    ] {
        assert_eq!(h.refused(&h.ctx, t).await, "invalid_arguments");
    }
}

#[tokio::test]
async fn permissions_and_risk_are_checked_again_for_the_edited_text() {
    let h = held().await;
    // The new text needs a permission the employee does not hold.
    assert_eq!(
        h.refused(&h.ctx, texts("body", "@all the fix")).await,
        "permission_denied"
    );
    // The employee lost the tool since it asked.
    let mut lost = h.f.ctx(&[]);
    lost.employee_id = h.ctx.employee_id;
    assert_eq!(
        h.refused(&lost, texts("body", "the fix")).await,
        "permission_denied"
    );
    // Emergency stop.
    let stopped = h.ctx.clone();
    stopped
        .emergency_stop
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        h.refused(&stopped, texts("body", "the fix")).await,
        "policy_denied"
    );
    stopped
        .emergency_stop
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // Refusals are on record.
    let rows = h.f.registry.audit().for_run(h.ctx.run_id).await.unwrap();
    assert!(
        rows.iter()
            .any(|r| r.decision == AuditDecision::DeniedPermission
                && r.approval_id == Some(h.request.id))
    );

    // A riskier text raises the risk the person has to be allowed to approve.
    let edited =
        h.f.registry
            .recheck_edited(&h.ctx, &h.request, &texts("body", "urgent: the fix"))
            .await
            .unwrap();
    assert_eq!(edited.risk, RiskLevel::Critical);
}

#[tokio::test]
async fn an_edit_applies_only_to_the_pending_request_that_was_shown() {
    let h = held().await;
    let store = h.f.registry.approvals();
    let edited =
        h.f.registry
            .recheck_edited(&h.ctx, &h.request, &texts("body", "the fix"))
            .await
            .unwrap();
    let other = store
        .approve_edited(h.request.id, "another digest", &edited, "user:1", None)
        .await;
    assert!(matches!(other, Err(ToolError::ApprovalState(_))));
    let nobody = store
        .approve_edited(h.request.id, &h.request.args_digest, &edited, " ", None)
        .await;
    assert!(matches!(nobody, Err(ToolError::InvalidArguments(_))));
    assert_eq!(h.stored().await, h.request);

    store.reject(h.request.id, "user:1", None).await.unwrap();
    let late = store
        .approve_edited(
            h.request.id,
            &h.request.args_digest,
            &edited,
            "user:1",
            None,
        )
        .await;
    assert!(matches!(late, Err(ToolError::ApprovalState(_))));
    let stored = h.stored().await;
    assert_eq!(stored.status, ApprovalStatus::Rejected);
    assert_eq!(stored.arguments, h.request.arguments);
    assert!(store.edit_of(h.request.id).await.unwrap().is_none());
}
