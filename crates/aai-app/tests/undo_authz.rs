//! Restoring a run's files and rewinding a run go through the security
//! service (`files.restore`, `run.rewind`): the role matrix and the user's
//! company scope decide, not just "is a person". Refusals change nothing and
//! are audited. Reading a run (its diffs, transcript, rewind preview and
//! report) is `run.view`, scoped to the run's company the same way.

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
use aai_tasks::overlap::{OverlapKind, OverlapNotice, OverlapNotices};
use aai_tasks::{NewTask, TaskStatus};
use aai_undo::{RestoreOptions, SeenFile};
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
        // With a criterion the work is handed in for review, not closed.
        new.spec.acceptance_criteria = vec!["Two notes".into()];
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
        assert!(
            self.core
                .run_rewinds(&self.owner, run)
                .await
                .unwrap()
                .is_empty()
        );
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

/// A refusal that tells the caller nothing about what they asked for: not
/// the company (name or id), the employee, the task or the file.
fn says_nothing(w: &World, err: CoreError) {
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    let text = err.to_string();
    let company = w.company.to_string();
    for secret in ["Studio", "Ada", "Write the notes", "notes.txt", &company] {
        assert!(!text.contains(secret), "{secret:?} in {text:?}");
    }
}

/// Every run read the desktop offers (transcript, file diffs, rewind preview,
/// archived branches, report) is refused for `actor`, as `run.view`.
async fn reads_refused(w: &World, actor: &Actor, run: RunId) {
    let denied = |r: Result<(), CoreError>, what: &str| {
        says_nothing(w, r.expect_err(what));
    };
    denied(w.core.run_changes(actor, run).await.map(drop), "changes");
    denied(
        w.core.rewind_preview(actor, run, 1).await.map(drop),
        "preview",
    );
    denied(w.core.run_rewinds(actor, run).await.map(drop), "branches");
    denied(w.core.run_detail(actor, run).await.map(drop), "detail");
    denied(w.core.run_report(actor, run).await.map(drop), "report");
    denied(w.core.run_notes(actor, run).await.map(drop), "notes");
}

/// The same reads succeed for `actor` and show the run's diff.
async fn reads_allowed(w: &World, actor: &Actor, run: RunId) {
    let changes = w.core.run_changes(actor, run).await.unwrap();
    assert_eq!(changes.files.len(), 1, "notes.txt changed");
    let preview = w.core.rewind_preview(actor, run, 1).await.unwrap();
    assert!(!preview.files.is_empty());
    assert!(w.core.run_rewinds(actor, run).await.unwrap().is_empty());
    let detail = w.core.run_detail(actor, run).await.unwrap();
    assert!(!detail.transcript.is_empty());
    assert_eq!(w.core.run_report(actor, run).await.unwrap().run_id, run);
    assert!(w.core.run_notes(actor, run).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_runs_diffs_and_transcript_are_only_readable_inside_its_company() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.run(ada).await;

    // Users limited to another company see none of it, whatever their role.
    for (name, role) in [
        ("Otto", UserRole::Manager),
        ("Olga", UserRole::Member),
        ("Ola", UserRole::Viewer),
    ] {
        let outsider = w.user(name, role, CompanyScope::only([w.other])).await;
        reads_refused(&w, &outsider, run).await;
    }
    // Nor do AI employees, the system or paired devices.
    reads_refused(&w, &Actor::Employee(ada), run).await;
    reads_refused(&w, &Actor::System, run).await;
    reads_refused(&w, &Actor::Device(DeviceId::new()), run).await;
    // 6 actors x 6 reads, every refusal on record against the run.
    let q = AuditQuery {
        action: Some("run.view".into()),
        outcome: Some(AuditOutcome::Denied),
        run_id: Some(run),
        ..Default::default()
    };
    let denied = w.core.security.audit().query(&q).await.unwrap().entries;
    assert_eq!(denied.len(), 36);

    // Users scoped to the run's company, and the owner, can read it.
    for (name, role) in [
        ("Mona", UserRole::Manager),
        ("Mel", UserRole::Member),
        ("Val", UserRole::Viewer),
    ] {
        let insider = w.user(name, role, CompanyScope::only([w.company])).await;
        reads_allowed(&w, &insider, run).await;
    }
    reads_allowed(&w, &w.owner, run).await;
    // Allowed reads write nothing to the trail.
    assert_eq!(w.audited("run.view", AuditOutcome::Allowed).await, 0);
    // Reading changed nothing.
    assert_eq!(w.notes().as_deref(), Some("two\n"));
}

#[tokio::test]
async fn the_review_inbox_leaves_out_other_companies_work_and_its_diffs() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.run(ada).await;

    // The handed-in work, with the run's diff, is in the owner's inbox.
    let inbox = w.core.review_inbox(&w.owner, None).await.unwrap();
    let ours = |items: &[aai_app::review_inbox::InboxItem]| {
        items
            .iter()
            .filter(|i| i.diff.files.iter().any(|f| f.run_id == run))
            .count()
    };
    assert_eq!(ours(&inbox.items), 1, "{inbox:?}");

    // A manager of the same company sees it too.
    let insider = w
        .user("Mona", UserRole::Manager, CompanyScope::only([w.company]))
        .await;
    let inbox = w.core.review_inbox(&insider, None).await.unwrap();
    assert_eq!(ours(&inbox.items), 1);

    // A manager of another company sees nothing, asked for all companies or
    // for this one by name.
    let outsider = w
        .user("Otto", UserRole::Manager, CompanyScope::only([w.other]))
        .await;
    for company in [None, Some(w.company)] {
        let theirs = w.core.review_inbox(&outsider, company).await.unwrap();
        assert!(theirs.items.is_empty());
        // Nor do the counts give it away.
        assert_eq!((theirs.unseen, theirs.changed_since_seen), (0, 0));
    }
    // Asked about the item by its key, right or stale, they learn nothing.
    let item = &inbox.items[0];
    for fingerprint in [item.fingerprint.as_str(), "stale"] {
        let refused = w
            .core
            .review_inbox_mark_seen(&outsider, &item.key, fingerprint)
            .await;
        says_nothing(&w, refused.unwrap_err());
    }
}

#[tokio::test]
async fn reports_are_limited_to_the_users_companies() {
    let w = world().await;
    let request = |company: Option<CompanyId>| aai_app::ReportRequest {
        kind: aai_app::reports::ReportKind::Cost,
        company,
        preset: aai_analytics::RangePreset::Last7Days,
        utc_offset_minutes: 0,
    };
    let manager = w
        .user("Mona", UserRole::Manager, CompanyScope::only([w.company]))
        .await;
    // Their own company: allowed.
    w.core
        .report_build(&manager, &request(Some(w.company)))
        .await
        .unwrap();
    // Another company, or every company at once: refused and audited.
    for company in [Some(w.other), None] {
        let err = w
            .core
            .report_build(&manager, &request(company))
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    }
    assert_eq!(w.audited("company.view", AuditOutcome::Denied).await, 2);
    // The owner covers every company.
    w.core.report_build(&w.owner, &request(None)).await.unwrap();
}

#[tokio::test]
async fn task_handbook_and_list_reads_are_limited_to_the_users_companies() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.run(ada).await;
    let task = w.core.agent_runs(None, 1).await.unwrap()[0]
        .task_id
        .unwrap();
    // A second run in the same company, left unfinished, for the run wall.
    let mut open = w.core.engine.store().get(run).await.unwrap();
    open.id = RunId::new();
    open.status = aai_runtime::AgentStatus::Paused;
    w.core.engine.store().insert(&open).await.unwrap();

    // An overlap notice quotes the other task's title and files.
    let notice = OverlapNotice {
        company_id: w.company,
        task_id: task,
        other_task_id: task,
        other_title: "Write the notes".into(),
        kind: OverlapKind::WriteWarned,
        files: vec!["notes.txt".into()],
        modules: Vec::new(),
        reason: "shares notes.txt".into(),
        at: aai_core::now(),
    };
    OverlapNotices::new(&w.core.db).add(&notice).await.unwrap();

    let insider = w
        .user("Mona", UserRole::Manager, CompanyScope::only([w.company]))
        .await;
    let outsider = w
        .user("Otto", UserRole::Manager, CompanyScope::only([w.other]))
        .await;

    for actor in [&w.owner, &insider] {
        let overlaps = w.core.work_overlaps_for(actor, w.company).await.unwrap();
        assert_eq!(overlaps.len(), 1);
        w.core.task_view_for(actor, task).await.unwrap();
        w.core.task_notes(actor, task).await.unwrap();
        w.core.company_handbook(actor, w.company).await.unwrap();
        let wall = w.core.run_wall(actor).await.unwrap();
        assert_eq!(wall.len(), 1);
        assert_eq!(wall[0].run.id, open.id);
        assert_eq!(
            w.core.agent_runs_for(actor, None, 5).await.unwrap().len(),
            2
        );
        assert_eq!(
            w.core.agent_runs_for(actor, None, 0).await.unwrap().len(),
            1
        );
        assert_eq!(w.core.undo_recent_runs(actor, 5).await.unwrap().len(), 1);
        assert_eq!(
            w.core.reviews_pending_for(actor, None).await.unwrap().len(),
            1
        );
    }

    // Stopping a run is a change to its company's work.
    let stop = aai_app::Change::Run(open.id);
    let refused = w.core.changing(&outsider, stop).await.map(drop);
    says_nothing(&w, refused.unwrap_err());
    w.core.changing(&insider, stop).await.unwrap();
    // By id: refused.
    for refused in [
        w.core.task_view_for(&outsider, task).await.map(drop),
        w.core.task_notes(&outsider, task).await.map(drop),
        w.core
            .company_handbook(&outsider, w.company)
            .await
            .map(drop),
        w.core
            .work_overlaps_for(&outsider, w.company)
            .await
            .map(drop),
    ] {
        says_nothing(&w, refused.unwrap_err());
    }
    assert_eq!(w.audited("task.view", AuditOutcome::Denied).await, 3);
    assert_eq!(w.audited("task.update", AuditOutcome::Denied).await, 1);
    // Lists: left out, also when the company is named.
    assert!(w.core.run_wall(&outsider).await.unwrap().is_empty());
    assert!(
        w.core
            .undo_recent_runs(&outsider, 5)
            .await
            .unwrap()
            .is_empty()
    );
    for company in [None, Some(w.company)] {
        let runs = w.core.agent_runs_for(&outsider, company, 5).await.unwrap();
        assert!(runs.is_empty());
        let reviews = w
            .core
            .reviews_pending_for(&outsider, company)
            .await
            .unwrap();
        assert!(reviews.is_empty());
    }
}

#[tokio::test]
async fn approvals_and_guard_holds_are_limited_to_the_users_companies() {
    let w = world().await;
    let ada = w.employee().await;
    let folder = w.dir.path().join(w.company.to_string());
    // Deleting a whole folder is what the destructive-command guard holds.
    std::fs::create_dir_all(folder.join("old")).unwrap();
    std::fs::write(folder.join("old/a.txt"), "stale").unwrap();
    w.mock
        .push(MockStep::Respond(ChatResponse {
            model: "m".into(),
            message: Message {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall {
                    id: "d1".into(),
                    name: "fs_delete".into(),
                    arguments: json!({"path": "old", "recursive": true}),
                }],
            },
            stop_reason: StopReason::ToolUse,
            usage: Usage::default(),
        }))
        .push(MockStep::Text("Left it.".into()));
    let mut new = NewTask::new(w.company, "Tidy");
    new.status = Some(TaskStatus::Ready);
    let t = w.core.owner_tasks().create_task(new).await.unwrap();
    w.core.owner_tasks().assign(t.id, ada).await.unwrap();
    w.core.start_task_work(t.id).await.unwrap();
    assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");

    let insider = w
        .user("Mona", UserRole::Manager, CompanyScope::only([w.company]))
        .await;
    let outsider = w
        .user("Otto", UserRole::Manager, CompanyScope::only([w.other]))
        .await;
    let pending = w.core.approvals_pending_for(&insider, None).await.unwrap();
    assert_eq!(pending.len(), 1);
    let none = w.core.approvals_pending_for(&outsider, None).await.unwrap();
    assert!(none.is_empty());

    let holds = |o: aai_app::guard_settings::GuardOverview| o.recent_holds.len();
    let held = holds(w.core.guard_overview(&w.owner, 10).await.unwrap());
    assert_eq!(held, 1, "the delete was held by the guard");
    assert_eq!(holds(w.core.guard_overview(&insider, 10).await.unwrap()), 1);
    assert_eq!(
        holds(w.core.guard_overview(&outsider, 10).await.unwrap()),
        0
    );

    w.core
        .reject_tool_call(&w.owner, pending[0].request.id, None)
        .await
        .unwrap();
    assert!(w.core.wait_for_idle(WAIT).await, "work did not settle");
    let decided = w
        .core
        .approvals_decided_for(&insider, None, 5)
        .await
        .unwrap();
    assert_eq!(decided.len(), 1);
    let none = w
        .core
        .approvals_decided_for(&outsider, None, 5)
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn restoring_a_run_covers_only_the_files_that_were_shown() {
    let w = world().await;
    let ada = w.employee().await;
    let run = w.run(ada).await;
    let shown: Vec<SeenFile> = w
        .core
        .undo
        .files(run)
        .await
        .unwrap()
        .into_iter()
        .map(|f| SeenFile {
            path: f.path,
            after: f.after,
        })
        .collect();
    let options = RestoreOptions::default();

    // A list that is not what the run left: refused, and nothing is touched or recorded.
    let r = w
        .core
        .restore_seen_run_files(&w.owner, run, &[], options)
        .await;
    assert!(matches!(r, Err(CoreError::Conflict(_))), "{r:?}");
    assert_eq!(w.notes().as_deref(), Some("two\n"));
    assert_eq!(w.audited("files.restore", AuditOutcome::Allowed).await, 0);

    // Knowing the list gives nobody the right to restore.
    let member = w.user("Mel", UserRole::Member, CompanyScope::All).await;
    let r = w
        .core
        .restore_seen_run_files(&member, run, &shown, options)
        .await;
    assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
    assert_eq!(w.notes().as_deref(), Some("two\n"));

    let records = w
        .core
        .restore_seen_run_files(&w.owner, run, &shown, options)
        .await
        .unwrap();
    assert_eq!(records.len(), shown.len());
    assert_eq!(w.notes(), None);
}
