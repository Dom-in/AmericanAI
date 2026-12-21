//! The owner's conversations with employees through AppCore: the list, the
//! pages, posting and reading, who may do it, and that it is on record.
//! Mock provider and an in-memory database only.

use aai_app::AppCore;
use aai_app::team_chat::{ChatPresence, ChatRow};
use aai_comms::{NewMessage, Page, Participant};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, Event, EventKind};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, AuditRecord, CompanyScope, NewCredential, NewUser,
    Role as UserRole, Secret, SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use serde_json::json;
use std::time::Duration;

struct World {
    core: AppCore,
    authority: SessionAuthority,
    company: CompanyId,
    other: CompanyId,
    owner: Actor,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut ids = Vec::new();
    for name in ["Studio", "Elsewhere"] {
        let c = core.org.create_company(NewCompany::named(name)).await;
        ids.push(c.unwrap().id);
    }
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Olga", Some(NewCredential::password(password("Olga"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Olga")))
        .await
        .unwrap()
        .0
        .actor();
    World {
        core,
        authority,
        company: ids[0],
        other: ids[1],
        owner,
        _dir: dir,
    }
}

impl World {
    async fn user(&self, name: &str, role: UserRole) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope: match role {
                UserRole::Admin => CompanyScope::All,
                _ => CompanyScope::only([self.company]),
            },
            credential: NewCredential::password(password(name)),
        };
        let user = self.core.security.create_user(&self.owner, new).await;
        self.authority
            .login(user.unwrap().id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn hire(&self, company: CompanyId, name: &str) -> EmployeeId {
        let e = NewEmployee::new(company, name, "Developer", RoleKind::Specialist);
        self.core.org.hire_employee(e).await.unwrap().id
    }

    /// What `message.send` to the owner does.
    async fn says(&self, who: EmployeeId, text: &str) -> aai_comms::Message {
        let comms = &self.core.comms;
        let ch = comms
            .direct_channel(who.into(), Participant::Owner)
            .await
            .unwrap();
        comms
            .post(NewMessage::chat(ch.id, who.into(), text))
            .await
            .unwrap()
    }

    async fn row(&self, who: EmployeeId) -> ChatRow {
        let list = self.core.team_chat_list(&self.owner).await.unwrap();
        list.companies
            .into_iter()
            .flat_map(|c| c.employees)
            .find(|r| r.employee_id == who)
            .expect("in the list")
    }

    async fn audited(&self, outcome: AuditOutcome) -> Vec<AuditRecord> {
        let q = AuditQuery {
            action: Some("employee.message".into()),
            outcome: Some(outcome),
            ..Default::default()
        };
        self.core.security.audit().query(&q).await.unwrap().entries
    }
}

async fn next(rx: &mut tokio::sync::broadcast::Receiver<Event>, kind: EventKind) -> Event {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let e = rx.recv().await.unwrap();
            if e.kind == kind {
                return e;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {kind:?} event"))
}

#[tokio::test]
async fn the_list_and_pages_show_real_messages_and_unread_counts() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    let bo = w.hire(w.other, "Bo").await;
    let mut events = w.core.bus.subscribe();

    let empty = w.row(ada).await;
    assert_eq!((empty.unread, &empty.last_message), (0, &None));
    assert_eq!(empty.activity.presence, ChatPresence::Idle);
    let page = w
        .core
        .team_chat_page(&w.owner, ada, Page::default())
        .await
        .unwrap();
    assert_eq!(page.channel_id, None, "reading creates no conversation");

    let first = w.says(ada, "Which branch?").await;
    let e = next(&mut events, EventKind::MessagePosted).await;
    assert_eq!(e.payload["employee_id"], json!(ada));
    assert_eq!(e.payload["message_id"], json!(first.id));
    assert!(
        !serde_json::to_string(&e).unwrap().contains("Which branch"),
        "events carry no text"
    );
    let second = w.says(ada, "Never mind, dev.").await;
    w.says(bo, "Hello").await;

    let list = w.core.team_chat_list(&w.owner).await.unwrap();
    assert_eq!(list.unread, 3);
    let names: Vec<_> = list.companies.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"Studio") && names.contains(&"Elsewhere"));
    let row = w.row(ada).await;
    assert_eq!((row.unread, row.title.as_str()), (2, "Developer"));
    assert_eq!(row.last_message.unwrap().preview, "Never mind, dev.");

    // Paging back from the newest, without marking anything read.
    let page = |p| w.core.team_chat_page(&w.owner, ada, p);
    let latest = page(Page::latest(1)).await.unwrap();
    assert_eq!(latest.messages[0].id, second.id);
    assert!(latest.has_more);
    assert_eq!((latest.unread, latest.last_read_message_id), (2, None));
    let older = page(Page::before(second.id, 10)).await.unwrap();
    assert_eq!(older.messages.len(), 1);
    assert!(!older.has_more);

    // Reading up to the first leaves the second unread, and is announced.
    let read = |id| w.core.team_chat_mark_read(&w.owner, ada, id);
    assert_eq!(read(first.id).await.unwrap(), 1);
    let e = next(&mut events, EventKind::MessagesRead).await;
    assert_eq!(e.payload["unread"], json!(1));
    assert_eq!(read(second.id).await.unwrap(), 0);
    assert_eq!(read(first.id).await.unwrap(), 0, "never moves backwards");
    assert_eq!(w.row(ada).await.unread, 0);
    assert_eq!(w.row(bo).await.unread, 1, "the other is untouched");
}

#[tokio::test]
async fn a_post_is_the_owners_is_audited_and_is_not_unread_for_them() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    let sent = w
        .core
        .team_chat_post(&w.owner, ada, "  Use dev, please  ")
        .await
        .unwrap();
    assert_eq!(sent.author, Participant::Owner);
    assert_eq!(sent.body, "Use dev, please");
    let row = w.row(ada).await;
    assert_eq!(row.unread, 0);
    assert_eq!(row.last_message.unwrap().id, sent.id);

    let audit = w.audited(AuditOutcome::Allowed).await;
    assert_eq!(audit.len(), 1, "reading the list is not a change");
    // The audit keeps the length and a hash of the words, never the words.
    let text = &audit[0].details["text"];
    assert_eq!(text["chars"], json!(15));
    assert_eq!(
        text["sha256"],
        json!(aai_mcp::hash::sha256_hex(b"Use dev, please"))
    );
    assert_eq!(audit[0].details["message_id"], json!(sent.id));
    assert!(audit[0].details.get("body").is_none());
    assert_eq!(audit[0].details["from"], json!("owner"));
    assert_eq!(audit[0].company_id, Some(w.company.to_string()));

    // The employee reads it in the inbox their tool shows.
    let inbox = w
        .core
        .comms
        .list_messages(sent.channel_id, ada.into(), Page::default())
        .await
        .unwrap();
    assert_eq!(inbox.messages.len(), 1);

    let empty = w.core.team_chat_post(&w.owner, ada, "  ").await;
    assert!(matches!(empty, Err(CoreError::Invalid(_))));
}

#[tokio::test]
async fn another_companys_conversations_are_refused_and_the_refusal_is_audited() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    let bo = w.hire(w.other, "Bo").await;
    w.says(ada, "For the owner").await;
    let theirs = w.says(bo, "Company secret").await;
    let manager = w.user("Mia", UserRole::Manager).await;

    let list = w.core.team_chat_list(&manager).await.unwrap();
    assert_eq!(list.companies.len(), 1);
    assert_eq!(list.companies[0].id, w.company);
    assert_eq!(list.unread, 0, "the owner's unread messages are not theirs");
    let mine = w.core.team_chat_post(&manager, ada, "Hi").await.unwrap();
    assert!(w.audited(AuditOutcome::Denied).await.is_empty());

    let denied = |r: Result<(), CoreError>| {
        assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}")
    };
    let core = &w.core;
    let page = core.team_chat_page(&manager, bo, Page::default()).await;
    denied(page.map(|_| ()));
    let post = core.team_chat_post(&manager, bo, "hi").await;
    denied(post.map(|_| ()));
    let read = core.team_chat_mark_read(&manager, bo, theirs.id).await;
    denied(read.map(|_| ()));
    assert_eq!(w.audited(AuditOutcome::Denied).await.len(), 3);

    // Nor through a message id of the other conversation.
    for p in [Page::before(theirs.id, 5), Page::after(theirs.id, 5)] {
        let r = core.team_chat_page(&manager, ada, p).await;
        assert!(r.is_err(), "{r:?}");
    }
    let r = core.team_chat_mark_read(&manager, ada, theirs.id).await;
    assert!(r.is_err());
    assert_eq!(
        core.team_chat_mark_read(&manager, ada, mine.id)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn only_a_signed_in_person_with_the_right_role_may_use_it() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    w.says(ada, "Hello").await;
    let viewer = w.user("Vic", UserRole::Viewer).await;
    let phone = w
        .authority
        .owner_channel_actor("telegram", &"ab".repeat(32))
        .await
        .unwrap();
    for actor in [viewer, phone, Actor::System, Actor::Employee(ada)] {
        let core = &w.core;
        assert!(core.team_chat_list(&actor).await.is_err(), "{actor:?}");
        let page = core.team_chat_page(&actor, ada, Page::default()).await;
        assert!(page.is_err(), "{actor:?}");
        assert!(core.team_chat_post(&actor, ada, "hi").await.is_err());
    }
    assert!(w.audited(AuditOutcome::Allowed).await.is_empty());
}

#[tokio::test]
async fn someone_who_left_can_be_read_but_not_written_to() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    let cy = w.hire(w.company, "Cy").await;
    w.says(ada, "Goodbye").await;
    for e in [ada, cy] {
        w.core.org.retire_employee(e).await.unwrap();
    }
    let row = w.row(ada).await;
    assert!(row.retired);
    assert_eq!(row.unread, 1);
    let list = w.core.team_chat_list(&w.owner).await.unwrap();
    assert!(
        list.companies
            .iter()
            .flat_map(|c| &c.employees)
            .all(|r| r.employee_id != cy),
        "nothing was ever said"
    );
    let r = w.core.team_chat_post(&w.owner, ada, "Wait").await;
    assert!(matches!(r, Err(CoreError::Conflict(_))), "{r:?}");
}

#[tokio::test]
async fn the_state_comes_from_the_run_and_a_cancelled_task_waits_for_nobody() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    let mut new = NewTask::new(w.company, "Write the notes");
    new.status = Some(TaskStatus::Ready);
    let task = w.core.owner_tasks().create_task(new).await.unwrap().id;
    w.core.owner_tasks().assign(task, ada).await.unwrap();
    // No account is connected: the run ends up waiting for a model.
    w.core.start_task_work(task).await.unwrap();
    assert_eq!(w.row(ada).await.activity.task_id, Some(task));
    assert!(w.core.wait_for_idle(Duration::from_secs(20)).await);
    let a = w.row(ada).await.activity;
    assert_eq!(a.presence, ChatPresence::OnHold, "{a:?}");
    assert!(a.reason.is_some() && a.run_id.is_some());

    w.core
        .owner_tasks()
        .cancel(task, "not needed")
        .await
        .unwrap();
    assert_eq!(w.row(ada).await.activity.presence, ChatPresence::Idle);
}

#[tokio::test]
async fn an_admin_writes_as_themselves_and_never_as_the_owner() {
    let w = world().await;
    let ada = w.hire(w.company, "Ada").await;
    let admin = w.user("Abe", UserRole::Admin).await;
    let abe = Participant::Person(admin.human().unwrap().user_id().as_uuid());
    let core = &w.core;
    core.team_chat_post(&w.owner, ada, "Salaries are private")
        .await
        .unwrap();
    let sent = core.team_chat_post(&admin, ada, "Hello Ada").await.unwrap();
    assert_eq!(sent.author, abe);
    let audit = w.audited(AuditOutcome::Allowed).await;
    assert!(audit.iter().any(
        |a| a.details["from"] == json!(abe.key()) && a.details["message_id"] == json!(sent.id)
    ));

    // Ada answers Abe: unread for Abe, not for the owner.
    core.comms
        .post(NewMessage::chat(sent.channel_id, ada.into(), "Hello Abe"))
        .await
        .unwrap();
    let theirs = core
        .team_chat_page(&admin, ada, Page::default())
        .await
        .unwrap();
    let bodies: Vec<_> = theirs.messages.iter().map(|m| m.body.as_str()).collect();
    assert_eq!(bodies, ["Hello Ada", "Hello Abe"]);
    assert_eq!(core.team_chat_list(&admin).await.unwrap().unread, 1);
    let owners = core
        .team_chat_page(&w.owner, ada, Page::default())
        .await
        .unwrap();
    assert_eq!(owners.messages.len(), 1);
    assert_eq!(owners.messages[0].author, Participant::Owner);
    assert_eq!(w.row(ada).await.unread, 0);

    // Nor can they reach the owner's conversation around the list.
    let direct = core
        .comms
        .list_messages(owners.channel_id.unwrap(), abe, Page::default());
    assert!(direct.await.is_err());
    let forged = NewMessage::chat(owners.channel_id.unwrap(), abe, "hi");
    assert!(core.comms.post(forged).await.is_err());
}
