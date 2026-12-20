//! v0.1.1 wiring: phone decisions (aai-ownerlink) against a real AppCore
//! with an in-memory database.

use aai_app::AppCore;
use aai_app::phone_link::{ActorFuture, ChannelActors, CoreAudit, CoreDecisions, CoreStop};
use aai_core::id::{CompanyId, EmployeeId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_ownerlink::{
    AuditSink, ChannelDecision, ChannelError, ChannelFactory, ChannelKind, DecisionOutcome,
    DecisionSink, EmergencyStop, InboundEvent, IntegrationStatus, LinkConfig, LinkError, LinkEvent,
    MessageRef, OutboundMessage, OwnerChannel, PeerAddress, PhoneVerdict, PollBatch, StopRequest,
};
use aai_security::{Actor, AuditOutcome, AuditQuery, SessionAuthority, SystemClock};
use aai_tasks::{NewTask, TaskStatus};
use aai_tools::ApprovalStatus;
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const SENDER: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

struct World {
    core: AppCore,
    authority: Arc<SessionAuthority>,
    mock: MockProvider,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    World {
        core,
        authority: Arc::new(authority),
        mock,
        company,
        dir,
    }
}

fn call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}"),
                name: name.into(),
                arguments: args,
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

impl World {
    /// An employee's `fs_delete` held for the owner; returns its approval id.
    async fn held_delete(&self) -> String {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        let ada: EmployeeId = self.core.org.hire_employee(e).await.unwrap().id;
        let ws = self.dir.path().join(self.company.to_string());
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("old.txt"), "stale").unwrap();
        self.mock
            .push(call("fs_delete", json!({"path": "old.txt"})))
            .push(MockStep::Text("Finished.".into()));
        let mut new = NewTask::new(self.company, "Remove the stale file");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, ada).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(Duration::from_secs(20)).await);
        let pending = self.core.approvals_pending(None).await.unwrap();
        assert_eq!(pending.len(), 1);
        pending[0].request.id.to_string()
    }

    async fn status(&self, id: &str) -> ApprovalStatus {
        let id = aai_tools::ApprovalId(id.parse().unwrap());
        self.core
            .tools
            .approvals()
            .get(id)
            .await
            .unwrap()
            .unwrap()
            .status
    }
}

/// The desktop's implementation: the owner, through the session authority.
struct Authority(Arc<SessionAuthority>);

impl ChannelActors for Authority {
    fn actor(
        &self,
        channel: String,
        sender_hash: String,
    ) -> ActorFuture<'_, Result<Actor, String>> {
        Box::pin(async move {
            self.0
                .owner_channel_actor(&channel, &sender_hash)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn end(&self, actor: Actor) -> ActorFuture<'_, ()> {
        Box::pin(async move { self.0.end_owner_channel_actor(&actor).await.unwrap() })
    }
    fn is_locked(&self) -> bool {
        false
    }
}

/// The desktop while it is locked: no owner session may be made.
struct Locked;

impl ChannelActors for Locked {
    fn actor(&self, _: String, _: String) -> ActorFuture<'_, Result<Actor, String>> {
        panic!("no owner session is made while the app is locked")
    }
    fn end(&self, _: Actor) -> ActorFuture<'_, ()> {
        panic!("no owner session is made while the app is locked")
    }
    fn is_locked(&self) -> bool {
        true
    }
}

/// Before aai-security support existed, every phone decision was refused.
struct NoActors;

impl ChannelActors for NoActors {
    fn actor(&self, _: String, _: String) -> ActorFuture<'_, Result<Actor, String>> {
        Box::pin(async { Err("phone approvals need aai-security support".to_string()) })
    }
    fn end(&self, _: Actor) -> ActorFuture<'_, ()> {
        Box::pin(async {})
    }
    fn is_locked(&self) -> bool {
        false
    }
}

fn decision(id: &str, verdict: PhoneVerdict) -> ChannelDecision {
    ChannelDecision {
        channel: ChannelKind::Telegram,
        approval_id: id.into(),
        approval_kind: "tool_call".into(),
        verdict,
        sender_hash: SENDER.into(),
        decided_at: chrono::Utc::now(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_denies_a_held_call_as_the_owner_but_cannot_approve_a_delete() {
    let w = world().await;
    let id = w.held_delete().await;

    let refused = CoreDecisions::new(w.core.clone(), Arc::new(NoActors));
    assert!(matches!(
        refused.decide(&decision(&id, PhoneVerdict::Deny)).await,
        DecisionOutcome::Refused(_)
    ));
    assert_eq!(w.status(&id).await, ApprovalStatus::Pending);

    let sink = CoreDecisions::new(w.core.clone(), Arc::new(Authority(w.authority.clone())));
    // A delete is destructive: never approved off the desk.
    assert!(matches!(
        sink.decide(&decision(&id, PhoneVerdict::AllowOnce)).await,
        DecisionOutcome::Refused(_)
    ));
    assert_eq!(w.status(&id).await, ApprovalStatus::Pending);
    assert!(matches!(
        sink.decide(&decision("not-an-id", PhoneVerdict::Deny))
            .await,
        DecisionOutcome::Refused(_)
    ));

    assert_eq!(
        sink.decide(&decision(&id, PhoneVerdict::Deny)).await,
        DecisionOutcome::Applied
    );
    assert_eq!(w.status(&id).await, ApprovalStatus::Rejected);
    assert_eq!(
        sink.decide(&decision(&id, PhoneVerdict::Deny)).await,
        DecisionOutcome::AlreadyDecided
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_app_refuses_phone_decisions_but_the_phone_can_still_stop() {
    let w = world().await;
    let id = w.held_delete().await;

    let sink = CoreDecisions::new(w.core.clone(), Arc::new(Locked));
    for verdict in [PhoneVerdict::AllowOnce, PhoneVerdict::Deny] {
        assert_eq!(
            sink.decide(&decision(&id, verdict)).await,
            DecisionOutcome::Locked
        );
    }
    assert_eq!(w.status(&id).await, ApprovalStatus::Pending);

    // The owner link reports the refusal; it lands on the trail as denied.
    CoreAudit::new(w.core.clone())
        .record(&LinkEvent {
            channel: ChannelKind::Telegram,
            kind: "ownerlink.decision_refused",
            sender_hash: Some(SENDER.into()),
            approval_id: Some(id.clone()),
            detail: "refused: the app is locked".into(),
            at: chrono::Utc::now(),
        })
        .await;
    let q = AuditQuery {
        action: Some("ownerlink.decision_refused".into()),
        outcome: Some(AuditOutcome::Denied),
        ..Default::default()
    };
    let trail = w.core.security.audit().query(&q).await.unwrap().entries;
    assert_eq!(trail.len(), 1);
    assert_eq!(trail[0].details["approval_id"], json!(id));

    // /stop is not gated on the lock.
    CoreStop::new(w.core.clone())
        .engage(&StopRequest {
            channel: ChannelKind::Telegram,
            sender_hash: SENDER.into(),
            at: chrono::Utc::now(),
        })
        .await;
    assert!(
        w.core
            .emergency_stop_flag()
            .load(std::sync::atomic::Ordering::SeqCst)
    );
    let stops = AuditQuery {
        action: Some("emergency.stop".into()),
        ..Default::default()
    };
    assert!(
        !w.core
            .security
            .audit()
            .query(&stops)
            .await
            .unwrap()
            .entries
            .is_empty()
    );
}

struct Quiet;

#[async_trait]
impl OwnerChannel for Quiet {
    async fn verify(&self) -> Result<(), ChannelError> {
        Ok(())
    }
    async fn poll(&self, _: Option<i64>, _: u64) -> Result<PollBatch, ChannelError> {
        Ok(PollBatch {
            events: Vec::<InboundEvent>::new(),
            next_cursor: None,
        })
    }
    async fn send(&self, _: &PeerAddress, _: &OutboundMessage) -> Result<MessageRef, ChannelError> {
        Ok(MessageRef("1".into()))
    }
    async fn answer_button(&self, _: &str, _: &str) -> Result<(), ChannelError> {
        Ok(())
    }
}

struct QuietFactory;

impl ChannelFactory for QuietFactory {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Telegram
    }
    fn connect(&self, _: &str) -> Result<Arc<dyn OwnerChannel>, ChannelError> {
        Ok(Arc::new(Quiet))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn setting_up_the_phone_link_needs_the_person_at_the_desk() {
    let w = world().await;
    let phone = w.core.phone_link_with(
        Arc::new(QuietFactory),
        Arc::new(Authority(w.authority.clone())),
        Arc::new(SystemClock),
        LinkConfig::default(),
    );
    let link = phone.link();
    assert_eq!(
        link.status().await.unwrap().status,
        IntegrationStatus::NotSetUp
    );
    let agent = Actor::Employee(EmployeeId::new());
    assert!(matches!(
        link.enable(&agent, "123:abc").await,
        Err(LinkError::NotAuthorised)
    ));
    let (session, _) = w.authority.start_unlocked_session().await.unwrap();
    let owner = session.actor();
    let status = link.enable(&owner, "123:abc").await.unwrap();
    assert!(status.enabled && !status.paired);
    let code = link.begin_pairing(&owner).await.unwrap();
    assert_eq!(code.code.len(), 8);
    assert!(link.status().await.unwrap().pairing_active);
    phone.start(&w.core).await;
    phone.shutdown().await;
    link.disable(&owner, true).await.unwrap();
    assert!(!link.status().await.unwrap().enabled);
}
