//! AmericanAI agent toolkit: the tools that give AI employees git, web
//! research, long-term memory, the task engine and messaging.
//!
//! Each tool is an [`aai_tools::Tool`] over a service that already enforces
//! its own rules (`GitService` policy, `BrowserService` SSRF/robots/budgets,
//! `MemoryService` secret rejection, `TaskService` evidence gate,
//! `CommsService` membership and chatter guard). This crate adds the part
//! that belongs to the tool boundary:
//!
//! * **Identity from the run, never from the model.** The acting employee,
//!   the company and the task come from the [`aai_tools::ToolContext`] and are
//!   verified against the database before any tool runs (the employee and
//!   the task must belong to the run's company).
//! * **Ids from the model are checked.** Any task, employee or channel id in
//!   the arguments must belong to the run's company; a foreign id is reported
//!   exactly like a missing one.
//! * **No paths from the model** for git: the repository is one connected to
//!   the task's project and the working directory is the employee's own
//!   registered worktree.
//! * **Risk and untrusted output.** Outward-facing calls (push, pull request,
//!   messages to the owner or the company) carry High/Medium risk so the
//!   company's approval policy applies; anything that came from outside (web
//!   pages, repository contents, other people's messages, task text) is
//!   marked untrusted so the gatekeeper fences it.
//!
//! Entry point: [`register_toolkit`].

mod common;
pub mod git;
mod knowledge;
mod memory;
mod messages;
pub mod perm;
mod research;
mod tasks;
mod web;

pub use git::GitTools;
pub use tasks::{MAX_PROPOSALS_PER_RUN, PROPOSAL_STATUS};

use aai_browser::BrowserService;
use aai_comms::CommsService;
use aai_memory::MemoryService;
use aai_memory::knowledge::KnowledgeBase;
use aai_storage::Db;
use aai_tasks::TaskService;
use aai_tools::{Tool, ToolError, ToolRegistry};
use common::Org;
use std::sync::Arc;

/// The services the toolkit can wrap. Every service is optional: the
/// application registers the tool families for what it has.
pub struct ToolkitServices {
    /// The application database: used read-only to resolve and verify the
    /// run's company, employee and task.
    pub db: Db,
    pub git: Option<GitTools>,
    pub browser: Option<BrowserService>,
    pub memory: Option<MemoryService>,
    pub knowledge: Option<KnowledgeBase>,
    pub tasks: Option<TaskService>,
    pub comms: Option<CommsService>,
    /// The test runs the app recorded, shown by `task.get`.
    pub test_runs: Option<aai_projectkit::testruns::TestRunStore>,
}

impl ToolkitServices {
    /// No services yet; add them with the struct fields.
    pub fn new(db: Db) -> Self {
        Self {
            db,
            git: None,
            browser: None,
            memory: None,
            knowledge: None,
            tasks: None,
            comms: None,
            test_runs: None,
        }
    }
}

/// Register every tool whose service is present. Returns the ids registered,
/// in registration order. Fails (registering nothing further) if the registry
/// rejects a descriptor or an id is already taken.
///
/// | family | needs | tools |
/// |---|---|---|
/// | git | `git` | git.status, git.diff, git.log, git.branch, git.commit, git.push, git.open_pull_request |
/// | web | `browser` | web.search, web.fetch, research.start, research.search, research.fetch, research.cite, research.citations, research.finish |
/// | memory | `memory` | memory.remember, memory.search |
/// | knowledge | `knowledge` | knowledge.search, knowledge.read |
/// | tasks | `tasks` | task.get, task.list, task.search, task.update_progress, task.add_link, task.record_result, task.propose |
/// | task discussion | `comms` | task.comment |
/// | messages | `comms` | message.send, message.read_inbox, message.read_channel, message.mark_handled, message.escalate |
pub fn register_toolkit(
    registry: &mut ToolRegistry,
    services: ToolkitServices,
) -> Result<Vec<String>, ToolError> {
    let org = Org::new(services.db.pool().clone());
    let mut tools: Vec<Arc<dyn Tool>> = Vec::new();

    if let Some(git) = services.git {
        let s = git::GitShared::new(git, org.clone());
        tools.push(Arc::new(git::GitStatus::new(s.clone())));
        tools.push(Arc::new(git::GitDiff::new(s.clone())));
        tools.push(Arc::new(git::GitLog::new(s.clone())));
        tools.push(Arc::new(git::GitBranch::new(s.clone())));
        tools.push(Arc::new(git::GitCommit::new(s.clone())));
        tools.push(Arc::new(git::GitPush::new(s.clone())));
        tools.push(Arc::new(git::GitOpenPullRequest::new(s)));
    }
    if let Some(browser) = services.browser {
        tools.push(Arc::new(web::WebSearch::new(browser.clone(), org.clone())));
        tools.push(Arc::new(web::WebFetch::new(browser.clone(), org.clone())));
        let r = research::Research::new(browser, org.clone());
        tools.push(Arc::new(research::ResearchStart::new(r.clone())));
        tools.push(Arc::new(research::ResearchSearch::new(r.clone())));
        tools.push(Arc::new(research::ResearchFetch::new(r.clone())));
        tools.push(Arc::new(research::ResearchCite::new(r.clone())));
        tools.push(Arc::new(research::ResearchCitations::new(r.clone())));
        tools.push(Arc::new(research::ResearchFinish::new(r)));
    }
    if let Some(memory) = services.memory {
        tools.push(Arc::new(memory::MemoryRemember::new(
            memory.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(memory::MemorySearch::new(memory, org.clone())));
    }
    if let Some(kb) = services.knowledge {
        tools.push(Arc::new(knowledge::KnowledgeSearch::new(
            kb.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(knowledge::KnowledgeRead::new(kb, org.clone())));
    }
    if let Some(task_service) = services.tasks {
        let s = tasks::TaskTools {
            tasks: task_service,
            comms: services.comms.clone(),
            test_runs: services.test_runs,
            org: org.clone(),
        };
        tools.push(Arc::new(tasks::TaskGet::new(s.clone())));
        tools.push(Arc::new(tasks::TaskList::new(s.clone())));
        tools.push(Arc::new(tasks::TaskSearch::new(s.clone())));
        tools.push(Arc::new(tasks::TaskUpdateProgress::new(s.clone())));
        tools.push(Arc::new(tasks::TaskAddLink::new(s.clone())));
        tools.push(Arc::new(tasks::TaskRecordResult::new(s.clone())));
        tools.push(Arc::new(tasks::TaskPropose::new(s)));
    }
    if let Some(comms) = services.comms {
        tools.push(Arc::new(tasks::TaskComment::new(
            comms.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(messages::MessageSend::new(
            comms.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(messages::MessageReadInbox::new(
            comms.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(messages::MessageReadChannel::new(
            comms.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(messages::MessageMarkHandled::new(
            comms.clone(),
            org.clone(),
        )));
        tools.push(Arc::new(messages::MessageEscalate::new(comms, org)));
    }

    let mut ids = Vec::with_capacity(tools.len());
    for tool in tools {
        let id = tool.descriptor().id.clone();
        registry.register_arc(tool)?;
        ids.push(id);
    }
    Ok(ids)
}
