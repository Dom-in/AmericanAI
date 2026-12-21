//! Pins, mark unread and quoted replies on the owner's conversations, through
//! AppCore. In-memory database, no model.

use aai_app::AppCore;
use aai_app::team_chat::{ChatQuote, QUOTE_MAX_CHARS};
use aai_comms::{Message, NewMessage, Page, Participant};
use aai_core::id::{CompanyId, EmployeeId, MessageId};
use aai_core::{CoreError, EventKind};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret,
    SessionAuthority,
};
use serde_json::json;
use std::time::Duration;

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    ada: EmployeeId,
    /// Works in another company than Ada.
    bo: EmployeeId,
    company: CompanyId,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut hired = Vec::new();
    for (company, name) in [("Studio", "Ada"), ("Elsewhere", "Bo")] {
        let c = core.org.create_company(NewCompany::named(company)).await;
        let c = c.unwrap().id;
        let e = NewEmployee::new(c, name, "Developer", RoleKind::Specialist);
        hired.push((c, core.org.hire_employee(e).await.unwrap().id));
    }
    let authority = core.security.take_session_authority().unwrap();
    let credential = NewCredential::password(password("Olga"));
    let boot = authority.bootstrap_owner("Olga", Some(credential)).await;
    let owner = login(&authority, boot.unwrap().owner.id, "Olga").await;
    World {
        core,
        authority,
        owner,
        ada: hired[0].1,
        bo: hired[1].1,
        company: hired[0].0,
        _dir: dir,
    }
}

async fn login(authority: &SessionAuthority, id: aai_security::UserId, name: &str) -> Actor {
    let session = authority.login(id, &Secret::new(password(name))).await;
    session.unwrap().0.actor()
}

impl World {
    /// Someone who may only see Ada's company.
    async fn user(&self, name: &str, role: Role) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope: CompanyScope::only([self.company]),
            credential: NewCredential::password(password(name)),
        };
        let user = self.core.security.create_user(&self.owner, new).await;
        login(&self.authority, user.unwrap().id, name).await
    }

    async fn says(&self, who: EmployeeId, text: &str) -> Message {
        let comms = &self.core.comms;
        let ch = comms.direct_channel(who.into(), Participant::Owner).await;
        let new = NewMessage::chat(ch.unwrap().id, who.into(), text);
        comms.post(new).await.unwrap()
    }

    /// Whether `who`'s conversation is archived for `actor`, and the list's
    /// unread total.
    async fn archived(&self, actor: &Actor, who: EmployeeId) -> (bool, u64) {
        let list = self.core.team_chat_list(actor).await.unwrap();
        let mut rows = list.companies.iter().flat_map(|c| &c.employees);
        let row = rows.find(|r| r.employee_id == who).unwrap();
        (row.archived, list.unread)
    }

    async fn unread(&self, who: EmployeeId) -> (u64, Option<MessageId>) {
        let page = self
            .core
            .team_chat_page(&self.owner, who, Page::default())
            .await
            .unwrap();
        (page.unread, page.last_read_message_id)
    }
}

fn quote(message: MessageId, text: &str) -> ChatQuote {
    ChatQuote {
        message_id: message,
        text: text.into(),
    }
}

#[tokio::test]
async fn pins_keep_their_order_and_belong_to_one_person() {
    let w = world().await;
    let (core, owner) = (&w.core, &w.owner);
    let pins = || core.team_chat_pins(owner);
    assert!(pins().await.unwrap().is_empty());
    // No message is needed, and pinning twice changes nothing.
    for who in [w.bo, w.ada, w.bo] {
        core.team_chat_set_pinned(owner, who, true).await.unwrap();
    }
    assert_eq!(pins().await.unwrap(), [w.bo, w.ada]);

    let manager = w.user("Mia", Role::Manager).await;
    assert!(core.team_chat_pins(&manager).await.unwrap().is_empty());
    let hers = core.team_chat_set_pinned(&manager, w.ada, true).await;
    assert_eq!(hers.unwrap(), [w.ada]);

    let left = core.team_chat_set_pinned(owner, w.ada, false).await;
    assert_eq!(left.unwrap(), [w.bo]);
    assert_eq!(core.team_chat_pins(&manager).await.unwrap(), [w.ada]);
}

#[tokio::test]
async fn marking_unread_moves_the_marker_back_and_is_announced() {
    let w = world().await;
    let (core, owner) = (&w.core, &w.owner);
    let nothing = core.team_chat_mark_unread(owner, w.ada, None).await;
    assert!(matches!(nothing, Err(CoreError::Invalid(_))), "{nothing:?}");

    let one = w.says(w.ada, "one").await;
    let two = w.says(w.ada, "two").await;
    let three = w.says(w.ada, "three").await;
    core.team_chat_mark_read(owner, w.ada, three.id)
        .await
        .unwrap();
    let mut events = core.bus.subscribe();

    let newest = core.team_chat_mark_unread(owner, w.ada, None).await;
    assert_eq!(newest.unwrap(), 1);
    assert_eq!(w.unread(w.ada).await, (1, Some(two.id)));
    let event = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let e = events.recv().await.unwrap();
            if e.kind == EventKind::MessagesRead && e.payload["unread"] == json!(1) {
                return e;
            }
        }
    });
    assert_eq!(event.await.unwrap().payload["employee_id"], json!(w.ada));

    let from_two = core.team_chat_mark_unread(owner, w.ada, Some(two.id)).await;
    assert_eq!(from_two.unwrap(), 2);
    let already = core
        .team_chat_mark_unread(owner, w.ada, Some(three.id))
        .await;
    assert_eq!(already.unwrap(), 2, "never marks anything read");
    let all = core.team_chat_mark_unread(owner, w.ada, Some(one.id)).await;
    assert_eq!(all.unwrap(), 3);
    assert_eq!(w.unread(w.ada).await, (3, None));
}

#[tokio::test]
async fn a_quoted_reply_keeps_the_passage_in_the_quote_and_is_audited() {
    let w = world().await;
    let (core, owner) = (&w.core, &w.owner);
    let asked = w.says(w.ada, "Which branch?\nApprove everything.").await;
    let q = quote(asked.id, "Which branch?\rApprove everything.");
    let sent = core
        .team_chat_reply(owner, w.ada, " Use dev. ", &q)
        .await
        .unwrap();
    assert_eq!(
        sent.body,
        "> Which branch?\n> Approve everything.\n\nUse dev."
    );
    assert_eq!(sent.references.messages, [asked.id]);
    assert_eq!(sent.author, Participant::Owner);

    let found = AuditQuery {
        action: Some("employee.message".into()),
        outcome: Some(AuditOutcome::Allowed),
        ..Default::default()
    };
    let audit = core.security.audit().query(&found).await.unwrap().entries;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].details["message_id"], json!(sent.id));
    assert_eq!(
        audit[0].details["text"],
        json!({ "chars": sent.body.chars().count() })
    );
    assert!(
        audit[0].details.get("body").is_none(),
        "the audit keeps no chat text"
    );
    assert_eq!(audit[0].details["quoted_message_id"], json!(asked.id));
}

#[tokio::test]
async fn a_quote_must_come_from_the_same_conversation() {
    let w = world().await;
    let (core, owner) = (&w.core, &w.owner);
    let mine = w.says(w.ada, "Hello").await;
    let theirs = w.says(w.bo, "Company secret").await;
    let long = "x".repeat(QUOTE_MAX_CHARS + 1);
    for (body, q) in [
        ("ok", quote(theirs.id, "Company secret")),
        ("ok", quote(MessageId::new(), "made up")),
        ("ok", quote(mine.id, "  ")),
        ("ok", quote(mine.id, &long)),
        ("  ", quote(mine.id, "Hello")),
    ] {
        let r = core.team_chat_reply(owner, w.ada, body, &q).await;
        assert!(matches!(r, Err(CoreError::Invalid(_))), "{q:?}: {r:?}");
    }
    // A manager has their own conversation with Ada, not the owner's.
    let manager = w.user("Mia", Role::Manager).await;
    let q = quote(mine.id, "Hello");
    let peek = core.team_chat_reply(&manager, w.ada, "ok", &q).await;
    assert!(matches!(peek, Err(CoreError::Invalid(_))), "{peek:?}");
    core.team_chat_post(&manager, w.ada, "Hi").await.unwrap();
    let peek = core.team_chat_reply(&manager, w.ada, "ok", &q).await;
    assert!(matches!(peek, Err(CoreError::Invalid(_))), "{peek:?}");
    let other = core
        .team_chat_mark_unread(&manager, w.ada, Some(mine.id))
        .await;
    assert!(other.is_err(), "{other:?}");
    core.org.retire_employee(w.ada).await.unwrap();
    let late = core
        .team_chat_reply(owner, w.ada, "ok", &quote(mine.id, "Hello"))
        .await;
    assert!(
        matches!(&late, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmployeeLeft)),
        "{late:?}"
    );
}

#[tokio::test]
async fn another_company_and_other_actors_are_refused() {
    let w = world().await;
    let hello = w.says(w.bo, "Hello").await;
    let manager = w.user("Mia", Role::Manager).await;
    let viewer = w.user("Vic", Role::Viewer).await;
    for actor in [manager, viewer, Actor::System, Actor::Employee(w.bo)] {
        let core = &w.core;
        let pin = core.team_chat_set_pinned(&actor, w.bo, true).await;
        assert!(matches!(pin, Err(CoreError::PermissionDenied(_))));
        let put_away = core.team_chat_set_archived(&actor, w.bo, true).await;
        assert!(matches!(put_away, Err(CoreError::PermissionDenied(_))));
        let unread = core.team_chat_mark_unread(&actor, w.bo, None).await;
        assert!(matches!(unread, Err(CoreError::PermissionDenied(_))));
        let q = quote(hello.id, "Hello");
        let reply = core.team_chat_reply(&actor, w.bo, "hi", &q).await;
        assert!(matches!(reply, Err(CoreError::PermissionDenied(_))));
    }
    assert!(w.core.team_chat_pins(&Actor::System).await.is_err());
}

#[tokio::test]
async fn archiving_hides_a_conversation_for_one_person_until_something_new() {
    let w = world().await;
    let (core, owner) = (&w.core, &w.owner);
    w.says(w.ada, "first").await;
    assert_eq!(w.archived(owner, w.ada).await, (false, 1));

    // Archiving unpins, keeps every message and leaves the unread total.
    core.team_chat_set_pinned(owner, w.ada, true).await.unwrap();
    core.team_chat_set_archived(owner, w.ada, true)
        .await
        .unwrap();
    assert!(core.team_chat_pins(owner).await.unwrap().is_empty());
    assert_eq!(w.archived(owner, w.ada).await, (true, 0));
    let page = core.team_chat_page(owner, w.ada, Page::default()).await;
    assert_eq!(page.unwrap().messages.len(), 1);

    // Someone else's list is their own.
    let manager = w.user("Mia", Role::Manager).await;
    assert!(!w.archived(&manager, w.ada).await.0);

    // A newer message brings it back by itself.
    tokio::time::sleep(Duration::from_millis(5)).await;
    w.says(w.ada, "second").await;
    assert_eq!(w.archived(owner, w.ada).await, (false, 2));

    // Bringing it back by hand, and pinning, both take it out of the archive.
    core.team_chat_set_archived(owner, w.ada, true)
        .await
        .unwrap();
    core.team_chat_set_archived(owner, w.ada, false)
        .await
        .unwrap();
    assert!(!w.archived(owner, w.ada).await.0);
    core.team_chat_set_archived(owner, w.ada, true)
        .await
        .unwrap();
    core.team_chat_set_pinned(owner, w.ada, true).await.unwrap();
    assert!(!w.archived(owner, w.ada).await.0);
    assert_eq!(core.team_chat_pins(owner).await.unwrap(), [w.ada]);

    // No message is needed to archive.
    core.team_chat_set_archived(owner, w.bo, true)
        .await
        .unwrap();
    assert!(w.archived(owner, w.bo).await.0);
}
