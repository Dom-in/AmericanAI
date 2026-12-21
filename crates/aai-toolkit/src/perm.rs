//! Permission strings required by the toolkit's tools.
//!
//! Matching is exact (see `aai_tools::PermissionSet`): holding `git.read`
//! never implies `git.write`, and holding `git.write` never implies `git.push`.

/// git.status, git.diff, git.log.
pub const GIT_READ: &str = "git.read";
/// git.branch, git.commit (inside the agent's own worktree).
pub const GIT_WRITE: &str = "git.write";
/// git.push (outward-facing, High risk).
pub const GIT_PUSH: &str = "git.push";
/// git.open_pull_request (outward-facing, High risk).
pub const GIT_PR: &str = "git.pr";

/// web.search, research.search (search provider APIs; may be billed per query).
pub const WEB_SEARCH: &str = "web.search";
/// web.fetch and the research session tools.
pub const WEB_FETCH: &str = "web.fetch";

/// memory.search, knowledge.search, knowledge.read. Which documents an employee
/// may read is decided per document, not by this.
pub const MEMORY_READ: &str = "memory.read";
/// memory.remember.
pub const MEMORY_WRITE: &str = "memory.write";

/// task.get, task.list, task.search.
pub const TASK_READ: &str = "task.read";
/// task.update_progress, task.add_link, task.record_result, task.comment.
pub const TASK_WRITE: &str = "task.write";
/// task.propose (new work pending triage).
pub const TASK_PROPOSE: &str = "task.propose";

/// message.send, message.escalate.
pub const MESSAGE_SEND: &str = "message.send";
/// message.read_inbox, message.read_channel, message.mark_handled.
pub const MESSAGE_READ: &str = "message.read";

/// Every permission the toolkit uses, for UIs and the permission mapping.
pub const ALL: [&str; 13] = [
    GIT_READ,
    GIT_WRITE,
    GIT_PUSH,
    GIT_PR,
    WEB_SEARCH,
    WEB_FETCH,
    MEMORY_READ,
    MEMORY_WRITE,
    TASK_READ,
    TASK_WRITE,
    TASK_PROPOSE,
    MESSAGE_SEND,
    MESSAGE_READ,
];
