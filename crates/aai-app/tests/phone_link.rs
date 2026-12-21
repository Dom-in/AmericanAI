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

/// A phone that pairs with whatever code the test hands it, and keeps what it is sent.
#[derive(Clone, Default)]
struct Phone {
    inbound: Arc<std::sync::Mutex<Vec<InboundEvent>>>,
    sent: Arc<std::sync::Mutex<Vec<OutboundMessage>>>,
}

impl Phone {
    fn text(&self, text: &str) {
        let mut inbound = self.inbound.lock().unwrap();
        let cursor = inbound.len() as i64 + 1;
        inbound.push(InboundEvent {
            cursor,
            sender: aai_ownerlink::SenderIdentity {
                chat_id: "77".into(),
                user_id: "77".into(),
                private_chat: true,
            },
            kind: aai_ownerlink::InboundKind::Text(text.into()),
        });
    }
    /// Messages with buttons: the approval messages.
    fn approvals(&self) -> Vec<OutboundMessage> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|m| !m.buttons.is_empty())
            .cloned()
            .collect()
    }
}

#[async_trait]
impl OwnerChannel for Phone {
    async fn verify(&self) -> Result<(), ChannelError> {
        Ok(())
    }
    async fn poll(&self, cursor: Option<i64>, _: u64) -> Result<PollBatch, ChannelError> {
        let from = cursor.unwrap_or(0);
        let events: Vec<InboundEvent> = self
            .inbound
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.cursor >= from)
            .cloned()
            .collect();
        let next_cursor = events.last().map(|e| e.cursor + 1);
        Ok(PollBatch {
            events,
            next_cursor,
        })
    }
    async fn send(&self, _: &PeerAddress, m: &OutboundMessage) -> Result<MessageRef, ChannelError> {
        let mut sent = self.sent.lock().unwrap();
        sent.push(m.clone());
        Ok(MessageRef(sent.len().to_string()))
    }
    async fn answer_button(&self, _: &str, _: &str) -> Result<(), ChannelError> {
        Ok(())
    }
}

impl ChannelFactory for Phone {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Telegram
    }
    fn connect(&self, _: &str) -> Result<Arc<dyn OwnerChannel>, ChannelError> {
        Ok(Arc::new(self.clone()))
    }
}

/// The desk, locked or not as the test says.
struct Desk {
    authority: Arc<SessionAuthority>,
    locked: std::sync::atomic::AtomicBool,
}

impl ChannelActors for Desk {
    fn actor(&self, c: String, s: String) -> ActorFuture<'_, Result<Actor, String>> {
        Box::pin(async move {
            self.authority
                .owner_channel_actor(&c, &s)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn end(&self, actor: Actor) -> ActorFuture<'_, ()> {
        Box::pin(async move {
            self.authority
                .end_owner_channel_actor(&actor)
                .await
                .unwrap()
        })
    }
    fn is_locked(&self) -> bool {
        self.locked.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn approvals_held_at_start_are_offered_to_the_phone_once_when_the_desk_is_unlocked() {
    use aai_security::Clock;
    let w = world().await;
    let id = w.held_delete().await;
    let phone = Phone::default();
    let clock = aai_security::ManualClock::new(chrono::Utc::now());
    let desk = Arc::new(Desk {
        authority: w.authority.clone(),
        locked: std::sync::atomic::AtomicBool::new(true),
    });
    let restart = || {
        w.core.phone_link_with(
            Arc::new(phone.clone()),
            desk.clone(),
            Arc::new(clock.clone()),
            LinkConfig {
                poll_timeout_secs: 0,
                ..LinkConfig::default()
            },
        )
    };

    // Pair the phone at the desk.
    let pl = restart();
    let (session, _) = w.authority.start_unlocked_session().await.unwrap();
    let owner = session.actor();
    pl.link().enable(&owner, "123:abc").await.unwrap();
    let code = pl.link().begin_pairing(&owner).await.unwrap();
    phone.text(&code.code);
    pl.link().poll_once().await.unwrap();
    assert!(pl.link().status().await.unwrap().paired);
    pl.link().flush_outbox().await.unwrap();

    // "Start" with the delete already held while the desk is locked:
    // nothing is offered, the locked app would refuse the buttons.
    pl.sync_feed(&w.core).await;
    pl.sync_feed(&w.core).await;
    pl.link().flush_outbox().await.unwrap();
    assert!(phone.approvals().is_empty());

    // Quiet hours hold it back too.
    let mut prefs = w.core.notifications.preferences().await.unwrap();
    let t = clock.now().time();
    prefs.quiet_hours = Some(aai_comms::QuietHours {
        start: t - chrono::Duration::minutes(30),
        end: t + chrono::Duration::minutes(30),
        utc_offset_minutes: 0,
    });
    w.core.notifications.set_preferences(&prefs).await.unwrap();
    desk.locked
        .store(false, std::sync::atomic::Ordering::SeqCst);
    pl.sync_feed(&w.core).await;
    pl.link().flush_outbox().await.unwrap();
    assert!(phone.approvals().is_empty());

    // Unlocked, outside quiet hours: offered once, Deny only (a delete).
    clock.advance_secs(3600);
    pl.sync_feed(&w.core).await;
    pl.sync_feed(&w.core).await;
    pl.link().flush_outbox().await.unwrap();
    let sent = phone.approvals();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]
            .buttons
            .iter()
            .map(|b| b.label.as_str())
            .collect::<Vec<_>>(),
        ["Deny"]
    );

    // Another restart while those buttons are live: not sent again.
    let again = restart();
    again.sync_feed(&w.core).await;
    again.link().flush_outbox().await.unwrap();
    assert_eq!(phone.approvals().len(), 1);

    // Nobody answers. The buttons run out, and after the owner's four hours
    // the phone is told again, once, but not while the desk is locked or the
    // emergency stop is on.
    clock.advance_secs(5 * 3600);
    desk.locked.store(true, std::sync::atomic::Ordering::SeqCst);
    again.sync_feed(&w.core).await;
    desk.locked
        .store(false, std::sync::atomic::Ordering::SeqCst);
    w.core.set_emergency_stop(true).await.unwrap();
    again.sync_feed(&w.core).await;
    again.link().flush_outbox().await.unwrap();
    assert_eq!(phone.approvals().len(), 1);
    w.core.set_emergency_stop(false).await.unwrap();
    again.sync_feed(&w.core).await;
    again.sync_feed(&w.core).await;
    again.link().flush_outbox().await.unwrap();
    let sent = phone.approvals();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].text.starts_with("Still waiting for you ("));
    assert_eq!(sent[1].buttons.len(), 1, "a delete can only be denied");
    // A reminder decides nothing: the call is still held.
    assert_eq!(w.status(&id).await, ApprovalStatus::Pending);

    // Decided at the desk, then a restart after the buttons ran out: nothing to offer.
    let aid = aai_tools::ApprovalId(id.parse().unwrap());
    w.core.reject_tool_call(&owner, aid, None).await.unwrap();
    clock.advance_secs(6 * 3600);
    let after = restart();
    after.sync_feed(&w.core).await;
    after.link().flush_outbox().await.unwrap();
    assert_eq!(phone.approvals().len(), 2);
    assert_eq!(w.status(&id).await, ApprovalStatus::Rejected);
}
