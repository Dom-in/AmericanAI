//! One connection to Discord's Gateway
//! (<https://docs.discord.com/developers/events/gateway>).
//!
//! Hello, then Identify or Resume, then heartbeats at the interval Discord
//! gives (the first after a random share of it). A heartbeat that was not
//! acknowledged by the next one means the connection is dead. After a lost
//! connection the session is resumed at the address Discord gave for it, so
//! messages in between are delivered; the rules in [`super::inbound`] drop
//! repeats and what is too old.
//!
//! The session lives in memory only. After a restart the bot starts anew
//! and hears nothing written while the app was closed.

use super::inbound::Admitted;
use super::link::DiscordLink;
use super::rest::DiscordRest;
use super::wire::{Frame, Hello, Ready, op, typed};
use super::ws::{Socket, connect};
use crate::error::{ChannelError, LinkError, LinkResult};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const GUILD_MESSAGES: u64 = 1 << 9;
const DIRECT_MESSAGES: u64 = 1 << 12;

const HELLO_TIMEOUT: Duration = Duration::from_secs(20);
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// Identifying is limited (1000 a day, and the token is reset past that), so
/// never faster than this, whatever goes wrong.
const IDENTIFY_EVERY: Duration = Duration::from_secs(6);
/// Keep some of the day's starts for the owner's own attempts.
const KEEP_STARTS: u64 = 20;

/// The fewest intents. Neither is privileged: Discord gives the text of
/// direct messages and of messages that mention the bot without the Message
/// Content intent, and leaves it empty for the rest
/// (<https://docs.discord.com/developers/events/gateway#message-content-intent>).
pub fn intents(has_channels: bool) -> u64 {
    if has_channels {
        DIRECT_MESSAGES | GUILD_MESSAGES
    } else {
        DIRECT_MESSAGES
    }
}

/// What is needed to resume.
#[derive(Debug, Clone)]
struct Session {
    id: String,
    address: String,
    seq: Option<i64>,
    intents: u64,
}

/// Why a connection ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// Connect again and resume, if there is a session.
    Again,
    /// Off, paused, nobody paired, or the app is closing.
    Quiet,
    /// Only the owner can fix it.
    Stop(String),
    /// Too few starts are left today: try again after so many seconds.
    /// Only connecting waits; sending messages has limits of its own.
    Later(u64),
}

pub(crate) struct Gateway {
    link: Arc<DiscordLink>,
    commands: mpsc::Sender<Admitted>,
    stopped: watch::Receiver<bool>,
    session: Option<Session>,
    identified: Option<Instant>,
    /// READY or RESUMED came on the last connection.
    worked: bool,
}

/// A random share of one, for the first heartbeat.
fn jitter() -> f64 {
    let mut b = [0u8; 4];
    match getrandom::fill(&mut b) {
        Ok(()) => f64::from(u32::from_le_bytes(b)) / (f64::from(u32::MAX) + 1.0),
        Err(_) => 0.5,
    }
}

/// What a close code asks for, from
/// <https://docs.discord.com/developers/topics/opcodes-and-status-codes#gateway>.
fn after_close(code: Option<u16>, session: &mut Option<Session>) -> End {
    match code {
        Some(4004) => {
            End::Stop("The bot token was refused. Set the bot up again with a new token.".into())
        }
        Some(c @ (4010..=4014)) => End::Stop(format!(
            "Discord refused the connection (code {c}). An update of this app may be needed."
        )),
        // The session is gone: normal closure, invalid seq, timed out.
        Some(1000 | 1001 | 4003 | 4007 | 4009) => {
            *session = None;
            End::Again
        }
        _ => End::Again,
    }
}

async fn send(socket: &mut Socket, payload: Value) -> LinkResult<()> {
    timeout(
        SEND_TIMEOUT,
        socket.send(Message::text(payload.to_string())),
    )
    .await
    .map_err(|_| lost("the Gateway did not take a message"))?
    .map_err(|_| lost("the connection to the Gateway was lost"))
}

fn lost(why: &str) -> LinkError {
    ChannelError::Transient(why.into()).into()
}

/// Close our side. `keep`: the session is resumed, which 1000 would end.
async fn close(socket: &mut Socket, keep: bool) {
    let code = if keep {
        CloseCode::Library(4000)
    } else {
        CloseCode::Normal
    };
    let frame = CloseFrame {
        code,
        reason: "".into(),
    };
    // The connection may be gone already; then there is nobody to tell.
    if timeout(Duration::from_secs(2), socket.close(Some(frame)))
        .await
        .is_err()
    {
        tracing::debug!("the Gateway did not take the close");
    }
}

impl Gateway {
    pub(crate) fn new(
        link: Arc<DiscordLink>,
        commands: mpsc::Sender<Admitted>,
        stopped: watch::Receiver<bool>,
    ) -> Self {
        Self {
            link,
            commands,
            stopped,
            session: None,
            identified: None,
            worked: false,
        }
    }

    /// Connect and stay connected until something ends it. `Ok(true)` when
    /// it should be tried again at once; errors are retried with back-off.
    pub(crate) async fn run_once(&mut self) -> LinkResult<bool> {
        self.worked = false;
        let rest = self.link.connected_rest()?;
        let result = self.connection(&rest).await;
        self.link.set_online(false);
        match result {
            Ok(End::Again) => Ok(self.worked),
            Ok(End::Quiet) => {
                self.session = None;
                Ok(false)
            }
            Ok(End::Stop(why)) => {
                self.session = None;
                self.link.give_up(&why).await;
                Ok(false)
            }
            // Not through `failed`: that would hold up the outbox as well.
            Ok(End::Later(secs)) => Err(ChannelError::RateLimited(secs).into()),
            Err(LinkError::Channel(e)) => Err(self.link.failed(e).await),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn worked(&self) -> bool {
        self.worked
    }

    async fn wanted_intents(&self) -> LinkResult<u64> {
        Ok(intents(!self.link.store.channels().await?.is_empty()))
    }

    async fn connection(&mut self, rest: &Arc<DiscordRest>) -> LinkResult<End> {
        let mut changes = self.link.changes();
        let intents = self.wanted_intents().await?;
        if self.session.as_ref().is_some_and(|s| s.intents != intents) {
            self.session = None;
        }
        let address = match &self.session {
            Some(s) => s.address.clone(),
            None => {
                let g = rest.gateway().await?;
                let limit = g.session_start_limit;
                if limit.remaining <= KEEP_STARTS {
                    return Ok(End::Later(limit.reset_after.div_ceil(1000)));
                }
                g.url
            }
        };
        let mut socket = match connect(rest, &address).await {
            Ok(s) => s,
            Err(e) => {
                // Its address may be the problem: start anew.
                self.session = None;
                return Err(e.into());
            }
        };
        let hello = timeout(HELLO_TIMEOUT, next_frame(&mut socket))
            .await
            .map_err(|_| lost("the Gateway said nothing"))??;
        let hello = match hello {
            Incoming::Frame(f) if f.op == op::HELLO => {
                serde_json::from_value::<Hello>(f.d).map_err(|_| lost("unexpected Hello"))?
            }
            Incoming::Closed(code) => return Ok(after_close(code, &mut self.session)),
            _ => return Err(lost("the Gateway did not say Hello")),
        };
        let every = Duration::from_millis(hello.heartbeat_interval.clamp(50, 600_000));
        let mut beat = Instant::now() + every.mul_f64(jitter());
        let mut unanswered = false;

        match &self.session {
            Some(s) => {
                let d = json!({ "token": rest.token, "session_id": s.id, "seq": s.seq });
                send(&mut socket, json!({ "op": op::RESUME, "d": d })).await?;
            }
            None => {
                if let Some(at) = self.identified {
                    sleep_until(at + IDENTIFY_EVERY).await;
                }
                self.identified = Some(Instant::now());
                let d = json!({
                    "token": rest.token,
                    "intents": intents,
                    "properties": { "os": "windows", "browser": "AmericanAI", "device": "AmericanAI" },
                });
                send(&mut socket, json!({ "op": op::IDENTIFY, "d": d })).await?;
            }
        }

        let mut stopped = self.stopped.clone();
        loop {
            if *stopped.borrow() {
                close(&mut socket, false).await;
                return Ok(End::Quiet);
            }
            tokio::select! {
                _ = stopped.changed() => {}
                _ = changes.changed() => {
                    let same = self.link.connected_rest().is_ok_and(|r| Arc::ptr_eq(&r, rest));
                    if !self.link.should_run().await? {
                        close(&mut socket, false).await;
                        return Ok(End::Quiet);
                    }
                    if !same || self.wanted_intents().await? != intents {
                        self.session = None;
                        close(&mut socket, false).await;
                        return Ok(End::Again);
                    }
                }
                () = sleep_until(beat) => {
                    if unanswered {
                        close(&mut socket, true).await;
                        return Ok(End::Again);
                    }
                    // A pairing code may have run out with nobody paired.
                    if !self.link.should_run().await? {
                        close(&mut socket, false).await;
                        return Ok(End::Quiet);
                    }
                    self.heartbeat(&mut socket).await?;
                    unanswered = true;
                    beat = Instant::now() + every;
                }
                got = next_frame(&mut socket) => match got? {
                    Incoming::Closed(code) => return Ok(after_close(code, &mut self.session)),
                    Incoming::Other => {}
                    Incoming::Frame(f) => {
                        if f.op == op::HEARTBEAT_ACK {
                            unanswered = false;
                        } else if let Some(end) = self.frame(&mut socket, f, intents).await? {
                            return Ok(end);
                        }
                    }
                },
            }
        }
    }

    async fn heartbeat(&self, socket: &mut Socket) -> LinkResult<()> {
        let seq = self.session.as_ref().and_then(|s| s.seq);
        send(socket, json!({ "op": op::HEARTBEAT, "d": seq })).await
    }

    async fn frame(
        &mut self,
        socket: &mut Socket,
        f: Frame,
        intents: u64,
    ) -> LinkResult<Option<End>> {
        match f.op {
            op::DISPATCH => {
                if let (Some(s), Some(seq)) = (self.session.as_mut(), f.s) {
                    s.seq = Some(seq);
                }
                self.dispatch(f, intents).await?;
            }
            op::HEARTBEAT => self.heartbeat(socket).await?,
            op::RECONNECT => {
                close(socket, true).await;
                return Ok(Some(End::Again));
            }
            op::INVALID_SESSION => {
                let resumable = f.d.as_bool().unwrap_or(false);
                if !resumable {
                    self.session = None;
                }
                close(socket, resumable).await;
                return Ok(Some(End::Again));
            }
            _ => {}
        }
        Ok(None)
    }

    async fn dispatch(&mut self, f: Frame, intents: u64) -> LinkResult<()> {
        match f.t.as_deref() {
            Some("READY") => {
                let r: Ready = serde_json::from_value(f.d).map_err(|_| lost("unexpected READY"))?;
                let bot = self.link.store.bot().await?;
                if bot.is_none_or(|b| b.bot_user_id != r.user.id) {
                    return Err(lost("the Gateway answered for another bot"));
                }
                self.session = Some(Session {
                    id: r.session_id,
                    address: r.resume_gateway_url,
                    seq: f.s,
                    intents,
                });
                self.worked = true;
                self.link.set_online(true);
            }
            Some("RESUMED") => {
                self.worked = true;
                self.link.set_online(true);
            }
            // Edits (MESSAGE_UPDATE) never count: a changed message is not
            // a new command.
            Some("MESSAGE_CREATE") => {
                let Some(m) = typed(f.d) else {
                    return Ok(());
                };
                match self.link.receive(m).await {
                    Ok(Some(a)) => match self.commands.try_send(a) {
                        Ok(()) => {}
                        // Not carried out, and whoever wrote it is told.
                        Err(mpsc::error::TrySendError::Full(a)) => {
                            tracing::warn!("too many Discord commands wait; one was turned away");
                            if let Err(e) = self.link.busy(a).await {
                                tracing::warn!(error = %e, "a turned-away Discord command could not be answered");
                            }
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => {
                            tracing::warn!(
                                "the Discord commands are no longer carried out; one was dropped"
                            );
                        }
                    },
                    Ok(None) => {}
                    // Not handled, and not tried again: nothing was done.
                    Err(e) => {
                        tracing::warn!(error = %e, "a Discord message could not be looked at")
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

enum Incoming {
    Frame(Frame),
    Closed(Option<u16>),
    /// Pings and unreadable text.
    Other,
}

async fn next_frame(socket: &mut Socket) -> LinkResult<Incoming> {
    match socket.next().await {
        None => Ok(Incoming::Closed(None)),
        Some(Err(_)) => Ok(Incoming::Closed(None)),
        Some(Ok(Message::Close(c))) => Ok(Incoming::Closed(c.map(|c| c.code.into()))),
        Some(Ok(Message::Text(t))) => {
            Ok(serde_json::from_str(t.as_str()).map_or(Incoming::Other, Incoming::Frame))
        }
        Some(Ok(_)) => Ok(Incoming::Other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Option<Session> {
        Some(Session {
            id: "s".into(),
            address: "wss://gateway.discord.gg".into(),
            seq: Some(1),
            intents: 0,
        })
    }

    #[test]
    fn only_the_intents_that_are_needed_and_none_privileged() {
        assert_eq!(intents(false), 4096);
        assert_eq!(intents(true), 4608);
        let privileged = (1 << 1) | (1 << 8) | (1 << 15);
        assert_eq!(intents(true) & privileged, 0);
    }

    #[test]
    fn close_codes() {
        for code in [4004, 4010, 4011, 4012, 4013, 4014] {
            assert!(matches!(
                after_close(Some(code), &mut session()),
                End::Stop(_)
            ));
        }
        for (code, resumes) in [
            (None, true),
            (Some(1006), true),
            (Some(4000), true),
            (Some(4008), true),
            (Some(1000), false),
            (Some(4007), false),
            (Some(4009), false),
        ] {
            let mut s = session();
            assert_eq!(after_close(code, &mut s), End::Again);
            assert_eq!(s.is_some(), resumes, "{code:?}");
        }
    }

    #[test]
    fn jitter_is_a_share_of_one() {
        for _ in 0..100 {
            assert!((0.0..1.0).contains(&jitter()));
        }
    }
}
