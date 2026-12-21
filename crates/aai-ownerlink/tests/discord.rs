//! The Discord bot against a loopback stand-in: who is heard, replays and
//! forgeries, where answers go, the Gateway's rules, and that the token
//! stays in the credential store. Discord itself is never contacted.

mod discord_fake;
mod support;

use aai_gateway::{MemorySecretStore, SecretStore};
use aai_ownerlink::discord::*;
use aai_ownerlink::*;
use aai_security::{Clock, ManualClock};
use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use discord_fake::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What reached the app.
#[derive(Default)]
struct App {
    commands: Mutex<Vec<(ChatCaller, ChatCommand)>>,
    stops: Mutex<Vec<StopRequest>>,
    audit: Mutex<Vec<LinkEvent>>,
    /// Held by a test to keep commands from finishing.
    gate: tokio::sync::RwLock<()>,
}

#[async_trait]
impl ChatCommands for App {
    async fn run(&self, caller: &ChatCaller, command: ChatCommand) -> ChatReply {
        let _open = self.gate.read().await;
        self.commands
            .lock()
            .unwrap()
            .push((caller.clone(), command.clone()));
        match command {
            ChatCommand::Ask(_) => ChatReply::Asked {
                text: "Sent to Ada.".into(),
                message_id: "m-1".into(),
                employee_id: "e-ada".into(),
            },
            c => ChatReply::Text(format!("did {}", c.name())),
        }
    }
}
#[async_trait]
impl EmergencyStop for App {
    async fn engage(&self, r: &StopRequest) -> StopReport {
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
    async fn decide(&self, _: &ChannelDecision) -> DecisionOutcome {
        panic!("Discord decides nothing")
    }
}

struct World {
    fake: Fake,
    link: Arc<DiscordLink>,
    app: Arc<App>,
    secrets: Arc<MemorySecretStore>,
    clock: ManualClock,
    db: aai_storage::Db,
    owner: aai_security::Actor,
    running: Option<DiscordHandle>,
}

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
    let secrets = Arc::new(MemorySecretStore::default());
    let clock = ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 18, 9, 0, 0).unwrap());
    let link = DiscordLink::new(
        db.pool().clone(),
        secrets.clone(),
        Arc::new(DiscordFactory::loopback(fake.port).unwrap()),
        Hooks {
            decisions: app.clone(),
            stop: app.clone(),
            audit: app.clone(),
        },
        app.clone(),
        Arc::new(clock.clone()),
        LinkConfig::default(),
    );
    World {
        fake,
        link: Arc::new(link),
        app,
        secrets,
        clock,
        db,
        owner,
        running: None,
    }
}

impl World {
    /// Set up, running, with `OWNER` paired.
    async fn paired() -> Self {
        let mut w = world().await;
        w.link.set_up(&w.owner, TOKEN).await.unwrap();
        w.link.add_person(&w.owner, OWNER, "Me").await.unwrap();
        w.start();
        w.pair(OWNER, OWNER_DM).await;
        w
    }

    /// The same with the channel `ROOM`.
    async fn with_room(details: bool) -> Self {
        let w = Self::paired().await;
        w.link.add_channel(&w.owner, ROOM).await.unwrap();
        let link = &w.link;
        link.set_channel_details(&w.owner, ROOM, details)
            .await
            .unwrap();
        // Listening in channels needs one more intent: a new connection.
        w.fake
            .until("the new intents", |s| s.identifies.len() == 2)
            .await;
        w.fake.until_online().await;
        w
    }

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

    fn dm(&self, text: &str) {
        self.fake.say(self.millis(), OWNER, OWNER_DM, None, text);
    }

    fn commands(&self) -> Vec<ChatCommand> {
        let c = self.app.commands.lock().unwrap();
        c.iter().map(|(_, c)| c.clone()).collect()
    }

    fn stops(&self) -> usize {
        self.app.stops.lock().unwrap().len()
    }

    /// Everything sent so far was looked at: a command after it is done.
    async fn settled(&self) {
        let before = self.fake.posted(OWNER_DM).len();
        let tasks = |w: &Self| {
            w.commands()
                .iter()
                .filter(|c| **c == ChatCommand::Tasks)
                .count()
        };
        let asked = tasks(self);
        self.dm("tasks");
        // Messages act in order, so once this "tasks" has acted, every earlier
        // one has too. A late answer to an earlier message must not count.
        for _ in 0..1500 {
            if tasks(self) > asked {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(
            tasks(self) > asked,
            "it did not happen: a later command acts"
        );
        let done = |s: &Inner| s.posts.iter().filter(|(c, _)| c == OWNER_DM).count() > before;
        self.fake.until("a later command is answered", done).await;
    }

    async fn events(&self) -> Vec<(String, String)> {
        let all = self.link.events(200).await.unwrap();
        all.into_iter().map(|e| (e.kind, e.detail)).collect()
    }

    async fn logged(&self, kind: &str, detail: &str) -> bool {
        let all = self.events().await;
        all.iter().any(|(k, d)| k == kind && d.contains(detail))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn off_by_default_and_quiet_until_somebody_pairs() {
    let mut w = world().await;
    w.start();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(counts(&w.fake)["requests"], 0);
    assert!(!w.link.status().await.unwrap().enabled);

    w.link.set_up(&w.owner, TOKEN).await.unwrap();
    let s = w.link.status().await.unwrap();
    assert!(s.enabled && !s.online);
    let bot = s.bot.unwrap();
    assert!(bot.is_public, "the owner is told");
    let invite =
        format!("https://discord.com/oauth2/authorize?client_id={APP}&scope=bot&permissions=3072");
    assert_eq!(s.invite_url, Some(invite));
    // No code without somebody to send it.
    assert!(w.link.begin_pairing(&w.owner).await.is_err());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(counts(&w.fake)["connections"], 0, "nobody to listen to");

    w.link.add_person(&w.owner, OWNER, "Me").await.unwrap();
    w.pair(OWNER, OWNER_DM).await;
    let s = w.link.status().await.unwrap();
    assert!(s.online && s.people[0].paired_at.is_some() && !s.pairing_active);
    let id = w.fake.lock().identifies[0].clone();
    assert_eq!(id["intents"], 4096, "direct messages only");
    assert_eq!(id["token"], TOKEN);

    w.dm("status");
    w.fake.until_posted(OWNER_DM, "did status").await;
    assert_eq!(w.commands(), [ChatCommand::Status]);

    // Off: the token goes, and the connection.
    assert!(w.link.disable(&w.owner, false).await.is_err());
    w.link.disable(&w.owner, true).await.unwrap();
    w.fake
        .until("it disconnects", |s| !s.closed.is_empty())
        .await;
    assert_eq!(w.fake.lock().closed, [Some(1000)]);
    let secret = w.secrets.get("ownerlink.discord.bot_token").unwrap();
    assert!(secret.is_none());
    let s = w.link.status().await.unwrap();
    assert!(!s.enabled && s.people.is_empty() && s.bot.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_is_heard_or_answered() {
    let w = World::with_room(true).await;
    w.link.add_person(&w.owner, FRIEND, "Friend").await.unwrap();
    let now = w.millis();
    let at_bot = |t: &str| format!("<@{BOT}> {t}");
    let before = counts(&w.fake)["posts"];

    // Not on the list, with the owner's display name.
    w.fake.say(now, STRANGER, STRANGER_DM, None, "stop");
    w.fake
        .say(now, STRANGER, ROOM, Some(GUILD), &at_bot("stop"));
    // On the list, not paired.
    w.fake.say(now, FRIEND, FRIEND_DM, None, "stop");
    w.fake
        .say(now, FRIEND, ROOM, Some(GUILD), &at_bot("new task: x"));
    // The owner's id on something a person did not type.
    for (key, value) in [
        ("webhook_id", json!("1300000000000000777")),
        ("application_id", json!("1300000000000000777")),
        ("type", json!(20)),
        (
            "author",
            json!({ "id": OWNER, "username": "dom", "bot": true }),
        ),
        (
            "author",
            json!({ "id": OWNER, "username": "dom", "system": true }),
        ),
        ("author", json!({ "username": "dom" })),
        ("id", json!("x")),
    ] {
        let mut m = w.fake.message(now, OWNER, OWNER_DM, None, "stop");
        m[key] = value;
        w.fake.event("MESSAGE_CREATE", m);
    }
    // The owner, where the bot was not allowed: another channel, another
    // server, another conversation, and without addressing it.
    w.fake
        .say(now, OWNER, OTHER_ROOM, Some(GUILD), &at_bot("stop"));
    w.fake.say(now, OWNER, ROOM, Some(APP), &at_bot("stop"));
    w.fake.say(now, OWNER, STRANGER_DM, None, "stop");
    w.fake.say(now, OWNER, ROOM, Some(GUILD), "stop");
    w.fake
        .say(now, OWNER, ROOM, Some(GUILD), &format!("no <@{BOT}> stop"));
    // Changing an old message is not a command.
    let m = w.fake.message(now, OWNER, OWNER_DM, None, "stop");
    w.fake.event("MESSAGE_UPDATE", m);

    w.settled().await;
    assert_eq!(w.stops(), 0);
    assert_eq!(w.commands(), [ChatCommand::Tasks], "only the last one");
    assert_eq!(counts(&w.fake)["posts"], before + 1, "no answer to anybody");
    assert!(
        w.logged("ownerlink.rejected_sender", "not on the list")
            .await
    );
    assert!(w.logged("ownerlink.rejected_sender", "not paired").await);
    assert!(
        w.logged("ownerlink.command_refused", "another conversation")
            .await
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_acts_once_also_after_a_restart() {
    let mut w = World::paired().await;
    let now = w.millis();
    let status = w.fake.message(now, OWNER, OWNER_DM, None, "status");
    let stop = w.fake.message(now, OWNER, OWNER_DM, None, "stop");
    for m in [&status, &status, &stop, &stop, &status] {
        w.fake.event("MESSAGE_CREATE", m.clone());
    }
    w.settled().await;
    assert_eq!(w.commands(), [ChatCommand::Status, ChatCommand::Tasks]);
    assert_eq!(w.stops(), 1);
    assert!(
        w.logged("ownerlink.command_refused", "handled before")
            .await
    );

    w.restart().await;
    // The owner released the stop meanwhile; the old message must not act.
    for m in [status, stop] {
        w.fake.event("MESSAGE_CREATE", m);
    }
    w.settled().await;
    assert_eq!(w.commands().len(), 3);
    assert_eq!(w.stops(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn late_future_and_too_many_messages_do_nothing() {
    let w = World::paired().await;
    let now = w.millis();
    let minute = 60_000;
    // Dated in the future: refused, and later messages still count.
    w.fake
        .say(now + 60 * minute, OWNER, OWNER_DM, None, "status");
    w.settled().await;
    assert_eq!(w.commands(), [ChatCommand::Tasks]);
    assert!(w.logged("ownerlink.command_refused", "in the future").await);

    // Delivered 20 minutes late by a resumed connection.
    let late = w
        .fake
        .message(w.millis(), OWNER, OWNER_DM, None, "new task: x");
    let stop = w.fake.message(w.millis(), OWNER, OWNER_DM, None, "stop");
    w.clock.advance_secs(20 * 60);
    w.fake.event("MESSAGE_CREATE", late);
    w.fake.until_posted(OWNER_DM, "reached me late").await;
    // Stopping late is still the safe thing to do.
    w.fake.event("MESSAGE_CREATE", stop);
    w.fake.until_posted(OWNER_DM, "emergency stop is on").await;
    assert_eq!(w.stops(), 1);
    assert_eq!(w.commands(), [ChatCommand::Tasks]);

    w.clock.advance_secs(2 * 60);
    for _ in 0..40 {
        w.dm("help");
    }
    w.dm("stop");
    let stopped = || w.stops() == 2;
    for _ in 0..500 {
        if stopped() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(stopped(), "the stop is never held up");
    let many = w.events().await;
    let many = many.iter().filter(|(_, d)| d.contains("too many"));
    assert_eq!(many.count(), 1, "said once");
    let helped = w.events().await;
    let helped = helped.iter().filter(|(_, d)| d.contains("\"help\""));
    assert!(helped.count() <= 20);
}

/// When so many commands wait that one more cannot, it is not dropped
/// silently: whoever wrote it is told to send it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_finds_too_many_waiting_is_answered() {
    let w = World::paired().await;
    w.link.add_person(&w.owner, FRIEND, "Friend").await.unwrap();
    w.pair(FRIEND, FRIEND_DM).await;
    let held = w.app.gate.write().await;
    // 17 each stays under the limit per person and minute; 34 are more
    // than the one carried out (and held) and the 32 that may wait.
    for _ in 0..17 {
        w.dm("tasks");
    }
    for _ in 0..17 {
        w.fake.say(w.millis(), FRIEND, FRIEND_DM, None, "tasks");
    }
    w.fake.until_posted(FRIEND_DM, "still waiting").await;
    assert!(
        w.logged(
            "ownerlink.command_refused",
            "too many commands were waiting"
        )
        .await
    );
    // Released, what waited is carried out, and later commands too.
    drop(held);
    w.settled().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_needs_the_list_the_code_and_a_direct_message() {
    let mut w = world().await;
    w.link.set_up(&w.owner, TOKEN).await.unwrap();
    for bad in ["dom", "dom#1234", "<@1300000000000000201>", "", BOT, APP] {
        assert!(w.link.add_person(&w.owner, bad, "").await.is_err(), "{bad}");
    }
    w.link.add_person(&w.owner, OWNER, "Me").await.unwrap();
    assert!(w.link.add_person(&w.owner, OWNER, "Me").await.is_err());
    w.start();
    let code = w.link.begin_pairing(&w.owner).await.unwrap().code;
    w.fake.until_online().await;
    let now = w.millis();
    let wrong = if code.starts_with('A') {
        "BBBBBBBB"
    } else {
        "AAAAAAAA"
    };

    // A stranger with the right code, many wrong ones from strangers: they
    // neither pair nor use the code up.
    w.fake.say(now, STRANGER, STRANGER_DM, None, &code);
    for i in 0..30 {
        let who = format!("13000000000000006{i:02}");
        w.fake.say(now, &who, STRANGER_DM, None, wrong);
    }
    // The right account in a channel, then with a wrong code.
    let in_room = format!("<@{BOT}> {code}");
    w.fake.say(now, OWNER, ROOM, Some(GUILD), &in_room);
    w.fake.say(now, OWNER, OWNER_DM, None, wrong);
    w.fake.say(now, OWNER, OWNER_DM, None, "status");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let s = w.link.status().await.unwrap();
    assert!(s.pairing_active && s.people[0].paired_at.is_none());
    assert_eq!(counts(&w.fake)["posts"], 0);

    w.fake.say(now, OWNER, OWNER_DM, None, &code.to_lowercase());
    w.fake.until_posted(OWNER_DM, "Paired").await;
    assert!(w.commands().is_empty());

    // Used up: a second account needs its own code.
    w.link.add_person(&w.owner, FRIEND, "Friend").await.unwrap();
    w.fake.say(now, FRIEND, FRIEND_DM, None, &code);
    w.settled().await;
    let s = w.link.status().await.unwrap();
    assert!(s.people[1].paired_at.is_none());

    // Expired.
    let code = w.link.begin_pairing(&w.owner).await.unwrap().code;
    w.clock.advance_secs(11 * 60);
    w.fake.say(w.millis(), FRIEND, FRIEND_DM, None, &code);
    w.settled().await;
    assert!(w.link.status().await.unwrap().people[1].paired_at.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn taking_an_account_off_the_list_works_at_once() {
    let w = World::paired().await;
    w.link.add_person(&w.owner, FRIEND, "Friend").await.unwrap();
    w.pair(FRIEND, FRIEND_DM).await;
    w.fake
        .say(w.millis(), FRIEND, FRIEND_DM, None, "ask Ada hi");
    w.fake.until_posted(FRIEND_DM, "Sent to Ada").await;
    let ask = w.link.asks().await.unwrap().remove(0);

    w.link.remove_person(&w.owner, FRIEND).await.unwrap();
    assert!(w.link.asks().await.unwrap().is_empty());
    // An answer that was on its way is not sent any more.
    w.link
        .answer(&ask, "the secret plan", false, false)
        .await
        .unwrap();
    w.fake.say(w.millis(), FRIEND, FRIEND_DM, None, "status");
    w.settled().await;
    assert_eq!(w.commands().len(), 2, "{:?}", w.commands());
    assert!(!w.fake.posted(FRIEND_DM).join(" ").contains("secret plan"));

    // Paused: nothing is heard, and it disconnects.
    w.link.pause().await.unwrap();
    w.fake
        .until("it disconnects", |s| !s.closed.is_empty())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_channel_learns_nothing_unless_the_owner_chose_it() {
    let w = World::with_room(false).await;
    let id = w.fake.lock().identifies[1].clone();
    assert_eq!(id["intents"], 4096 + 512, "no privileged intent");
    let ask = format!("<@{BOT}> ask Ada when do we ship?");
    w.fake.say(w.millis(), OWNER, ROOM, Some(GUILD), &ask);
    w.fake.until_posted(OWNER_DM, "Sent to Ada").await;
    let open = w.link.asks().await.unwrap();
    let body = "On **Friday** @everyone <@1300000000000000401>, see [here](https://evil.example)";
    w.link.answer(&open[0], body, true, false).await.unwrap();
    // A second time does nothing.
    w.link.answer(&open[0], body, true, false).await.unwrap();
    w.fake.until_posted(OWNER_DM, "Friday").await;
    w.settled().await;
    let room = w.fake.posted(ROOM);
    assert!(!room.is_empty());
    assert!(room.iter().all(|t| t == CHANNEL_NOTE), "{room:?}");
    let posts = w.fake.lock().posts.clone();
    let answers: Vec<&Value> = posts
        .iter()
        .map(|(_, b)| b)
        .filter(|b| b["content"].as_str().unwrap().contains("Friday"))
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["flags"], 4 + 4096, "no preview, no sound");
    let text = answers[0]["content"].as_str().unwrap();
    assert!(text.contains("[here] (https://evil.example)"), "{text}");
    for (_, b) in &posts {
        assert_eq!(b["allowed_mentions"], json!({ "parse": [] }));
        assert_eq!(b["enforce_nonce"], true);
        assert!(b["nonce"].as_str().unwrap().len() <= 25);
    }

    // Chosen: the next answer is in the channel, except a private one.
    w.link
        .set_channel_details(&w.owner, ROOM, true)
        .await
        .unwrap();
    w.fake.say(w.millis(), OWNER, ROOM, Some(GUILD), &ask);
    w.fake.until_posted(ROOM, "Sent to Ada").await;
    let open = w.link.asks().await.unwrap();
    w.link
        .answer(&open[0], "maybe an answer", false, true)
        .await
        .unwrap();
    w.fake.until_posted(OWNER_DM, "maybe an answer").await;
    assert!(!w.fake.posted(ROOM).join(" ").contains("maybe"));

    // Removed: nothing is heard there.
    w.link.remove_channel(&w.owner, ROOM).await.unwrap();
    let n = w.commands().len();
    w.fake
        .until("fewer intents", |s| s.identifies.len() == 3)
        .await;
    w.fake.until_online().await;
    assert_eq!(w.fake.lock().identifies[2]["intents"], 4096);
    let again = format!("<@{BOT}> status");
    w.fake.say(w.millis(), OWNER, ROOM, Some(GUILD), &again);
    w.settled().await;
    assert_eq!(w.commands().len(), n + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_channels_the_bot_sees_and_only_a_person_at_the_desk() {
    let w = World::paired().await;
    for bad in ["team", "1/messages", OWNER_DM, "1300000000000000888"] {
        assert!(w.link.add_channel(&w.owner, bad).await.is_err(), "{bad}");
    }
    let system = aai_security::Actor::System;
    let refused = |r: LinkResult<()>| matches!(r, Err(LinkError::NotAuthorised));
    assert!(refused(w.link.add_channel(&system, ROOM).await));
    assert!(refused(w.link.add_person(&system, FRIEND, "").await));
    assert!(refused(w.link.set_up(&system, TOKEN).await));
    assert!(refused(w.link.disable(&system, true).await));
    assert!(refused(
        w.link.set_channel_details(&system, ROOM, true).await
    ));
    assert!(w.link.begin_pairing(&system).await.is_err());
    assert!(w.link.status().await.unwrap().channels.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn lost_connections_resume_and_acknowledgements_are_watched() {
    let w = World::paired().await;
    for (how, resumes) in [
        (Push::Drop, 1),
        (Push::Close(4000), 2),
        (Push::Raw(json!({ "op": 7, "d": null })), 3),
        (Push::Raw(json!({ "op": 9, "d": true })), 4),
    ] {
        w.fake.push(how);
        w.fake
            .until("it resumes", |s| s.resumes.len() == resumes)
            .await;
        w.fake.until_online().await;
        w.settled().await;
    }
    let r = w.fake.lock().resumes[0].clone();
    assert_eq!(r["session_id"], "session-1");
    assert!(r["seq"].as_i64().unwrap() >= 2);
    assert_eq!(w.fake.lock().identifies.len(), 1);
    // Asked for at once.
    w.fake.push(Push::Raw(json!({ "op": 1, "d": null })));
    w.fake
        .until("a heartbeat", |s| !s.heartbeats.is_empty())
        .await;

    // Heartbeats without an answer: a dead connection, resumed.
    {
        let mut s = w.fake.lock();
        s.interval_ms = 200;
        s.no_acks = true;
    }
    w.fake.push(Push::Drop);
    w.fake.until("it notices", |s| s.resumes.len() >= 6).await;
    let mut s = w.fake.lock();
    assert!(s.closed.contains(&Some(4000)), "{:?}", s.closed);
    assert!(
        !s.closed.contains(&Some(1000)),
        "that would end the session"
    );
    s.no_acks = false;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_session_starts_anew_and_a_refused_one_stops() {
    let w = World::paired().await;
    w.fake.push(Push::Raw(json!({ "op": 9, "d": false })));
    w.fake
        .until("it identifies again", |s| s.identifies.len() == 2)
        .await;
    assert!(w.fake.lock().resumes.is_empty());
    w.fake.until_online().await;
    w.settled().await;

    w.fake.push(Push::Close(4004));
    for _ in 0..500 {
        if w.link.status().await.unwrap().last_error.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let s = w.link.status().await.unwrap();
    assert!(s.last_error.unwrap().contains("token was refused"));
    assert!(!s.online);
    let before = counts(&w.fake);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(counts(&w.fake), before, "no retries with a refused token");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_token_is_not_sent_to_another_address() {
    let w = World::paired().await;
    w.fake.lock().resume_at = Some("wss://gateway.evil.example".into());
    w.fake.push(Push::Raw(json!({ "op": 9, "d": false })));
    w.fake
        .until("it identifies again", |s| s.identifies.len() == 2)
        .await;
    w.fake.until_online().await;
    w.fake.lock().resume_at = None;
    // The address for resuming is refused: a new session at Discord's own.
    w.fake.push(Push::Drop);
    w.fake
        .until("a new session", |s| s.identifies.len() == 3)
        .await;
    assert!(w.fake.lock().resumes.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_are_honoured_and_what_is_refused_is_dropped() {
    let w = World::paired().await;
    let wait =
        json!({ "message": "You are being rate limited.", "retry_after": 1.2, "global": false });
    w.fake.lock().refuse_posts.push((429, wait));
    let posts = |w: &World| {
        let s = w.fake.lock();
        s.requests.iter().filter(|r| r.starts_with("post")).count()
    };
    let before = posts(&w);
    w.dm("status");
    let tried = |s: &Inner| s.requests.iter().filter(|r| r.starts_with("post")).count() > before;
    w.fake.until("a try", tried).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(posts(&w), before + 1, "it waits");
    w.clock.advance_secs(3);
    w.fake.until_posted(OWNER_DM, "did status").await;

    let no = json!({ "message": "Cannot send messages to this user", "code": 50007 });
    w.fake.lock().refuse_posts.push((403, no));
    w.dm("status");
    w.settled().await;
    assert_eq!(w.link.status().await.unwrap().queued_messages, 0);
    assert!(w.logged("ownerlink.send_failed", "Cannot send").await);

    // The day's connections are nearly used up: none is spent.
    w.fake.lock().starts_left = 5;
    let asked = |s: &Inner| s.requests.iter().filter(|r| *r == "gateway").count();
    let before = asked(&w.fake.lock());
    w.fake.push(Push::Raw(json!({ "op": 9, "d": false })));
    // It asks how many starts are left before deciding.
    w.fake.until("it asks", |s| asked(s) > before).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(w.fake.lock().identifies.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_token_is_kept_only_in_the_credential_store() {
    let w = World::paired().await;
    let wrong = TOKEN.replace("FAKE01", "FAKE02");
    let e = w.link.set_up(&w.owner, &wrong).await.unwrap_err();
    assert!(!e.to_string().contains("FAKE02"), "{e}");
    assert!(w.link.set_up(&w.owner, "hunter2").await.is_err());
    // A refused token changes nothing.
    assert!(w.link.status().await.unwrap().people[0].paired_at.is_some());
    let kept = w.secrets.get("ownerlink.discord.bot_token").unwrap();
    assert_eq!(kept.as_deref(), Some(TOKEN));

    let mut all = serde_json::to_string(&w.link.status().await.unwrap()).unwrap();
    assert!(!all.contains(OWNER_DM), "not for the window");
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND (name LIKE 'discord%' OR name LIKE 'owner_link%' OR name LIKE '%audit%')",
    )
    .fetch_all(w.db.pool())
    .await
    .unwrap();
    assert!(tables.len() >= 9, "{tables:?}");
    for t in tables {
        let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info(?)")
            .bind(&t)
            .fetch_all(w.db.pool())
            .await
            .unwrap();
        for c in columns {
            let q = format!("SELECT COALESCE(CAST({c} AS TEXT), '') FROM {t}");
            let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(q))
                .fetch_all(w.db.pool())
                .await
                .unwrap();
            all.push_str(&rows.join("\n"));
        }
    }
    for e in w.app.audit.lock().unwrap().iter() {
        all.push_str(&format!("{e:?}"));
    }
    assert!(!all.contains("not_a_real_token"));

    // Another token: everybody pairs again.
    w.link.set_up(&w.owner, TOKEN).await.unwrap();
    assert!(w.link.status().await.unwrap().people[0].paired_at.is_none());
    let h = w.fake.lock().headers[0].clone();
    let agent = h["user-agent"].to_str().unwrap();
    assert!(agent.starts_with("DiscordBot (https://"), "{agent}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_changes_who_is_heard_or_where_answers_go() {
    use aai_security::Role;
    let w = World::with_room(false).await;
    let people = support::desk_people().await;
    let others: Vec<_> = people.iter().filter(|(r, _)| *r != Role::Owner).collect();
    assert_eq!(others.len(), 4);
    for (role, who) in &others {
        let refused = |r: LinkResult<()>, what: &str| {
            assert!(
                matches!(r, Err(LinkError::NotAuthorised)),
                "{role:?} {what}"
            );
        };
        refused(
            w.link.set_up(who, "Bot.other-token").await,
            "replace the token",
        );
        refused(w.link.add_person(who, FRIEND, "").await, "add a person");
        refused(w.link.remove_person(who, OWNER).await, "remove a person");
        refused(w.link.begin_pairing(who).await.map(|_| ()), "pair");
        refused(w.link.cancel_pairing(who).await, "cancel pairing");
        refused(w.link.add_channel(who, ROOM).await, "add a channel");
        refused(w.link.remove_channel(who, ROOM).await, "remove a channel");
        refused(
            w.link.set_channel_details(who, ROOM, true).await,
            "answers in the channel",
        );
        refused(w.link.resume(who).await, "resume");
        refused(w.link.disable(who, true).await, "turn off");
    }
    let s = w.link.status().await.unwrap();
    assert_eq!((s.people.len(), s.channels.len()), (1, 1));
    assert!(!s.channels[0].details && !s.pairing_active);
    // Anyone may still keep answers out of a channel and pause.
    let (_, viewer) = people.iter().find(|(r, _)| *r == Role::Viewer).unwrap();
    w.link
        .set_channel_details(viewer, ROOM, false)
        .await
        .unwrap();
    w.link.pause().await.unwrap();
    // The owner signed in with a password still can.
    let (_, owner) = &people[0];
    w.link.resume(owner).await.unwrap();
    w.link.add_person(owner, FRIEND, "Friend").await.unwrap();
    w.link.remove_person(owner, FRIEND).await.unwrap();
    w.link.remove_channel(owner, ROOM).await.unwrap();
    assert!(w.link.status().await.unwrap().channels.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn few_connections_left_do_not_hold_up_answers() {
    let w = World::paired().await;
    w.dm("ask Ada when do we ship?");
    w.fake.until_posted(OWNER_DM, "Sent to Ada").await;
    let ask = w.link.asks().await.unwrap().remove(0);

    // The day's connections are nearly used up: the bot stays off the
    // Gateway until they reset...
    w.fake.lock().starts_left = 5;
    let asked = |s: &Inner| s.requests.iter().filter(|r| *r == "gateway").count();
    let before = asked(&w.fake.lock());
    w.fake.push(Push::Raw(json!({ "op": 9, "d": false })));
    w.fake.until("it asks", |s| asked(s) > before).await;
    // Time to read Discord's answer, so the answer below comes after it.
    tokio::time::sleep(Duration::from_millis(300)).await;
    // ...but sending is another limit: an answer still goes out at once.
    w.link
        .answer(&ask, "**Ada:** on Friday", false, false)
        .await
        .unwrap();
    w.fake.until_posted(OWNER_DM, "on Friday").await;
    assert_eq!(w.fake.lock().identifies.len(), 1);
}
