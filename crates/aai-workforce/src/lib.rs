//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! connects tasks to agent runs, under the tool grants built in [`permissions_for`]
//! over the registry assembled by [`register_workforce_tools`].

mod automation;
pub mod blocks;
mod bridge_backend;
mod bridge_models;
mod bridge_stop;
mod bridge_work;
mod budget_models;
mod cancel;
mod company_git;
mod dispatch;
mod external;
mod folders;
mod goals;
mod handbook;
mod improve;
mod learning;
mod mcp_tools;
mod models;
mod net_scopes;
mod org;
mod pause;
mod plan_gate;
mod project_notes;
mod questions;
mod role;
mod run_context;
mod skill_tools;
mod tools;
mod toolset;
mod wintest_tools;
mod worker;

pub use automation::{
    AUTOMATION_ORIGIN_PREFIX, AutomationHandle, AutomationLimits, AutomationOrigin, WorkStarter,
    WorkforceActions, automation_service, start_automation,
};
pub use bridge_backend::GatewayInferenceBackend;
pub use bridge_models::{
    BridgeModels, DeviceModels, MODEL_ERROR_PREFIX, REMOTE_CHAT_KIND, REMOTE_MODELS_POLICY_KEY,
    RemoteModel, RemoteModelError, RemoteModelUse, device_account_id, is_device_account,
};
pub use bridge_stop::{EMERGENCY_STOP_REASON, follow_emergency_stop, sync_bridge_halt};
pub use bridge_work::{
    Offload, OffloadState, REMOTE_TASK_KIND, REMOTE_WORK_EMPLOYEE, RemoteEmployee,
    RemoteTaskExecutor, RemoteTaskPayload, RemoteWork, RemoteWorkConfig,
};
pub use budget_models::{
    BUDGET_BLOCKED, BUDGET_CHECK_FAILED, BudgetedModels, CALL_LIMITED, CHECK_RETRY, CallLimit,
    NO_TOKEN_LIMIT_SENT,
};
pub use company_git::{CompanyGit, WORKTREES_DIR};
pub use dispatch::{
    Dispatcher, EmployeeDirectory, RunPreparer, WorkOutcome, WorkerProfile, objective,
};
pub use external::{
    ExternalOutcome, ExternalWork, Handover, HandoverTo, LaunchWait, Notice as ExternalNotice,
};
pub use folders::CompanyFolders;
pub use goals::{
    GOAL_BEGIN, GOAL_END, GOAL_TITLE_MAX_CHARS, GOAL_WHY_MAX_CHARS, Goal, GoalEdit, GoalId,
    GoalPreparer, GoalStatus, GoalStore, GoalTarget, GoalVia, ProjectGoal, TaskGoal, render_goal,
    with_goal,
};
pub use handbook::{
    HANDBOOK_BEGIN, HANDBOOK_END, HANDBOOK_MAX_CHARS, HANDBOOK_NOTE_MAX_CHARS, HandbookEdit,
    HandbookPreparer, HandbookStore, HandbookVersion, render_handbook, strip_handbook,
    with_handbook,
};
pub use improve::{
    Best, BestFor, CHAT_LESSON_KNOWN, CHAT_LESSON_OFF, CHAT_LESSON_ORDERS, Candidate,
    ChatCorrection, ChatWork, CompanyLearning, Compared, ENOUGH_TASKS, Effort, FailureFacts,
    FailureItem, FailureRule, LESSON_MAX_CHARS, LearnedAction, LearnedEvent, LearnedId,
    LearnedItem, LearnedKind, LearnedState, Measure, NewRepeat, REPEATED_TIMES, RepeatedWork,
    ShareTarget, Tally, Verdict,
};
pub use learning::{
    LESSONS_BEGIN, LESSONS_END, LearningConfig, LearningPreparer, LearningResult, LessonContext,
    LessonRecorder, ReviewOutcome, ReviewPeriodStats, ReviewStats, SkipReason, StatsPeriod,
    render_lessons, review_stats_from, strip_lessons, with_lessons,
};
pub use mcp_tools::{
    LOAD_TOOLS, MCP_PREFIX, McpRegistration, McpToolset, SkippedMcpTool, mcp_permission,
    mcp_tool_id, mcp_tool_requires_approval, mcp_tool_risk, registry_schema,
};
pub use models::{
    AgentModelPolicy, DEFAULT_FALLBACK_ORDER_KEY, FallbackEntry, RetryConfig, RoutedModels,
    default_fallback_order, set_default_fallback_order,
};
pub use net_scopes::{LoadedScopes, RunNetworkScopes, ScopeRecord, ScopeStore};
pub use org::{OrgStaff, model_policy};
pub use pause::{
    ORG_PAUSE_PREFIX, PauseBoard, PauseCheck, PauseHold, check_and_record as check_pause,
    describe as describe_pause, parked_by_pause,
};
pub use plan_gate::{
    PLAN_FIRST_BEGIN, PLAN_FIRST_END, PLAN_SUBMIT, PlanFirst, PlanFirstMode, PlanGate, PlanScope,
    PlanStore, PlanSubmitTool, TaskPlanRecord, plan_required, render_plan,
};
pub use project_notes::{
    ProjectNotesPreparer, ProjectNotesStore, RunCheckout, RunCheckouts, RunProjectNotes,
    TaskWorktrees, strip_project_notes, with_project_notes,
};
pub use questions::{
    AnswerOutcome, AskOwnerTool, EmployeeQuestion, MAX_ANSWER_CHARS, NewQuestion, OWNER_ASK,
    QUESTION_PREFIX, QuestionAnswer, QuestionChoice, QuestionStatus, QuestionStore, QuestionTools,
    answer_text, hold_id,
};
pub use role::{ROLE_BEGIN, ROLE_END, ROLE_MAX_CHARS, role_block};
pub use run_context::{RunContextSource, RunGrantContext};
pub use skill_tools::{
    EmployeePackages, IncludedSkill, RefusedSkill, SKILLS_BEGIN, SKILLS_END, SkillContext,
    SkillContextConfig, SkillPreparer, skill_grants, strip_skills, with_skills,
};
pub use tools::{
    BASELINE_PERMISSIONS, RegistryTools, RunCancellation, ToolOffer, company_workspace,
    extension_permission, permissions_for, tool_output, unbacked_tools, unbacked_tools_in,
};
pub use toolset::{WorkforceToolServices, register_workforce_tools};
pub use wintest_tools::{
    APP_CONTROL, APP_TEST_GRANT, APP_TEST_PERMISSIONS, APPROVED_APPS_KEY, ApprovedApp, OpenApp,
    TEST_EVIDENCE, WintestLimits, WintestRunGuard, WintestToolset,
};
pub use worker::{PassReport, Worker, WorkerConfig};
