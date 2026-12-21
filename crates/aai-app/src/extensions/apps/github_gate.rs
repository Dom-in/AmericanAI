//! What employees may reach through GitHub's tools while these use the
//! connected account.
//!
//! The account's token reaches every repository of that account, also those
//! of the owner's other companies. So each call is checked here, outside the
//! model, before it is sent: it must name one repository, and that repository
//! must be connected to the company of the employee who calls. Everything not
//! known to stay inside the named repository is refused: tools that take no
//! repository (search, notifications, gists, projects), tools this list does
//! not know, arguments it does not know, and values that could lead out of
//! the address they are put into. A tool the server adds later stays refused
//! until it is added here.
//!
//! Connected repositories are allowed instead of other companies' ones being
//! refused, because a name is not proof: GitHub follows the old name of a
//! renamed repository.
//!
//! Tools with a key of their own are not checked: what that key reaches is
//! what the owner chose when making it.

use super::github::GITHUB_APP;
use super::model::{AppConnection, SETTING_APP_CONNECTIONS};
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use aai_git::{ConnectedRepo, GitService, ProviderKind};
use aai_mcp::sanitize::sanitize_line;
use aai_mcp::{CallGate, CallScope, McpError, McpResult, McpServer};
use aai_org::OrgService;
use aai_storage::Db;
use aai_tasks::TaskService;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::BTreeMap;

/// GitHub's tools whose effect stays in the repository named by `owner` and
/// `repo`, with their other arguments (github-mcp-server, December 2026).
/// Left out on purpose: `parent_owner`/`parent_repo` of `issue_write` name a
/// second repository; `threadId`, `commentNodeID` and `sub_issue_id` are
/// global ids that can belong to any repository.
const TOOLS: &[(&str, &[&str])] = &[
    ("actions_get", &["method", "resource_id"]),
    (
        "actions_list",
        &[
            "method",
            "page",
            "perPage",
            "resource_id",
            "workflow_jobs_filter",
            "workflow_runs_filter",
        ],
    ),
    (
        "actions_run_trigger",
        &["inputs", "method", "ref", "run_id", "workflow_id"],
    ),
    (
        "add_comment_to_pending_review",
        &[
            "body",
            "line",
            "path",
            "pullNumber",
            "side",
            "startLine",
            "startSide",
            "subjectType",
        ],
    ),
    (
        "add_issue_comment",
        &["body", "comment_id", "issue_number", "reaction"],
    ),
    (
        "add_reply_to_pull_request_comment",
        &["body", "commentId", "pullNumber", "reaction"],
    ),
    ("create_branch", &["branch", "from_branch"]),
    (
        "create_or_update_file",
        &["branch", "content", "message", "path", "sha"],
    ),
    (
        "create_pull_request",
        &[
            "base",
            "body",
            "draft",
            "head",
            "maintainer_can_modify",
            "reviewers",
            "title",
        ],
    ),
    ("delete_file", &["branch", "message", "path"]),
    ("get_code_scanning_alert", &["alertNumber"]),
    ("get_commit", &["detail", "page", "perPage", "sha"]),
    ("get_dependabot_alert", &["alertNumber"]),
    ("get_discussion", &["discussionNumber"]),
    (
        "get_discussion_comments",
        &["after", "discussionNumber", "includeReplies", "perPage"],
    ),
    ("get_file_contents", &["fields", "path", "ref", "sha"]),
    (
        "get_job_logs",
        &[
            "failed_only",
            "job_id",
            "return_content",
            "run_id",
            "tail_lines",
        ],
    ),
    ("get_label", &["name"]),
    ("get_latest_release", &[]),
    ("get_release_by_tag", &["tag"]),
    (
        "get_repository_tree",
        &["path_filter", "recursive", "tree_sha"],
    ),
    ("get_secret_scanning_alert", &["alertNumber", "hide_secret"]),
    ("get_tag", &["tag"]),
    ("issue_read", &["issue_number", "method", "page", "perPage"]),
    (
        "issue_write",
        &[
            "assignees",
            "body",
            "duplicate_of",
            "issue_number",
            "labels",
            "method",
            "milestone",
            "state",
            "state_reason",
            "title",
            "type",
        ],
    ),
    (
        "label_write",
        &["color", "description", "method", "name", "new_name"],
    ),
    ("list_branches", &["page", "perPage"]),
    (
        "list_code_scanning_alerts",
        &["page", "perPage", "ref", "severity", "state", "tool_name"],
    ),
    (
        "list_commits",
        &[
            "author", "fields", "page", "path", "perPage", "sha", "since", "until",
        ],
    ),
    (
        "list_dependabot_alerts",
        &["after", "perPage", "severity", "state"],
    ),
    ("list_discussion_categories", &[]),
    (
        "list_discussions",
        &["after", "category", "direction", "orderBy", "perPage"],
    ),
    (
        "list_issues",
        &[
            "after",
            "direction",
            "fields",
            "labels",
            "orderBy",
            "perPage",
            "since",
            "state",
        ],
    ),
    ("list_label", &["after", "perPage"]),
    (
        "list_pull_requests",
        &[
            "base",
            "direction",
            "fields",
            "head",
            "page",
            "perPage",
            "sort",
            "state",
        ],
    ),
    ("list_releases", &["fields", "page", "perPage"]),
    (
        "list_repository_collaborators",
        &["affiliation", "page", "perPage"],
    ),
    (
        "list_secret_scanning_alerts",
        &[
            "hide_secret",
            "page",
            "perPage",
            "resolution",
            "secret_type",
            "state",
        ],
    ),
    ("list_tags", &["page", "perPage"]),
    (
        "merge_pull_request",
        &[
            "commit_message",
            "commit_title",
            "expectedHeadSha",
            "merge_method",
            "pullNumber",
        ],
    ),
    (
        "pull_request_read",
        &["after", "method", "page", "perPage", "pullNumber"],
    ),
    (
        "pull_request_review_write",
        &["body", "commitID", "event", "method", "pullNumber"],
    ),
    ("push_files", &["branch", "files", "message"]),
    ("request_copilot_review", &["pullNumber"]),
    ("update_issue_comment", &["body", "comment_id"]),
    (
        "update_pull_request",
        &[
            "base",
            "body",
            "draft",
            "maintainer_can_modify",
            "pullNumber",
            "reviewers",
            "state",
            "title",
        ],
    ),
    (
        "update_pull_request_branch",
        &["expectedHeadSha", "pullNumber"],
    ),
];

/// Free text, sent as content and never as part of an address.
const TEXT: &[&str] = &[
    "body",
    "commit_message",
    "commit_title",
    "content",
    "description",
    "files",
    "inputs",
    "message",
    "title",
];

/// The repository a call stays in, or why it cannot be let through.
fn one_repository<'a>(tool: &str, arguments: &'a Value) -> Result<(&'a str, &'a str), String> {
    let known = TOOLS
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, arguments)| *arguments)
        .ok_or("it does not stay inside one repository")?;
    let given = arguments.as_object().ok_or("it names no repository")?;
    for (name, value) in given {
        if name == "owner" || name == "repo" {
            continue;
        }
        if !known.contains(&name.as_str()) {
            return Err(format!(
                "its argument {} may point outside the repository",
                sanitize_line(name, 60)
            ));
        }
        if !TEXT.contains(&name.as_str()) && leads_out(value) {
            return Err(format!("the value of {name} is not allowed"));
        }
    }
    // `someone:branch` takes the code of a copy that belongs to someone else.
    if tool == "create_pull_request"
        && ["head", "base"]
            .iter()
            .any(|n| given.get(*n).is_some_and(|v| v.to_string().contains(':')))
    {
        return Err("only branches of the repository itself can be proposed".into());
    }
    match (
        given.get("owner").and_then(Value::as_str),
        given.get("repo").and_then(Value::as_str),
    ) {
        (Some(owner), Some(repo)) => Ok((owner, repo)),
        _ => Err("it names no repository".into()),
    }
}

/// Whether a value could change the address it becomes a part of.
fn leads_out(value: &Value) -> bool {
    match value {
        Value::String(s) => {
            s.contains("..")
                || s.chars()
                    .any(|c| c.is_control() || matches!(c, '?' | '#' | '%' | '\\'))
        }
        Value::Array(items) => items.iter().any(leads_out),
        Value::Object(fields) => fields
            .iter()
            .any(|(k, v)| leads_out(&Value::String(k.clone())) || leads_out(v)),
        _ => false,
    }
}

/// Asked by [`aai_mcp::McpManager`] before every tool call.
pub(crate) struct GithubGate {
    pub(crate) db: Db,
    pub(crate) git: GitService,
    pub(crate) org: OrgService,
    pub(crate) tasks: TaskService,
}

impl GithubGate {
    /// The server's credential is the connected account's.
    async fn uses_account(&self, server: &McpServer) -> CoreResult<bool> {
        let all: BTreeMap<String, AppConnection> = self
            .db
            .settings()
            .get(SETTING_APP_CONNECTIONS)
            .await?
            .unwrap_or_default();
        let Some(record) = all.get(GITHUB_APP).filter(|r| r.git_account.is_some()) else {
            return Ok(false);
        };
        // Also another server that was pointed at the same stored token.
        Ok(record.server_id == server.id
            || server
                .transport
                .secret_refs()
                .iter()
                .any(|r| record.secret_refs.iter().any(|s| s == r.as_str())))
    }

    /// The company that owns a repository: through its project, or the only
    /// company. The same answer as [`crate::AppCore::repo_company`].
    async fn company_of(&self, repo: &ConnectedRepo) -> CoreResult<Option<CompanyId>> {
        if let Some(project) = repo.project_id {
            return Ok(Some(self.tasks.get_project(project).await?.company));
        }
        let companies = self.org.list_companies().await?;
        Ok(match companies.as_slice() {
            [only] => Some(only.id),
            _ => None,
        })
    }

    /// Whether `owner/name` on github.com is connected to `company`.
    async fn connected_to(&self, company: &str, owner: &str, name: &str) -> CoreResult<bool> {
        let accounts = self.git.list_accounts().await?;
        for repo in self.git.list_repositories().await? {
            // GitHub ignores case in names. Anything else must match as it is.
            if !repo.owner.eq_ignore_ascii_case(owner) || !repo.name.eq_ignore_ascii_case(name) {
                continue;
            }
            // The same name on another server is another repository.
            let on_github = accounts.iter().any(|a| {
                Some(a.id) == repo.account_id
                    && a.provider == ProviderKind::GitHub
                    && a.base_url.is_none()
            });
            if on_github
                && self
                    .company_of(&repo)
                    .await?
                    .is_some_and(|c| c.to_string() == company)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[async_trait]
impl CallGate for GithubGate {
    async fn check(
        &self,
        server: &McpServer,
        scope: &CallScope,
        tool: &str,
        arguments: &Value,
    ) -> McpResult<()> {
        // What cannot be read is refused, not waved through.
        let unreadable = |e: aai_core::CoreError| {
            McpError::ScopeDenied(format!("the repositories could not be checked: {e}"))
        };
        if !self.uses_account(server).await.map_err(unreadable)? {
            return Ok(());
        }
        let (owner, repo) = one_repository(tool, arguments).map_err(|why| {
            McpError::ScopeDenied(format!(
                "{} is refused: {why}. With the owner's connected GitHub account, tools work only in repositories connected to your company.",
                sanitize_line(tool, 100)
            ))
        })?;
        let allowed = match &scope.company_id {
            Some(company) => self
                .connected_to(company, owner, repo)
                .await
                .map_err(unreadable)?,
            None => false,
        };
        if allowed {
            return Ok(());
        }
        // The same answer whether it is another company's or does not exist.
        Err(McpError::ScopeDenied(format!(
            "{}/{} is not a repository connected to your company",
            sanitize_line(owner, 100),
            sanitize_line(repo, 100)
        )))
    }
}

#[cfg(test)]
#[path = "github_gate_tests.rs"]
mod tests;
