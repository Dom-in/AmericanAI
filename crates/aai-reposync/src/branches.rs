//! Agent branch names, ownership rules and stale-branch records. Pure; the
//! service applies them against git and the database.

use crate::error::{SyncError, SyncResult};
use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepoPolicy;
use aai_git::policy::check_push;
use aai_git::pr::{sanitize_branch, slugify};
use serde::{Deserialize, Serialize};

/// Longest branch name an agent may create.
pub const MAX_BRANCH_LEN: usize = 100;
/// Variables a branch pattern may use.
pub const PATTERN_VARS: [&str; 3] = ["employee", "task-slug", "task-id"];

/// A name git accepts and this crate would itself produce: no option-like,
/// traversing or empty segments, no spaces or control characters.
pub fn is_git_safe(name: &str) -> bool {
    name.len() <= 255 && sanitize_branch(name).is_ok_and(|s| s == name)
}

/// What a new branch is named after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchVars {
    /// Employee display name (slugged).
    pub employee: String,
    pub task_id: TaskId,
    /// Task title (slugged).
    pub task_title: String,
}

fn lookup(name: &str, v: &BranchVars) -> Option<String> {
    Some(match name {
        "employee" => slugify(&v.employee, 30),
        "task-slug" => slugify(&v.task_title, 40),
        "task-id" => {
            let s = v.task_id.0.simple().to_string();
            s[s.len() - 8..].to_string()
        }
        _ => return None,
    })
}

/// Substitute `{var}`s in one pass; unknown or unterminated variables are errors.
pub fn render_pattern(pattern: &str, vars: &BranchVars) -> SyncResult<String> {
    let mut out = String::with_capacity(pattern.len() + 32);
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after
            .find('}')
            .ok_or_else(|| SyncError::invalid(format!("unterminated variable in {pattern:?}")))?;
        let name = &after[..close];
        let value = lookup(name.trim(), vars).ok_or_else(|| {
            SyncError::invalid(format!(
                "unknown variable {{{name}}} in branch pattern; use {}",
                PATTERN_VARS.map(|v| format!("{{{v}}}")).join(", ")
            ))
        })?;
        out.push_str(&value);
        rest = &after[close + 1..];
    }
    if rest.contains('}') {
        return Err(SyncError::invalid(format!("stray '}}' in {pattern:?}")));
    }
    out.push_str(rest);
    // Empty variables (e.g. a title with no letters) must not leave "a//b".
    let joined = out
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    let name = sanitize_branch(&joined).map_err(|e| SyncError::invalid(e.to_string()))?;
    if name.len() > MAX_BRANCH_LEN {
        let cut: String = name.chars().take(MAX_BRANCH_LEN).collect();
        return Ok(cut.trim_end_matches(['-', '/', '.']).to_string());
    }
    Ok(name)
}

/// Check an owner-set pattern: known variables only, a task variable so
/// names differ per task, and a git-safe result for sample values.
pub fn validate_pattern(pattern: &str) -> SyncResult<()> {
    let p = pattern.trim();
    if p.is_empty() || p.len() > 120 {
        return Err(SyncError::invalid(
            "the branch pattern must be 1 to 120 characters",
        ));
    }
    if !p.contains("{task-slug}") && !p.contains("{task-id}") {
        return Err(SyncError::invalid(
            "the branch pattern must contain {task-slug} or {task-id} so each task gets its own branch",
        ));
    }
    let sample = BranchVars {
        employee: "Ada Lovelace".into(),
        task_id: TaskId::new(),
        task_title: "Fix the login form".into(),
    };
    let rendered = render_pattern(p, &sample)?;
    let literal = p.split('{').next().unwrap_or_default();
    if !literal.is_empty() && !rendered.starts_with(literal.trim_end_matches('-')) {
        return Err(SyncError::invalid(format!(
            "the prefix {literal:?} is not git-safe (it would become {rendered:?})"
        )));
    }
    Ok(())
}

/// Whether `branch` is protected by the repository policy (fail closed on
/// an invalid policy), independent of whether direct pushes are allowed.
pub fn is_protected(policy: &RepoPolicy, branch: &str) -> bool {
    let mut probe = policy.clone();
    probe.allow_direct_push = false;
    probe.allow_force_push = true;
    !check_push(&probe, branch, false).allowed
}

/// May an employee push to `branch` for `task`?
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum BranchPermission {
    Allowed { reason: String },
    Refused { reason: String },
}

impl BranchPermission {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed { .. })
    }
}

/// Facts about a branch the permission rule needs.
#[derive(Debug, Clone, Default)]
pub struct BranchFacts {
    pub is_work_branch: bool,
    pub is_default_branch: bool,
    pub is_protected: bool,
    /// The owner assigned the branch to this task.
    pub assigned_to_task: bool,
    /// The owner assigned the branch to another task.
    pub assigned_elsewhere: Option<TaskId>,
    /// A managed worktree of this employee created the branch.
    pub created_by_employee: bool,
}

/// The rule: never the work branch, the default branch or a protected one;
/// otherwise an owner assignment to this task, or (when agents may create
/// branches) a branch this employee created.
pub fn branch_permission(
    facts: &BranchFacts,
    allow_new_branches: bool,
    employee: EmployeeId,
) -> BranchPermission {
    let refuse = |r: &str| BranchPermission::Refused { reason: r.into() };
    if facts.is_work_branch {
        return refuse("agents never push to the work branch; open a pull request into it");
    }
    if facts.is_default_branch {
        return refuse("agents never push to the default branch");
    }
    if facts.is_protected {
        return refuse("the branch is protected by the repository policy");
    }
    if let Some(t) = facts.assigned_elsewhere {
        return refuse(&format!("the owner assigned this branch to task {t}"));
    }
    if facts.assigned_to_task {
        return BranchPermission::Allowed {
            reason: "the owner assigned this branch to the task".into(),
        };
    }
    if facts.created_by_employee && allow_new_branches {
        return BranchPermission::Allowed {
            reason: format!("created by employee {employee} for its task"),
        };
    }
    if allow_new_branches {
        refuse("the branch was not created by this employee; create a new branch for the task")
    } else {
        refuse(
            "agents may not create branches here; the owner must assign an existing branch to the task",
        )
    }
}

/// An agent branch whose PR was merged or closed and which still exists.
/// Listed for cleanup; deleting it needs the owner's approval and is never
/// automatic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleBranch {
    pub branch: String,
    pub pr_number: Option<u64>,
    /// `merged` or `closed`.
    pub pr_state: String,
    pub employee_id: Option<EmployeeId>,
    pub on_remote: bool,
    pub local: bool,
    pub has_active_worktree: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(title: &str) -> BranchVars {
        BranchVars {
            employee: "Ada Lovelace".into(),
            task_id: "0195d2c8-7a3b-7c4d-8e9f-0123456789ab".parse().unwrap(),
            task_title: title.into(),
        }
    }

    #[test]
    fn default_pattern_and_prefixes_render() {
        let v = vars("Fix: login fails on Safari!");
        assert_eq!(
            render_pattern(crate::model::DEFAULT_BRANCH_PATTERN, &v).unwrap(),
            "ai/ada-lovelace/fix-login-fails-on-safari"
        );
        assert_eq!(
            render_pattern("dom/{task-id}-{task-slug}", &v).unwrap(),
            "dom/456789ab-fix-login-fails-on-safari"
        );
        // A title with nothing sluggable leaves no empty segment.
        assert_eq!(
            render_pattern("ai/{task-slug}/{task-id}", &vars("!!!")).unwrap(),
            "ai/456789ab"
        );
    }

    #[test]
    fn patterns_are_validated() {
        validate_pattern("ai/{employee}/{task-slug}").unwrap();
        validate_pattern("dom/{task-slug}").unwrap();
        assert!(
            validate_pattern("ai/{employee}").is_err(),
            "needs a task variable"
        );
        assert!(validate_pattern("ai/{nope}/{task-slug}").is_err());
        assert!(validate_pattern("ai/{task-slug").is_err());
        assert!(validate_pattern("-x/../{task-slug}").is_err());
        assert!(validate_pattern("").is_err());
    }

    #[test]
    fn hostile_titles_cannot_make_unsafe_names() {
        let n = render_pattern("ai/{task-slug}", &vars("--upload-pack=evil ../../x")).unwrap();
        assert!(
            is_git_safe(&n) && !n.contains("..") && !n.starts_with('-'),
            "{n}"
        );
        let long = "word ".repeat(80);
        assert!(
            render_pattern("ai/{employee}/{task-slug}/{task-id}", &vars(&long))
                .unwrap()
                .len()
                <= MAX_BRANCH_LEN
        );
    }

    #[test]
    fn permission_rule() {
        let e = EmployeeId::new();
        let mine = BranchFacts {
            created_by_employee: true,
            ..Default::default()
        };
        assert!(branch_permission(&mine, true, e).is_allowed());
        assert!(!branch_permission(&mine, false, e).is_allowed());
        let assigned = BranchFacts {
            assigned_to_task: true,
            ..Default::default()
        };
        assert!(branch_permission(&assigned, false, e).is_allowed());
        let work = BranchFacts {
            is_work_branch: true,
            assigned_to_task: true,
            ..Default::default()
        };
        assert!(!branch_permission(&work, true, e).is_allowed());
        let prot = BranchFacts {
            is_protected: true,
            created_by_employee: true,
            ..Default::default()
        };
        assert!(!branch_permission(&prot, true, e).is_allowed());
        assert!(!branch_permission(&BranchFacts::default(), true, e).is_allowed());
    }

    #[test]
    fn protection_ignores_direct_push_permission() {
        let p = RepoPolicy {
            allow_direct_push: true,
            protected_branches: vec!["main".into(), "dev/**".into()],
            ..RepoPolicy::default()
        };
        assert!(is_protected(&p, "main"));
        assert!(is_protected(&p, "dev/next"));
        assert!(!is_protected(&p, "ai/x/y"));
    }
}
