//! "Save as…": what goes into the file is what the signed-in person may
//! read, nothing more, and the file carries no secret.

use aai_app::AppCore;
use aai_app::save_as::{Cost, SaveFormat, SaveLabels, TranscriptKind, render};
use aai_comms::{NewMessage, Participant};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority};
use aai_tasks::{NewTask, TaskStatus};

struct Firm {
    id: CompanyId,
    employee: EmployeeId,
    task: TaskId,
}

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    bank: Firm,
    farm: Firm,
    _dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn firm(core: &AppCore, name: &str) -> Firm {
    let id = core
        .org
        .create_company(NewCompany::named(name))
        .await
        .unwrap()
        .id;
    let employee = core
        .org
        .hire_employee(NewEmployee::new(
            id,
            format!("{name} Mia"),
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let mut new = NewTask::new(id, format!("{name} quarterly report"));
    new.status = Some(TaskStatus::Ready);
    new.assignee = Some(employee);
    let task = core.owner_tasks().create_task(new).await.unwrap().id;
    Firm { id, employee, task }
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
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
    let (bank, farm) = (firm(&core, "Bank").await, firm(&core, "Farm").await);
    World {
        core,
        authority,
        owner,
        bank,
        farm,
        _dir: dir,
    }
}

impl World {
    /// A signed-in person who may see the bank only.
    async fn person(&self, name: &str, role: Role) -> Actor {
        let new = NewUser {
            display_name: name.into(),
            role,
            scope: CompanyScope::only([self.bank.id]),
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

    /// A message in the direct conversation between `a` and `b`.
    async fn post(&self, a: Participant, b: Participant, text: &str) {
        let comms = &self.core.comms;
        let ch = comms.direct_channel(a, b).await.unwrap();
        comms.post(NewMessage::chat(ch.id, a, text)).await.unwrap();
    }
}

fn labels() -> SaveLabels {
    let mut l = SaveLabels {
        language: "en".into(),
        ..Default::default()
    };
    for (field, text) in [
        (&mut l.conversation, "Conversation"),
        (&mut l.task, "Task"),
        (&mut l.saved, "Saved"),
        (&mut l.company, "Company"),
        (&mut l.participants, "Who took part"),
        (&mut l.messages, "Messages"),
        (&mut l.steps, "Steps"),
        (&mut l.result, "Result"),
        (&mut l.files, "Files changed"),
        (&mut l.cost, "Cost"),
        (&mut l.unknown, "unknown"),
        (&mut l.owner, "Owner"),
        (&mut l.system, "AmericanAI"),
    ] {
        *field = text.into();
    }
    l
}

fn refused<T: std::fmt::Debug>(r: Result<T, CoreError>) {
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
}

#[tokio::test]
async fn a_task_is_saved_only_inside_the_persons_scope() {
    let w = world().await;
    let l = labels();
    let vera = w.person("Vera", Role::Viewer).await;

    let t = w
        .core
        .task_transcript(&vera, w.bank.task, &l)
        .await
        .unwrap();
    assert_eq!(t.kind, TranscriptKind::Task);
    assert_eq!(t.title, "Bank quarterly report");
    assert_eq!(t.company, "Bank");
    assert_eq!(t.participants, vec!["Bank Mia (Developer)".to_string()]);
    assert!(!t.entries.is_empty(), "the task's history is its steps");
    assert!(t.files.is_empty());
    // Nothing ran: nothing is recorded, so the cost is not known.
    assert_eq!(t.cost, Cost::Unknown);

    refused(w.core.task_transcript(&vera, w.farm.task, &l).await);
    // AI employees and the system save nothing this way.
    refused(
        w.core
            .task_transcript(&Actor::Employee(w.bank.employee), w.bank.task, &l)
            .await,
    );
    w.core
        .task_transcript(&w.owner, w.farm.task, &l)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_conversation_is_the_persons_own_and_inside_their_scope() {
    let w = world().await;
    let l = labels();
    let bank_mia = Participant::Employee(w.bank.employee);
    w.post(Participant::Owner, bank_mia, "Owner only: the vault code")
        .await;
    w.post(
        bank_mia,
        Participant::Owner,
        "Here it is: sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    )
    .await;

    let t = w
        .core
        .conversation_transcript(&w.owner, w.bank.employee, &l)
        .await
        .unwrap();
    assert_eq!(t.kind, TranscriptKind::Conversation);
    assert_eq!(t.title, "Bank Mia");
    assert_eq!(
        t.participants,
        vec!["Olga".to_string(), "Bank Mia (Developer)".to_string()]
    );
    let who: Vec<_> = t.entries.iter().map(|e| e.who.clone().unwrap()).collect();
    assert_eq!(who, ["Olga", "Bank Mia (Developer)"]);
    assert_eq!(t.cost, Cost::Unknown);

    // The secret is in the store but never in the file.
    let file = render(&t, &l, SaveFormat::Markdown, chrono::Utc::now(), 0).unwrap();
    assert!(file.contents.contains("Owner only: the vault code"));
    assert!(!file.contents.contains("sk-ant-api03"), "{}", file.contents);
    // In Markdown the brackets of message text are escaped.
    assert!(
        file.contents.contains("Here it is: \\[redacted\\]"),
        "{}",
        file.contents
    );
    assert_eq!(file.suggested_name, "Bank Mia.md");

    // A manager of the bank has conversations of their own: none of the owner's.
    let max = w.person("Max", Role::Manager).await;
    let theirs = w
        .core
        .conversation_transcript(&max, w.bank.employee, &l)
        .await
        .unwrap();
    assert!(theirs.entries.is_empty(), "{:?}", theirs.entries);
    // And nothing at all in a company outside their scope.
    refused(
        w.core
            .conversation_transcript(&max, w.farm.employee, &l)
            .await,
    );
    // A viewer may not message, so has no conversation to save.
    let vera = w.person("Vera", Role::Viewer).await;
    refused(
        w.core
            .conversation_transcript(&vera, w.bank.employee, &l)
            .await,
    );
}
