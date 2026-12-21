//! The owner's Discord bot (aai-ownerlink `discord`): the app's side.
//!
//! Off by default. [`AppCore::discord_bot`] builds the link with the app's
//! commands ([`commands`]); [`DiscordBot::start`] runs its connection (no
//! network traffic until the owner set it up and pairs an account) and the
//! relay that brings employees' answers back to whoever asked.
//!
//! A command reaches [`commands::CoreCommands`] only from a paired account.
//! It is then carried out as the owner through
//! [`ChannelActors::chat_actor`]: a session for this one command that may
//! read tasks, write to employees, create tasks and pause work. The same
//! checks, audit, budgets, pauses and holds apply as to the owner's own
//! clicks. Such a session decides no approval.
//!
//! Approvals from Discord are off until the owner chooses one confirmed
//! account at the desk. Then [`approvals`] tells that account about held
//! tool calls, as the phone link does, and its "approve CODE" or "deny CODE"
//! reaches [`CoreDecisions`] exactly like a phone's button: as the owner
//! through [`ChannelActors::actor`], below Critical, never while locked.

mod approvals;
mod commands;
mod names;

use crate::AppCore;
use crate::phone_link::{ChannelActors, CoreAudit, CoreDecisions, CoreStop};
use crate::team_chat::{MessageDelivery, ReplyState, ReplyView};
use aai_comms::{Page, Participant};
use aai_core::id::{EmployeeId, MessageId};
use aai_core::{CoreResult, EventKind};
use aai_ownerlink::discord::{self, DiscordFactory, DiscordHandle, DiscordLink};
use aai_ownerlink::{Hooks, LinkConfig, LinkError};
use aai_security::{Clock, SystemClock};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// Answers are looked for when a conversation changes, and this often.
const RELAY_EVERY: Duration = Duration::from_secs(15);

/// The connection, the relay of answers and the approval feed.
type Tasks = (
    DiscordHandle,
    tokio::task::JoinHandle<()>,
    tokio::task::JoinHandle<()>,
);

/// The bot and its background tasks.
pub struct DiscordBot {
    link: Arc<DiscordLink>,
    actors: Arc<dyn ChannelActors>,
    clock: Arc<dyn Clock>,
    tasks: tokio::sync::Mutex<Option<Tasks>>,
}

impl AppCore {
    pub fn discord_bot(&self, actors: Arc<dyn ChannelActors>) -> Result<DiscordBot, String> {
        let factory = DiscordFactory::new().map_err(|e| e.to_string())?;
        Ok(self.discord_bot_with(
            Arc::new(factory),
            actors,
            Arc::new(SystemClock),
            LinkConfig::default(),
        ))
    }

    /// [`AppCore::discord_bot`] with a stand-in, a clock or limits (tests).
    pub fn discord_bot_with(
        &self,
        factory: Arc<DiscordFactory>,
        actors: Arc<dyn ChannelActors>,
        clock: Arc<dyn Clock>,
        cfg: LinkConfig,
    ) -> DiscordBot {
        let hooks = Hooks {
            // Asked only for the account chosen for approvals, after the
            // link checked its one-time code (`aai_ownerlink::discord`).
            decisions: Arc::new(CoreDecisions::new(self.clone(), actors.clone())),
            stop: Arc::new(CoreStop::new(self.clone())),
            audit: Arc::new(CoreAudit::new(self.clone())),
        };
        let commands = commands::CoreCommands::new(self.clone(), actors.clone());
        let link = DiscordLink::new(
            self.db.pool().clone(),
            self.secrets.clone(),
            factory,
            hooks,
            Arc::new(commands),
            clock.clone(),
            cfg,
        );
        DiscordBot {
            link: Arc::new(link),
            actors,
            clock,
            tasks: tokio::sync::Mutex::new(None),
        }
    }
}

impl DiscordBot {
    pub fn link(&self) -> &Arc<DiscordLink> {
        &self.link
    }

    /// Start the connection and the relay. Safe to call once per start.
    pub async fn start(&self, core: &AppCore) {
        let mut tasks = self.tasks.lock().await;
        if tasks.is_some() {
            return;
        }
        let relay = Relay {
            core: core.clone(),
            link: self.link.clone(),
            actors: self.actors.clone(),
            clock: self.clock.clone(),
        };
        let feeder = approvals::spawn(
            core.clone(),
            self.link.clone(),
            self.actors.clone(),
            self.clock.clone(),
        );
        *tasks = Some((
            discord::spawn(self.link.clone()),
            tokio::spawn(relay.run()),
            feeder,
        ));
    }

    /// Stop everything (on exit).
    pub async fn shutdown(&self) {
        if let Some((handle, relay, feeder)) = self.tasks.lock().await.take() {
            relay.abort();
            feeder.abort();
            handle.shutdown().await;
        }
    }
}

/// Brings answers back. It sends only what answers a question asked from
/// Discord: what the owner and the employee write to each other in the app
/// stays there.
struct Relay {
    core: AppCore,
    link: Arc<DiscordLink>,
    actors: Arc<dyn ChannelActors>,
    clock: Arc<dyn Clock>,
}

/// What there is to tell about a question.
enum News {
    Nothing,
    /// Said once; the question stays open.
    Waits(String),
    Answer(String),
    /// Like `Answer`, but not certainly one, so never in a channel.
    Note(String),
}

impl Relay {
    async fn run(self) {
        let mut bus = self.core.bus.subscribe();
        let mut tick = tokio::time::interval(RELAY_EVERY);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                e = bus.recv() => match e {
                    Ok(e) if matches!(e.kind, EventKind::MessagePosted | EventKind::MessageUpdated) => {}
                    Ok(_) => continue,
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                },
            }
            if let Err(e) = self.sync().await {
                tracing::warn!(error = %e, "answers for Discord could not be looked up; trying again");
            }
        }
    }

    async fn sync(&self) -> Result<(), RelayError> {
        let asks = self.link.asks().await?;
        // Nothing leaves a locked app; the answers wait for the owner.
        if asks.is_empty() || self.actors.is_locked() {
            return Ok(());
        }
        let silent = self.quiet().await;
        let mut answered: HashSet<(String, String, Option<String>)> = HashSet::new();
        for ask in &asks {
            let (Ok(employee), Ok(message)) = (
                ask.employee_id.parse::<EmployeeId>(),
                ask.message_id.parse::<MessageId>(),
            ) else {
                self.link.close(ask).await?;
                continue;
            };
            // One question that cannot be looked up holds up no other: it is
            // passed over this time and looked at again on the next pass.
            let (news, reply) = match self.news(employee, message).await {
                Ok(found) => found,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        message = %ask.message_id,
                        "the answer to a Discord question could not be looked up; passing over it"
                    );
                    continue;
                }
            };
            match news {
                News::Nothing => {}
                News::Waits(why) => self.link.waiting(ask, &why, silent).await?,
                News::Note(body) => self.link.answer(ask, &body, silent, true).await?,
                News::Answer(body) => {
                    // Messages sent together get one answer.
                    let key = reply.map(|r| (r, ask.user_id.clone(), ask.channel_id.clone()));
                    if key.is_some_and(|k| !answered.insert(k)) {
                        self.link.close(ask).await?;
                    } else {
                        self.link.answer(ask, &body, silent, false).await?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The owner's quiet hours: answers come without a sound.
    async fn quiet(&self) -> bool {
        match self.core.notifications.preferences().await {
            Ok(p) => p.quiet_hours.is_some_and(|q| q.contains(self.clock.now())),
            Err(e) => {
                tracing::warn!(error = %e, "could not read quiet hours; answering without a sound");
                true
            }
        }
    }

    /// What became of a message, from the records of the chat, and the
    /// reply it belongs to.
    async fn news(
        &self,
        employee: EmployeeId,
        message: MessageId,
    ) -> CoreResult<(News, Option<String>)> {
        let name = self.core.org.get_employee(employee).await?.name;
        let (deliveries, replies) = self
            .core
            .chat_outcomes(employee, Participant::Owner, &[message])
            .await?;
        let Some(d) = deliveries.into_iter().find(|d| d.message_id == message) else {
            let gone = format!("The message to {name} was removed in the app.");
            return Ok((News::Answer(gone), None));
        };
        let news = match d.state {
            MessageDelivery::Held => News::Answer(format!(
                "{name} has not got your message: {}. It waits in the chat in the app, where you can send it.",
                d.reason.as_deref().unwrap_or("it is held")
            )),
            MessageDelivery::Waiting => match d.reason {
                Some(why) => News::Waits(format!("{name} has not read it yet: {why}.")),
                None => News::Nothing,
            },
            MessageDelivery::NextStep => News::Waits(format!(
                "{name} is working and reads your message at the next step."
            )),
            MessageDelivery::Read => {
                match d
                    .reply_id
                    .as_ref()
                    .and_then(|id| replies.into_iter().find(|r| r.id == *id))
                {
                    Some(reply) => self.of_reply(&name, &reply).await?,
                    None => self.of_work(employee, message).await?,
                }
            }
        };
        Ok((news, d.reply_id))
    }

    async fn of_reply(&self, name: &str, reply: &ReplyView) -> CoreResult<News> {
        let said = match reply.message_id {
            Some(id) => Some(
                self.core
                    .comms
                    .get_message(id, Participant::Owner)
                    .await?
                    .body,
            ),
            None => None,
        };
        let why = reply.reason.as_deref().unwrap_or("no reason was recorded");
        Ok(match (reply.state, said) {
            (ReplyState::Working, _) => News::Nothing,
            (ReplyState::Waiting, _) => News::Waits(format!(
                "{name}'s answer waits: {why}. See to it in the app."
            )),
            (ReplyState::Done, Some(body)) => News::Answer(format!("**{name}:** {body}")),
            (ReplyState::Done, None) => {
                News::Answer(format!("{name} finished without writing an answer."))
            }
            (ReplyState::Stopped, Some(body)) => {
                News::Answer(format!("**{name}:** {body}\n(Not finished: {why})"))
            }
            (ReplyState::Stopped, None) => {
                News::Answer(format!("There is no answer from {name}: {why}."))
            }
        })
    }

    /// Read as a note during other work: the next thing they write to the
    /// owner is most likely about it.
    async fn of_work(&self, employee: EmployeeId, message: MessageId) -> CoreResult<News> {
        let me = Participant::Owner;
        let comms = &self.core.comms;
        let Some(channel) = comms.find_direct_channel(me, employee.into()).await? else {
            return Ok(News::Nothing);
        };
        let page = Page {
            after: Some(message),
            limit: 50,
            ..Page::default()
        };
        let next = comms
            .list_messages(channel.id, me, page)
            .await?
            .messages
            .into_iter()
            .find(|m| m.author == Participant::Employee(employee));
        let name = self.core.org.get_employee(employee).await?.name;
        Ok(match next {
            Some(m) => News::Note(format!("**{name}:** {}", m.body)),
            None => News::Waits(format!(
                "{name} read it while working on a task, and may answer later."
            )),
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum RelayError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Core(#[from] aai_core::CoreError),
}

impl From<aai_comms::CommsError> for RelayError {
    fn from(e: aai_comms::CommsError) -> Self {
        Self::Core(e.into())
    }
}
