//! AmericanAI workforce orchestration.
//!
//! Domain crates do not depend on each other. This crate is where they meet:
//! it implements the runtime's `ModelClient` over the router and gateway, and
//! connects tasks to agent runs, under the tool grants built in [`permissions_for`]
//! over the registry assembled by [`register_workforce_tools`].

mod automation;
mod blocks;
mod company_git;
mod dispatch;
mod learning;
mod mcp_tools;
mod models;
mod org;
mod skill_tools;
mod tools;
mod toolset;
mod worker;

pub use automation::{
    AUTOMATION_ORIGIN_PREFIX, AutomationHandle, AutomationLimits, AutomationOrigin, WorkStarter,
    WorkforceActions, automation_service, start_automation,
};
pub use company_git::{CompanyGit, WORKTREES_DIR};
pub use dispatch::{Dispatcher, EmployeeDirectory, RunPreparer, WorkOutcome, WorkerProfile};
pub use learning::{
    LESSONS_BEGIN, LESSONS_END, LearningConfig, LearningPreparer, LearningResult, LessonContext,
    LessonRecorder, ReviewOutcome, ReviewPeriodStats, ReviewStats, SkipReason, StatsPeriod,
    render_lessons, review_stats_from, strip_lessons, with_lessons,
};
pub use mcp_tools::{
    MCP_PREFIX, McpRegistration, McpToolset, SkippedMcpTool, mcp_permission, mcp_tool_id,
    mcp_tool_requires_approval, mcp_tool_risk, registry_schema,
};
pub use models::{
    AgentModelPolicy, DEFAULT_FALLBACK_ORDER_KEY, FallbackEntry, RetryConfig, RoutedModels,
    default_fallback_order, set_default_fallback_order,
};
pub use org::{OrgStaff, model_policy};
pub use skill_tools::{
    IncludedSkill, RefusedSkill, SKILLS_BEGIN, SKILLS_END, SkillContext, SkillContextConfig,
    SkillPreparer, skill_grants, strip_skills, with_skills,
};
pub use tools::{
    BASELINE_PERMISSIONS, RegistryTools, ToolOffer, company_workspace, extension_permission,
    permissions_for, tool_output, unbacked_tools, unbacked_tools_in,
};
pub use toolset::{WorkforceToolServices, register_workforce_tools};
pub use worker::{PassReport, Worker, WorkerConfig};
