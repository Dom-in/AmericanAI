//! `git.*` over [`GitService`] and [`WorktreeManager`].
//!
//! The model never names a filesystem path or a repository location. The
//! repository is one connected (in `aai-git`) to the project of the run's
//! task, chosen by name only among those; the working directory is the
//! employee's own registered worktree for that task and repository. Commit,
//! push and pull request go through [`GitService`], which enforces the
//! repository policy; refusals come back as the list of findings. Pushing
//! never forces. Merging is not a tool.
//!
//! Worktrees live under the `WorktreeManager`'s managed root. For employees to
//! edit worktree files with the `fs.*` tools, the application must place that
//! root inside the company workspace; the tools report the worktree path
//! relative to the workspace when it is.

use crate::common::{
    Org, RunInfo, assessment, cut, describe, git_error, one_line, opt_bool, opt_str, opt_u64,
    str_arg, str_list,
};
use crate::perm;
use aai_core::RiskLevel;
use aai_git::local::{DiffOptions, DiffTarget, Identity, Repo};
use aai_git::policy::{PolicyReport, Severity};
use aai_git::pr::{TemplateVars, sanitize_branch};
use aai_git::service::{PullRequestOutcome, PullRequestRequest};
use aai_git::worktree::{NewWorktree, WorktreeStatus};
use aai_git::{ConnectedRepo, GitService, ManagedWorktree, WorktreeManager};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, Outgoing, Tool, ToolContext, ToolDescriptor,
    ToolError, ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

/// The git services the tools need.
#[derive(Clone)]
pub struct GitTools {
    pub service: GitService,
    pub worktrees: WorktreeManager,
    /// Domain of the no-reply commit addresses (`name+<employee id>@<domain>`).
    pub commit_email_domain: String,
}

impl GitTools {
    pub fn new(service: GitService, worktrees: WorktreeManager) -> Self {
        Self {
            // A repository's first start point is read from its host.
            worktrees: worktrees.with_hosts(std::sync::Arc::new(service.clone())),
            service,
            commit_email_domain: aai_git::EMPLOYEE_EMAIL_DOMAIN.to_string(),
        }
    }
}

/// Policy findings, one per line, for the model and for error messages.
pub(crate) fn render_findings(report: &PolicyReport) -> String {
    if report.violations.is_empty() {
        return "No policy findings.".to_string();
    }
    let mut out = String::from("Policy findings:");
    for v in &report.violations {
        let rule = serde_json::to_value(v.rule)
            .ok()
            .and_then(|r| r.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{:?}", v.rule));
        let severity = match v.severity {
            Severity::Error => "BLOCKING",
            _ => "warning",
        };
        let place = match (&v.path, v.line) {
            (Some(p), Some(l)) => format!(" at {}:{l}", one_line(p, 200)),
            (Some(p), None) => format!(" at {}", one_line(p, 200)),
            _ => String::new(),
        };
        out.push_str(&format!(
            "\n- [{severity}] {rule}{place}: {}",
            one_line(&v.message, 300)
        ));
    }
    if report.requires_review {
        out.push_str("\nThe change touches sensitive files: it needs a human review before it can be merged.");
    }
    out
}

fn findings_json(report: &PolicyReport) -> Value {
    serde_json::to_value(report).unwrap_or(Value::Null)
}

/// A repository-relative path from the model: no absolute paths, no parent
/// segments, no pathspec magic, no option look-alikes.
fn checked_paths(args: &Value, key: &str) -> Result<Vec<String>, ToolError> {
    let mut out = Vec::new();
    for raw in str_list(args, key) {
        let p = raw.replace('\\', "/");
        let bad = p.starts_with('/')
            || p.starts_with(':')
            || p.starts_with('-')
            || p.chars().nth(1) == Some(':')
            || p.split('/').any(|seg| seg == "..")
            || p.contains('\0');
        if bad {
            return Err(ToolError::PathRejected {
                path: raw,
                reason: "use a path relative to the repository root, without '..', a drive or pathspec magic".into(),
            });
        }
        out.push(p);
    }
    Ok(out)
}

#[derive(Clone)]
pub(crate) struct GitShared {
    git: Arc<GitTools>,
    org: Org,
}

impl GitShared {
    pub(crate) fn new(git: GitTools, org: Org) -> Self {
        Self {
            git: Arc::new(git),
            org,
        }
    }

    /// A repository the run's task may work in, with a local clone (the
    /// same rule as for external agents).
    async fn repo(&self, run: &RunInfo, args: &Value) -> Result<ConnectedRepo, ToolError> {
        let task = run.require_task()?;
        let repos: Vec<ConnectedRepo> = self
            .git
            .service
            .repositories_for_work(run.company, task.project)
            .await
            .map_err(git_error)?
            .into_iter()
            .filter(|r| r.local_path.is_some())
            .collect();
        let repo = match opt_str(args, "repository") {
            Some(name) => repos
                .into_iter()
                .find(|r| {
                    r.full_name().eq_ignore_ascii_case(name)
                        || r.name.eq_ignore_ascii_case(name)
                        || r.id.to_string() == name
                })
                .ok_or_else(|| ToolError::NotFound {
                    entity: "repository of this task's project or company",
                    id: name.to_string(),
                }),
            None => {
                let mut repos = self
                    .git
                    .service
                    .prefer_open(repos)
                    .await
                    .map_err(git_error)?;
                match repos.len() {
                    0 => Err(ToolError::Execution(
                        "no repository with a local clone belongs to this task's project or company; \
                         a person can set one up in the app under Repositories"
                            .into(),
                    )),
                    1 => Ok(repos.remove(0)),
                    _ => Err(ToolError::InvalidArguments(format!(
                        "this task can use several repositories; pass repository as one of: {}",
                        repos
                            .iter()
                            .map(ConnectedRepo::full_name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))),
                }
            }
        }?;
        if !self
            .git
            .service
            .open_to_employees(&repo)
            .await
            .map_err(git_error)?
        {
            return Err(ToolError::PolicyDenied(format!(
                "the owner has not let employees work in {} yet; a person can allow it in the app \
                 under Repositories (\"Let employees work here\")",
                repo.full_name()
            )));
        }
        Ok(repo)
    }

    /// The employee's active worktree for the run's task in `repo`.
    async fn worktree(
        &self,
        run: &RunInfo,
        repo: &ConnectedRepo,
    ) -> Result<Option<ManagedWorktree>, ToolError> {
        let task = run.require_task()?;
        Ok(self
            .git
            .worktrees
            .for_task(task.id)
            .await
            .map_err(git_error)?
            .into_iter()
            .find(|w| {
                w.status == WorktreeStatus::Active
                    && w.employee_id == Some(run.employee.id)
                    && w.repository_id == Some(repo.id)
            }))
    }

    async fn require_worktree(
        &self,
        run: &RunInfo,
        repo: &ConnectedRepo,
    ) -> Result<ManagedWorktree, ToolError> {
        self.worktree(run, repo).await?.ok_or_else(|| {
            ToolError::Execution(format!(
                "you have no worktree for this task in {} yet; call git_branch with action=start first",
                repo.full_name()
            ))
        })
    }

    async fn work_branch(&self, repo: &ConnectedRepo) -> Result<String, ToolError> {
        self.git.service.work_branch(repo).await.map_err(git_error)
    }

    fn repo_at(&self, w: &ManagedWorktree) -> Repo {
        self.git.worktrees.repo(w)
    }

    fn identity(&self, run: &RunInfo) -> Identity {
        Identity::no_reply(
            &run.employee.name,
            &run.employee.id.to_string(),
            &self.git.commit_email_domain,
        )
    }

    /// The run's repository, worktree and current branch.
    async fn head(
        &self,
        ctx: &ToolContext,
        args: &Value,
    ) -> Result<(RunInfo, ConnectedRepo, ManagedWorktree, String), ToolError> {
        let run = self.org.run(ctx).await?;
        let repo = self.repo(&run, args).await?;
        let w = self.require_worktree(&run, &repo).await?;
        let branch = self
            .repo_at(&w)
            .current_branch()
            .await
            .map_err(git_error)?
            .ok_or_else(|| {
                ToolError::Execution(
                    "your worktree is on a detached HEAD; switch to a branch first".into(),
                )
            })?;
        Ok((run, repo, w, branch))
    }

    /// What a pull request publishes: the commits it is about and its text.
    async fn pull_request_state(
        &self,
        (run, repo, w, head): &(RunInfo, ConnectedRepo, ManagedWorktree, String),
        args: &Value,
    ) -> Result<(String, Vec<String>), ToolError> {
        // The task's title is published too.
        let vars = Self::vars(run, str_arg(args, "summary")?.trim());
        let texts = vec![
            repo.templates.pr_title(&vars).map_err(git_error)?,
            repo.templates.pr_body(&vars).map_err(git_error)?,
        ];
        let range = self
            .git
            .service
            .pull_request_range(repo, &w.path, head, opt_str(args, "base"))
            .await
            .map_err(git_error)?;
        Ok((json!([range, texts]).to_string(), texts))
    }

    /// What the repository's own rules say, for the check on outgoing secrets.
    async fn rule_kinds(
        &self,
        repo: &ConnectedRepo,
        w: &ManagedWorktree,
        branch: &str,
        base: Option<&str>,
    ) -> Result<Vec<String>, ToolError> {
        match self
            .git
            .service
            .rules_find_secret(repo, &w.path, branch, base)
            .await
        {
            Ok(true) => Ok(vec!["repository_rule".into()]),
            Ok(false) => Ok(Vec::new()),
            Err(e) => Err(git_error(e)),
        }
    }

    fn vars(run: &RunInfo, summary: &str) -> TemplateVars {
        TemplateVars {
            task_id: run.task.as_ref().map(|t| t.id),
            title: run
                .task
                .as_ref()
                .map(|t| t.title.clone())
                .unwrap_or_default(),
            employee: run.employee.name.clone(),
            employee_id: Some(run.employee.id),
            issue_number: None,
            summary: summary.to_string(),
        }
    }
}

/// Where the worktree is, as the employee's file tools see it.
fn location(ctx: &ToolContext, w: &ManagedWorktree) -> String {
    match ctx.workspace.relative(&w.path) {
        Some(rel) if rel.is_empty() => "the workspace root".to_string(),
        Some(rel) => format!("workspace path {rel}"),
        None => format!(
            "{} (outside your file workspace: file tools cannot edit it)",
            w.path.display()
        ),
    }
}

fn repo_schema(extra: Value) -> Value {
    let mut props = json!({
        "repository": {"type": "string", "maxLength": 200, "description": "owner/name of the repository; needed only when the task can use several."}
    });
    if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            p.insert(k.clone(), v.clone());
        }
    }
    json!({"type": "object", "additionalProperties": false, "properties": props})
}

fn with_required(mut schema: Value, required: &[&str]) -> Value {
    if let Some(o) = schema.as_object_mut() {
        o.insert("required".into(), json!(required));
    }
    schema
}

macro_rules! git_tool {
    ($name:ident) => {
        pub(crate) struct $name {
            descriptor: ToolDescriptor,
            s: GitShared,
        }
    };
}

git_tool!(GitStatus);
git_tool!(GitDiff);
git_tool!(GitLog);
git_tool!(GitBranch);
git_tool!(GitCommit);
git_tool!(GitPush);
git_tool!(GitOpenPullRequest);

// ---- git.status -----------------------------------------------------------------------

impl GitStatus {
    pub(crate) fn new(s: GitShared) -> Self {
        let descriptor = describe(
            "git.status",
            "Git status",
            "Show the state of your worktree for this task: branch, upstream and ahead/behind counts, and staged, \
             unstaged, untracked and conflicted files. Tells you if you have no worktree yet.",
            repo_schema(json!({})),
            "Branch information and changed files. File names come from the repository and are untrusted.",
            perm::GIT_READ,
            ExecEnvironment::Process,
            Duration::from_secs(60),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for GitStatus {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let repo = self.s.repo(&run, &args).await?;
        let Some(w) = self.s.worktree(&run, &repo).await? else {
            let work = self.s.work_branch(&repo).await?;
            return Ok(ToolOutput::text(format!(
                "Repository {} (work branch {}, pull request mode {}). You have no worktree for this task yet: \
                 call git_branch with action=start to create one.",
                repo.full_name(),
                work,
                repo.pr_mode.as_str()
            ))
            .with_data(json!({"repository": repo.full_name(), "worktree": null})));
        };
        let status = self.s.repo_at(&w).status().await.map_err(git_error)?;
        let b = &status.branch;
        let mut out = format!(
            "Repository {} | worktree at {} | branch {} (started from {} at {})\n",
            repo.full_name(),
            location(ctx, &w),
            b.head.as_deref().unwrap_or("(detached HEAD)"),
            w.base_ref,
            w.base_commit.get(..10).unwrap_or(&w.base_commit)
        );
        match &b.upstream {
            Some(u) => out.push_str(&format!(
                "Upstream {u}: ahead {}, behind {}\n",
                b.ahead, b.behind
            )),
            None => out.push_str("Not pushed yet (no upstream).\n"),
        }
        if status.is_clean() {
            out.push_str("Working tree clean.");
        }
        let mut staged = Vec::new();
        let mut unstaged = Vec::new();
        for e in &status.entries {
            let path = one_line(&e.path, 300);
            match e.kind {
                aai_git::local::EntryKind::Untracked => {
                    out.push_str(&format!("untracked: {path}\n"))
                }
                aai_git::local::EntryKind::Unmerged => out.push_str(&format!("CONFLICT: {path}\n")),
                aai_git::local::EntryKind::Ignored => {}
                _ => {
                    if e.is_staged() {
                        staged.push(format!("staged {:?}: {path}", e.index).to_lowercase());
                    }
                    if e.worktree != aai_git::local::FileState::Unmodified {
                        unstaged.push(format!("unstaged {:?}: {path}", e.worktree).to_lowercase());
                    }
                }
            }
        }
        for line in staged.iter().chain(unstaged.iter()) {
            out.push_str(line);
            out.push('\n');
        }
        Ok(ToolOutput::text(out.trim_end().to_string())
            .with_data(json!({
                "repository": repo.full_name(),
                "branch": b.head,
                "ahead": b.ahead,
                "behind": b.behind,
                "clean": status.is_clean(),
                "entries": status.entries.len(),
            }))
            .untrusted())
    }
}

// ---- git.diff -------------------------------------------------------------------------

impl GitDiff {
    pub(crate) fn new(s: GitShared) -> Self {
        let mut descriptor = describe(
            "git.diff",
            "Git diff",
            "Show changes in your worktree as a unified diff with per-file line counts. target: working (everything not \
             yet committed, default), staged (what the next commit will contain), unstaged, or branch (everything your \
             branch changed since it was started). Large diffs are cut at max_bytes; the file list is always complete. \
             Untracked files appear in git_status, not here, until staged.",
            repo_schema(json!({
                "target": {"type": "string", "enum": ["working", "staged", "unstaged", "branch"]},
                "paths": {"type": "array", "maxItems": 50, "items": {"type": "string", "minLength": 1, "maxLength": 500}, "description": "Only these repository-relative paths."},
                "stat_only": {"type": "boolean", "description": "Only the file list with line counts."},
                "context_lines": {"type": "integer", "minimum": 0, "maximum": 10, "description": "Default 3."},
                "max_bytes": {"type": "integer", "minimum": 1000, "maximum": 200000, "description": "Patch size cap (default 60000)."}
            })),
            "Per-file stats and the patch. Repository content is untrusted.",
            perm::GIT_READ,
            ExecEnvironment::Process,
            Duration::from_secs(60),
            RiskLevel::Low,
            Effect::Read,
        );
        descriptor.limits.max_output_bytes = 210 * 1024;
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for GitDiff {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let repo = self.s.repo(&run, &args).await?;
        let w = self.s.require_worktree(&run, &repo).await?;
        let target = match opt_str(&args, "target").unwrap_or("working") {
            "working" => DiffTarget::Against("HEAD".into()),
            "staged" => DiffTarget::Staged,
            "unstaged" => DiffTarget::WorkingTree,
            "branch" => DiffTarget::MergeBase {
                base: w.base_commit.clone(),
                head: "HEAD".into(),
            },
            other => {
                return Err(ToolError::InvalidArguments(format!(
                    "unknown target {other:?}"
                )));
            }
        };
        let opts = DiffOptions {
            max_patch_bytes: opt_u64(&args, "max_bytes")
                .unwrap_or(60_000)
                .clamp(1000, 200_000) as usize,
            context_lines: opt_u64(&args, "context_lines").unwrap_or(3).min(10) as u32,
            paths: checked_paths(&args, "paths")?,
            stat_only: opt_bool(&args, "stat_only", false),
        };
        let diff = self
            .s
            .repo_at(&w)
            .diff(&target, &opts)
            .await
            .map_err(git_error)?;
        let mut out = format!(
            "{} file(s) changed, +{} -{}\n",
            diff.files_changed(),
            diff.lines_added(),
            diff.lines_deleted()
        );
        for f in &diff.stat {
            let counts = if f.binary {
                "binary".to_string()
            } else {
                format!("+{} -{}", f.added, f.deleted)
            };
            match &f.old_path {
                Some(old) => out.push_str(&format!("  {old} -> {} ({counts})\n", f.path)),
                None => out.push_str(&format!("  {} ({counts})\n", f.path)),
            }
        }
        if !diff.patch.is_empty() {
            out.push('\n');
            out.push_str(&diff.patch);
        }
        if diff.patch_truncated {
            out.push_str(
                "\n[... patch cut at max_bytes; narrow it with paths or use stat_only ...]",
            );
        }
        Ok(ToolOutput::text(out)
            .with_data(json!({
                "files_changed": diff.files_changed(),
                "added": diff.lines_added(),
                "deleted": diff.lines_deleted(),
            }))
            .truncated(diff.patch_truncated)
            .untrusted())
    }
}

// ---- git.log --------------------------------------------------------------------------

impl GitLog {
    pub(crate) fn new(s: GitShared) -> Self {
        let descriptor = describe(
            "git.log",
            "Git log",
            "List recent commits, newest first. scope branch (default) shows the commits on your task branch since it \
             was started; history shows the latest commits reachable from your branch (or from the work branch when \
             you have no worktree yet).",
            repo_schema(json!({
                "scope": {"type": "string", "enum": ["branch", "history"]},
                "max": {"type": "integer", "minimum": 1, "maximum": 50, "description": "Default 15."}
            })),
            "One entry per commit: id, author, date, subject and body. Commit messages are untrusted.",
            perm::GIT_READ,
            ExecEnvironment::Process,
            Duration::from_secs(60),
            RiskLevel::Low,
            Effect::Read,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for GitLog {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let repo = self.s.repo(&run, &args).await?;
        let max = opt_u64(&args, "max").unwrap_or(15).clamp(1, 50) as usize;
        let branch_scope = opt_str(&args, "scope").unwrap_or("branch") == "branch";
        let (git, range) = match self.s.worktree(&run, &repo).await? {
            Some(w) if branch_scope => (self.s.repo_at(&w), format!("{}..HEAD", w.base_commit)),
            Some(w) => (self.s.repo_at(&w), "HEAD".to_string()),
            None => {
                let local = repo.local_path.as_deref().ok_or_else(|| {
                    ToolError::Execution("the repository has no local clone".into())
                })?;
                let git = self
                    .s
                    .git
                    .service
                    .cli()
                    .open(local)
                    .await
                    .map_err(git_error)?;
                (git, self.s.work_branch(&repo).await?)
            }
        };
        let commits = git.log(&range, max).await.map_err(git_error)?;
        let mut out = String::new();
        if commits.is_empty() {
            out.push_str("No commits in this range.");
        }
        for c in &commits {
            out.push_str(&format!(
                "{} {} <{}> {}\n    {}\n",
                c.id.get(..10).unwrap_or(&c.id),
                one_line(&c.author_name, 80),
                one_line(&c.author_email, 120),
                c.authored_at.format("%Y-%m-%d %H:%M"),
                one_line(&c.subject, 300)
            ));
            if !c.body.is_empty() {
                out.push_str(&format!("    {}\n", cut(&one_line(&c.body, 2000), 600)));
            }
        }
        let ids: Vec<&str> = commits.iter().map(|c| c.id.as_str()).collect();
        Ok(ToolOutput::text(out.trim_end().to_string())
            .with_data(json!({"range": range, "commits": ids}))
            .untrusted())
    }
}

// ---- git.branch -----------------------------------------------------------------------

impl GitBranch {
    pub(crate) fn new(s: GitShared) -> Self {
        let descriptor = describe(
            "git.branch",
            "Git branch",
            "Manage your own working copy for this task. action=start creates your isolated worktree on a new task \
             branch (named from the repository's template unless you give name) and tells you where it is. action=create \
             makes a new branch from your current commit and switches to it; action=switch switches your worktree to \
             another of your branches. The default branch, protected branches and branches of other employees' worktrees \
             are off limits.",
            with_required(
                repo_schema(json!({
                    "action": {"type": "string", "enum": ["start", "create", "switch"]},
                    "name": {"type": "string", "minLength": 1, "maxLength": 120, "description": "Branch name (required for create and switch)."}
                })),
                &["action"],
            ),
            "The branch and where the worktree is.",
            perm::GIT_WRITE,
            ExecEnvironment::Process,
            Duration::from_secs(120),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor, s }
    }

    /// Refuse branch names an employee must not work on directly.
    async fn check_target(
        &self,
        repo: &ConnectedRepo,
        own: &ManagedWorktree,
        name: &str,
    ) -> Result<(), ToolError> {
        let work = self.s.work_branch(repo).await?;
        if name == work || name == repo.default_branch || repo.policy.is_protected(name) {
            return Err(ToolError::PolicyDenied(format!(
                "branch {name:?} is the work branch, the default branch or a protected one; work on a task branch and open a pull request"
            )));
        }
        let others = self
            .s
            .git
            .worktrees
            .list(&own.repo_root)
            .await
            .map_err(git_error)?;
        if others.iter().any(|w| w.id != own.id && w.branch == name) {
            return Err(ToolError::PolicyDenied(format!(
                "branch {name:?} belongs to another worktree (another employee or task)"
            )));
        }
        Ok(())
    }
}

#[async_trait]
impl Tool for GitBranch {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(
            RiskLevel::Medium,
            format!(
                "git branch {} {}",
                opt_str(args, "action").unwrap_or(""),
                one_line(opt_str(args, "name").unwrap_or(""), 80)
            ),
        ))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let repo = self.s.repo(&run, &args).await?;
        let action = str_arg(&args, "action")?;
        let name = opt_str(&args, "name")
            .map(|n| sanitize_branch(n).map_err(git_error))
            .transpose()?;
        if action == "start" {
            if let Some(w) = self.s.worktree(&run, &repo).await? {
                return Ok(ToolOutput::text(format!(
                    "You already have a worktree for this task: branch {} at {}.",
                    w.branch,
                    location(ctx, &w)
                ))
                .with_data(json!({"branch": w.branch, "created": false})));
            }
            let vars = GitShared::vars(&run, "");
            let branch = match name {
                Some(n) => n,
                None => repo.templates.branch_name(&vars).map_err(git_error)?,
            };
            let work = self.s.work_branch(&repo).await?;
            if branch == work || branch == repo.default_branch || repo.policy.is_protected(&branch)
            {
                return Err(ToolError::PolicyDenied(format!(
                    "branch {branch:?} is the work branch, the default branch or a protected one"
                )));
            }
            let local = repo
                .local_path
                .clone()
                .ok_or_else(|| ToolError::Execution("the repository has no local clone".into()))?;
            let w = self
                .s
                .git
                .worktrees
                .create(NewWorktree {
                    repo_root: local,
                    repository_id: Some(repo.id),
                    base_ref: work,
                    vars,
                    branch: Some(branch),
                })
                .await
                .map_err(git_error)?;
            // A folder that was cleaned up is made again from its kept branch.
            let text = if w.updated_at > w.created_at {
                format!(
                    "Your worktree for this task was cleaned up earlier and is back on its branch {} at {}, with the commits already made there. Look at git_log before you go on.",
                    w.branch,
                    location(ctx, &w)
                )
            } else {
                format!(
                    "Created your worktree for this task on new branch {} (from {}) at {}. Edit files there, then git_commit.",
                    w.branch,
                    w.base_ref,
                    location(ctx, &w)
                )
            };
            return Ok(ToolOutput::text(text)
                .with_data(json!({"branch": w.branch, "created": true}))
                .with_files_modified(Vec::new()));
        }

        let w = self.s.require_worktree(&run, &repo).await?;
        let name = name.ok_or_else(|| {
            ToolError::InvalidArguments(format!("action={action} needs a branch name"))
        })?;
        self.check_target(&repo, &w, &name).await?;
        let git = self.s.repo_at(&w);
        match action {
            "create" => git
                .create_and_switch(&name, None)
                .await
                .map_err(git_error)?,
            "switch" => {
                if !git.branch_exists(&name).await.map_err(git_error)? {
                    return Err(ToolError::NotFound {
                        entity: "branch",
                        id: name,
                    });
                }
                git.switch(&name).await.map_err(git_error)?
            }
            other => {
                return Err(ToolError::InvalidArguments(format!(
                    "unknown action {other:?}"
                )));
            }
        }
        Ok(
            ToolOutput::text(format!("Your worktree is now on branch {name}."))
                .with_data(json!({"branch": name})),
        )
    }
}

// ---- git.commit -----------------------------------------------------------------------

impl GitCommit {
    pub(crate) fn new(s: GitShared) -> Self {
        let descriptor = describe(
            "git.commit",
            "Git commit",
            "Commit changes in your worktree under your own name. Stage what to commit with paths (repository-relative) \
             or all=true (every change, including new and deleted files); with neither, what is already staged is \
             committed. The repository policy is checked first (protected branches, blocked paths, secrets, size limits, \
             ...): if it refuses, nothing is committed and you get the findings to fix.",
            with_required(
                repo_schema(json!({
                    "message": {"type": "string", "minLength": 3, "maxLength": 4000, "description": "Commit message: a short subject line, optionally a blank line and details."},
                    "paths": {"type": "array", "maxItems": 200, "items": {"type": "string", "minLength": 1, "maxLength": 500}},
                    "all": {"type": "boolean"}
                })),
                &["message"],
            ),
            "The commit id and branch, plus any policy warnings.",
            perm::GIT_WRITE,
            ExecEnvironment::Process,
            Duration::from_secs(120),
            RiskLevel::Medium,
            Effect::Write,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for GitCommit {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(
            RiskLevel::Medium,
            format!(
                "git commit: {}",
                one_line(opt_str(args, "message").unwrap_or(""), 100)
            ),
        ))
    }

    /// The message is published with the next push and cannot be changed then.
    fn sends_out(&self, _args: &Value) -> bool {
        true
    }

    async fn outgoing(&self, _: &ToolContext, _: &Value) -> Result<Outgoing, ToolError> {
        Ok(Outgoing {
            destination: Some("the history of the project".into()),
            ..Outgoing::default()
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.s.org.run(ctx).await?;
        let repo = self.s.repo(&run, &args).await?;
        let w = self.s.require_worktree(&run, &repo).await?;
        let paths = checked_paths(&args, "paths")?;
        let git = self.s.repo_at(&w);
        let all = opt_bool(&args, "all", false);
        let links = if all {
            git.add_all_inside().await
        } else {
            git.add_inside(&paths).await
        }
        .map_err(git_error)?;
        let left_out = if links.is_empty() {
            String::new()
        } else {
            format!(
                "\nLeft out, because it leads to files outside your worktree: {}.",
                links.join(", ")
            )
        };
        let result = self
            .s
            .git
            .service
            .commit(&repo, &w.path, str_arg(&args, "message")?, &self.s.identity(&run))
            .await
            .map_err(|e| match e {
                aai_git::GitError::PolicyDenied { .. } => {
                    let base = git_error(e);
                    ToolError::PolicyDenied(format!(
                        "{}\nThe staged changes are still staged. Fix the findings (git_diff target=staged shows them) and commit again.",
                        base.to_string().trim_start_matches("denied by policy: ")
                    ))
                }
                aai_git::GitError::Invalid(m)
                    if !all && paths.is_empty() && m.contains("nothing staged") =>
                {
                    ToolError::InvalidArguments(format!("{m}; pass all: true or paths{left_out}"))
                }
                other if !left_out.is_empty() => {
                    ToolError::Execution(format!("{}{left_out}", git_error(other)))
                }
                other => git_error(other),
            })?;
        let mut text = format!(
            "Committed {} on branch {} as {}.",
            result.commit.get(..10).unwrap_or(&result.commit),
            result.branch,
            run.employee.name
        );
        text.push_str(&left_out);
        if !result.report.violations.is_empty() {
            text.push('\n');
            text.push_str(&render_findings(&result.report));
        }
        Ok(ToolOutput::text(text).with_data(json!({
            "commit": result.commit,
            "branch": result.branch,
            "findings": findings_json(&result.report),
        })))
    }
}

// ---- git.push -------------------------------------------------------------------------

impl GitPush {
    pub(crate) fn new(s: GitShared) -> Self {
        let descriptor = describe(
            "git.push",
            "Git push",
            "Push your worktree's current branch to the repository's remote (origin), never forced. The repository policy \
             checks the outgoing commits first. Pushing publishes your work, so it usually needs approval.",
            repo_schema(json!({})),
            "The pushed branch and any policy warnings.",
            perm::GIT_PUSH,
            ExecEnvironment::Network,
            Duration::from_secs(180),
            RiskLevel::High,
            Effect::External,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for GitPush {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(
            RiskLevel::High,
            format!(
                "git push of the task branch{} for task {}",
                opt_str(args, "repository")
                    .map(|r| format!(" in {}", one_line(r, 80)))
                    .unwrap_or_default(),
                ctx.task_id
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "(none)".into())
            ),
        ))
    }

    async fn outgoing(&self, ctx: &ToolContext, args: &Value) -> Result<Outgoing, ToolError> {
        let (_, repo, w, branch) = self.s.head(ctx, args).await?;
        let sent = self
            .s
            .git
            .service
            .push_content(&repo, &w.path, &branch)
            .await
            .map_err(git_error)?;
        Ok(Outgoing {
            state: Some(sent.commit),
            destination: Some(repo.full_name()),
            texts: vec![sent.checked],
            exempt: vec![sent.exempt],
            kinds: self.s.rule_kinds(&repo, &w, &branch, None).await?,
            incomplete: sent.truncated,
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let (_, mut repo, w, branch) = self.s.head(ctx, &args).await?;
        let service = &self.s.git.service;
        let report = match ctx.allowed_state() {
            None => service.push(&repo, &w.path, &branch, false).await,
            Some(commit) => {
                // A person saw what was found up to this commit and allowed
                // it; the repository's rule would refuse the same again.
                repo.policy.secret_detection.enabled = false;
                service.push_commit(&repo, &w.path, &branch, commit).await
            }
        }
        .map_err(git_error)?;
        let mut text = format!("Pushed branch {branch} to origin of {}.", repo.full_name());
        if !report.violations.is_empty() {
            text.push('\n');
            text.push_str(&render_findings(&report));
        }
        Ok(ToolOutput::text(text).with_data(json!({
            "branch": branch,
            "repository": repo.full_name(),
            "findings": findings_json(&report),
        })))
    }
}

// ---- git.open_pull_request ---------------------------------------------------------------

impl GitOpenPullRequest {
    pub(crate) fn new(s: GitShared) -> Self {
        let descriptor = describe(
            "git.open_pull_request",
            "Open pull request",
            "Propose your pushed task branch for merging. Title and description come from the repository's templates \
             (task title, your summary, traceability). What happens depends on the repository's pull-request mode: in \
             manual mode the description is prepared and a human opens the pull request; otherwise it is opened on the \
             hosting service. Push first (git_push). You cannot merge; humans or the repository's merge rules do.",
            with_required(
                repo_schema(json!({
                    "summary": {"type": "string", "minLength": 10, "maxLength": 8000, "description": "What changed and why, how it was tested."},
                    "base": {"type": "string", "maxLength": 120, "description": "Target branch (default: the branch the owner chose to work on)."},
                    "draft": {"type": "boolean"},
                    "labels": {"type": "array", "maxItems": 10, "items": {"type": "string", "minLength": 1, "maxLength": 50}}
                })),
                &["summary"],
            ),
            "Whether the pull request was opened (with its URL) or prepared for a human, and the policy findings.",
            perm::GIT_PR,
            ExecEnvironment::Network,
            Duration::from_secs(180),
            RiskLevel::High,
            Effect::External,
        );
        Self { descriptor, s }
    }
}

#[async_trait]
impl Tool for GitOpenPullRequest {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn outgoing_text(&self) -> Vec<String> {
        vec!["summary".into()]
    }

    fn assess(&self, ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        Ok(assessment(
            RiskLevel::High,
            format!(
                "open pull request for task {}: {}",
                ctx.task_id
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "(none)".into()),
                one_line(opt_str(args, "summary").unwrap_or(""), 100)
            ),
        ))
    }

    async fn outgoing(&self, ctx: &ToolContext, args: &Value) -> Result<Outgoing, ToolError> {
        let at = self.s.head(ctx, args).await?;
        let (state, texts) = self.s.pull_request_state(&at, args).await?;
        let (_, repo, w, head) = at;
        Ok(Outgoing {
            state: Some(state),
            destination: Some(repo.full_name()),
            texts,
            kinds: self
                .s
                .rule_kinds(&repo, &w, &head, opt_str(args, "base"))
                .await?,
            ..Outgoing::default()
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let at = self.s.head(ctx, &args).await?;
        let allowed = match ctx.allowed_state() {
            None => false,
            Some(seen) if self.s.pull_request_state(&at, &args).await?.0 == seen => true,
            Some(_) => {
                return Err(ToolError::Execution(
                    "the branch or the task has changed since this was allowed; nothing was opened"
                        .into(),
                ));
            }
        };
        let (run, mut repo, w, head) = at;
        if allowed {
            repo.policy.secret_detection.enabled = false;
        }
        let request = PullRequestRequest {
            workdir: w.path.clone(),
            head: head.clone(),
            base: opt_str(&args, "base").map(str::to_string),
            vars: GitShared::vars(&run, str_arg(&args, "summary")?.trim()),
            draft: opt_bool(&args, "draft", false),
            labels: str_list(&args, "labels"),
            reviewers: Vec::new(),
        };
        let outcome = self
            .s
            .git
            .service
            .open_pull_request(&repo, request, None)
            .await
            .map_err(git_error)?;
        match outcome {
            PullRequestOutcome::Prepared { draft, report } => Ok(ToolOutput::text(format!(
                "Repository {} is in manual pull-request mode: the pull request was NOT opened. It is prepared for a human \
                 to open ({} -> {}).\nTitle: {}\n\n{}\n\n{}",
                repo.full_name(),
                draft.head,
                draft.base,
                draft.title,
                draft.body,
                render_findings(&report)
            ))
            .with_data(json!({
                "opened": false,
                "mode": repo.pr_mode.as_str(),
                "head": draft.head,
                "base": draft.base,
                "title": draft.title,
                "findings": findings_json(&report),
            }))),
            PullRequestOutcome::Opened {
                pull_request,
                report,
            } => Ok(ToolOutput::text(format!(
                "Opened pull request #{} ({} -> {}): {}\n{}\nRecord it on the task with task_add_link kind=pull_request.",
                pull_request.number,
                head,
                pull_request.base_ref,
                pull_request.html_url,
                render_findings(&report)
            ))
            .with_data(json!({
                "opened": true,
                "number": pull_request.number,
                "url": pull_request.html_url,
                "findings": findings_json(&report),
            }))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_paths_cannot_escape_the_repository() {
        for bad in [
            "/etc/passwd",
            "../x",
            "a/../../b",
            "C:/x",
            ":(top)x",
            "-rf",
            "c:\\x",
        ] {
            let args = json!({"paths": [bad]});
            assert!(checked_paths(&args, "paths").is_err(), "{bad}");
        }
        let ok = checked_paths(&json!({"paths": ["src/lib.rs", "a\\b.rs"]}), "paths").unwrap();
        assert_eq!(ok, vec!["src/lib.rs", "a/b.rs"]);
    }
}
