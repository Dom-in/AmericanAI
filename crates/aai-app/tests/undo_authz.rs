//! Restoring a run's files and rewinding a run go through the security
//! service (`files.restore`, `run.rewind`): the role matrix and the user's
//! company scope decide, not just "is a person". Refusals change nothing and
//! are audited.

use aai_app::AppCore;
use aai_app::rewind::RewindRequest;
use aai_core::CoreError;
use aai_core::id::{CompanyId, DeviceId, EmployeeId, RunId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, AuditOutcome, AuditQuery, CompanyScope, NewCredential, NewUser, Role as UserRole,
    Secret, SessionAuthority,
};
use aai_tasks::{NewTask, TaskStatus};
use aai_undo::RestoreOptions;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    authority: SessionAuthority,
    company: CompanyId,
    other: CompanyId,
    owner: Actor,
    mock: MockProvider,
    dir: tempfile::TempDir,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let other = core
        .org
        .create_company(NewCompany::named("Elsewhere"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    // The app lock is on, so other users can sign in with their own role.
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
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    World {
        core,
        authority,
        company,
        other,
        owner,
        mock,
        dir,
    }
}

impl World {
    async fn user(&self, name: &str, role: UserRole, scope: CompanyScope) -> Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role,
                    scope,
                    credential: NewCredential::password(password(name)),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn employee(&self) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    /// A finished run that wrote `notes.txt` twice: "one", then "two".
    async fn run(&self, who: EmployeeId) -> RunId {
        self.mock
            .push(write("c1", "notes.txt", "one\n"))
            .push(write("c2", "notes.txt", "two\n"))
            .push(MockStep::Text("Done.".into()));
        let mut new = NewTask::new(self.company, "Write the notes");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        self.core.task_view(t.id).await.unwrap().runs[0].id
    }

    fn notes(&self) -> Option<String> {
        std::fs::read_to_string(
            self.dir
                .path()
                .join(self.company.to_string())
                .join("notes.txt"),
        )
        .ok()
    }

    async fn audited(&self, action: &str, outcome: AuditOutcome) -> usize {
        let q = AuditQuery {
            action: Some(action.into()),
            outcome: Some(outcome),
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

    /// Both destructive calls are refused for `actor` and change nothing.
    async fn refused(&self, actor: &Actor, run: RunId) {
        let err = self
            .core
            .restore_run_files(actor, run, RestoreOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
        let path = self
            .dir
            .path()
            .join(self.company.to_string())
            .join("notes.txt");
        let err = self
            .core
            .restore_run_file(actor, run, &path, RestoreOptions::default())
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
        let err = self
            .core
            .rewind_run(actor, rewind(run, 1))
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
        assert_eq!(self.notes().as_deref(), Some("two\n"), "nothing changed");
        assert!(self.core.run_rewinds(run).await.unwrap().is_empty());
    }
}

fn write(id: &str, path: &str, content: &str) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
                name: "fs_write".into(),
                arguments: json!({"path": path, "content": content}),
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

fn rewind(run_id: RunId, to_step: u32) -> RewindRequest {
    RewindRequest {
        run_id,
        to_step,
        instruction: None,
        force: false,
        resume: false,
    }
}

#[tokio::test]
async fn only_users_allowed_in_the_runs_company_may_restore_or_rewind() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.run(ada).await;
    assert_eq!(w.notes().as_deref(), Some("two\n"));

    // A member has no `files.restore` / `run.rewind` permission at all.
    let member = w.user("Mel", UserRole::Member, CompanyScope::All).await;
    w.refused(&member, run).await;
    // A manager may, but only inside their own companies.
    let outsider = w
        .user("Otto", UserRole::Manager, CompanyScope::only([w.other]))
        .await;
    w.refused(&outsider, run).await;
    // AI employees, the system and paired devices are never allowed.
    w.refused(&Actor::Employee(ada), run).await;
    w.refused(&Actor::System, run).await;
    w.refused(&Actor::Device(DeviceId::new()), run).await;

    // Every refusal is on record: 5 actors x 2 restore calls, 5 rewinds.
    assert_eq!(w.audited("files.restore", AuditOutcome::Denied).await, 10);
    assert_eq!(w.audited("run.rewind", AuditOutcome::Denied).await, 5);
    assert_eq!(w.audited("files.restore", AuditOutcome::Allowed).await, 0);
    assert_eq!(w.audited("run.rewind", AuditOutcome::Allowed).await, 0);

    // A manager of the run's company may rewind.
    let manager = w
        .user("Mona", UserRole::Manager, CompanyScope::only([w.company]))
        .await;
    let outcome = w.core.rewind_run(&manager, rewind(run, 1)).await.unwrap();
    assert!(!outcome.files.is_empty());
    assert_eq!(w.notes().as_deref(), Some("one\n"));
    assert_eq!(w.audited("run.rewind", AuditOutcome::Allowed).await, 1);

    // The owner may restore the whole run: the file did not exist before it.
    let records = w
        .core
        .restore_run_files(&w.owner, run, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(w.notes(), None);
    let restored = AuditQuery {
        action: Some("files.restore".into()),
        outcome: Some(AuditOutcome::Allowed),
        company_id: Some(w.company),
        ..Default::default()
    };
    let entries = w.core.security.audit().query(&restored).await.unwrap();
    assert!(
        !entries.entries.is_empty(),
        "restores are recorded with the run's company"
    );
}

#[tokio::test]
async fn the_owner_can_restore_a_single_file() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.run(ada).await;
    let path = w.dir.path().join(w.company.to_string()).join("notes.txt");
    let record = w
        .core
        .restore_run_file(&w.owner, run, &path, RestoreOptions::default())
        .await
        .unwrap();
    assert_eq!(record.run_id, run);
    assert_eq!(w.notes(), None);
    assert_eq!(w.audited("files.restore", AuditOutcome::Allowed).await, 1);
}
