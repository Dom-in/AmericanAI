//! Approvals from Discord against the loopback stand-in: off by default,
//! only the chosen account in its own direct messages, only what may be
//! approved off the desk, each code and message once (also after a
//! restart), never from an edit, and the emergency stop first.

mod discord_fake;

use aai_core::RiskLevel;
use aai_gateway::MemorySecretStore;
use aai_ownerlink::discord::*;
use aai_ownerlink::*;
use aai_security::{Clock, ManualClock};
use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use discord_fake::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What reached the app.
#[derive(Default)]
struct App {
    decisions: Mutex<Vec<ChannelDecision>>,
    stops: Mutex<Vec<StopRequest>>,
    audit: Mutex<Vec<LinkEvent>>,
    /// The app's emergency stop: no approval is applied while it holds.
    stopped: Mutex<bool>,
}

#[async_trait]
impl ChatCommands for App {
    async fn run(&self, _: &ChatCaller, command: ChatCommand) -> ChatReply {
        assert!(
            !matches!(command, ChatCommand::Decide { .. }),
            "a decision never reaches the app as a command"
        );
        ChatReply::Text(format!("did {}", command.name()))
    }
}
#[async_trait]
impl EmergencyStop for App {
    async fn engage(&self, r: &StopRequest) -> StopReport {
        *self.stopped.lock().unwrap() = true;
        self.stops.lock().unwrap().push(r.clone());
        StopReport { saved: true }
    }
}
#[async_trait]
impl AuditSink for App {
    async fn record(&self, e: &LinkEvent) {
        self.audit.lock().unwrap().push(e.clone());
    }
}
#[async_trait]
impl DecisionSink for App {
    async fn decide(&self, d: &ChannelDecision) -> DecisionOutcome {
        if *self.stopped.lock().unwrap() && d.verdict == PhoneVerdict::AllowOnce {
            return DecisionOutcome::Refused("the emergency stop is on".into());
        }
        self.decisions.lock().unwrap().push(d.clone());
        DecisionOutcome::Applied
    }
}

struct World {
    fake: Fake,
    link: Arc<DiscordLink>,
    app: Arc<App>,
    clock: ManualClock,
    owner: aai_security::Actor,
    running: Option<DiscordHandle>,
}

/// Set up, running, `OWNER` and `FRIEND` paired, approvals still off.
async fn world() -> World {
    let fake = Fake::serve().await;
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let security = aai_security::SecurityService::new(
        db.clone(),
        aai_core::EventBus::default(),
        Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let app = Arc::new(App::default());
    let clock = ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 18, 9, 0, 0).unwrap());
    let link = Arc::new(DiscordLink::new(
        db.pool().clone(),
        Arc::new(MemorySecretStore::default()),
        Arc::new(DiscordFactory::loopback(fake.port).unwrap()),
        Hooks {
            decisions: app.clone(),
            stop: app.clone(),
            audit: app.clone(),
        },
        app.clone(),
        Arc::new(clock.clone()),
        LinkConfig::default(),
    ));
    let mut w = World {
        fake,
        link,
        app,
        clock,
        owner,
        running: None,
    };
    w.link.set_up(&w.owner, TOKEN).await.unwrap();
    w.link.add_person(&w.owner, OWNER, "Me").await.unwrap();
    w.link.add_person(&w.owner, FRIEND, "Friend").await.unwrap();
    w.start();
    w.pair(OWNER, OWNER_DM).await;
    w.pair(FRIEND, FRIEND_DM).await;
    w
}

fn notice(id: &str, risk: RiskLevel, destructive: bool) -> ApprovalNotice {
    ApprovalNotice {
        approval_id: id.into(),
        approval_kind: "tool_call".into(),
        title: format!("Ship {id}"),
        employee: "Ada".into(),
        action_summary: "cargo publish --token sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            .into(),
        risk,
        destructive,
    }
}

impl World {
    fn start(&mut self) {
        self.running = Some(aai_ownerlink::discord::spawn(self.link.clone()));
    }

    async fn restart(&mut self) {
        self.running.take().unwrap().shutdown().await;
        let seen = self.fake.lock().identifies.len();
        self.start();
        self.fake
            .until("a new connection", |s| s.identifies.len() > seen)
            .await;
        self.fake.until_online().await;
    }

    fn millis(&self) -> i64 {
        self.clock.now().timestamp_millis()
    }

    async fn pair(&self, user: &str, dm: &str) {
        let code = self.link.begin_pairing(&self.owner).await.unwrap().code;
        self.fake.until_online().await;
        self.fake.say(self.millis(), user, dm, None, &code);
        self.fake.until_posted(dm, "Paired").await;
    }

    async fn approvals_for(&self, user: &str) {
        self.link.set_approver(&self.owner, user).await.unwrap();
        assert_eq!(
            self.link.status().await.unwrap().approver.as_deref(),
            Some(user)
        );
    }

    /// Queue a held action and return the code in the message about it.
    async fn offer(&self, n: &ApprovalNotice) -> String {
        assert!(
            self.link
                .approvals()
                .notify(&Notice::Approval(n.clone()))
                .await
                .unwrap()
        );
        self.fake.until_posted(OWNER_DM, &n.title).await;
        let message = self
            .fake
            .posted(OWNER_DM)
            .into_iter()
            .rfind(|t| t.contains(&n.title))
            .unwrap();
        let at = message.find("**deny ").expect("a code to deny") + "**deny ".len();
        message[at..at + 9].to_string()
    }

    fn dm(&self, text: &str) {
        self.fake.say(self.millis(), OWNER, OWNER_DM, None, text);
    }

    /// Write and wait for the next answer in the owner's direct messages.
    async fn answer(&self, user: &str, dm: &str, guild: Option<&str>, text: &str) -> String {
        let n = self.fake.posted(OWNER_DM).len() + self.fake.posted(FRIEND_DM).len();
        self.fake.say(self.millis(), user, dm, guild, text);
        let more = |s: &Inner| {
            s.posts
                .iter()
                .filter(|(c, _)| c == OWNER_DM || c == FRIEND_DM)
                .count()
                > n
        };
        self.fake.until(text, more).await;
        let s = self.fake.lock();
        let last = s
            .posts
            .iter()
            .rfind(|(c, _)| c == OWNER_DM || c == FRIEND_DM)
            .unwrap();
        last.1["content"].as_str().unwrap().to_string()
    }

    async fn owner_says(&self, text: &str) -> String {
        self.answer(OWNER, OWNER_DM, None, text).await
    }

    fn decided(&self) -> Vec<(String, PhoneVerdict)> {
        let d = self.app.decisions.lock().unwrap();
        d.iter()
            .map(|d| (d.approval_id.clone(), d.verdict))
            .collect()
    }

    async fn logged(&self, kind: &str, detail: &str) -> bool {
        let all = self.link.events(200).await.unwrap();
        all.iter()
            .any(|e| e.kind == kind && e.detail.contains(detail))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn off_by_default_and_only_the_owner_turns_it_on() {
    let w = world().await;
    assert_eq!(w.link.status().await.unwrap().approver, None);
    // Nobody to tell, so nothing is queued.
    let held = Notice::Approval(notice("a-1", RiskLevel::Low, false));
    assert!(!w.link.approvals().notify(&held).await.unwrap());
    assert!(!w.link.approvals_on().await.unwrap());
    let said = w.owner_says("approve K7QX-2MPA").await;
    assert!(said.contains("off for this account"), "{said}");
    assert!(w.decided().is_empty());

    let system = aai_security::Actor::System;
    let refused = w.link.set_approver(&system, OWNER).await;
    assert!(matches!(refused, Err(LinkError::NotAuthorised)));
    // Not confirmed, not on the list.
    w.link
        .add_person(&w.owner, "1300000000000000601", "New")
        .await
        .unwrap();
    for who in ["1300000000000000601", STRANGER] {
        assert!(w.link.set_approver(&w.owner, who).await.is_err(), "{who}");
    }
    w.approvals_for(OWNER).await;
    assert!(
        w.logged("ownerlink.approvals_on", "one confirmed account")
            .await
    );
    let help = w.owner_says("help").await;
    assert!(help.contains("approve"), "{help}");
    // Anyone may turn it off, and the codes die with it.
    let code = w.offer(&notice("a-2", RiskLevel::Low, false)).await;
    w.link.approvals_off().await.unwrap();
    let said = w.owner_says(&format!("approve {code}")).await;
    assert!(said.contains("off for this account"), "{said}");
    assert!(w.decided().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_owner_approves_once_in_plain_words_without_secrets() {
    let w = world().await;
    w.approvals_for(OWNER).await;
    let n = notice("a-1", RiskLevel::Medium, false);
    let code = w.offer(&n).await;
    let message = w
        .fake
        .posted(OWNER_DM)
        .into_iter()
        .rfind(|t| t.contains("Ship a-1"))
        .unwrap();
    assert!(message.contains("Employee: Ada"), "{message}");
    assert!(message.contains("Risk: medium"), "{message}");
    assert!(
        message.contains(&format!("**approve {code}**")),
        "{message}"
    );
    assert!(!message.contains("sk-ant-api03-AAAA"), "{message}");
    // Nothing was sent anywhere else.
    assert!(!w.fake.posted(FRIEND_DM).join(" ").contains("Ship a-1"));

    // An edit of a message is never read.
    let m = w.fake.message(
        w.millis(),
        OWNER,
        OWNER_DM,
        None,
        &format!("approve {code}"),
    );
    w.fake.event("MESSAGE_UPDATE", m);
    let said = w
        .owner_says(&format!("approve {}", code.to_lowercase()))
        .await;
    assert_eq!(said, "Allowed once.");
    assert_eq!(w.decided(), [("a-1".to_string(), PhoneVerdict::AllowOnce)]);
    let d = w.app.decisions.lock().unwrap()[0].clone();
    assert_eq!(d.channel, ChannelKind::Discord);
    assert_eq!(d.approval_kind, "tool_call");
    let audited = w.app.audit.lock().unwrap().clone();
    assert!(audited.iter().any(|e| e.kind == "ownerlink.decision"
        && e.approval_id.as_deref() == Some("a-1")
        && e.detail == "allowed once from Discord"));

    // Used: neither verdict works again.
    for again in [format!("approve {code}"), format!("deny {code}")] {
        let said = w.owner_says(&again).await;
        assert!(said.contains("not valid any more"), "{said}");
    }
    assert!(
        w.logged("ownerlink.decision_refused", "code already used")
            .await
    );
    assert_eq!(w.decided().len(), 1);

    // Deny works the same way.
    let code = w.offer(&notice("a-2", RiskLevel::Low, false)).await;
    assert_eq!(w.owner_says(&format!("deny {code}")).await, "Denied.");
    assert_eq!(w.decided()[1], ("a-2".to_string(), PhoneVerdict::Deny));

    // Run out.
    let code = w.offer(&notice("a-3", RiskLevel::Low, false)).await;
    w.clock.advance_secs(31 * 60);
    let said = w.owner_says(&format!("approve {code}")).await;
    assert!(said.contains("not valid any more"), "{said}");
    assert!(w.logged("ownerlink.decision_refused", "code expired").await);
    assert_eq!(w.decided().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_or_another_listed_account_decides_nothing() {
    let w = world().await;
    w.approvals_for(OWNER).await;
    let code = w.offer(&notice("a-1", RiskLevel::Low, false)).await;
    let posts = counts(&w.fake)["posts"];
    // Not on the list: no answer at all.
    for text in [format!("approve {code}"), format!("deny {code}")] {
        w.fake.say(w.millis(), STRANGER, STRANGER_DM, None, &text);
        // Not on the list, writing in the owner's conversation.
        w.fake.say(w.millis(), STRANGER, OWNER_DM, None, &text);
    }
    // On the list and confirmed, but not chosen: told so.
    let said = w
        .answer(FRIEND, FRIEND_DM, None, &format!("approve {code}"))
        .await;
    assert!(said.contains("off for this account"), "{said}");
    assert_eq!(
        counts(&w.fake)["posts"],
        posts + 1,
        "only the friend is answered"
    );
    assert!(
        w.logged("ownerlink.rejected_sender", "not on the list")
            .await
    );
    assert!(
        w.logged("ownerlink.decision_refused", "may not decide approvals")
            .await
    );
    assert!(w.decided().is_empty());
    // The code is still the owner's to use.
    assert_eq!(
        w.owner_says(&format!("approve {code}")).await,
        "Allowed once."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_channel_decides_nothing() {
    let w = world().await;
    w.link.add_channel(&w.owner, ROOM).await.unwrap();
    w.link
        .set_channel_details(&w.owner, ROOM, true)
        .await
        .unwrap();
    w.fake
        .until("the new intents", |s| s.identifies.len() == 2)
        .await;
    w.fake.until_online().await;
    w.approvals_for(OWNER).await;
    let code = w.offer(&notice("a-1", RiskLevel::Low, false)).await;

    let said = w
        .answer(
            OWNER,
            ROOM,
            Some(GUILD),
            &format!("<@{BOT}> approve {code}"),
        )
        .await;
    assert!(said.contains("never in a server channel"), "{said}");
    assert!(!w.fake.posted(ROOM).join(" ").contains("Allowed"));
    assert!(
        w.logged("ownerlink.decision_refused", "server channel")
            .await
    );
    assert!(w.decided().is_empty());
    // Still good in the direct message.
    assert_eq!(
        w.owner_says(&format!("approve {code}")).await,
        "Allowed once."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_only_the_desk_may_approve_can_only_be_denied() {
    let w = world().await;
    w.approvals_for(OWNER).await;
    for (id, risk, destructive) in [
        ("crit", RiskLevel::Critical, false),
        ("dest", RiskLevel::Low, true),
    ] {
        let n = notice(id, risk, destructive);
        let code = w.offer(&n).await;
        let message = w
            .fake
            .posted(OWNER_DM)
            .into_iter()
            .rfind(|t| t.contains(&n.title))
            .unwrap();
        assert!(!message.contains("**approve"), "{message}");
        assert!(message.contains("only be approved in the app"), "{message}");
        let said = w.owner_says(&format!("approve {code}")).await;
        assert!(said.contains("only be approved in the app"), "{said}");
        assert!(w.decided().iter().all(|(a, _)| a != id));
        assert_eq!(w.owner_says(&format!("deny {code}")).await, "Denied.");
    }
    assert!(
        w.logged("ownerlink.decision_refused", "only the desk")
            .await
    );
    assert_eq!(
        w.decided(),
        [
            ("crit".to_string(), PhoneVerdict::Deny),
            ("dest".to_string(), PhoneVerdict::Deny)
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_message_decides_nothing_also_after_a_restart() {
    let mut w = world().await;
    w.approvals_for(OWNER).await;
    let code = w.offer(&notice("a-1", RiskLevel::Low, false)).await;
    let approve = w.fake.message(
        w.millis(),
        OWNER,
        OWNER_DM,
        None,
        &format!("approve {code}"),
    );
    w.fake.event("MESSAGE_CREATE", approve.clone());
    w.fake.until_posted(OWNER_DM, "Allowed once.").await;
    w.fake.event("MESSAGE_CREATE", approve.clone());

    // A new held action, then the old message again after a restart.
    let code = w.offer(&notice("a-2", RiskLevel::Low, false)).await;
    w.restart().await;
    w.fake.event("MESSAGE_CREATE", approve);
    let old = w.fake.message(
        w.millis() - 1,
        OWNER,
        OWNER_DM,
        None,
        &format!("approve {code}"),
    );
    w.fake.event("MESSAGE_CREATE", old);
    // Messages act in order: once this is answered, the replays were seen.
    assert_eq!(w.owner_says("status").await, "did status");
    assert_eq!(w.decided(), [("a-1".to_string(), PhoneVerdict::AllowOnce)]);
    assert!(
        w.logged("ownerlink.command_refused", "handled before")
            .await
    );
    // The code of a-2 is still good in a new message.
    assert_eq!(
        w.owner_says(&format!("approve {code}")).await,
        "Allowed once."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_emergency_stop_wins() {
    let w = world().await;
    w.approvals_for(OWNER).await;
    let first = w.offer(&notice("a-1", RiskLevel::Low, false)).await;
    let second = w.offer(&notice("a-2", RiskLevel::Low, false)).await;
    // The stop and an approval right behind it: the stop acts at once and
    // voids every code, so the approval waiting behind it finds none.
    w.dm("stop");
    w.dm(&format!("approve {first}"));
    w.fake.until_posted(OWNER_DM, "emergency stop is on").await;
    w.fake.until_posted(OWNER_DM, "not valid any more").await;
    assert_eq!(w.app.stops.lock().unwrap().len(), 1);
    let said = w.owner_says(&format!("approve {second}")).await;
    assert!(said.contains("not valid any more"), "{said}");
    assert!(w.decided().is_empty());

    // A held action offered while the stop holds: the app refuses it.
    let code = w.offer(&notice("a-3", RiskLevel::Low, false)).await;
    let said = w.owner_says(&format!("approve {code}")).await;
    assert_eq!(said, "Not applied. Check your desk.");
    assert!(w.logged("ownerlink.decision", "emergency stop is on").await);
    assert!(w.decided().is_empty());
    tokio::time::sleep(Duration::from_millis(50)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn taking_the_account_off_the_list_ends_its_approvals() {
    let w = world().await;
    w.approvals_for(OWNER).await;
    w.offer(&notice("a-1", RiskLevel::Low, false)).await;
    w.link.remove_person(&w.owner, OWNER).await.unwrap();
    let s = w.link.status().await.unwrap();
    assert_eq!(s.approver, None);
    assert!(!w.link.approvals_on().await.unwrap());
    let held = Notice::Approval(notice("a-2", RiskLevel::Low, false));
    assert!(!w.link.approvals().notify(&held).await.unwrap());
}
