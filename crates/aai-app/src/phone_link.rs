//! The owner's phone link (aai-ownerlink, see its WIRING.md): approvals,
//! notices and the emergency stop over the owner's own Telegram bot.
//!
//! Off by default. [`AppCore::phone_link`] builds the [`OwnerLink`] with the
//! app's hooks; [`PhoneLink::start`] runs its poll loop (idle, with no
//! network traffic, until the owner sets it up and pairs a phone) and a
//! feeder that queues notices for held tool calls, finished tasks and
//! budget stops.
//!
//! A phone decision reaches [`CoreDecisions`] only after the owner link has
//! checked the paired sender and a single-use button token. It is then made
//! as the owner through [`ChannelActors`] (the desktop's session authority:
//! a short-lived `PairedChannel` session that may decide held actions below
//! Critical and nothing else) and goes through the same `decide_approval`
//! check and audit as a decision at the desk.

use crate::AppCore;
use aai_core::EventKind;
use aai_core::RiskLevel;
use aai_ownerlink::{
    ApprovalNotice, AuditSink, ChannelDecision, ChannelFactory, DecisionOutcome, DecisionSink,
    EmergencyStop, Hooks, LinkConfig, LinkEvent, Notice, OwnerLink, PhoneVerdict, RunnerHandle,
    StopRequest, TelegramFactory,
};
use aai_security::{Actor, ActorRef, AuditEntry, AuditOutcome, Clock, SystemClock};
use aai_tools::{ApprovalId, ApprovalStatus, Effect};
use async_trait::async_trait;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// How often held tool calls are compared with what the phone was told.
const FEED_EVERY: Duration = Duration::from_secs(15);

/// A boxed future, so hosts implement [`ChannelActors`] without a macro.
pub type ActorFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Makes the owner's actor for one phone decision. The desktop implements
/// it over its session authority (`SessionAuthority::owner_channel_actor`).
pub trait ChannelActors: Send + Sync {
    fn actor(&self, channel: String, sender_hash: String)
    -> ActorFuture<'_, Result<Actor, String>>;
    /// End the session behind `actor` once the decision is applied.
    fn end(&self, actor: Actor) -> ActorFuture<'_, ()>;
    /// Whether the desktop app is locked now. While it is, no approval or
    /// denial is taken from the phone (`/stop` still is). Fail closed: a
    /// host that cannot tell answers `true`.
    fn is_locked(&self) -> bool;
}

/// The owner link and its background tasks.
pub struct PhoneLink {
    link: Arc<OwnerLink>,
    tasks: tokio::sync::Mutex<Option<(RunnerHandle, tokio::task::JoinHandle<()>)>>,
}

impl PhoneLink {
    pub fn link(&self) -> &Arc<OwnerLink> {
        &self.link
    }

    /// Start the poll loop and the notice feeder. Safe to call once per start.
    pub async fn start(&self, core: &AppCore) {
        let mut tasks = self.tasks.lock().await;
        if tasks.is_some() {
            return;
        }
        let runner = aai_ownerlink::spawn(self.link.clone());
        let feeder = spawn_feeder(core.clone(), self.link.clone());
        *tasks = Some((runner, feeder));
    }

    /// Stop both loops (on exit).
    pub async fn shutdown(&self) {
        if let Some((runner, feeder)) = self.tasks.lock().await.take() {
            feeder.abort();
            runner.shutdown().await;
        }
    }
}

impl AppCore {
    /// The Telegram owner link over the OS credential store.
    pub fn phone_link(&self, actors: Arc<dyn ChannelActors>) -> Result<PhoneLink, String> {
        let factory = TelegramFactory::new().map_err(|e| e.to_string())?;
        Ok(self.phone_link_with(
            Arc::new(factory),
            actors,
            Arc::new(SystemClock),
            LinkConfig::default(),
        ))
    }

    /// [`AppCore::phone_link`] with another channel, clock or limits (tests).
    pub fn phone_link_with(
        &self,
        factory: Arc<dyn ChannelFactory>,
        actors: Arc<dyn ChannelActors>,
        clock: Arc<dyn Clock>,
        cfg: LinkConfig,
    ) -> PhoneLink {
        let hooks = Hooks {
            decisions: Arc::new(CoreDecisions::new(self.clone(), actors)),
            stop: Arc::new(CoreStop { core: self.clone() }),
            audit: Arc::new(CoreAudit { core: self.clone() }),
        };
        let link = OwnerLink::new(
            self.db.pool().clone(),
            self.secrets.clone(),
            factory,
            hooks,
            clock,
            cfg,
        );
        PhoneLink {
            link: Arc::new(link),
            tasks: tokio::sync::Mutex::new(None),
        }
    }
}

/// Writes, executes outside the workspace, or is High or above: the phone
/// may only deny it (`phone_may_approve`).
fn destructive(risk: RiskLevel, effect: Effect) -> bool {
    matches!(risk, RiskLevel::High | RiskLevel::Critical) || effect == Effect::External
}

/// Applies verified phone decisions on held tool calls.
pub struct CoreDecisions {
    core: AppCore,
    actors: Arc<dyn ChannelActors>,
}

impl CoreDecisions {
    pub fn new(core: AppCore, actors: Arc<dyn ChannelActors>) -> Self {
        Self { core, actors }
    }
}

#[async_trait]
impl DecisionSink for CoreDecisions {
    async fn decide(&self, d: &ChannelDecision) -> DecisionOutcome {
        // Locked at the desk: neither allow nor deny, before anything is
        // looked up. The owner link records the refusal (audited as denied).
        if self.actors.is_locked() {
            return DecisionOutcome::Locked;
        }
        if d.approval_kind != "tool_call" {
            return DecisionOutcome::Refused(format!(
                "{} cannot be decided from the phone",
                d.approval_kind
            ));
        }
        let Ok(uuid) = d.approval_id.parse() else {
            return DecisionOutcome::Refused("not an approval id".into());
        };
        let id = ApprovalId(uuid);
        let request = match self.core.tools.approvals().get(id).await {
            Ok(Some(r)) => r,
            Ok(None) => return DecisionOutcome::Refused("no such approval".into()),
            Err(e) => return DecisionOutcome::Refused(e.to_string()),
        };
        if request.status != ApprovalStatus::Pending {
            return DecisionOutcome::AlreadyDecided;
        }
        // Defence in depth: the link never offers these, and the actor could not.
        if d.verdict == PhoneVerdict::AllowOnce && destructive(request.risk, request.effect) {
            return DecisionOutcome::Refused("this action can only be approved at the desk".into());
        }
        let actor = match self
            .actors
            .actor(d.channel.as_str().to_string(), d.sender_hash.clone())
            .await
        {
            Ok(a) => a,
            Err(e) => return DecisionOutcome::Refused(e),
        };
        // Locked while the actor was being made: give the session back unused.
        if self.actors.is_locked() {
            self.actors.end(actor).await;
            return DecisionOutcome::Locked;
        }
        let short = &d.sender_hash[..12.min(d.sender_hash.len())];
        let note = Some(format!("from {}, sender {short}", d.channel.as_str()));
        let result = match d.verdict {
            PhoneVerdict::AllowOnce => self
                .core
                .approve_tool_call(&actor, id, note)
                .await
                .map(|_| ()),
            PhoneVerdict::Deny => self
                .core
                .reject_tool_call(&actor, id, note)
                .await
                .map(|_| ()),
        };
        self.actors.end(actor).await;
        match result {
            Ok(()) => DecisionOutcome::Applied,
            Err(e) => match self.core.tools.approvals().get(id).await {
                Ok(Some(r)) if r.status != ApprovalStatus::Pending => {
                    DecisionOutcome::AlreadyDecided
                }
                _ => DecisionOutcome::Refused(e.to_string()),
            },
        }
    }
}

/// "/stop" from the paired phone, locked or not. Releasing stays at the desk.
pub struct CoreStop {
    core: AppCore,
}

impl CoreStop {
    pub fn new(core: AppCore) -> Self {
        Self { core }
    }
}

#[async_trait]
impl EmergencyStop for CoreStop {
    async fn engage(&self, r: &StopRequest) {
        if let Err(e) = self.core.set_emergency_stop(true).await {
            tracing::error!(error = %e, "the emergency stop from the phone could not be engaged");
            return;
        }
        let reason = format!(
            "engaged from paired {} sender {}",
            r.channel.as_str(),
            r.sender_hash
        );
        let receipt = self
            .core
            .security
            .record_emergency_stop(None, &reason)
            .await;
        if let Some(e) = receipt.audit_error {
            tracing::error!(error = %e, "the phone emergency stop is engaged but not on record");
        }
    }
}

/// Mirrors owner link events into the audit trail.
pub struct CoreAudit {
    core: AppCore,
}

impl CoreAudit {
    pub fn new(core: AppCore) -> Self {
        Self { core }
    }
}

#[async_trait]
impl AuditSink for CoreAudit {
    async fn record(&self, e: &LinkEvent) {
        let outcome = match e.kind {
            "ownerlink.rejected_sender" | "ownerlink.decision_refused" => AuditOutcome::Denied,
            _ => AuditOutcome::Allowed,
        };
        let entry = AuditEntry::custom(ActorRef::system(), e.kind, "owner_link", outcome)
            .with_details(json!({
                "channel": e.channel.as_str(),
                "sender_hash": e.sender_hash,
                "approval_id": e.approval_id,
                "detail": e.detail,
            }));
        if let Err(err) = self.core.security.audit().record(entry).await {
            tracing::error!(error = %err, kind = e.kind, "an owner link event could not be audited");
        }
    }
}

fn spawn_feeder(core: AppCore, link: Arc<OwnerLink>) -> tokio::task::JoinHandle<()> {
    let mut deliveries = core.notifications.subscribe();
    let mut bus = core.bus.subscribe();
    tokio::spawn(async move {
        let mut feed = Feed::default();
        let mut tick = tokio::time::interval(FEED_EVERY);
        loop {
            tokio::select! {
                _ = tick.tick() => feed.sync(&core, &link).await,
                d = deliveries.recv() => match d {
                    Ok(d) => {
                        let n = &d.notification;
                        let finished = match n.kind.as_str() {
                            "task_completed" => Some(true),
                            "agent_failed" => Some(false),
                            "approval_needed" => { feed.sync(&core, &link).await; None }
                            _ => None,
                        };
                        if let Some(succeeded) = finished {
                            let employee = match n.entities.employee {
                                Some(id) => core.org.get_employee(id).await.map(|e| e.name).unwrap_or_default(),
                                None => String::new(),
                            };
                            let notice = Notice::TaskFinished { title: n.title.clone(), employee, succeeded, summary: n.body.clone() };
                            queue(&link, &notice).await;
                        }
                    }
                    Err(RecvError::Lagged(_)) => feed.sync(&core, &link).await,
                    Err(RecvError::Closed) => break,
                },
                e = bus.recv() => match e {
                    Ok(e) if e.kind == EventKind::BudgetBlocked => {
                        queue(&link, &Notice::Budget { title: "Spending stopped".into(), detail: e.summary }).await;
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
        }
    })
}

async fn queue(link: &OwnerLink, notice: &Notice) {
    if let Err(e) = link.notify(notice).await {
        tracing::warn!(error = %e, kind = notice.kind(), "a phone notice could not be queued");
    }
}

/// Which held tool calls the phone was told about.
#[derive(Default)]
struct Feed {
    told: BTreeSet<String>,
    /// The first sync only records what is pending at start, so a restart
    /// does not send every held call again.
    primed: bool,
}

impl Feed {
    async fn sync(&mut self, core: &AppCore, link: &OwnerLink) {
        let pending = match core.approvals_pending(None).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, "could not list held tool calls for the phone");
                return;
            }
        };
        let ids: BTreeSet<String> = pending.iter().map(|v| v.request.id.to_string()).collect();
        for gone in self.told.difference(&ids) {
            if let Err(e) = link.approval_closed(gone).await {
                tracing::warn!(error = %e, "could not void the phone buttons of a decided call");
            }
        }
        if self.primed {
            for v in pending
                .iter()
                .filter(|v| !self.told.contains(&v.request.id.to_string()))
            {
                let r = &v.request;
                let notice = Notice::Approval(ApprovalNotice {
                    approval_id: r.id.to_string(),
                    approval_kind: "tool_call".into(),
                    title: v.task_title.clone().unwrap_or_else(|| r.tool.clone()),
                    employee: v.employee_name.clone().unwrap_or_default(),
                    action_summary: r.summary.clone(),
                    risk: r.risk,
                    destructive: destructive(r.risk, r.effect),
                });
                queue(link, &notice).await;
            }
        }
        self.primed = true;
        self.told = ids;
    }
}
