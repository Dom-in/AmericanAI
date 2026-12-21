//! Held tool calls for the Discord account chosen for approvals: the phone
//! link's [`Feed`], on the owner link under the bot.
//!
//! While nobody is chosen, nothing is queued and the feed starts anew, so
//! the calls already held when the owner turns approvals on are offered
//! once, as at a start of the app (unlocked and outside quiet hours).

use crate::AppCore;
use crate::phone_link::ChannelActors;
use crate::phone_link::feed::Feed;
use aai_comms::NotificationKind;
use aai_ownerlink::discord::DiscordLink;
use aai_security::Clock;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

/// How often held tool calls are compared with what Discord was told.
const FEED_EVERY: Duration = Duration::from_secs(15);

pub(super) fn spawn(
    core: AppCore,
    link: Arc<DiscordLink>,
    actors: Arc<dyn ChannelActors>,
    clock: Arc<dyn Clock>,
) -> tokio::task::JoinHandle<()> {
    let mut deliveries = core.notifications.subscribe();
    tokio::spawn(async move {
        let fresh = || Feed::new(actors.clone(), clock.clone());
        let mut feed = fresh();
        let mut tick = tokio::time::interval(FEED_EVERY);
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                d = deliveries.recv() => match d {
                    Ok(d) if matches!(d.notification.kind, NotificationKind::ApprovalNeeded) => {}
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                },
            }
            match link.approvals_on().await {
                Ok(true) => feed.sync(&core, link.approvals()).await,
                Ok(false) => feed = fresh(),
                Err(e) => {
                    tracing::warn!(error = %e, "could not tell whether approvals from Discord are on")
                }
            }
        }
    })
}
