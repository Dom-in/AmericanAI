//! The owner's slice end to end, against a mock provider and an in-memory
//! database: company -> task -> assignment -> work -> approval -> completion.

use aai_app::{AppCore, CriterionVerdict};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_core::{CoreError, EventKind};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind, TemplateOptions, templates};
use aai_runtime::{
    AgentIdentity, AgentStatus, HandoverReason, ModelNeeds, StartRun, trailing_progress,
};
use aai_tasks::{ColumnKey, MoveOutcome, NewTask, TaskStatus, Transition};
use aai_tools::{ApprovalStatus, AuditDecision, ToolContext, ToolStatus, Workspace};
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    mock: MockProvider,
    company: CompanyId,
    /// The signed-in owner, as the desktop command layer would hold it.
    owner: aai_security::Actor,
    dir: tempfile::TempDir,
}

/// What the desktop does at startup: take the session authority once, create
/// the single local owner on first run, and open the owner's session.
async fn owner_session(core: &AppCore) -> aai_security::Actor {
    let authority = core
        .security
        .take_session_authority()
        .expect("the authority is taken once");
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _token) = authority.start_unlocked_session().await.unwrap();
    session.actor()
}

async fn add_mock(core: &AppCore, name: &str) -> (ProviderAccount, MockProvider) {
    let mock = MockProvider::new(&["m"]);
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: name.into(),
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
    (acc, mock)
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let (_, mock) = add_mock(&core, "Main").await;
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let owner = owner_session(&core).await;
    World {
        core,
        mock,
        company,
        owner,
        dir,
    }
}

impl World {
    async fn employee(&self, name: &str, tools: &[&str]) -> EmployeeId {
        let mut e = NewEmployee::new(self.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools.iter().map(|t| t.to_string()).collect();
        self.core.org.hire_employee(e).await.unwrap().id
    }

    async fn task(&self, title: &str, who: EmployeeId, criteria: &[&str]) -> TaskId {
        let mut new = NewTask::new(self.company, title);
        new.status = Some(TaskStatus::Ready);
        new.spec.acceptance_criteria = criteria.iter().map(|c| c.to_string()).collect();
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        t.id
    }

    fn workspace(&self) -> std::path::PathBuf {
        self.dir.path().join(self.company.to_string())
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.tasks.get_task(task).await.unwrap().status
    }

    async fn idle(&self) {
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
    }
}

fn call(name: &str, args: serde_json::Value) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: format!("c-{name}"),
                name: name.into(),
                arguments: args,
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

/// A provider that waits before answering, and can run a hook on each call.
struct Slow {
    inner: MockProvider,
    delay: Duration,
    calls: Arc<AtomicUsize>,
    on_call: Option<Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>>,
}

#[async_trait]
impl ModelProvider for Slow {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        self.inner.list_models().await
    }
    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(self.delay).await;
        if let Some(hook) = &self.on_call {
            hook().await;
        }
        self.inner.chat(req).await
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.inner.chat_stream(req).await
    }
}

#[tokio::test]
async fn a_company_from_a_template_takes_a_task_and_completes_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let (_, mock) = add_mock(&core, "Main").await;
    mock.push(MockStep::Text("Shipped the changelog.".into()));
    let mut events = core.bus.subscribe();

    let studio = core
        .org
        .create_company_from_template(templates::SOFTWARE_STUDIO, TemplateOptions::default())
        .await
        .unwrap();
    let company = studio.company.id;
    let mut new = NewTask::new(company, "Write the changelog");
    new.status = Some(TaskStatus::Ready);
    let task = core.owner_tasks().create_task(new).await.unwrap();

    // The scheduler proposes; nothing is assigned until the owner accepts.
    let proposals = core.assignment_proposals(company, 5).await.unwrap();
    let pick = proposals
        .iter()
        .find(|p| p.task == task.id)
        .expect("a proposal for the task");
    assert_eq!(core.tasks.get_task(task.id).await.unwrap().assignee, None);

    let work = core.assign_and_start(task.id, pick.employee).await.unwrap();
    assert_eq!(work.task_id, task.id);
    assert!(core.wait_for_idle(WAIT).await);

    let view = core.task_view(task.id).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    assert_eq!(
        view.detail.task.result.as_ref().unwrap().summary,
        "Shipped the changelog."
    );
    assert_eq!(view.runs.len(), 1);
    assert_eq!(view.runs[0].status, AgentStatus::Completed);
    assert!(!view.executing && view.last_error.is_none());
    assert!(
        view.timeline.iter().any(|e| e.kind == "agent_completed"),
        "{:?}",
        view.timeline.iter().map(|e| &e.kind).collect::<Vec<_>>()
    );
    assert!(core.work_running().is_empty());

    // Results arrived as events, ending with the worker's own "work ended".
    let mut kinds = vec![];
    while let Ok(e) = events.try_recv() {
        if e.payload["change"] == "work_ended" {
            assert_eq!(e.payload["task_status"], "completed");
        }
        kinds.push(e.kind);
    }
    for expected in [
        EventKind::TaskAssigned,
        EventKind::AgentStarted,
        EventKind::AgentCompleted,
        EventKind::TaskStatusChanged,
        EventKind::TaskUpdated,
    ] {
        assert!(
            kinds.contains(&expected),
            "missing {expected:?} in {kinds:?}"
        );
    }

    // The read models are built from the same records.
    let overview = core.company_overview(company).await.unwrap();
    assert_eq!(overview.stats.headcount, studio.employees.len());
    assert_eq!(overview.task_stats.counts.completed, 1);
    assert!(overview.working.is_empty() && overview.pending_approvals == 0);
    let profile = core.employee_profile(pick.employee).await.unwrap();
    assert_eq!(profile.recent_runs.len(), 1);
    assert!(profile.current_run.is_none());
    let owner = owner_session(&core).await;
    let run = core.run_detail(&owner, view.runs[0].id).await.unwrap();
    assert_eq!(run.result.as_deref(), Some("Shipped the changelog."));
    assert!(run.transcript.len() >= 2);
    let counts = core.work_counts().await.unwrap();
    assert_eq!(
        (
            counts.working,
            counts.pending_approvals,
            counts.reviewing_tasks
        ),
        (0, 0, 0)
    );
}

/// The result of the last tool call in the model's latest request. It must be
/// the last message of the transcript: nothing may come between a tool call
/// and its result. Only the runtime's progress notes, which change every step,
/// follow the transcript.
fn last_tool_result(w: &World) -> (String, bool) {
    let request = w
        .mock
        .requests()
        .last()
        .cloned()
        .expect("the model was asked");
    let transcript =
        &request.messages[..request.messages.len() - trailing_progress(&request.messages)];
    let last = transcript.last().expect("a message");
    last.content
        .iter()
        .find_map(|p| match p {
            ContentPart::ToolResult {
                content, is_error, ..
            } => Some((content.clone(), *is_error)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the last message is not a tool result: {last:?}"))
}

async fn held_delete(w: &World) -> TaskId {
    let ada = w.employee("Ada", &["fs.read", "fs.write"]).await;
    std::fs::create_dir_all(w.workspace()).unwrap();
    std::fs::write(w.workspace().join("old.txt"), "stale").unwrap();
    w.mock
        .push(call("fs_delete", json!({"path": "old.txt"})))
        .push(MockStep::Text("Finished.".into()));
    let task = w.task("Remove the stale file", ada, &[]).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    task
}

#[tokio::test]
async fn approving_a_held_action_runs_it_exactly_once_and_the_run_continues() {
    let w = world().await;
    let task = held_delete(&w).await;

    assert!(
        w.workspace().join("old.txt").exists(),
        "a held action has not run"
    );
    // The run is held, not carried on: the model is not asked what to do
    // without the answer, and the task shows it is waiting on the owner.
    assert_eq!(
        w.mock.requests().len(),
        1,
        "the model was asked again while its action was held"
    );
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    let held = w.core.task_view(task).await.unwrap();
    assert_eq!(held.runs[0].status, AgentStatus::WaitingForApproval);
    assert!(!held.executing);
    // Asking to continue does not get around the hold.
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.mock.requests().len(), 1);
    assert!(w.workspace().join("old.txt").exists());
    let pending = w.core.approvals_pending(Some(w.company)).await.unwrap();
    assert_eq!(pending.len(), 1);
    let p = &pending[0];
    assert_eq!(
        (
            p.request.tool.as_str(),
            p.employee_name.as_deref(),
            p.task_title.as_deref()
        ),
        ("fs.delete", Some("Ada"), Some("Remove the stale file"))
    );
    assert_eq!(p.request.arguments, json!({"path": "old.txt"}));
    assert!(p.request.workspace_root.contains(&w.company.to_string()));
    assert_eq!(w.core.work_counts().await.unwrap().pending_approvals, 1);
    assert_eq!(w.core.briefing().await.unwrap().pending_approvals.len(), 1);

    let outcome = w
        .core
        .approve_tool_call(&w.owner, p.request.id, Some("go ahead".into()))
        .await
        .unwrap();
    assert_eq!(outcome.result.as_ref().unwrap().status, ToolStatus::Success);
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    let decided_by = outcome.request.decided_by.clone().unwrap();
    assert!(
        decided_by.starts_with("user:"),
        "decided by the signed-in user, not a free string: {decided_by}"
    );
    assert!(outcome.resumed, "{:?}", outcome.not_resumed_reason);
    assert!(
        !w.workspace().join("old.txt").exists(),
        "the approved action ran"
    );

    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    // The held call's result, as the model saw it, is the approved call's real output.
    let (told, is_error) = last_tool_result(&w);
    assert!(!is_error, "{told}");
    assert!(
        told.contains("old.txt") && !told.to_lowercase().contains("approval"),
        "{told}"
    );

    // Exactly once: a second decision is refused and nothing more ran.
    let again = w.core.approve_tool_call(&w.owner, p.request.id, None).await;
    assert!(matches!(again, Err(CoreError::Conflict(_))), "{again:?}");
    let view = w.core.task_view(task).await.unwrap();
    let ran: Vec<_> = view
        .tool_calls
        .iter()
        .filter(|a| a.tool == "fs.delete" && a.decision == AuditDecision::Approved)
        .collect();
    assert_eq!(ran.len(), 1);
    assert_eq!(view.approvals.len(), 1);
    assert!(w.core.approvals_pending(None).await.unwrap().is_empty());
    assert_eq!(w.core.approvals_decided(None, 10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_employee_cannot_decide_on_a_held_action() {
    let w = world().await;
    let task = held_delete(&w).await;
    let pending = w.core.approvals_pending(None).await.unwrap();
    let id = pending[0].request.id;
    let requester = pending[0].request.employee_id;

    // Neither the employee that asked, nor another employee, nor the system
    // can approve or reject: only a human from a signed-in session can.
    let other = w.employee("Grace", &["fs.read", "fs.write"]).await;
    for actor in [
        aai_security::Actor::Employee(requester),
        aai_security::Actor::Employee(other),
        aai_security::Actor::System,
    ] {
        let approved = w
            .core
            .approve_tool_call(&actor, id, Some("approving my own request".into()))
            .await;
        assert!(
            matches!(approved, Err(CoreError::PermissionDenied(_))),
            "{approved:?}"
        );
        let rejected = w.core.reject_tool_call(&actor, id, None).await;
        assert!(
            matches!(rejected, Err(CoreError::PermissionDenied(_))),
            "{rejected:?}"
        );
    }
    w.idle().await;

    // Nothing changed: still pending, not run, the run still held.
    let still = w.core.approvals_pending(None).await.unwrap();
    assert_eq!(still.len(), 1);
    assert_eq!(still[0].request.status, ApprovalStatus::Pending);
    assert_eq!(still[0].request.decided_by, None);
    assert!(
        w.workspace().join("old.txt").exists(),
        "a refused approval must not run the action"
    );
    assert_eq!(w.mock.requests().len(), 1, "the run must stay held");
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    // The refusals are in the audit trail, and the trail is intact.
    let report = w.core.security.audit().verify_chain().await.unwrap();
    assert!(report.ok, "{report:?}");

    // The owner still can.
    let outcome = w.core.approve_tool_call(&w.owner, id, None).await.unwrap();
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    assert!(!w.workspace().join("old.txt").exists());
}

#[tokio::test]
async fn rejecting_a_held_action_never_runs_it() {
    let w = world().await;
    let task = held_delete(&w).await;
    let id = w.core.approvals_pending(None).await.unwrap()[0].request.id;

    let outcome = w
        .core
        .reject_tool_call(&w.owner, id, Some("keep that file".into()))
        .await
        .unwrap();
    assert!(outcome.result.is_none());
    assert_eq!(outcome.request.status, ApprovalStatus::Rejected);
    assert!(outcome.resumed);
    w.idle().await;

    assert!(
        w.workspace().join("old.txt").exists(),
        "a rejected action must not run"
    );
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    let (told, is_error) = last_tool_result(&w);
    assert!(
        is_error && told.starts_with("REJECTED") && told.contains("keep that file"),
        "{told}"
    );
    // It can never be approved afterwards.
    assert!(matches!(
        w.core.approve_tool_call(&w.owner, id, None).await,
        Err(CoreError::Conflict(_))
    ));
    assert!(w.workspace().join("old.txt").exists());
    let view = w.core.task_view(task).await.unwrap();
    assert!(
        view.tool_calls
            .iter()
            .all(|a| a.decision != AuditDecision::Approved)
    );
}

#[tokio::test]
async fn the_emergency_stop_holds_a_waiting_approval_until_it_is_released() {
    let w = world().await;
    let task = held_delete(&w).await;
    let id = w.core.approvals_pending(None).await.unwrap()[0].request.id;
    let asked = w.mock.requests().len();

    w.core.set_emergency_stop(true).await.unwrap();
    // Approving while stopped is refused before anything is decided or run.
    let approved = w.core.approve_tool_call(&w.owner, id, None).await;
    assert!(
        matches!(&approved, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)),
        "{approved:?}"
    );
    w.idle().await;
    let still = w.core.tools.approvals().get(id).await.unwrap().unwrap();
    assert_eq!(still.status, ApprovalStatus::Pending);
    assert_eq!(still.decided_by, None);
    assert!(
        w.workspace().join("old.txt").exists(),
        "nothing ran under the stop"
    );
    assert_eq!(w.mock.requests().len(), asked, "the model was not asked");
    assert_eq!(w.status(task).await, TaskStatus::Waiting);
    // Releasing does not approve it either: it waits for the owner again.
    w.core.set_emergency_stop(false).await.unwrap();
    w.idle().await;
    assert!(w.workspace().join("old.txt").exists());
    assert_eq!(
        w.core.approvals_pending(None).await.unwrap().len(),
        1,
        "still waiting for the owner after the release"
    );

    let outcome = w.core.approve_tool_call(&w.owner, id, None).await.unwrap();
    assert_eq!(outcome.request.status, ApprovalStatus::Executed);
    assert!(!w.workspace().join("old.txt").exists());
}

#[tokio::test]
async fn emergency_stop_is_one_switch_for_chat_work_runs_and_tools() {
    let w = world().await;
    let ada = w.employee("Ada", &["fs.read", "fs.write"]).await;
    let task = w.task("Write notes", ada, &[]).await;

    // Engaged while the model is asked for the first time: that request is
    // cut off, so its answer, a tool call, never executes.
    let (acc, _) = (w.core.gateway.accounts().await.unwrap().remove(0), ());
    let scripted = MockProvider::new(&["m"]);
    scripted
        .push(call(
            "fs_write",
            json!({"path": "notes.md", "content": "x"}),
        ))
        .push(MockStep::Text("Done.".into()));
    let core = w.core.clone();
    let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let slow = Slow {
        inner: scripted,
        delay: Duration::ZERO,
        calls: Arc::default(),
        on_call: Some(Arc::new(move || {
            let core = core.clone();
            let engage = first.swap(false, Ordering::SeqCst);
            Box::pin(async move {
                if engage {
                    core.set_emergency_stop(true).await.unwrap();
                }
            })
        })),
    };
    w.core.gateway.install_provider(acc.id, Arc::new(slow));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;

    let run = w.core.task_view(task).await.unwrap().runs.remove(0);
    assert_eq!(run.status, AgentStatus::Paused);
    assert_eq!(
        run.status_reason.as_deref(),
        Some("emergency stop is engaged")
    );
    assert!(
        !w.workspace().join("notes.md").exists(),
        "no tool runs after the stop"
    );
    assert_eq!(w.status(task).await, TaskStatus::Waiting);

    // New work cannot start, waiting runs are not retried, approvals are not run, chat is refused.
    assert!(matches!(
        w.core.start_task_work(task).await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)
    ));
    assert!(matches!(
        w.core.assign_and_start(task, ada).await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)
    ));
    assert!(matches!(
        w.core.resume_waiting().await,
        Err(e) if e.is_refused_for(aai_core::RefusalCode::EmergencyStop)
    ));
    assert!(w.core.ensure_running().is_err());

    // The tool gatekeeper reads the same flag.
    let ws = Workspace::new(w.dir.path()).unwrap();
    let mut perms = aai_tools::PermissionSet::new();
    perms
        .grant(aai_tools::perm::FS_READ)
        .grant(aai_tools::perm::FS_LIST);
    let ctx = ToolContext::new(run.id, ada, ws)
        .with_permissions(perms)
        .with_emergency_stop(w.core.emergency_stop_flag());
    let denied = w
        .core
        .tools
        .invoke(&ctx, "fs_list", json!({"path": "."}))
        .await;
    assert_eq!(denied.status, ToolStatus::Denied, "{denied:?}");

    // Released: the same run asks again and the tool call now executes.
    w.core.set_emergency_stop(false).await.unwrap();
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert!(w.workspace().join("notes.md").exists());
    assert_eq!(
        w.core.task_view(task).await.unwrap().runs.len(),
        1,
        "the paused run was continued, not replaced"
    );
}

#[tokio::test]
async fn startup_recovery_resumes_an_interrupted_run() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w.task("Summarise the meeting", ada, &[]).await;
    // A run that was mid-work when the process died.
    let mut run = w
        .core
        .engine
        .start(StartRun {
            employee_id: ada,
            company_id: Some(w.company),
            task_id: Some(task),
            objective: "Summarise the meeting".into(),
            identity: AgentIdentity {
                name: "Ada".into(),
                title: "Developer".into(),
                instructions: String::new(),
            },
            needs: ModelNeeds::default(),
        })
        .await
        .unwrap();
    run.status = AgentStatus::Working;
    w.core.engine.store().save(&mut run).await.unwrap();
    w.core
        .tasks
        .transition(task, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();

    // "Restart": a new application over the same database.
    let restarted = AppCore::assemble(
        w.core.db.clone(),
        Arc::new(MemorySecretStore::default()),
        w.dir.path().to_path_buf(),
    )
    .await
    .unwrap();
    let account = restarted.gateway.accounts().await.unwrap().remove(0);
    restarted
        .gateway
        .install_provider(account.id, Arc::new(MockProvider::new(&["m"])));
    let report = restarted.recover_interrupted_work().await.unwrap();
    assert_eq!(report.interrupted.len(), 1);
    let found = &report.interrupted[0];
    assert_eq!(
        (found.run_id, found.task_id, found.resumed),
        (run.id, Some(task), true),
        "{found:?}"
    );
    assert_eq!(restarted.recovery_report().unwrap(), report);
    assert!(restarted.wait_for_idle(WAIT).await);

    let view = restarted.task_view(task).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    assert_eq!(
        view.runs.len(),
        1,
        "the interrupted run was continued, not replaced"
    );
    assert_eq!(view.runs[0].status, AgentStatus::Completed);
    let detail = restarted.run_detail(&w.owner, run.id).await.unwrap();
    assert!(
        detail
            .handovers
            .iter()
            .any(|h| h.reason == HandoverReason::Interrupted)
    );
}

#[tokio::test]
async fn recovery_continues_a_held_run_whose_call_was_decided_before_the_restart() {
    let w = world().await;
    let task = held_delete(&w).await;
    let pending = w.core.approvals_pending(None).await.unwrap();
    let request = pending[0].request.clone();
    // The decision reached the approval store, but the process ended before
    // it was handed to the run.
    w.core
        .tools
        .approvals()
        .reject(request.id, "user:owner", Some("not now"))
        .await
        .unwrap();
    let undecided = w.core.approvals_pending(None).await.unwrap();
    assert!(undecided.is_empty());

    let restarted = AppCore::assemble(
        w.core.db.clone(),
        Arc::new(MemorySecretStore::default()),
        w.dir.path().to_path_buf(),
    )
    .await
    .unwrap();
    let account = restarted.gateway.accounts().await.unwrap().remove(0);
    let mock = MockProvider::new(&["m"]);
    mock.push(MockStep::Text("Left the file alone.".into()));
    restarted
        .gateway
        .install_provider(account.id, Arc::new(mock.clone()));
    let report = restarted.recover_interrupted_work().await.unwrap();
    assert_eq!(report.interrupted.len(), 1, "{report:?}");
    assert!(report.interrupted[0].resumed, "{:?}", report.interrupted[0]);
    assert!(restarted.wait_for_idle(WAIT).await);

    assert_eq!(
        restarted.task_view(task).await.unwrap().detail.task.status,
        TaskStatus::Completed
    );
    assert!(
        w.workspace().join("old.txt").exists(),
        "a rejected action must not run"
    );
    let seen = mock.requests().last().cloned().unwrap();
    let result = seen
        .messages
        .last()
        .unwrap()
        .content
        .iter()
        .find_map(|p| match p {
            ContentPart::ToolResult { content, .. } => Some(content.clone()),
            _ => None,
        });
    assert!(
        result
            .as_deref()
            .is_some_and(|r| r.starts_with("REJECTED") && r.contains("not now")),
        "{result:?}"
    );
}

#[tokio::test]
async fn recovery_leaves_an_undecided_held_run_waiting() {
    let w = world().await;
    let task = held_delete(&w).await;
    let restarted = AppCore::assemble(
        w.core.db.clone(),
        Arc::new(MemorySecretStore::default()),
        w.dir.path().to_path_buf(),
    )
    .await
    .unwrap();
    let report = restarted.recover_interrupted_work().await.unwrap();
    assert!(report.interrupted.is_empty(), "{report:?}");
    assert!(restarted.work_running().is_empty());
    assert_eq!(
        restarted.task_view(task).await.unwrap().runs[0].status,
        AgentStatus::WaitingForApproval
    );
}

#[tokio::test]
async fn recovery_does_not_resume_while_the_emergency_stop_is_engaged() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w.task("Summarise", ada, &[]).await;
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    let mut run = w
        .core
        .engine
        .store()
        .list_for_task(task)
        .await
        .unwrap()
        .remove(0);
    run.status = AgentStatus::Working;
    run.finished_at = None;
    w.core.engine.store().save(&mut run).await.unwrap();
    w.core.set_emergency_stop(true).await.unwrap();

    let restarted = AppCore::assemble(
        w.core.db.clone(),
        Arc::new(MemorySecretStore::default()),
        w.dir.path().to_path_buf(),
    )
    .await
    .unwrap();
    assert!(restarted.is_stopped(), "the stop survives the restart");
    let report = restarted.recover_interrupted_work().await.unwrap();
    assert_eq!(report.interrupted.len(), 1);
    assert!(!report.interrupted[0].resumed);
    assert_eq!(
        report.interrupted[0].not_resumed_reason.as_deref(),
        Some("emergency stop is engaged")
    );
    assert!(restarted.work_running().is_empty());
}

#[tokio::test]
async fn concurrent_start_requests_for_one_task_run_it_once() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w.task("Do it once", ada, &[]).await;
    let acc = w.core.gateway.accounts().await.unwrap().remove(0);
    let calls = Arc::new(AtomicUsize::new(0));
    let inner = MockProvider::new(&["m"]);
    inner.push(MockStep::Text("Done once.".into()));
    w.core.gateway.install_provider(
        acc.id,
        Arc::new(Slow {
            inner,
            delay: Duration::from_millis(150),
            calls: calls.clone(),
            on_call: None,
        }),
    );

    let starts = futures::future::join_all((0..8).map(|_| {
        let core = w.core.clone();
        tokio::spawn(async move { core.start_task_work(task).await })
    }))
    .await;
    let results: Vec<_> = starts.into_iter().map(|j| j.unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| matches!(e, CoreError::Conflict(_)))
    );
    assert_eq!(w.core.work_running().len(), 1);
    assert_eq!(w.core.work_counts().await.unwrap().working, 1);

    w.idle().await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "the model was asked once");
    assert_eq!(w.core.task_view(task).await.unwrap().runs.len(), 1);
    assert_eq!(w.status(task).await, TaskStatus::Completed);
}

#[tokio::test]
async fn an_employee_works_one_task_at_a_time_and_a_run_can_be_stopped_and_continued() {
    let w = world().await;
    let ada = w.employee("Ada", &["fs.read"]).await;
    let first = w.task("First", ada, &[]).await;
    let second = w.task("Second", ada, &[]).await;
    let acc = w.core.gateway.accounts().await.unwrap().remove(0);
    let inner = MockProvider::new(&["m"]);
    inner
        .push(call(
            "record_progress",
            json!({"activity": "researching", "completed": ["read the brief"]}),
        ))
        .push(MockStep::Text("First done.".into()));
    w.core.gateway.install_provider(
        acc.id,
        Arc::new(Slow {
            inner,
            delay: Duration::from_millis(200),
            calls: Arc::default(),
            on_call: None,
        }),
    );

    w.core.start_task_work(first).await.unwrap();
    let busy = w.core.start_task_work(second).await;
    assert!(
        matches!(&busy, Err(e) if e.is_refused_for(aai_core::RefusalCode::EmployeeBusy) && e.to_string().contains("one task at a time")),
        "{busy:?}"
    );

    // Stop it: the step in flight is cut off and the task waits.
    w.core.stop_task_work(first, WAIT).await.unwrap();
    let view = w.core.task_view(first).await.unwrap();
    assert_eq!(view.runs[0].status, AgentStatus::Paused);
    assert_eq!(
        view.runs[0].status_reason.as_deref(),
        Some("stopped by the owner")
    );
    assert_eq!(view.detail.task.status, TaskStatus::Waiting);
    assert!(
        matches!(
            w.core.stop_run(view.runs[0].id).await,
            Err(CoreError::Conflict(_))
        ),
        "nothing is executing now"
    );

    // Start it again: the same run continues and finishes.
    w.core.start_task_work(first).await.unwrap();
    w.idle().await;
    let view = w.core.task_view(first).await.unwrap();
    assert_eq!(
        (view.runs.len(), view.runs[0].status),
        (1, AgentStatus::Completed)
    );
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
}

/// A model that never answers must not hold a stopped employee: the request
/// ends (its connection is closed) and the run can be continued later.
#[tokio::test]
async fn both_stops_cut_off_a_model_request_that_is_running() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let acc = w.core.gateway.accounts().await.unwrap().remove(0);
    for emergency in [true, false] {
        let task = w.task("Wait for ever", ada, &[]).await;
        let calls = Arc::new(AtomicUsize::new(0));
        w.core.gateway.install_provider(
            acc.id,
            Arc::new(Slow {
                inner: MockProvider::new(&["m"]),
                delay: Duration::from_secs(600),
                calls: calls.clone(),
                on_call: None,
            }),
        );
        w.core.start_task_work(task).await.unwrap();
        let deadline = tokio::time::Instant::now() + WAIT;
        while calls.load(Ordering::SeqCst) == 0 {
            assert!(tokio::time::Instant::now() < deadline, "never asked");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let reason = if emergency {
            w.core.set_emergency_stop(true).await.unwrap();
            "emergency stop is engaged"
        } else {
            w.core.stop_task_work(task, WAIT).await.unwrap();
            "stopped by the owner"
        };
        w.idle().await;
        let run = w.core.task_view(task).await.unwrap().runs.remove(0);
        assert_eq!(run.status, AgentStatus::Paused);
        assert_eq!(run.status_reason.as_deref(), Some(reason));

        w.core.set_emergency_stop(false).await.unwrap();
        let answers = MockProvider::new(&["m"]);
        answers.push(MockStep::Text("Done.".into()));
        w.core.gateway.install_provider(acc.id, Arc::new(answers));
        w.core.start_task_work(task).await.unwrap();
        w.idle().await;
        assert_eq!(w.status(task).await, TaskStatus::Completed);
    }
}

#[tokio::test]
async fn a_run_waiting_for_a_model_is_retried_when_an_account_becomes_usable() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let mut new = NewTask::new(company, "Write");
    new.status = Some(TaskStatus::Ready);
    let task = core.owner_tasks().create_task(new).await.unwrap().id;

    // No account at all: the run waits and says why.
    core.assign_and_start(task, ada).await.unwrap();
    assert!(core.wait_for_idle(WAIT).await);
    let briefing = core.briefing().await.unwrap();
    assert_eq!(briefing.waiting_runs.len(), 1);
    assert!(briefing.waiting_runs[0].status_reason.is_some());
    assert_eq!(
        core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Waiting
    );
    assert!(
        core.resume_waiting_if_resources_changed()
            .await
            .unwrap()
            .is_empty(),
        "nothing usable yet"
    );

    add_mock(&core, "Main").await;
    let attempts = core.resume_waiting_if_resources_changed().await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert!(attempts[0].started, "{:?}", attempts[0].error);
    assert!(core.wait_for_idle(WAIT).await);
    assert_eq!(
        core.tasks.get_task(task).await.unwrap().status,
        TaskStatus::Completed
    );
    assert!(
        core.resume_waiting_if_resources_changed()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn reviewed_work_is_completed_only_with_every_criterion_verified_or_sent_back() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w
        .task(
            "Write the guide",
            ada,
            &["Covers installation", "Has a troubleshooting section"],
        )
        .await;
    w.mock.push(MockStep::Text("Guide written.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;

    // The employee saying "done" is not verification.
    assert_eq!(w.status(task).await, TaskStatus::Reviewing);
    let reviews = w.core.reviews_pending(None).await.unwrap();
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].detail.unverified_criteria.len(), 2);
    assert_eq!(w.core.work_counts().await.unwrap().reviewing_tasks, 1);

    let partial = w
        .core
        .review_complete(
            &w.owner,
            task,
            vec![CriterionVerdict {
                index: 0,
                note: None,
            }],
        )
        .await;
    assert!(
        matches!(&partial, Err(e) if e.is_refused_for(aai_core::RefusalCode::TaskUnproven)),
        "{partial:?}"
    );
    assert_eq!(w.status(task).await, TaskStatus::Reviewing);

    // Sent back with feedback, which the next attempt is given.
    w.mock.push(MockStep::Text("Added troubleshooting.".into()));
    let back = w
        .core
        .review_send_back(
            &w.owner,
            task,
            "The troubleshooting section is missing",
            true,
        )
        .await
        .unwrap();
    assert!(
        back.description
            .contains("The troubleshooting section is missing")
    );
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Reviewing);
    let objective = w
        .mock
        .requests()
        .last()
        .unwrap()
        .system
        .clone()
        .unwrap_or_default()
        + &w.mock
            .requests()
            .last()
            .unwrap()
            .messages
            .iter()
            .map(Message::text)
            .collect::<String>();
    assert!(
        objective.contains("The troubleshooting section is missing"),
        "{objective}"
    );
    assert!(matches!(
        w.core.review_send_back(&w.owner, task, "  ", false).await,
        Err(CoreError::Invalid(_))
    ));

    let done = w
        .core
        .review_complete(
            &w.owner,
            task,
            vec![
                CriterionVerdict {
                    index: 0,
                    note: Some("Read it".into()),
                },
                CriterionVerdict {
                    index: 1,
                    note: None,
                },
            ],
        )
        .await
        .unwrap();
    assert_eq!(done.status, TaskStatus::Completed);
    let view = w.core.task_view(task).await.unwrap();
    assert!(view.detail.verified);
    assert_eq!(view.detail.task.result.unwrap().evidence.len(), 2);
}

#[tokio::test]
async fn only_a_signed_in_human_can_review_and_every_review_is_audited() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w.task("Write the notes", ada, &["Lists the changes"]).await;
    w.mock.push(MockStep::Text("Notes written.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Reviewing);

    // The employee whose work it is, and the system, can neither complete nor send back.
    for actor in [
        aai_security::Actor::Employee(ada),
        aai_security::Actor::System,
    ] {
        let done = w
            .core
            .review_complete(
                &actor,
                task,
                vec![CriterionVerdict {
                    index: 0,
                    note: None,
                }],
            )
            .await;
        assert!(
            matches!(done, Err(CoreError::PermissionDenied(_))),
            "{done:?}"
        );
        let back = w
            .core
            .review_send_back(&actor, task, "Redo it", false)
            .await;
        assert!(
            matches!(back, Err(CoreError::PermissionDenied(_))),
            "{back:?}"
        );
    }
    assert_eq!(
        w.status(task).await,
        TaskStatus::Reviewing,
        "a refused review changes nothing"
    );

    let audit = |outcome: aai_security::AuditOutcome| {
        let core = w.core.clone();
        async move {
            let q = aai_security::AuditQuery {
                action: Some("task.update".into()),
                task_id: Some(task),
                outcome: Some(outcome),
                ..Default::default()
            };
            core.security.audit().query(&q).await.unwrap().entries
        }
    };
    assert_eq!(
        audit(aai_security::AuditOutcome::Denied).await.len(),
        4,
        "each refusal is on record"
    );

    // An authorised review the task engine then refuses is recorded as failed.
    let wrong = w
        .core
        .review_complete(
            &w.owner,
            task,
            vec![CriterionVerdict {
                index: 5,
                note: None,
            }],
        )
        .await;
    assert!(matches!(wrong, Err(CoreError::Invalid(_))), "{wrong:?}");
    let failed = audit(aai_security::AuditOutcome::Failed).await;
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].details["review"], "complete");

    // The owner completes it; the decision is attributed to the signed-in user.
    let done = w
        .core
        .review_complete(
            &w.owner,
            task,
            vec![CriterionVerdict {
                index: 0,
                note: Some("Read them".into()),
            }],
        )
        .await
        .unwrap();
    assert_eq!(done.status, TaskStatus::Completed);
    let allowed = audit(aai_security::AuditOutcome::Allowed).await;
    assert_eq!(
        allowed.len(),
        2,
        "the refused attempt and the completion were both authorised"
    );
    let latest = &allowed[0];
    assert_eq!(latest.details["review"], "complete");
    assert_eq!(latest.actor.kind(), aai_security::ActorKind::Human);
    assert_eq!(
        latest.actor.id(),
        Some(w.owner.human().unwrap().user_id().to_string().as_str())
    );
    assert_eq!(
        latest.company_id.as_deref(),
        Some(w.company.to_string().as_str())
    );
    assert!(w.core.security.audit().verify_chain().await.unwrap().ok);
}

#[tokio::test]
async fn a_board_move_that_would_interrupt_work_asks_first() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w.task("Long job", ada, &[]).await;
    let acc = w.core.gateway.accounts().await.unwrap().remove(0);
    let inner = MockProvider::new(&["m"]);
    inner
        .push(call("record_progress", json!({"completed": ["step one"]})))
        .push(MockStep::Text("Done.".into()));
    w.core.gateway.install_provider(
        acc.id,
        Arc::new(Slow {
            inner,
            delay: Duration::from_millis(200),
            calls: Arc::default(),
            on_call: None,
        }),
    );
    w.core.start_task_work(task).await.unwrap();
    // Wait for the task engine to see the work.
    for _ in 0..200 {
        if w.status(task).await == TaskStatus::InProgress {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    let backlog = ColumnKey::Core(TaskStatus::Blocked);
    let asked = w
        .core
        .board_move(task, backlog.clone(), false)
        .await
        .unwrap();
    assert!(
        matches!(asked, MoveOutcome::RequiresInterrupt { .. }),
        "{asked:?}"
    );
    assert!(w.core.is_task_running(task), "asking changed nothing");

    let moved = w.core.board_move(task, backlog, true).await.unwrap();
    assert!(moved.is_moved(), "{moved:?}");
    assert_eq!(w.status(task).await, TaskStatus::Blocked);
    assert!(!w.core.is_task_running(task));

    // A move the task engine refuses comes back with its reason.
    let refused = w
        .core
        .board_move(task, ColumnKey::Core(TaskStatus::Completed), false)
        .await
        .unwrap();
    assert!(
        refused.refusal().is_some_and(|r| !r.message.is_empty()),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_failure_to_drive_work_is_recorded_and_surfaced() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    // Blocked by an unfinished dependency: the task engine refuses to start it.
    let dep = w
        .core
        .owner_tasks()
        .create_task(NewTask::new(w.company, "Prerequisite"))
        .await
        .unwrap();
    let mut new = NewTask::new(w.company, "Depends on it");
    new.dependencies = vec![dep.id];
    let task = w.core.owner_tasks().create_task(new).await.unwrap().id;
    w.core.owner_tasks().assign(task, ada).await.unwrap();
    let mut events = w.core.bus.subscribe();

    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    let error = w.core.work_error(task).expect("the failure is kept");
    assert_eq!(error.code, "conflict");
    assert_eq!(
        w.core.task_view(task).await.unwrap().last_error,
        Some(error.clone())
    );
    assert_eq!(w.core.briefing().await.unwrap().work_errors, vec![error]);
    let mut surfaced = false;
    while let Ok(e) = events.try_recv() {
        surfaced |= e.kind == EventKind::AgentFailed && e.payload["stage"] == "dispatch";
    }
    assert!(surfaced, "the failure was published");
    assert!(w.mock.requests().is_empty(), "no model was called");
}

#[tokio::test]
async fn the_scripted_mock_parses_text_and_tool_steps() {
    let steps = aai_app::mock_script_from_json(
        r#"[{"tool":"fs_write","arguments":{"path":"a.txt","content":"x"}},{"text":"Done."}]"#,
    )
    .unwrap();
    assert_eq!(steps.len(), 2);
    assert!(matches!(&steps[0], MockStep::Respond(r) if r.tool_calls().count() == 1));
    assert!(matches!(&steps[1], MockStep::Text(t) if t == "Done."));
    assert!(aai_app::mock_script_from_json("{").is_err());
}

#[tokio::test]
async fn employees_are_offered_the_workforce_tools_their_grants_cover() {
    let w = world().await;
    let ids: Vec<String> = w
        .core
        .tools
        .descriptors()
        .iter()
        .map(|d| d.id.clone())
        .collect();
    for expected in [
        "fs.read",
        "task.get",
        "task.update_progress",
        "memory.search",
        "message.send",
        "web.fetch",
        "git.status",
    ] {
        assert!(
            ids.iter().any(|i| i == expected),
            "{expected} is not registered: {ids:?}"
        );
    }
    // Baseline permissions: an employee with only file access can still read
    // its task, message colleagues and use memory, but is not offered git.
    let ada = w.employee("Ada", &["fs.read"]).await;
    let profile = w.core.employee_profile(ada).await.unwrap();
    assert!(
        profile.unbacked_tools.is_empty(),
        "{:?}",
        profile.unbacked_tools
    );
    let task = w.task("Look around", ada, &[]).await;
    w.mock.push(MockStep::Text("Nothing to do.".into()));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    let offered: Vec<String> = w.mock.requests()[0]
        .tools
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert!(
        offered
            .iter()
            .any(|t| t.contains("task") && t.contains("get")),
        "{offered:?}"
    );
    assert!(offered.iter().any(|t| t.contains("memory")), "{offered:?}");
    assert!(!offered.iter().any(|t| t.contains("git")), "{offered:?}");
    assert!(
        !offered
            .iter()
            .any(|t| t.contains("fs") && t.contains("write")),
        "{offered:?}"
    );
}

/// The button "Try again" on a failed task: a new run, and the old one stays.
#[tokio::test]
async fn failed_work_can_be_tried_again() {
    let w = world().await;
    let ada = w.employee("Ada", &[]).await;
    let task = w.task("Write notes", ada, &[]).await;
    let acc = w.core.gateway.accounts().await.unwrap().remove(0);
    let answers = MockProvider::new(&["m"]);
    for _ in 0..3 {
        answers.push(MockStep::Text(String::new()));
    }
    answers.push(MockStep::Text("Done.".into()));
    w.core.gateway.install_provider(acc.id, Arc::new(answers));
    w.core.start_task_work(task).await.unwrap();
    w.idle().await;
    assert_eq!(w.status(task).await, TaskStatus::Failed);

    w.core.assign_and_start(task, ada).await.unwrap();
    w.idle().await;
    let view = w.core.task_view(task).await.unwrap();
    assert_eq!(view.detail.task.status, TaskStatus::Completed);
    assert_eq!(view.runs.len(), 2);
    assert!(view.detail.task.result.unwrap().failure.is_none());
}
