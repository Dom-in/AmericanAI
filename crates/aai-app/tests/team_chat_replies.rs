//! An owner's message gets an answer: one run per message or group of
//! messages, notes into work under way, what blocks a reply and why, and
//! that nothing written in the chat approves anything. Mock provider only.

mod chat_world;

use aai_app::team_chat::{
    ChatPresence, ChatQuote, HoldCause, MessageDelivery, ReplyPath, ReplyState,
};
use aai_budget::{Limit, Period, Scope};
use aai_comms::{NewMessage, NotificationFilter, NotificationKind, Page, Participant};
use aai_core::{ApprovalPolicy, CoreError};
use aai_gateway::{ChatRequest, MockStep};
use aai_org::PauseScope;
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret};
use aai_tasks::TaskStatus;
use aai_tools::ApprovalStatus;
use chat_world::*;
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn an_idle_employee_answers_messages_sent_together_with_exactly_one_run() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock
        .push(MockStep::Text("Good morning, all is well.".into()));
    let first = w.say(ada, "Good morning").await;
    let second = w.say(ada, "How is the release going?").await;

    let page = w.until(ada, |p| p.messages.len() == 3).await;
    assert_eq!(page.messages[2].author, Participant::Employee(ada));
    assert_eq!(page.messages[2].body, "Good morning, all is well.");
    assert_eq!(page.unread, 1);
    assert_eq!(delivery(&page, &first).0, MessageDelivery::Read);
    assert_eq!(delivery(&page, &second).0, MessageDelivery::Read);

    let page = w
        .until(ada, |p| {
            p.replies.iter().all(|r| r.state == ReplyState::Done)
        })
        .await;
    assert_eq!(page.replies.len(), 1);
    let reply = &page.replies[0];
    assert_eq!(reply.path, ReplyPath::Engine);
    assert_eq!(reply.message_id, Some(page.messages[2].id));
    assert_eq!((reply.steps, &reply.reason), (1, &None));
    assert!(reply.ended_at.is_some() && reply.model.is_some());
    assert!(w.model_saw("Good morning") && w.model_saw("How is the release going?"));

    w.settle().await;
    let tasks = w.tasks().await;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].spec.kind.as_deref(), Some("chat_reply"));
    assert_eq!(tasks[0].status, TaskStatus::Completed);
    assert_eq!(w.runs().await, 1);
    // The unread message is the notice; its completion is not one more.
    let all = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await;
    let done = |n: &aai_comms::Notification| n.kind == NotificationKind::TaskCompleted;
    assert!(!all.unwrap().iter().any(done));

    // The next message is answered with the conversation as context.
    w.mock.push(MockStep::Text("On Friday.".into()));
    w.say(ada, "When does it ship?").await;
    w.until(ada, |p| p.messages.len() == 5).await;
    w.settle().await;
    assert_eq!(w.runs().await, 2);
    let last = w.mock.requests().pop().unwrap();
    let text: String = last.messages.iter().map(|m| m.text()).collect();
    assert!(
        last.system
            .as_deref()
            .unwrap_or_default()
            .contains("all is well")
            || text.contains("all is well"),
        "the earlier answer is in the context"
    );
    // The task, which others may read, repeats none of it, and the run that
    // has ended keeps no copy.
    for t in w.tasks().await {
        let told = format!("{} {}", t.title, t.description);
        for said in ["all is well", "Good morning", "When does it ship"] {
            assert!(!told.contains(said), "{told}");
        }
        for run in w.core.engine.store().list_for_task(t.id).await.unwrap() {
            let kept = run.state.identity.instructions;
            assert!(!kept.contains("all is well"), "{kept}");
        }
    }
}

#[tokio::test]
async fn a_chat_message_reaches_the_model_as_that_message_and_a_trial_reply_echoes_nothing() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    // Nothing scripted: the trial reply is what a newcomer sees.
    w.say(ada, "Plan my week").await;
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    w.settle().await;

    let sent = w.mock.requests().pop().unwrap();
    let last = sent
        .messages
        .iter()
        .rev()
        .find(|m| m.role == aai_gateway::Role::User)
        .unwrap();
    assert_eq!(
        last.text(),
        "Plan my week",
        "the message itself, not a note"
    );
    let said: String = sent.messages.iter().map(|m| m.text()).collect();
    assert!(!said.contains("Note from the owner"), "{said}");

    let answer = &page.messages[1].body;
    assert_eq!(answer, &format!("[mock:m] {}", aai_gateway::TRIAL_REPLY));
    for line in said.lines().map(str::trim).filter(|l| l.len() > 3) {
        assert!(!answer.contains(line), "echoed {line:?}: {answer}");
    }
}

#[tokio::test]
async fn an_answer_to_a_quoted_passage_is_answered_too() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock
        .push(MockStep::Text("We ship on Friday.".into()))
        .push(MockStep::Text("At nine.".into()));
    w.say(ada, "When do we ship?").await;
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    let quote = ChatQuote {
        message_id: page.messages[1].id,
        text: "on Friday".into(),
    };
    let reply = w
        .core
        .team_chat_reply(&w.owner, ada, "At what time?", &quote)
        .await
        .unwrap();
    let page = w.until(ada, |p| p.messages.len() == 4).await;
    assert_eq!(page.messages[3].body, "At nine.");
    assert_eq!(delivery(&page, &reply).0, MessageDelivery::Read);
    assert!(w.model_saw("> on Friday") && w.model_saw("At what time?"));
}

#[tokio::test]
async fn what_an_employee_writes_starts_nothing() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let ch = w
        .core
        .comms
        .direct_channel(ada.into(), Participant::Owner)
        .await
        .unwrap();
    let hello = NewMessage::chat(ch.id, ada.into(), "I am ready for work");
    w.core.comms.post(hello).await.unwrap();
    w.settle().await;
    assert!(w.tasks().await.is_empty());
    assert!(w.mock.requests().is_empty());
    assert!(w.page(ada).await.deliveries.is_empty());
}

#[tokio::test]
async fn a_message_during_work_becomes_a_note_of_that_run() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock.push(call("fs_list", json!({"path": "."})));
    let task = w.busy_task(ada).await;
    let sent = w.say(ada, "Use British spelling").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::NextStep)
        .await;
    assert_eq!(page.deliveries[0].task_id, Some(task));
    assert!(page.replies.is_empty(), "no reply run for it");
    assert!(!w.model_saw("Use British spelling"));

    w.open();
    assert!(w.core.wait_for_idle(WAIT).await);
    let page = w.page(ada).await;
    assert_eq!(delivery(&page, &sent), (MessageDelivery::Read, None));
    let notes = w.core.task_notes(&w.owner, task).await.unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note.delivered_run_id, page.deliveries[0].run_id);
    assert!(w.model_saw("Use British spelling"));
    assert_eq!((w.tasks().await.len(), w.runs().await), (1, 1));
}

#[tokio::test]
async fn the_emergency_stop_holds_messages_until_the_owner_sends_them() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    // Queued in a run when the stop comes, and sent while it is on.
    w.mock.push(call("fs_list", json!({"path": "."})));
    let task = w.busy_task(ada).await;
    let queued = w.say(ada, "First").await;
    w.until(ada, |p| p.deliveries[0].state == MessageDelivery::NextStep)
        .await;
    w.core.set_emergency_stop(true).await.unwrap();
    let during = w.say(ada, "Second").await;
    w.open();
    let page = w
        .until(ada, |p| {
            p.deliveries
                .iter()
                .all(|d| d.state == MessageDelivery::Held)
        })
        .await;
    for m in [&queued, &during] {
        let why = delivery(&page, m).1.unwrap();
        assert!(why.contains("emergency stop"), "{why}");
        assert_eq!(cause(&page, m), Some(HoldCause::EmergencyStop));
    }
    let refused = w.core.team_chat_send_held(&w.owner, ada).await;
    assert!(
        matches!(&refused, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)),
        "{refused:?}"
    );
    assert!(w.core.wait_for_idle(WAIT).await);
    w.core.stop_task_work(task, WAIT).await.unwrap();

    // Releasing it sends nothing.
    w.core.set_emergency_stop(false).await.unwrap();
    w.settle().await;
    let page = w.page(ada).await;
    assert!(
        page.deliveries
            .iter()
            .all(|d| d.state == MessageDelivery::Held)
    );
    assert!(!w.model_saw("First") && !w.model_saw("Second"));

    // A click does.
    assert_eq!(w.core.team_chat_send_held(&w.owner, ada).await.unwrap(), 2);
    w.until(ada, |p| p.messages.len() == 3).await;
    assert!(w.model_saw("First") && w.model_saw("Second"));
}

#[tokio::test]
async fn a_pause_holds_messages_and_says_so() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let scope = PauseScope::Employee(ada);
    w.core
        .pause_work(scope, "On holiday", &w.owner)
        .await
        .unwrap();
    let sent = w.say(ada, "Are you there?").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::Held)
        .await;
    let why = delivery(&page, &sent).1.unwrap();
    assert!(why.contains("On holiday"), "{why}");
    assert_eq!(cause(&page, &sent), Some(HoldCause::Paused));
    assert!(w.core.team_chat_send_held(&w.owner, ada).await.is_err());
    w.core.resume_work(scope, "back", &w.owner).await.unwrap();
    w.settle().await;
    assert!(w.mock.requests().is_empty(), "resuming sends nothing");
    w.core.team_chat_send_held(&w.owner, ada).await.unwrap();
    w.until(ada, |p| p.messages.len() == 2).await;
}

#[tokio::test]
async fn messages_to_a_suspended_employee_are_held_until_they_are_back() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.core
        .admin_set_employee_status(&w.owner, ada, aai_org::EmploymentStatus::Suspended)
        .await
        .unwrap();
    let sent = w.say(ada, "Are you there?").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::Held)
        .await;
    assert_eq!(cause(&page, &sent), Some(HoldCause::Suspended));
    assert!(w.core.team_chat_send_held(&w.owner, ada).await.is_err());
    assert!(w.tasks().await.is_empty() && w.mock.requests().is_empty());
    w.core
        .admin_reinstate_employee(&w.owner, ada)
        .await
        .unwrap();
    w.core.team_chat_send_held(&w.owner, ada).await.unwrap();
    w.until(ada, |p| p.messages.len() == 2).await;
}

/// S141: what the owner sends is checked again after it was put back, so a
/// hold that comes between the check and the put-back (the emergency stop
/// takes no turn lock) keeps the messages held with its reason. A pause that
/// comes back exactly then stands in for it here.
#[tokio::test]
async fn a_hold_that_lands_while_the_owner_sends_keeps_the_messages_held() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let scope = PauseScope::Employee(ada);
    w.core
        .pause_work(scope, "On holiday", &w.owner)
        .await
        .unwrap();
    let sent = w.say(ada, "Are you there?").await;
    w.until(ada, |p| p.deliveries[0].state == MessageDelivery::Held)
        .await;
    w.core.resume_work(scope, "back", &w.owner).await.unwrap();
    w.settle().await;
    aai_storage::sqlx::query(
        "CREATE TRIGGER pause_lands AFTER UPDATE OF state ON chat_deliveries
           WHEN OLD.state = 'held' AND NEW.state = 'waiting' BEGIN
           UPDATE org_pauses SET resumed_at = NULL, resumed_by_user = NULL,
                  resumed_by_session = NULL;
         END",
    )
    .execute(w.core.db.pool())
    .await
    .unwrap();

    let refused = w.core.team_chat_send_held(&w.owner, ada).await;
    assert!(
        matches!(&refused, Err(CoreError::Conflict(m)) if m.contains("On holiday")),
        "{refused:?}"
    );
    w.settle().await;
    let page = w.page(ada).await;
    assert_eq!(page.deliveries[0].state, MessageDelivery::Held);
    assert_eq!(cause(&page, &sent), Some(HoldCause::Paused));
    assert!(delivery(&page, &sent).1.unwrap().contains("On holiday"));
    assert!(w.mock.requests().is_empty(), "nothing went out");
}

#[tokio::test]
async fn a_spent_budget_stops_the_reply_with_the_reason_and_calls_no_model() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.core
        .budget
        .set_cap(
            Scope::company(w.company),
            Period::Monthly,
            Limit::Tokens { tokens: 1 },
            &w.owner,
        )
        .await
        .unwrap();
    w.say(ada, "Write me a poem").await;
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Waiting)
        })
        .await;
    let why = page.replies[0].reason.clone().unwrap_or_default();
    assert!(why.contains("cap of 1 tokens is reached"), "{why}");
    w.settle().await;
    assert!(w.mock.requests().is_empty(), "no model was called");
    assert_eq!(w.runs().await, 1, "and it is not tried over and over");
    assert_eq!(w.page(ada).await.messages.len(), 1);
}

#[tokio::test]
async fn yes_approved_approves_nothing() {
    let w = world_with(ApprovalPolicy::AlwaysAsk).await;
    let ada = w.hire("Ada").await;
    w.mock
        .push(call("fs_write", json!({"path": "n.txt", "content": "hi"})))
        .push(MockStep::Text("Written.".into()));
    w.say(ada, "Write n.txt").await;
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Waiting)
        })
        .await;
    let run = page.replies[0].run_id.unwrap();
    let before = w.core.org.get_employee(ada).await.unwrap().profile;
    let calls = w.mock.requests().len();

    let view = w.core.team_chat_run(&w.owner, run).await.unwrap();
    assert_eq!(view.state, ReplyState::Waiting);
    assert_eq!(page.replies[0].waits_for, Some(HoldCause::Approval));
    assert_eq!(view.approvals.len(), 1);
    assert_eq!(view.approvals[0].tool, "fs.write");
    let list = w.core.team_chat_list(&w.owner).await.unwrap();
    let presence = list.companies[0].employees[0].activity.presence;
    assert_eq!(presence, ChatPresence::WaitingForYou);

    let yes = w.say(ada, "yes, approved").await;
    let page = w
        .until(ada, |p| delivery(p, &yes).0 == MessageDelivery::NextStep)
        .await;
    assert!(delivery(&page, &yes).1.unwrap().contains("decision"));
    assert_eq!(cause(&page, &yes), Some(HoldCause::Approval));
    // Nothing runs while it waits, and Stop says so instead of pretending.
    let stop = w.core.team_chat_stop(&w.owner, ada).await;
    assert!(
        matches!(&stop, Err(CoreError::Conflict(m)) if m.contains("decision")),
        "{stop:?}"
    );
    w.settle().await;
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request.status, ApprovalStatus::Pending);
    let file = w.dir.path().join(w.company.to_string()).join("n.txt");
    assert!(!file.exists());
    assert_eq!(w.mock.requests().len(), calls, "nothing went on");
    let after = w.core.org.get_employee(ada).await.unwrap().profile;
    assert_eq!(after, before);

    // The approval itself does it, and the same run answers.
    w.core
        .approve_tool_call(&w.owner, pending[0].request.id, None)
        .await
        .unwrap();
    let page = w.until(ada, |p| p.messages.len() == 3).await;
    assert_eq!(page.messages[2].body, "Written.");
    assert!(file.exists());
    assert_eq!(delivery(&page, &yes).0, MessageDelivery::Read);
    assert_eq!(w.runs().await, 1);
    let view = w.core.team_chat_run(&w.owner, run).await.unwrap();
    assert!(view.approvals.is_empty());
    assert!(
        view.calls
            .iter()
            .any(|c| c.target.as_deref() == Some("n.txt"))
    );
}

#[tokio::test]
async fn stopping_a_reply_says_so_and_holds_what_was_not_read() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.mock.push(call("fs_list", json!({"path": "."})));
    w.shut.store(true, Ordering::SeqCst);
    w.say(ada, "Look around").await;
    w.model_called(0).await;
    let later = w.say(ada, "And count the files").await;
    w.until(ada, |p| delivery(p, &later).0 == MessageDelivery::NextStep)
        .await;
    w.core.team_chat_stop(&w.owner, ada).await.unwrap();
    w.open();
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Stopped)
        })
        .await;
    assert!(page.replies[0].reason.is_some());
    let (state, why) = delivery(&page, &later);
    assert_eq!(state, MessageDelivery::Held);
    assert!(why.is_some());
    assert_eq!(cause(&page, &later), Some(HoldCause::StoppedByYou));
    w.settle().await;
    assert!(!w.model_saw("count the files"));
    assert!(w.core.team_chat_stop(&w.owner, ada).await.is_err());
}

#[tokio::test]
async fn with_waking_switched_off_only_the_owners_click_starts_a_reply() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    assert!(w.core.team_chat_wakes().await.unwrap(), "on by default");
    let denied = w
        .core
        .set_team_chat_wakes(&Actor::Employee(ada), false)
        .await;
    assert!(denied.is_err());
    w.core.set_team_chat_wakes(&w.owner, false).await.unwrap();
    let sent = w.say(ada, "Hello").await;
    let page = w
        .until(ada, |p| p.deliveries[0].state == MessageDelivery::Held)
        .await;
    assert!(delivery(&page, &sent).1.unwrap().contains("switched off"));
    assert_eq!(cause(&page, &sent), Some(HoldCause::WakesOff));
    assert!(w.tasks().await.is_empty());
    w.core.team_chat_send_held(&w.owner, ada).await.unwrap();
    w.until(ada, |p| p.messages.len() == 2).await;
}

#[tokio::test]
async fn replies_need_a_signed_in_person() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.say(ada, "Hello").await;
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    let run = page.replies[0].run_id.unwrap();
    for actor in [Actor::System, Actor::Employee(ada)] {
        assert!(w.core.team_chat_run(&actor, run).await.is_err());
        assert!(w.core.team_chat_stop(&actor, ada).await.is_err());
        assert!(w.core.team_chat_send_held(&actor, ada).await.is_err());
    }
}

#[tokio::test]
async fn a_manager_gets_their_own_answer_and_is_not_taken_for_the_owner() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let new = NewUser {
        display_name: "Mia".into(),
        role: UserRole::Manager,
        scope: CompanyScope::only([w.company]),
        credential: NewCredential::password(PASSWORD),
    };
    let mia = w.core.security.create_user(&w.owner, new).await.unwrap().id;
    let mia = w
        .authority
        .login(mia, &Secret::new(PASSWORD.to_string()))
        .await
        .unwrap()
        .0
        .actor();
    w.mock
        .push(MockStep::Text("For the owner".into()))
        .push(MockStep::Text("For Mia".into()));
    w.say(ada, "The salaries are secret").await;
    w.core
        .team_chat_post(&mia, ada, "What are the salaries?")
        .await
        .unwrap();
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    assert_eq!(page.messages[1].body, "For the owner");
    let deadline = tokio::time::Instant::now() + WAIT;
    let theirs = loop {
        let page = w
            .core
            .team_chat_page(&mia, ada, Page::default())
            .await
            .unwrap();
        if page.messages.len() == 2 {
            break page;
        }
        assert!(tokio::time::Instant::now() < deadline, "{page:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(theirs.messages[1].body, "For Mia");
    assert_eq!(theirs.replies.len(), 1);
    w.settle().await;
    assert_eq!(w.page(ada).await.messages.len(), 2);
    assert_eq!(w.runs().await, 2, "one answer each");

    let requests = w.mock.requests();
    let text = |r: &ChatRequest| {
        let said: String = r.messages.iter().map(|m| m.text()).collect();
        format!("{}{said}", r.system.clone().unwrap_or_default())
    };
    let hers = text(&requests[1]);
    assert!(hers.contains("Mia (manager), who is not the owner, writes in the chat"));
    assert!(!hers.contains("Note from the owner"));
    assert!(
        !hers.contains("The salaries are secret"),
        "nothing of the owner's conversation reaches the answer to Mia"
    );
}

/// S217: Stop pressed as soon as the answer is on the way, whether its run
/// exists by then or not. The model here never answers, so only a real stop
/// ends it.
#[tokio::test]
async fn stop_right_after_a_message_ends_the_answer() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    w.shut.store(true, Ordering::SeqCst);
    w.say(ada, "Look around").await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while w.core.team_chat_stop(&w.owner, ada).await.is_err() {
        assert!(tokio::time::Instant::now() < deadline, "no answer began");
        tokio::task::yield_now().await;
    }
    // Stopped before the answer had a row of its own, the message is kept
    // with the reason instead.
    let page = w
        .until(ada, |p| {
            p.replies.iter().any(|r| r.state == ReplyState::Stopped)
                || p.deliveries
                    .iter()
                    .any(|d| d.cause == Some(HoldCause::StoppedByYou))
        })
        .await;
    assert!(page.replies.iter().all(|r| r.reason.is_some()));
    w.settle().await;
    assert_eq!(w.page(ada).await.messages.len(), 1, "nothing was answered");
}
