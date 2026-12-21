//! The remaining reads limited to the user's companies: automations and
//! their runs, notifications, budgets, hiring options and the owner's own
//! app-wide data. Same shape as `company_scope.rs`: one thing of another
//! company is refused and audited without its name or id; a list leaves the
//! other companies out; the owner sees everything.

use aai_app::{AppCore, Readable};
use aai_comms::{EntityRefs, NewNotification, NotificationFilter, NotificationKind, Severity};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret,
    SessionAuthority,
};

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    bank: CompanyId,
    farm: CompanyId,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let mut ids = Vec::new();
    for name in ["Bank", "Farm"] {
        let c = core
            .org
            .create_company(aai_org::NewCompany::named(name))
            .await
            .unwrap();
        ids.push(c.id);
    }
    World {
        core,
        authority,
        owner,
        bank: ids[0],
        farm: ids[1],
        _dir: dir,
    }
}

impl World {
    async fn person(&self, name: &str, role: Role, company: CompanyId) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope: CompanyScope::only([company]),
            credential: NewCredential::password(password(name)),
        };
        let user = self
            .core
            .security
            .create_user(&self.owner, new)
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    /// A manager, a member and a viewer, each of Bank only.
    async fn bank_people(&self) -> Vec<Actor> {
        vec![
            self.person("Max", Role::Manager, self.bank).await,
            self.person("Mia", Role::Member, self.bank).await,
            self.person("Vera", Role::Viewer, self.bank).await,
        ]
    }

    async fn denied(&self) -> usize {
        let q = AuditQuery {
            outcome: Some(AuditOutcome::Denied),
            ..Default::default()
        };
        self.core
            .security
            .audit()
            .query(&q)
            .await
            .unwrap()
            .entries
            .len()
    }

    async fn note(&self, title: &str, company: Option<CompanyId>) {
        let new = NewNotification {
            kind: NotificationKind::TaskCompleted,
            severity: Severity::Info,
            title: title.into(),
            body: String::new(),
            entities: EntityRefs {
                company,
                ..Default::default()
            },
            dedupe_key: None,
        };
        self.core.notifications.notify(new).await.unwrap();
    }
}

/// The refusal is a permission error that names neither the company nor
/// its id.
fn assert_quiet_refusal(err: CoreError, company: CompanyId) {
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    let text = err.to_string();
    assert!(!text.contains("Farm"), "{text}");
    assert!(!text.contains(&company.to_string()), "{text}");
}

#[tokio::test]
async fn automations_are_read_only_inside_the_scope() {
    let w = world().await;
    let mut flows = Vec::new();
    for c in [w.bank, w.farm] {
        let wf = w
            .core
            .automation_create(&w.owner, "app-weekly-status-task", Some(c), None)
            .await
            .unwrap();
        flows.push(wf.id);
    }
    let (bank_flow, farm_flow) = (flows[0], flows[1]);

    for person in w.bank_people().await {
        let before = w.denied().await;
        w.core
            .reading(&person, Readable::Automation(bank_flow))
            .await
            .unwrap();
        w.core
            .reading(&person, Readable::Company(w.bank))
            .await
            .unwrap();
        for what in [
            Readable::Automation(farm_flow),
            Readable::Company(w.farm),
            Readable::CompanyWork(w.farm),
        ] {
            let err = w.core.reading(&person, what).await.map(drop).unwrap_err();
            assert_quiet_refusal(err, w.farm);
        }
        // The owner's own data across companies: the digest, usage, chats.
        let err = w
            .core
            .reading(&person, Readable::EveryCompany)
            .await
            .map(drop)
            .unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
        assert_eq!(w.denied().await, before + 4, "every refusal is audited");

        // Lists leave the other company out and refuse nothing.
        let list = w.core.automations_list_for(&person, None).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].workflow.id, bank_flow);
        let theirs = w
            .core
            .automations_list_for(&person, Some(w.farm))
            .await
            .unwrap();
        assert!(theirs.is_empty());
        let runs = w
            .core
            .automation_runs_for(&person, Some(farm_flow), 10)
            .await
            .unwrap();
        assert!(runs.is_empty());
        assert!(
            w.core
                .automation_approvals_for(&person)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            w.core
                .automation_incidents_for(&person, false, 50)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(w.core.github_watches_for(&person).await.unwrap().is_empty());
        assert!(w.core.repo_sync_list_for(&person).await.unwrap().is_empty());
        assert_eq!(w.denied().await, before + 4, "a list audits nothing");
    }

    // The owner reads all of it.
    for what in [
        Readable::Automation(bank_flow),
        Readable::Automation(farm_flow),
        Readable::EveryCompany,
    ] {
        w.core.reading(&w.owner, what).await.unwrap();
    }
    let all = w.core.automations_list_for(&w.owner, None).await.unwrap();
    assert_eq!(all.len(), 2);

    // AI employees and the system read nothing this way.
    for actor in [Actor::System] {
        assert!(
            w.core
                .reading(&actor, Readable::Automation(bank_flow))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn notifications_show_and_mark_only_the_users_companies() {
    let w = world().await;
    w.note("Bank news", Some(w.bank)).await;
    w.note("Farm news", Some(w.farm)).await;
    w.note("App news", None).await;
    let all = w
        .core
        .notifications_for(&w.owner, &NotificationFilter::default())
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(w.core.notifications_unread_for(&w.owner).await.unwrap(), 3);
    let farm_note = all.iter().find(|n| n.title == "Farm news").unwrap().id;
    let bank_note = all.iter().find(|n| n.title == "Bank news").unwrap().id;

    for person in w.bank_people().await {
        let mine = w
            .core
            .notifications_for(&person, &NotificationFilter::default())
            .await
            .unwrap();
        let titles: Vec<_> = mine.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, ["Bank news"]);
        let before = w.denied().await;
        let err = w
            .core
            .notification_mark_read_for(&person, farm_note)
            .await
            .map(drop)
            .unwrap_err();
        assert_quiet_refusal(err, w.farm);
        assert_eq!(w.denied().await, before + 1);
    }
    let mia = w.person("Mia2", Role::Member, w.bank).await;
    assert_eq!(w.core.notifications_unread_for(&mia).await.unwrap(), 1);
    w.core
        .notification_mark_read_for(&mia, bank_note)
        .await
        .unwrap();
    assert_eq!(w.core.notifications_unread_for(&mia).await.unwrap(), 0);
    assert_eq!(
        w.core.notifications_mark_all_read_for(&mia).await.unwrap(),
        0
    );
    // Nothing of Farm's or the app's was marked on Mia's behalf.
    assert_eq!(w.core.notifications_unread_for(&w.owner).await.unwrap(), 2);
    assert_eq!(
        w.core
            .notifications_mark_all_read_for(&w.owner)
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn hiring_options_of_another_company_are_refused_and_audited() {
    let w = world().await;
    for person in w.bank_people().await {
        w.core
            .company_hiring_options(&person, w.bank)
            .await
            .unwrap();
        let before = w.denied().await;
        let err = w
            .core
            .company_hiring_options(&person, w.farm)
            .await
            .map(drop)
            .unwrap_err();
        assert_quiet_refusal(err, w.farm);
        assert_eq!(w.denied().await, before + 1);
    }
    w.core
        .company_hiring_options(&w.owner, w.farm)
        .await
        .unwrap();
}

#[test]
fn a_repository_id_that_does_not_parse_is_invalid() {
    assert!(matches!(
        Readable::repository("not a repository"),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn only_the_owner_and_admins_read_the_owners_own_data() {
    let w = world().await;
    // A viewer whose scope covers every company may read figures over all
    // companies, but not the owner's assistant, chats, digest or usage.
    let new = NewUser {
        display_name: "Wide".into(),
        role: Role::Viewer,
        scope: CompanyScope::All,
        credential: NewCredential::password(password("Wide")),
    };
    let user = w.core.security.create_user(&w.owner, new).await.unwrap();
    let wide = w
        .authority
        .login(user.id, &Secret::new(password("Wide")))
        .await
        .unwrap()
        .0
        .actor();
    w.core.reading(&wide, Readable::EveryCompany).await.unwrap();
    let before = w.denied().await;
    let err = w
        .core
        .reading(&wide, Readable::OwnerData)
        .await
        .map(drop)
        .unwrap_err();
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    assert_eq!(w.denied().await, before + 1, "the refusal is audited");
    for person in w.bank_people().await {
        assert!(w.core.reading(&person, Readable::OwnerData).await.is_err());
    }

    let new = NewUser {
        display_name: "Ada".into(),
        role: Role::Admin,
        scope: CompanyScope::All,
        credential: NewCredential::password(password("Ada")),
    };
    let user = w.core.security.create_user(&w.owner, new).await.unwrap();
    let admin = w
        .authority
        .login(user.id, &Secret::new(password("Ada")))
        .await
        .unwrap()
        .0
        .actor();
    for actor in [&w.owner, &admin] {
        w.core.reading(actor, Readable::OwnerData).await.unwrap();
    }
}

#[tokio::test]
async fn only_the_owner_and_admins_send_into_the_owners_model_chats() {
    let w = world().await;
    let chat = w
        .core
        .conversations()
        .create(aai_app::NewConversation::default())
        .await
        .unwrap();
    let turn = || aai_app::TurnRequest {
        request_id: uuid::Uuid::now_v7().to_string(),
        conversation_id: chat.id,
        text: Some("spend the owner's accounts".into()),
        account_id: aai_core::id::AccountId::new(),
        model_id: "m".into(),
        attachments: Vec::new(),
        older_files_ok: true,
    };
    let new = NewUser {
        display_name: "Wide".into(),
        role: Role::Viewer,
        scope: CompanyScope::All,
        credential: NewCredential::password(password("Wide")),
    };
    let user = w.core.security.create_user(&w.owner, new).await.unwrap();
    let wide = w
        .authority
        .login(user.id, &Secret::new(password("Wide")))
        .await
        .unwrap()
        .0
        .actor();
    let mut people = w.bank_people().await;
    people.push(wide);
    for person in &people {
        let before = w.denied().await;
        let err = w
            .core
            .run_turn_as(person, turn(), |_| {})
            .await
            .map(drop)
            .unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
        assert_eq!(w.denied().await, before + 1, "the refusal is audited");
    }
    // Nothing reached the conversation.
    let thread = w.core.conversation_thread(chat.id).await.unwrap();
    assert!(thread.messages.is_empty());

    // The owner gets past the check; this turn then stops at the unknown
    // account, not at permissions.
    let owner = w.core.run_turn_as(&w.owner, turn(), |_| {}).await;
    assert!(
        !matches!(owner, Err(CoreError::PermissionDenied(_))),
        "{owner:?}"
    );
}
