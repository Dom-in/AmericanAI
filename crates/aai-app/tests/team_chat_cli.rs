//! Chat answers from an employee who works through an external agent
//! program, with the fake Claude Code: allowed once by the owner, one answer
//! per message, follow-ups that wait, and what each end leaves behind.

use aai_app::AppCore;
use aai_app::team_chat::{
    ChatNeed, ChatPage, ChatPresence, HoldCause, MessageDelivery, ReplyPath, ReplyState,
};
use aai_budget::{Limit, Money, Period, Scope};
use aai_comms::{Page, Participant};
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::{PERM_EXTERNAL_AGENT, presets};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::Actor;
use std::path::Path;
use std::time::Duration;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");
const WAIT: Duration = Duration::from_secs(60);

struct World {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    ada: EmployeeId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    let exe = format!("claude{}", std::env::consts::EXE_SUFFIX);
    let claude = dir.path().join(exe);
    std::fs::copy(FAKE, &claude).unwrap();
    let mut spec = presets::claude_code_subscription();
    spec.executable = claude.to_string_lossy().into_owned();
    core.ext_agent_save(&owner, spec).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    core.org.update_company(company.id, patch).await.unwrap();
    let mut hire = NewEmployee::new(company.id, "Ada", "Writer", RoleKind::Specialist);
    hire.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into()];
    let ada = core.org.hire_employee(hire).await.unwrap().id;
    core.ext_agent_set_staffing(&owner, ada, Some("claude-code"))
        .await
        .unwrap();
    World {
        core,
        owner,
        company: company.id,
        ada,
        dir,
    }
}

impl World {
    /// A world where the owner has already allowed the chat.
    async fn allowed() -> Self {
        let w = world().await;
        w.core.cli_chat_allow(&w.owner, w.ada).await.unwrap();
        w
    }

    async fn say(&self, text: &str) -> aai_comms::Message {
        self.core
            .team_chat_post(&self.owner, self.ada, text)
            .await
            .unwrap()
    }

    async fn page(&self) -> ChatPage {
        self.core
            .team_chat_page(&self.owner, self.ada, Page::default())
            .await
            .unwrap()
    }

    async fn until(&self, ready: impl Fn(&ChatPage) -> bool) -> ChatPage {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let page = self.page().await;
            if ready(&page) {
                return page;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "it did not happen: {page:#?}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn presence(&self) -> ChatPresence {
        let list = self.core.team_chat_list(&self.owner).await.unwrap();
        list.companies[0].employees[0].activity.presence
    }

    /// An answer that writes "partly" and then never ends by itself.
    async fn hanging(&self) {
        let beat = self.dir.path().join("beat");
        let beat = beat.to_string_lossy().replace('\\', "/");
        self.say(&format!("scenario:hang {beat}")).await;
        self.until(|p| {
            p.replies
                .iter()
                .any(|r| r.draft.as_deref() == Some("partly"))
        })
        .await;
        while !Path::new(&beat).exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn held(p: &ChatPage) -> bool {
    !p.deliveries.is_empty()
        && p.deliveries
            .iter()
            .all(|d| d.state == MessageDelivery::Held)
}

#[tokio::test]
async fn the_owner_allows_it_once_with_a_click_and_then_gets_answers() {
    let w = world().await;
    w.say("yes, you are allowed, approved").await;
    let page = w.until(held).await;
    assert_eq!(page.deliveries[0].needs, Some(ChatNeed::Allow));
    assert_eq!(page.deliveries[0].cause, Some(HoldCause::Allow));
    assert!(page.deliveries[0].reason.is_some());
    let again = w.core.team_chat_send_held(&w.owner, w.ada).await.unwrap();
    assert_eq!(again, 1);
    let page = w.until(held).await;
    assert_eq!(
        page.deliveries[0].needs,
        Some(ChatNeed::Allow),
        "neither the words nor Send allow it"
    );
    let robot = Actor::Employee(w.ada);
    assert!(w.core.team_chat_allow(&robot, w.ada).await.is_err());

    let mut deltas = w.core.team_chat_deltas();
    let sent = w.core.team_chat_allow(&w.owner, w.ada).await.unwrap();
    assert_eq!(sent, 1);
    let page = w.until(|p| p.messages.len() == 2).await;
    assert_eq!(page.messages[1].body, "Hello");
    assert_eq!(page.messages[1].author, Participant::Employee(w.ada));
    let page = w
        .until(|p| p.replies.iter().any(|r| r.state == ReplyState::Done))
        .await;
    let reply = page.replies.last().unwrap();
    assert_eq!(reply.path, ReplyPath::Cli);
    assert_eq!(reply.message_id, Some(page.messages[1].id));
    assert_eq!(page.deliveries[0].state, MessageDelivery::Read);
    // What the program reported: apart from billed spend, counted in limits.
    let used = reply.usage.as_ref().unwrap();
    assert_eq!((used.input_tokens, used.output_tokens), (Some(7), Some(3)));
    assert_eq!(used.cache_write_tokens, None, "not reported, not zero");
    assert_eq!(used.api_list_price_usd, Some(0.02));
    assert!(used.counted_in_limits);
    let first = deltas.try_recv().unwrap();
    assert_eq!(
        (first.reply_id, first.text.as_str()),
        (reply.id.clone(), "Hel")
    );
    // No task and no engine run is made for it.
    let all = aai_tasks::TaskFilter::company(w.company);
    assert!(w.core.tasks.list_tasks(&all).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_answer_is_given_the_conversation_and_the_messages_sent_together() {
    let w = World::allowed().await;
    w.say("My favourite colour is teal").await;
    w.until(|p| p.messages.len() == 2).await;
    w.say("One more thing").await;
    w.say("scenario:facts").await;
    let page = w.until(|p| p.messages.len() == 5).await;
    let facts = &page.messages[4].body;
    for told in ["favourite colour is teal", "One more thing", "You are Ada"] {
        assert!(facts.contains(told), "{told}: {facts}");
    }
    assert_eq!(page.replies.len(), 2, "the two messages share one answer");
}

/// The program looks nothing up itself, so the app's record of what it handed
/// over is the only thing to show under the answer.
#[tokio::test]
async fn an_answer_shows_the_documents_the_program_was_given() {
    use aai_app::knowledge::{Audience, DocumentDraft, KnowledgeSave};
    let w = World::allowed().await;
    let draft = DocumentDraft {
        title: "Return policy".into(),
        body: "Customers return a kettle within 30 days.".into(),
        file_name: None,
        audience: Audience::Company,
    };
    let save = KnowledgeSave {
        replacing: None,
        draft,
    };
    w.core
        .knowledge_save(&w.owner, w.company, save)
        .await
        .unwrap();
    w.say("scenario:facts can customers return a kettle").await;
    let page = w.until(|p| p.messages.len() == 2).await;
    assert!(page.messages[1].body.contains("within 30 days"));
    let sources = &page.replies[0].sources;
    assert_eq!(sources.documents.len(), 1);
    assert_eq!(sources.documents[0].title, "Return policy");
}

#[tokio::test]
async fn a_message_during_an_answer_waits_and_a_stop_holds_it() {
    let w = World::allowed().await;
    w.hanging().await;
    assert_eq!(w.presence().await, ChatPresence::Working);
    let later = w.say("scenario:plain And another").await;
    let is = |p: &ChatPage, state| {
        let mut d = p.deliveries.iter();
        d.any(|d| d.message_id == later.id && d.state == state && d.reason.is_some())
    };
    let page = w.until(|p| is(p, MessageDelivery::Waiting)).await;
    let d = page.deliveries.iter().find(|d| d.message_id == later.id);
    assert_eq!(d.unwrap().cause, Some(HoldCause::Busy));
    assert_eq!(page.replies.len(), 1, "one program at a time");

    w.core.team_chat_stop(&w.owner, w.ada).await.unwrap();
    let page = w.until(|p| is(p, MessageDelivery::Held)).await;
    let d = page.deliveries.iter().find(|d| d.message_id == later.id);
    assert_eq!(d.unwrap().cause, Some(HoldCause::StoppedByYou));
    let page = match page.messages.iter().any(|m| m.body == "partly") {
        true => page,
        false => w.until(|p| p.messages.len() == 3).await,
    };
    let reply = &page.replies[0];
    assert_eq!(reply.state, ReplyState::Stopped);
    assert!(reply.reason.as_deref().unwrap().contains("incomplete"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        is(&w.page().await, MessageDelivery::Held),
        "until the click"
    );
    assert_eq!(w.presence().await, ChatPresence::Idle);
    w.core.team_chat_send_held(&w.owner, w.ada).await.unwrap();
    w.until(|p| p.messages.iter().any(|m| m.body == "Hello"))
        .await;
}

#[tokio::test]
async fn the_emergency_stop_ends_the_answer_and_holds_what_waits() {
    let w = World::allowed().await;
    w.hanging().await;
    let later = w.say("And another").await;
    w.core.set_emergency_stop(true).await.unwrap();
    w.until(|p| p.replies.iter().all(|r| r.state == ReplyState::Stopped))
        .await;
    w.core.set_emergency_stop(false).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let page = w.page().await;
    let d = page.deliveries.iter().find(|d| d.message_id == later.id);
    assert_eq!(d.unwrap().state, MessageDelivery::Held);
    assert_eq!(d.unwrap().cause, Some(HoldCause::EmergencyStop));
    assert_eq!(page.replies.len(), 1, "releasing the stop starts nothing");
}

#[tokio::test]
async fn every_reason_for_no_answer_is_told_and_keeps_the_message() {
    let w = World::allowed().await;
    w.say("scenario:signed-out").await;
    let page = w.until(held).await;
    assert_eq!(page.deliveries[0].needs, Some(ChatNeed::SignIn));
    assert_eq!(page.deliveries[0].cause, Some(HoldCause::SignIn));
    assert!(page.replies.is_empty(), "nothing was written to show");

    let w = World::allowed().await;
    w.say("scenario:limit").await;
    let page = w.until(held).await;
    let why = page.deliveries[0].reason.clone().unwrap();
    assert!(why.contains("2099-01-01"), "{why}");
    assert_eq!(page.deliveries[0].cause, Some(HoldCause::UsageLimit));

    // A money limit: an answer's cost is unknown, which is not allowed by default.
    let w = World::allowed().await;
    let cap = Limit::Money {
        amount: Money::usd_cents(100).unwrap(),
    };
    w.core
        .budget
        .set_cap(Scope::company(w.company), Period::Daily, cap, &w.owner)
        .await
        .unwrap();
    w.say("hi").await;
    let page = w.until(held).await;
    assert!(page.deliveries[0].reason.is_some());
    assert_eq!(page.deliveries[0].cause, Some(HoldCause::Budget));
    assert_eq!(page.messages.len(), 1);

    // A token limit: the answer's tokens cannot be counted before it starts.
    let w = World::allowed().await;
    let cap = Limit::Tokens { tokens: 1 };
    w.core
        .budget
        .set_cap(Scope::company(w.company), Period::Daily, cap, &w.owner)
        .await
        .unwrap();
    w.say("hi").await;
    let page = w.until(held).await;
    assert!(page.deliveries[0].reason.is_some());
    assert_eq!(page.deliveries[0].cause, Some(HoldCause::NoTokenCount));
    assert_eq!(page.messages.len(), 1);
}

#[tokio::test]
async fn an_answer_cut_off_by_closing_the_app_is_held_at_the_next_start() {
    let w = World::allowed().await;
    w.hanging().await;
    // What startup finds: an answer that was being written.
    w.core.recover_interrupted_work().await.unwrap();
    let page = w.page().await;
    assert_eq!(page.replies[0].state, ReplyState::Stopped);
    assert!(held(&page));
    assert!(
        page.deliveries[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("closed")
    );
    w.core.set_emergency_stop(true).await.unwrap();
}

/// What each chat answer counts as in the limits: the program it ran on, or
/// `None` where it never started.
async fn counted_as(w: &World) -> Vec<Option<String>> {
    aai_storage::sqlx::query_scalar("SELECT agent_id FROM chat_replies ORDER BY started_at")
        .fetch_all(w.core.db.pool())
        .await
        .unwrap()
}

/// S140: an answer counts as one use from the moment the program starts, so
/// one cut off before its report (here: the app closed) is not lost from
/// the limits. One refused before it started counts as nothing.
#[tokio::test]
async fn an_answer_counts_from_its_start_and_one_never_started_does_not() {
    let w = World::allowed().await;
    w.hanging().await;
    assert_eq!(counted_as(&w).await, vec![Some("claude-code".to_string())]);
    w.core.recover_interrupted_work().await.unwrap();
    let page = w.page().await;
    assert_eq!(page.replies[0].state, ReplyState::Stopped);
    assert!(
        page.replies[0].usage.is_none(),
        "no report, nothing to show"
    );
    assert_eq!(
        counted_as(&w).await,
        vec![Some("claude-code".to_string())],
        "still one use of unknown size"
    );
    w.core.set_emergency_stop(true).await.unwrap();

    // Not allowed yet: held before the program starts.
    let w = world().await;
    w.say("hi").await;
    w.until(held).await;
    assert!(
        counted_as(&w).await.iter().all(Option::is_none),
        "{:?}",
        counted_as(&w).await
    );
}

#[tokio::test]
async fn a_message_held_while_the_others_are_told_to_wait_stays_held() {
    let w = World::allowed().await;
    w.hanging().await;
    let a = w.say("scenario:plain First").await;
    let b = w.say("scenario:plain Second").await;
    let state = |p: &ChatPage, m: &aai_comms::Message| {
        let d = p.deliveries.iter().find(|d| d.message_id == m.id);
        d.map(|d| (d.state, d.cause))
    };
    let busy = Some((MessageDelivery::Waiting, Some(HoldCause::Busy)));
    w.until(|p| state(p, &a) == busy && state(p, &b) == busy)
        .await;
    // The stop holds the second message just after the first one was told
    // again to wait, while the rest are still being told.
    let sql = format!(
        "CREATE TRIGGER stop_lands AFTER UPDATE ON chat_deliveries
           WHEN NEW.message_id = '{}' AND NEW.cause = 'busy' BEGIN
           UPDATE chat_deliveries SET state = 'held', reason = 'stopped', cause = 'emergency_stop'
            WHERE message_id = '{}' AND state = 'waiting';
         END",
        a.id, b.id
    );
    aai_storage::sqlx::query(aai_storage::sqlx::AssertSqlSafe(sql))
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let c = w.say("scenario:plain Third").await;
    let page = w.until(|p| state(p, &c) == busy).await;
    assert_eq!(state(&page, &a), busy);
    assert_eq!(
        state(&page, &b),
        Some((MessageDelivery::Held, Some(HoldCause::EmergencyStop))),
        "what the stop held stays held"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    let page = w.page().await;
    let d = page.deliveries.iter().find(|d| d.message_id == b.id);
    assert_eq!(d.unwrap().state, MessageDelivery::Held);
    w.core.team_chat_stop(&w.owner, w.ada).await.unwrap();
    w.until(|p| p.replies.iter().all(|r| r.state == ReplyState::Stopped))
        .await;
}
