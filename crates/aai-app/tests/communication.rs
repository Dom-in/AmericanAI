//! The Communication page through AppCore: what a person may look back on,
//! team channels and announcements, and that none of it starts work or
//! crosses a company. Mock provider and an in-memory database only.

mod chat_world;

use aai_app::team_chat::{
    ChannelDraft, RecordConversation, RecordKind, RecordList, RecordQuery, RecordThread,
};
use aai_app::unasked::{Ability, Answer};
use aai_comms::{
    Channel, CommsConfig, CommsError, CommsResult, CommsService, Directory, InboxFilter, Message,
    NewMessage, Participant, RecordFilter, RecordPage, RecordScope,
};
use aai_core::id::{ChannelId, CompanyId, DepartmentId, EmployeeId, MessageId};
use aai_core::{CoreError, CoreResult};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, AuditRecord, CompanyScope, NewCredential, NewUser,
    Role as UserRole, Secret,
};
use async_trait::async_trait;
use chat_world::{PASSWORD, World, world};
use std::sync::Arc;

async fn person(w: &World, name: &str, role: UserRole) -> Actor {
    let new = NewUser {
        display_name: name.into(),
        role,
        scope: match role {
            UserRole::Admin => CompanyScope::All,
            _ => CompanyScope::only([w.company]),
        },
        credential: NewCredential::password(PASSWORD),
    };
    let user = w.core.security.create_user(&w.owner, new).await.unwrap();
    let secret = Secret::new(PASSWORD.to_string());
    w.authority.login(user.id, &secret).await.unwrap().0.actor()
}

/// Another company with one employee.
async fn elsewhere(w: &World, name: &str) -> (CompanyId, EmployeeId) {
    let company = w.core.org.create_company(NewCompany::named("Elsewhere"));
    let company = company.await.unwrap().id;
    (company, hire_in(w, company, name).await)
}

async fn hire_in(w: &World, company: CompanyId, name: &str) -> EmployeeId {
    let e = NewEmployee::new(company, name, "Developer", RoleKind::Specialist);
    w.core.org.hire_employee(e).await.unwrap().id
}

/// What `message.send` to one other participant does.
async fn direct(w: &World, from: Participant, to: Participant, text: &str) -> Message {
    let ch = w.core.comms.direct_channel(from, to).await.unwrap();
    let new = NewMessage::chat(ch.id, from, text);
    w.core.comms.post(new).await.unwrap()
}

async fn list(w: &World, who: &Actor, query: RecordQuery) -> RecordList {
    w.core.communication_list(who, &query).await.unwrap()
}

fn ids(list: &RecordList) -> Vec<ChannelId> {
    list.conversations.iter().map(|c| c.channel_id).collect()
}

async fn read(w: &World, who: &Actor, ch: ChannelId, page: RecordPage) -> CoreResult<RecordThread> {
    w.core.communication_page(who, ch, page, Some(2)).await
}

async fn channel(w: &World, name: &str, members: &[EmployeeId]) -> RecordConversation {
    w.core
        .channel_create(&w.owner, w.company, &draft(name, members))
        .await
        .unwrap()
}

fn draft(name: &str, members: &[EmployeeId]) -> ChannelDraft {
    ChannelDraft {
        name: name.into(),
        topic: "Where it is decided".into(),
        members: members.to_vec(),
    }
}

async fn inbox(w: &World, who: EmployeeId) -> usize {
    let all = InboxFilter::default();
    w.core.comms.inbox(who.into(), &all).await.unwrap().len()
}

async fn audited(w: &World, outcome: AuditOutcome) -> Vec<AuditRecord> {
    let q = AuditQuery {
        action: Some("employee.message".into()),
        outcome: Some(outcome),
        ..Default::default()
    };
    w.core.security.audit().query(&q).await.unwrap().entries
}

fn not_found<T: std::fmt::Debug>(r: CoreResult<T>) {
    assert!(matches!(r, Err(CoreError::NotFound { .. })), "{r:?}");
}

fn denied<T: std::fmt::Debug>(r: CoreResult<T>) {
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
}

#[tokio::test]
async fn the_record_stays_inside_the_companies_and_leaves_other_peoples_talks_out() {
    let w = world().await;
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    let (other, zed) = elsewhere(&w, "Zed").await;
    let yan = hire_in(&w, other, "Yan").await;
    let admin = person(&w, "Mia", UserRole::Admin).await;
    let manager = person(&w, "Max", UserRole::Manager).await;

    let here = direct(&w, ada.into(), bo.into(), "the invoice is late").await;
    let there = direct(&w, zed.into(), yan.into(), "our invoice is secret").await;
    let mine = direct(&w, ada.into(), Participant::Owner, "invoice for you").await;
    let hers = w
        .core
        .team_chat_post(&admin, bo, "invoice, privately")
        .await
        .unwrap();

    let all = list(&w, &w.owner, RecordQuery::default()).await;
    assert_eq!(
        ids(&all),
        [mine.channel_id, there.channel_id, here.channel_id],
        "newest first, without what someone else wrote with an employee"
    );
    assert_eq!(all.conversations[0].chat_with, Some(ada));
    assert_eq!(all.conversations[2].chat_with, None);
    assert!(all.conversations.iter().all(|c| !c.can_write));
    let names: Vec<&str> = all.companies.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Studio", "Elsewhere"]);

    // Someone limited to one company sees neither the other one nor the owner's talks.
    let theirs = list(&w, &manager, RecordQuery::default()).await;
    assert_eq!(ids(&theirs), [here.channel_id]);
    assert_eq!(theirs.companies.len(), 1);
    for hidden in [&there, &mine, &hers] {
        let r = read(&w, &manager, hidden.channel_id, RecordPage::Latest).await;
        not_found(r);
        let upto = RecordPage::UpTo(hidden.id);
        not_found(read(&w, &manager, here.channel_id, upto).await);
    }
    not_found(read(&w, &w.owner, hers.channel_id, RecordPage::Latest).await);

    let search = |who: Actor, query: RecordQuery| {
        let core = w.core.clone();
        async move {
            let hits = core
                .communication_search(&who, "invoice", &query, None)
                .await;
            let hits = hits.unwrap();
            assert_eq!(hits.messages.len(), hits.conversations.len());
            hits.messages.iter().map(|m| m.id).collect::<Vec<_>>()
        }
    };
    let everything = RecordQuery::default;
    assert_eq!(
        search(w.owner.clone(), everything()).await,
        [mine.id, there.id, here.id]
    );
    assert_eq!(search(manager.clone(), everything()).await, [here.id]);
    let of = |employee, company| RecordQuery {
        employee: Some(employee),
        company,
        ..RecordQuery::default()
    };
    assert_eq!(search(w.owner.clone(), of(bo, None)).await, [here.id]);
    assert_eq!(search(w.owner.clone(), of(zed, None)).await, [there.id]);
    assert!(
        search(w.owner.clone(), of(zed, Some(w.company)))
            .await
            .is_empty()
    );
    assert!(search(manager.clone(), of(zed, None)).await.is_empty());

    // Asking for the other company by name is refused, and that is on record.
    let query = RecordQuery {
        company: Some(other),
        ..RecordQuery::default()
    };
    let before = audited(&w, AuditOutcome::Denied).await.len();
    denied(w.core.communication_list(&manager, &query).await);
    denied(
        w.core
            .communication_search(&manager, "invoice", &query, None)
            .await,
    );
    assert_eq!(audited(&w, AuditOutcome::Denied).await.len(), before + 2);
    assert_eq!(ids(&list(&w, &w.owner, query).await), [there.channel_id]);

    let viewer = person(&w, "Vic", UserRole::Viewer).await;
    denied(
        w.core
            .communication_list(&viewer, &RecordQuery::default())
            .await,
    );
}

#[tokio::test]
async fn a_conversation_is_read_page_by_page_and_only_from_its_own_messages() {
    let w = world().await;
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    let mut said = Vec::new();
    for text in ["one", "two", "three", "four", "five"] {
        said.push(direct(&w, ada.into(), bo.into(), text).await);
    }
    let ch = said[0].channel_id;
    let shown = |t: &RecordThread| t.messages.iter().map(|m| m.id).collect::<Vec<_>>();
    let id = |i: usize| said[i].id;

    let last = read(&w, &w.owner, ch, RecordPage::Latest).await.unwrap();
    assert_eq!((shown(&last), last.has_more), (vec![id(3), id(4)], true));
    let up = read(&w, &w.owner, ch, RecordPage::UpTo(id(2))).await;
    assert_eq!(shown(&up.unwrap()), [id(1), id(2)]);
    let first = read(&w, &w.owner, ch, RecordPage::Before(id(1)))
        .await
        .unwrap();
    assert_eq!((shown(&first), first.has_more), (vec![id(0)], false));
    let next = read(&w, &w.owner, ch, RecordPage::After(id(2)))
        .await
        .unwrap();
    assert_eq!((shown(&next), next.has_more), (vec![id(3), id(4)], false));

    let foreign = direct(&w, ada.into(), Participant::Owner, "hello").await;
    not_found(read(&w, &w.owner, ch, RecordPage::Before(foreign.id)).await);
    not_found(read(&w, &w.owner, ch, RecordPage::After(MessageId::new())).await);
}

#[tokio::test]
async fn a_channel_has_the_chosen_members_and_reaches_only_them() {
    let w = world().await;
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    let cy = w.hire("Cy").await;
    let (other, zed) = elsewhere(&w, "Zed").await;
    let comms = w.core.comms.clone();

    // Nobody of another company, nobody at all, no name.
    let make = |company, d: ChannelDraft| {
        let (core, owner) = (w.core.clone(), w.owner.clone());
        async move { core.channel_create(&owner, company, &d).await }
    };
    not_found(make(w.company, draft("Launch", &[ada, zed])).await);
    not_found(make(other, draft("Launch", &[ada])).await);
    assert!(make(w.company, draft("Launch", &[])).await.is_err());
    assert!(make(w.company, draft("  ", &[ada])).await.is_err());
    let none = list(&w, &w.owner, RecordQuery::default()).await;
    assert!(
        none.conversations.is_empty(),
        "a refused channel is not made"
    );

    let ch = channel(&w, "Launch", &[ada, bo]).await;
    assert_eq!((ch.kind, ch.name.as_str()), (RecordKind::Channel, "Launch"));
    assert!(ch.can_write && ch.can_edit);
    let now = list(&w, &w.owner, RecordQuery::default()).await;
    assert_eq!(ids(&now), [ch.channel_id], "also before the first message");

    let sent = w
        .core
        .channel_post(&w.owner, ch.channel_id, "We start on Monday")
        .await
        .unwrap();
    assert_eq!(sent.author, Participant::Owner);
    assert_eq!(
        (
            inbox(&w, ada).await,
            inbox(&w, bo).await,
            inbox(&w, cy).await
        ),
        (1, 1, 0)
    );
    let page = aai_comms::Page::default();
    let peek = comms.list_messages(ch.channel_id, cy.into(), page).await;
    assert!(matches!(peek, Err(CommsError::NotAMember { .. })));

    // An answer is unread until the owner has seen it.
    let answer = NewMessage::chat(ch.channel_id, ada.into(), "Fine by me");
    let answer = comms.post(answer).await.unwrap();
    let row = |l: RecordList| l.conversations[0].clone();
    assert_eq!(
        row(list(&w, &w.owner, RecordQuery::default()).await).unread,
        1
    );
    w.core
        .communication_mark_read(&w.owner, ch.channel_id, answer.id)
        .await
        .unwrap();
    assert_eq!(
        row(list(&w, &w.owner, RecordQuery::default()).await).unread,
        0
    );

    // Bo out, Cy in, a new name.
    let changed = w
        .core
        .channel_update(&w.owner, ch.channel_id, &draft("Release", &[ada, cy]))
        .await
        .unwrap();
    assert_eq!(changed.name, "Release");
    assert!(changed.members.contains(&Participant::Owner));
    let peek = comms.list_messages(ch.channel_id, bo.into(), page).await;
    assert!(matches!(peek, Err(CommsError::NotAMember { .. })));
    assert_eq!(inbox(&w, bo).await, 0, "what they had not read is gone too");
    let stranger = draft("Release", &[ada, zed]);
    not_found(
        w.core
            .channel_update(&w.owner, ch.channel_id, &stranger)
            .await,
    );

    // Archived: kept and readable, closed to everyone.
    let archive = |on| w.core.channel_set_archived(&w.owner, ch.channel_id, on);
    archive(true).await.unwrap();
    assert!(
        w.core
            .channel_post(&w.owner, ch.channel_id, "hello?")
            .await
            .is_err()
    );
    let late = NewMessage::chat(ch.channel_id, ada.into(), "still here");
    assert!(matches!(
        comms.post(late).await,
        Err(CommsError::ChannelArchived(_))
    ));
    assert!(ids(&list(&w, &w.owner, RecordQuery::default()).await).is_empty());
    let with_archived = RecordQuery {
        archived: true,
        kind: Some(RecordKind::Channel),
        ..RecordQuery::default()
    };
    assert!(row(list(&w, &w.owner, with_archived).await).archived);
    archive(false).await.unwrap();
    w.core
        .channel_post(&w.owner, ch.channel_id, "Open again")
        .await
        .unwrap();

    // On record, without the words.
    let changes: Vec<String> = audited(&w, AuditOutcome::Allowed)
        .await
        .iter()
        .map(|r| {
            let details = r.details.to_string();
            assert!(!details.contains("Monday") && !details.contains("Launch"));
            r.details["change"].as_str().unwrap_or("").to_string()
        })
        .collect();
    for change in [
        "channel_create",
        "send",
        "channel_update",
        "channel_archive",
        "channel_unarchive",
    ] {
        assert!(changes.iter().any(|c| c == change), "{change}: {changes:?}");
    }
}

#[tokio::test]
async fn a_private_or_task_conversation_cannot_be_written_in_or_changed_here() {
    let w = world().await;
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    let said = direct(&w, ada.into(), bo.into(), "between us").await;
    let ch = said.channel_id;
    let is_conflict = |r: CoreResult<()>| assert!(matches!(r, Err(CoreError::Conflict(_))));
    is_conflict(w.core.channel_post(&w.owner, ch, "hello").await.map(|_| ()));
    is_conflict(w.core.channel_set_archived(&w.owner, ch, true).await);
    let d = draft("Mine", &[ada]);
    is_conflict(w.core.channel_update(&w.owner, ch, &d).await.map(|_| ()));
}

#[tokio::test]
async fn an_announcement_reaches_everyone_who_works_there_and_nobody_else() {
    let w = world().await;
    let (_, zed) = elsewhere(&w, "Zed").await;
    let first = w
        .core
        .channel_announce(&w.owner, w.company, "Anyone?")
        .await;
    assert!(matches!(first, Err(CoreError::Conflict(_))), "nobody yet");
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    w.core.org.retire_employee(bo).await.unwrap();

    w.core
        .channel_announce(&w.owner, w.company, "Closed on Friday\n\nAll day.")
        .await
        .unwrap();
    let cy = w.hire("Cy").await;
    let manager = person(&w, "Max", UserRole::Manager).await;
    let two = w
        .core
        .channel_announce(&manager, w.company, "Open on Saturday")
        .await
        .unwrap();
    assert!(
        matches!(two.author, Participant::Person(_)),
        "never as the owner"
    );
    let reached = [ada, bo, cy, zed].map(|e| inbox(&w, e));
    let mut counts = Vec::new();
    for r in reached {
        counts.push(r.await);
    }
    assert_eq!(counts, [2, 0, 1, 0]);

    let only = RecordQuery {
        kind: Some(RecordKind::Announcements),
        ..RecordQuery::default()
    };
    let all = list(&w, &w.owner, only).await;
    assert_eq!(all.conversations.len(), 1, "one place per company");
    let (foreign, _) = elsewhere(&w, "Yan").await;
    denied(w.core.channel_announce(&manager, foreign, "hello").await);
}

#[tokio::test]
async fn a_channel_message_starts_no_work_and_the_next_run_is_told_of_it() {
    let w = world().await;
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    let ch = channel(&w, "Launch", &[ada, bo]).await;
    w.core
        .channel_post(&w.owner, ch.channel_id, "The word is walnut")
        .await
        .unwrap();
    w.core
        .channel_announce(&w.owner, w.company, "Free lunch")
        .await
        .unwrap();
    let answer = NewMessage::chat(ch.channel_id, ada.into(), "Noted");
    let answer = answer.mention(bo);
    w.core.comms.post(answer).await.unwrap();
    w.settle().await;
    assert_eq!(w.runs().await, 0, "nobody was put to work");
    assert!(w.tasks().await.is_empty());

    w.busy_task(ada).await;
    let asked = w.mock.requests();
    let told = asked.last().unwrap().system.clone().unwrap_or_default();
    assert!(told.contains("announcements and channels: 2."), "{told}");
    let told_what = told.contains("walnut") || w.model_saw("walnut");
    assert!(!told_what, "only how many, not what they say");
    w.open();
    w.settle().await;

    // An employee's chatter is cut off, in a channel as anywhere.
    let mut refused = None;
    for n in 0..40 {
        let new = NewMessage::chat(ch.channel_id, ada.into(), format!("ping {n}"));
        if let Err(e) = w.core.comms.post(new).await {
            refused = Some((n, e));
            break;
        }
    }
    let (n, e) = refused.expect("cut off");
    assert!(n < 31 && matches!(e, CommsError::RateLimited { .. }), "{e}");
}

/// Knows nothing; the tables answer.
struct Nobody;

#[async_trait]
impl Directory for Nobody {
    async fn manager_of(&self, _: EmployeeId) -> CommsResult<Option<EmployeeId>> {
        Ok(None)
    }
    async fn can_announce(&self, _: EmployeeId, _: CompanyId) -> CommsResult<bool> {
        Ok(false)
    }
    async fn department_members(&self, _: DepartmentId) -> CommsResult<Vec<EmployeeId>> {
        Ok(Vec::new())
    }
    async fn display_name(&self, _: EmployeeId) -> CommsResult<Option<String>> {
        Ok(None)
    }
}

#[tokio::test]
async fn searching_works_the_same_without_the_text_index() {
    let w = world().await;
    let (ada, bo) = (w.hire("Ada").await, w.hire("Bo").await);
    let (_, zed) = elsewhere(&w, "Zed").await;
    let hit = direct(&w, ada.into(), bo.into(), "ship 100% of the green boxes").await;
    direct(&w, ada.into(), bo.into(), "green light").await;
    direct(&w, zed.into(), Participant::Owner, "green boxes").await;
    let scope = RecordScope {
        reader: Participant::Owner,
        companies: vec![w.company],
    };
    for force_like_search in [false, true] {
        let config = CommsConfig {
            force_like_search,
            ..CommsConfig::default()
        };
        let comms = CommsService::builder(w.core.db.clone(), w.core.bus.clone(), Arc::new(Nobody))
            .config(config)
            .build();
        let find = |text: &'static str| {
            let (comms, scope) = (comms.clone(), scope.clone());
            async move {
                let all = RecordFilter::default();
                let found = comms.record_search(&scope, &all, text, None, 1).await;
                let (found, more) = found.unwrap();
                (found.iter().map(|m| m.id).collect::<Vec<_>>(), more)
            }
        };
        assert_eq!(find("green boxes").await, (vec![hit.id], false));
        assert!(find("green").await.1, "there are more than one");
        assert!(find("\" OR 1=1 --").await.0.is_empty());
        assert!(find("  ").await.0.is_empty());
    }
}

#[tokio::test]
async fn a_task_discussion_is_in_the_record_of_its_company_only() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let (other, _) = elsewhere(&w, "Zed").await;
    let new = aai_tasks::NewTask::new(w.company, "Paint the fence");
    let task = w.core.owner_tasks().create_task(new).await.unwrap().id;
    let channel: Channel = w.core.comms.task_channel(task).await.unwrap();
    let nothing = list(&w, &w.owner, RecordQuery::default()).await;
    assert!(nothing.conversations.is_empty(), "nobody said anything yet");
    let new = NewMessage::chat(channel.id, ada.into(), "Which colour?");
    w.core.comms.post(new).await.unwrap();

    let all = list(&w, &w.owner, RecordQuery::default()).await;
    let [c] = all.conversations.as_slice() else {
        panic!("one conversation: {all:?}")
    };
    assert_eq!((c.kind, c.task_id), (RecordKind::Task, Some(task)));
    assert_eq!(c.task_title.as_deref(), Some("Paint the fence"));
    let there = RecordQuery {
        company: Some(other),
        ..RecordQuery::default()
    };
    assert!(ids(&list(&w, &w.owner, there).await).is_empty());
}

/// Whether channels reach them, and whether the owner can change that.
async fn reach(w: &World, who: EmployeeId) -> (bool, bool) {
    let l = list(w, &w.owner, RecordQuery::default()).await;
    let people = l.companies.into_iter().flat_map(|c| c.people);
    let p = people.into_iter().find(|p| p.id == who).unwrap();
    (p.reads_channels, p.could_read)
}

async fn messages(w: &World, by: &Actor, who: EmployeeId, on: bool) -> CoreResult<()> {
    w.core.unasked_set(by, who, Ability::SendMessages, on).await
}

/// What the Permissions screen says about writing to a colleague.
async fn page_says(w: &World, who: EmployeeId) -> (Answer, bool) {
    let v = w.core.unasked_view(who).await.unwrap();
    let mut lines = v.groups.iter().flat_map(|g| &g.lines);
    let line = lines.find(|l| l.key == "message_colleague").unwrap();
    (line.answer, v.uses_tools)
}

/// As the first-run screen makes them (simple_start.rs).
async fn first_employee(w: &World) -> EmployeeId {
    let mut new = NewEmployee::new(w.company, "Alex", "Assistant", RoleKind::Specialist);
    new.profile.model_policy.requires_tools = false;
    w.core.org.hire_employee(new).await.unwrap().id
}

async fn offered(w: &World, who: EmployeeId) -> Vec<String> {
    w.busy_task(who).await;
    let last = w.mock.requests().pop().unwrap();
    w.open();
    w.settle().await;
    last.tools.into_iter().map(|t| t.name).collect()
}

#[tokio::test]
async fn an_employee_with_nothing_reads_channels_once_the_owner_lets_them() {
    let w = world().await;
    for (name, first) in [("plain Hire dialog", false), ("first employee", true)] {
        let who = if first {
            first_employee(&w).await
        } else {
            hire_in(&w, w.company, "Ada").await
        };
        channel(&w, name, &[who]).await;
        assert_eq!(reach(&w, who).await, (false, true), "{name}");
        assert_eq!(page_says(&w, who).await, (Answer::Never, false), "{name}");

        for by in [&Actor::Employee(who), &Actor::System] {
            denied(messages(&w, by, who, true).await);
        }
        assert_eq!(reach(&w, who).await, (false, true), "{name}");

        messages(&w, &w.owner, who, true).await.unwrap();
        assert_eq!(reach(&w, who).await, (true, false), "{name}");
        assert_eq!(page_says(&w, who).await, (Answer::Alone, true), "{name}");
        let tools = offered(&w, who).await;
        for tool in ["message_read_inbox", "message_send"] {
            assert!(tools.iter().any(|t| t == tool), "{name}: {tool}");
        }
        for tool in ["fs_read", "fs_write", "shell_run", "web_search"] {
            assert!(!tools.iter().any(|t| t == tool), "{name}: {tool}");
        }

        // One of two taken back leaves the other in effect.
        let read = async |on| {
            let set = w.core.unasked_set(&w.owner, who, Ability::ReadFiles, on);
            set.await.unwrap()
        };
        read(true).await;
        messages(&w, &w.owner, who, false).await.unwrap();
        assert!(offered(&w, who).await.iter().any(|t| t == "fs_read"));
        read(false).await;
        assert_eq!(reach(&w, who).await, (false, true), "{name}");
        assert_eq!(page_says(&w, who).await, (Answer::Never, false), "{name}");
    }
}

#[tokio::test]
async fn what_the_first_employee_held_without_effect_is_shown_as_such() {
    let w = world().await;
    let alex = first_employee(&w).await;
    let mut profile = w.core.org.get_employee(alex).await.unwrap().profile;
    profile.tool_permissions = vec!["fs.read".into()];
    w.core.org.update_profile(alex, profile).await.unwrap();
    // Nobody is changed until the owner does something, and nothing pretends.
    assert!(offered(&w, alex).await.is_empty());
    assert_eq!(reach(&w, alex).await, (false, true));
    let v = w.core.unasked_view(alex).await.unwrap();
    let on = v.groups.iter().flat_map(|g| &g.abilities).any(|a| a.on);
    assert!(!on && !v.uses_tools && !v.reads_in_automations);

    // Taking another one back does not put it into effect either.
    messages(&w, &w.owner, alex, false).await.unwrap();
    assert!(!w.core.unasked_view(alex).await.unwrap().uses_tools);

    // What would come along has to be named first, and is written down.
    assert_eq!(v.without_effect.len(), 1);
    assert_eq!(v.without_effect[0].tool, "fs.read");
    let unnamed = messages(&w, &w.owner, alex, true).await;
    assert!(
        matches!(unnamed, Err(CoreError::Conflict(_))),
        "{unnamed:?}"
    );
    assert_eq!(reach(&w, alex).await, (false, true));
    let named = ["fs.read".to_string()];

    // The same for a skill or an app on their page.
    let tool = "skill.americanai.starter-skills";
    let grants = w.core.extension_grants(w.company, Some(alex)).await;
    let grants = grants.unwrap();
    let skill = grants.iter().find(|g| g.tool.starts_with(tool)).unwrap();
    let give = async |who: Option<EmployeeId>, named: &[String]| {
        w.core
            .extension_grant_switch(&w.owner, w.company, who, &skill.tool, true, named)
            .await
    };
    give(None, &[]).await.unwrap();
    let unnamed = give(Some(alex), &[]).await;
    assert!(
        matches!(unnamed, Err(CoreError::Conflict(_))),
        "{unnamed:?}"
    );
    assert!(offered(&w, alex).await.is_empty());
    give(Some(alex), &named).await.unwrap();
    let q = AuditQuery {
        action: Some("employee.grant_permissions".into()),
        outcome: Some(AuditOutcome::Allowed),
        ..Default::default()
    };
    let found = w.core.security.audit().query(&q).await.unwrap().entries;
    assert!(
        found.iter().any(
            |r| r.details["grant"] == skill.tool && r.details["also_in_effect"][0] == "fs.read"
        ),
        "{found:?}"
    );
    assert!(!offered(&w, alex).await.is_empty());
    assert_eq!(reach(&w, alex).await, (true, false));
}

#[tokio::test]
async fn giving_an_ability_records_what_comes_along() {
    let w = world().await;
    let alex = first_employee(&w).await;
    let mut profile = w.core.org.get_employee(alex).await.unwrap().profile;
    profile.tool_permissions = vec!["fs.read".into(), "shell.run".into()];
    w.core.org.update_profile(alex, profile).await.unwrap();
    let give = async |named: &[&str]| {
        let named: Vec<String> = named.iter().map(|t| t.to_string()).collect();
        w.core
            .unasked_switch(&w.owner, alex, Ability::SendMessages, true, &named)
            .await
    };
    // One of two named is not enough.
    assert!(give(&["fs.read"]).await.is_err());
    assert!(offered(&w, alex).await.is_empty());
    give(&["fs.read", "shell.run"]).await.unwrap();
    let v = w.core.unasked_view(alex).await.unwrap();
    assert!(v.uses_tools && v.without_effect.is_empty());
    let q = AuditQuery {
        action: Some("employee.grant_permissions".into()),
        outcome: Some(AuditOutcome::Allowed),
        ..Default::default()
    };
    let found = w.core.security.audit().query(&q).await.unwrap().entries;
    let along = serde_json::json!(["fs.read", "shell.run"]);
    assert!(found.iter().any(|r| r.details["also_in_effect"] == along));
}
