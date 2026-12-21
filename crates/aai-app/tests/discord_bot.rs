//! The Discord bot against a real AppCore: what each command does, that the
//! lock and the emergency stop hold, that a message approves nothing unless
//! the owner chose the account for approvals, and that only answers to
//! questions from Discord leave the app. The model is a
//! mock and Discord a loopback stand-in.

mod chat_world;
#[path = "../../aai-ownerlink/tests/discord_fake/mod.rs"]
mod discord_fake;

use aai_app::discord_bot::DiscordBot;
use aai_app::phone_link::{ActorFuture, ChannelActors};
use aai_core::ApprovalPolicy;
use aai_gateway::MockStep;
use aai_ownerlink::LinkConfig;
use aai_ownerlink::discord::DiscordFactory;
use aai_security::{Actor, AuditOutcome, AuditQuery, AuthStrength, SessionAuthority, SystemClock};
use aai_tasks::TaskStatus;
use aai_tools::ApprovalStatus;
use chat_world::{World, call, world, world_with};
use discord_fake::*;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// The desktop: its session authority and its lock.
struct Desk {
    authority: Arc<SessionAuthority>,
    locked: Arc<AtomicBool>,
    /// Sessions made to decide an approval.
    decisions: Arc<AtomicUsize>,
}

impl ChannelActors for Desk {
    /// Only for the account chosen for approvals, after its code was checked.
    fn actor(&self, channel: String, sender: String) -> ActorFuture<'_, Result<Actor, String>> {
        assert_eq!(channel, "discord");
        self.decisions.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let made = self.authority.owner_channel_actor(&channel, &sender).await;
            made.map_err(|e| e.to_string())
        })
    }
    fn chat_actor(&self, chat: String, sender: String) -> ActorFuture<'_, Result<Actor, String>> {
        assert!(!self.is_locked(), "no session while the app is locked");
        Box::pin(async move {
            let made = self.authority.owner_chat_actor(&chat, &sender).await;
            made.map_err(|e| e.to_string())
        })
    }
    fn end(&self, actor: Actor) -> ActorFuture<'_, ()> {
        let auth = actor.human().unwrap().auth();
        assert!(matches!(
            auth,
            AuthStrength::PairedChat | AuthStrength::PairedChannel
        ));
        Box::pin(async move {
            self.authority
                .end_owner_channel_actor(&actor)
                .await
                .unwrap()
        })
    }
    fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }
}

struct Bot {
    w: World,
    fake: Fake,
    bot: DiscordBot,
    locked: Arc<AtomicBool>,
    decisions: Arc<AtomicUsize>,
}

/// Set up and paired, over `world`.
async fn bot(mut w: World) -> Bot {
    let fake = Fake::serve().await;
    let locked = Arc::new(AtomicBool::new(false));
    let decisions = Arc::new(AtomicUsize::new(0));
    // The world keeps a spare authority of its own database.
    let spare = chat_world::world().await;
    let authority = std::mem::replace(&mut w.authority, spare.authority);
    let desk = Desk {
        authority: Arc::new(authority),
        locked: locked.clone(),
        decisions: decisions.clone(),
    };
    let bot = w.core.discord_bot_with(
        Arc::new(DiscordFactory::loopback(fake.port).unwrap()),
        Arc::new(desk),
        Arc::new(SystemClock),
        LinkConfig {
            max_messages_per_minute: 1000,
            ..LinkConfig::default()
        },
    );
    let link = bot.link();
    link.set_up(&w.owner, TOKEN).await.unwrap();
    link.add_person(&w.owner, OWNER, "Me").await.unwrap();
    bot.start(&w.core).await;
    let code = link.begin_pairing(&w.owner).await.unwrap().code;
    let b = Bot {
        w,
        fake,
        bot,
        locked,
        decisions,
    };
    b.fake.until_online().await;
    b.write(&code);
    b.hears("Paired").await;
    b
}

impl Bot {
    fn write(&self, text: &str) {
        let now = chrono::Utc::now().timestamp_millis();
        self.fake.say(now, OWNER, OWNER_DM, None, text);
    }
    async fn hears(&self, text: &str) {
        self.fake.until_posted(OWNER_DM, text).await;
    }
    fn heard(&self) -> Vec<String> {
        self.fake.posted(OWNER_DM)
    }
    /// Write, and the next answer.
    async fn ask(&self, text: &str) -> String {
        let n = self.heard().len();
        self.write(text);
        let more = |s: &Inner| s.posts.iter().filter(|(c, _)| c == OWNER_DM).count() > n;
        self.fake.until(text, more).await;
        self.heard()[n].clone()
    }
    /// Ada, asked to write a file, waits for approval to do it.
    async fn hire_and_hold(&self) {
        self.w.hire("Ada").await;
        let dir = self.w.dir.path().join(self.w.company.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let write = json!({ "path": "a.txt", "content": "x" });
        self.w.mock.push(call("fs_write", write));
        self.w.mock.push(MockStep::Text("Written.".into()));
        self.ask("ask Ada please write a.txt").await;
        self.hears("See to it in the app").await;
        assert_eq!(self.w.core.approvals_pending(None).await.unwrap().len(), 1);
    }

    async fn audited(&self, action: &str) -> Vec<aai_security::AuditRecord> {
        let q = AuditQuery {
            action: Some(action.into()),
            ..Default::default()
        };
        let audit = self.w.core.security.audit();
        audit.query(&q).await.unwrap().entries
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_with_an_employee() {
    let b = bot(world().await).await;
    let ada = b.w.hire("Ada").await;
    b.w.hire("Max").await;
    assert!(b.ask("hello?").await.contains("Who is that for"));
    assert!(b.ask("ask Adam hi").await.contains("Ada, Max"));

    b.w.mock.push(MockStep::Text("On **Friday**.".into()));
    assert_eq!(b.ask("ask ada: when do we ship?").await, "Sent to Ada.");
    b.hears("**Ada:** On **Friday**.").await;
    // What comes next goes to the same person.
    b.w.mock.push(MockStep::Text("At noon.".into()));
    assert_eq!(b.ask("what time?").await, "Sent to Ada.");
    b.hears("At noon.").await;
    assert!(b.w.model_saw("what time?"));

    // The same conversation as in the app; what is written there stays there.
    let page = b.w.page(ada).await;
    assert_eq!(page.messages.len(), 4);
    b.w.mock.push(MockStep::Text("Only for the app.".into()));
    b.w.say(ada, "and between us?").await;
    b.w.until(ada, |p| p.messages.len() == 6).await;
    b.w.settle().await;
    b.ask("status").await;
    assert!(!b.heard().join("\n").contains("Only for the app"));

    // Each message as the owner, with a session that has ended.
    assert_eq!(b.audited("employee.message").await.len(), 3);
    assert_eq!(
        b.audited("auth.owner_channel_session").await[0].details["channel"],
        "discord"
    );
    let open: i64 = aai_storage::sqlx::query_scalar(
        "SELECT COUNT(*) FROM security_sessions WHERE auth = 'paired_chat' AND revoked_at IS NULL",
    )
    .fetch_one(b.w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(open, 0);
    b.bot.shutdown().await;
}

/// A question whose answer cannot be looked up (its employee is not there)
/// is passed over: the questions after it are still answered.
#[tokio::test(flavor = "multi_thread")]
async fn one_question_that_cannot_be_looked_up_holds_up_no_other() {
    let b = bot(world().await).await;
    b.w.hire("Ada").await;
    let earlier = chrono::Utc::now() - chrono::Duration::minutes(1);
    aai_storage::sqlx::query(
        "INSERT INTO discord_asks (message_id, employee_id, user_id, channel_id, created_at)
         VALUES (?, ?, ?, NULL, ?)",
    )
    .bind(aai_core::id::MessageId::new().to_string())
    .bind(aai_core::id::EmployeeId::new().to_string())
    .bind(OWNER)
    .bind(aai_storage::ts(earlier))
    .execute(b.w.core.db.pool())
    .await
    .unwrap();

    b.w.mock.push(MockStep::Text("On **Friday**.".into()));
    assert_eq!(b.ask("ask ada: when do we ship?").await, "Sent to Ada.");
    b.hears("**Ada:** On **Friday**.").await;
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tasks_status_and_pause() {
    let b = bot(world().await).await;
    let ada = b.w.hire("Ada").await;
    assert!(b.ask("tasks").await.contains("no open tasks"));
    assert!(b.ask("new task").await.contains("What should be done"));
    let added = b.ask("new task: Write the release notes").await;
    assert_eq!(added, "Added to the tasks: Write the release notes");
    let tasks = b.w.tasks().await;
    assert_eq!((tasks.len(), tasks[0].assignee), (1, None));
    let list = b.ask("tasks").await;
    assert_eq!(list, "- Write the release notes (not started)");
    assert!(b.ask("status").await.contains("1 open task."));
    assert!(
        b.ask("new task for Bob: x")
            .await
            .contains("do not know \"Bob\"")
    );
    assert_eq!(b.w.tasks().await.len(), 1);

    // Given to somebody: they start, under the usual rules.
    b.w.mock.push(MockStep::Text("Done.".into()));
    let started = b.ask("new task for Ada: Tidy the notes").await;
    assert_eq!(started, "Ada starts on it: Tidy the notes");
    b.w.settle().await;
    assert_eq!(b.w.runs().await, 1);

    assert!(b.ask("pause Ada").await.contains("Ada is paused"));
    assert!(b.w.core.org.is_paused(ada).await.unwrap().is_some());
    assert!(b.ask("pause Ada").await.contains("already paused"));
    let held = b.ask("new task for Ada: One more").await;
    assert!(held.contains("Given to Ada, but not started"), "{held}");
    assert_eq!(b.w.runs().await, 1);
    b.ask("ask Ada hi").await;
    b.hears("Ada has not got your message").await;
    // There is no word for resuming.
    assert!(b.ask("resume Ada").await.contains("Sent to Ada"));
    assert!(b.w.core.org.is_paused(ada).await.unwrap().is_some());

    assert_eq!(b.audited("task.create").await.len(), 3);
    assert_eq!(b.audited("org.pause").await.len(), 1);
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_app_does_nothing_but_stop() {
    let b = bot(world().await).await;
    let ada = b.w.hire("Ada").await;
    b.locked.store(true, Ordering::SeqCst);
    for text in [
        "status",
        "tasks",
        "ask Ada hi",
        "new task: x",
        "new task for Ada: x",
        "pause Ada",
        "hi",
    ] {
        let said = b.ask(text).await;
        assert_eq!(said, aai_ownerlink::LOCKED_REPLY, "{text}");
    }
    assert!(b.w.tasks().await.is_empty());
    assert!(b.w.page(ada).await.messages.is_empty());
    assert!(b.w.core.org.is_paused(ada).await.unwrap().is_none());
    assert!(b.audited("auth.owner_channel_session").await.is_empty());

    b.write("stop");
    b.hears("The emergency stop is on").await;
    assert!(b.w.core.is_stopped());
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_leaves_a_locked_app() {
    let b = bot(world().await).await;
    let ada = b.w.hire("Ada").await;
    b.w.mock.push(MockStep::Text("The secret plan.".into()));
    b.w.shut.store(true, Ordering::SeqCst);
    b.ask("ask Ada what is the plan?").await;
    b.w.model_called(0).await;
    b.locked.store(true, Ordering::SeqCst);
    b.w.open();
    b.w.until(ada, |p| p.messages.len() == 2).await;
    b.w.settle().await;
    assert!(!b.heard().join("\n").contains("secret plan"));
    // Unlocked: the answer follows, once.
    b.locked.store(false, Ordering::SeqCst);
    b.w.say(ada, "thanks").await;
    b.hears("The secret plan.").await;
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn under_the_emergency_stop_nothing_starts_and_discord_cannot_release_it() {
    let b = bot(world().await).await;
    let ada = b.w.hire("Ada").await;
    b.write("stop everything");
    b.hears("The emergency stop is on").await;
    assert!(b.w.core.is_stopped());
    assert!(!b.audited("emergency.stop").await.is_empty());
    for text in [
        "ask Ada hi",
        "new task for Ada: x",
        "pause Ada",
        "tasks",
        "release the stop",
        "resume",
        "start",
    ] {
        let said = b.ask(text).await;
        assert!(said.contains("emergency stop is on"), "{text}: {said}");
    }
    assert!(b.w.core.is_stopped());
    assert!(b.w.tasks().await.is_empty());
    assert!(b.w.page(ada).await.messages.is_empty());
    assert_eq!(b.w.runs().await, 0);
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_action_is_announced_but_not_decided_from_discord() {
    let b = bot(world_with(ApprovalPolicy::AlwaysAsk).await).await;
    let ada = b.w.hire("Ada").await;
    let dir = b.w.dir.path().join(b.w.company.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let write = json!({ "path": "a.txt", "content": "x" });
    b.w.mock.push(call("fs_write", write));
    b.ask("ask Ada please write a.txt").await;
    b.hears("See to it in the app").await;
    let pending = b.w.core.approvals_pending(None).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert!(
        b.ask("status")
            .await
            .contains("1 action waits for your approval")
    );
    for text in ["approve", "yes, allow it", "deny"] {
        b.ask(text).await;
    }
    let id = pending[0].request.id;
    let now = b.w.core.tools.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(now.status, ApprovalStatus::Pending);
    assert!(!dir.join("a.txt").exists());
    let decided = AuditQuery {
        action: Some("approval.approve_low".into()),
        outcome: Some(AuditOutcome::Allowed),
        ..Default::default()
    };
    let audit = b.w.core.security.audit();
    assert!(audit.query(&decided).await.unwrap().entries.is_empty());
    let open = b.w.tasks().await;
    assert!(open.iter().all(|t| t.status != TaskStatus::Completed));
    assert!(!b.w.page(ada).await.messages.is_empty());
    assert_eq!(b.decisions.load(Ordering::SeqCst), 0);
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_account_chosen_for_approvals_approves_a_held_action_once() {
    let b = bot(world_with(ApprovalPolicy::AlwaysAsk).await).await;
    b.bot.link().set_approver(&b.w.owner, OWNER).await.unwrap();
    b.hire_and_hold().await;
    let pending = b.w.core.approvals_pending(None).await.unwrap();
    let id = pending[0].request.id;
    let dir = b.w.dir.path().join(b.w.company.to_string());
    // The bot tells the chosen account, with a code.
    b.hears("**approve ").await;
    let message = b
        .heard()
        .into_iter()
        .rfind(|t| t.contains("**approve "))
        .unwrap();
    assert!(message.contains("Approval needed"), "{message}");
    assert!(message.contains("Employee: Ada"), "{message}");
    let at = message.find("**approve ").unwrap() + "**approve ".len();
    let code = message[at..at + 9].to_string();

    assert_eq!(b.ask(&format!("approve {code}")).await, "Allowed once.");
    let now = b.w.core.tools.approvals().get(id).await.unwrap().unwrap();
    // Approved, and run at once.
    assert!(
        matches!(
            now.status,
            ApprovalStatus::Approved | ApprovalStatus::Executed
        ),
        "{:?}",
        now.status
    );
    b.w.settle().await;
    assert!(dir.join("a.txt").exists());
    // As the owner, from Discord, with a session that has ended.
    let mut decided = Vec::new();
    for risk in ["low", "medium", "high", "critical"] {
        decided.extend(b.audited(&format!("approval.approve_{risk}")).await);
    }
    assert_eq!(decided.len(), 1, "one approval, below Critical");
    assert!(decided[0].action != "approval.approve_critical");
    assert_eq!(decided[0].outcome, AuditOutcome::Allowed);
    let sessions = b.audited("auth.owner_channel_session").await;
    assert!(sessions.iter().any(|s| s.details["channel"] == "discord"));
    let open: i64 = aai_storage::sqlx::query_scalar(
        "SELECT COUNT(*) FROM security_sessions WHERE auth = 'paired_channel' AND revoked_at IS NULL",
    )
    .fetch_one(b.w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(open, 0);
    assert!(!b.audited("ownerlink.decision").await.is_empty());

    // Once.
    let again = b.ask(&format!("approve {code}")).await;
    assert!(again.contains("not valid any more"), "{again}");
    assert_eq!(b.decisions.load(Ordering::SeqCst), 1);
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_from_discord_voids_every_approval_code() {
    let b = bot(world_with(ApprovalPolicy::AlwaysAsk).await).await;
    b.bot.link().set_approver(&b.w.owner, OWNER).await.unwrap();
    b.hire_and_hold().await;
    let id = b.w.core.approvals_pending(None).await.unwrap()[0]
        .request
        .id;
    b.hears("**approve ").await;
    let message = b
        .heard()
        .into_iter()
        .rfind(|t| t.contains("**approve "))
        .unwrap();
    let at = message.find("**approve ").unwrap() + "**approve ".len();
    let code = message[at..at + 9].to_string();

    // The stop from Discord wins over the code sent before it.
    b.write("stop");
    b.hears("emergency stop is on").await;
    let said = b.ask(&format!("approve {code}")).await;
    assert!(said.contains("not valid any more"), "{said}");
    let now = b.w.core.tools.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(now.status, ApprovalStatus::Pending);
    for risk in ["low", "medium"] {
        let action = format!("approval.approve_{risk}");
        assert!(b.audited(&action).await.is_empty());
    }
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_from_the_desk_voids_every_code_also_after_its_release() {
    let b = bot(world_with(ApprovalPolicy::AlwaysAsk).await).await;
    b.bot.link().set_approver(&b.w.owner, OWNER).await.unwrap();
    b.hire_and_hold().await;
    let id = b.w.core.approvals_pending(None).await.unwrap()[0]
        .request
        .id;
    b.hears("**approve ").await;
    let message = b
        .heard()
        .into_iter()
        .rfind(|t| t.contains("**approve "))
        .unwrap();
    let at = message.find("**approve ").unwrap() + "**approve ".len();
    let code = message[at..at + 9].to_string();

    // Stopped at the desk, not from Discord, and released at once.
    assert!(b.w.core.engage_emergency_stop().await.saved);
    b.w.core.release_emergency_stop().await.unwrap();
    // No button or code of any channel is left alive.
    let live: i64 = aai_storage::sqlx::query_scalar(
        "SELECT COUNT(*) FROM owner_link_tokens WHERE used_at IS NULL",
    )
    .fetch_one(b.w.core.db.pool())
    .await
    .unwrap();
    assert_eq!(live, 0);
    let said = b.ask(&format!("approve {code}")).await;
    assert!(said.contains("not valid any more"), "{said}");
    let now = b.w.core.tools.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(now.status, ApprovalStatus::Pending);
    assert_eq!(b.decisions.load(Ordering::SeqCst), 0);
    b.bot.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_reaches_nothing_of_the_app() {
    let b = bot(world().await).await;
    let ada = b.w.hire("Ada").await;
    let now = chrono::Utc::now().timestamp_millis();
    for text in ["ask Ada hi", "new task: x", "pause Ada", "stop", "status"] {
        b.fake.say(now, STRANGER, STRANGER_DM, None, text);
        let mut forged = b.fake.message(now, OWNER, OWNER_DM, None, text);
        forged["webhook_id"] = json!("1300000000000000777");
        b.fake.event("MESSAGE_CREATE", forged);
    }
    b.ask("status").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!b.w.core.is_stopped());
    assert!(b.w.tasks().await.is_empty());
    assert!(b.w.page(ada).await.messages.is_empty());
    assert!(b.fake.posted(STRANGER_DM).is_empty());
    assert_eq!(b.audited("auth.owner_channel_session").await.len(), 1);
    let refused = b.audited("ownerlink.rejected_sender").await;
    assert!(refused.iter().all(|r| r.outcome == AuditOutcome::Denied));
    assert!(!refused.is_empty());
    b.bot.shutdown().await;
}
