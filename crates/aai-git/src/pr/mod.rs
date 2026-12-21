//! Pull-request modes, naming templates, merge readiness and traceability.

mod proposals;
mod readiness;
mod trace;

pub use proposals::{NewProposal, Proposal, ProposalFile, ProposalState, ProposalStore};
pub use readiness::{MergeInputs, MergeReadiness, merge_readiness};
pub use trace::{BranchLink, TracePrState, TraceRecord, TraceStore};

use crate::error::{GitError, GitResult};
use aai_core::id::{EmployeeId, TaskId};
use serde::{Deserialize, Serialize};

/// How far automation goes for a connected repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrMode {
    /// Push the branch and prepare a PR description, then wait for a human to open the PR.
    #[default]
    Manual,
    /// Open the pull request automatically; a human merges.
    AutoPr,
    /// Open the pull request and merge it once every requirement in
    /// [`MergeReadiness`] holds. Never bypasses checks, reviews or protections.
    AutoMerge,
}

impl PrMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::AutoPr => "auto_pr",
            Self::AutoMerge => "auto_merge",
        }
    }
}

/// Naming templates. Variables are written `{name}`:
///
/// | variable          | value                                             |
/// |-------------------|---------------------------------------------------|
/// | `{task_id}`       | full task id (empty when there is no task)        |
/// | `{task_short}`    | last 8 hex digits of the task id                  |
/// | `{title}`         | task title                                        |
/// | `{slug}`          | title as a branch-safe slug (max 40 chars)        |
/// | `{employee}`      | employee display name                             |
/// | `{employee_slug}` | employee name as a slug                           |
/// | `{employee_id}`   | full employee id                                  |
/// | `{issue}`         | issue number (empty when none)                    |
/// | `{closes}`        | `Closes #<n>` when there is an issue, else empty  |
/// | `{summary}`       | summary of the change                             |
///
/// `{{` and `}}` produce literal braces. Unknown variables are an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Templates {
    pub branch: String,
    pub commit_message: String,
    pub pr_title: String,
    pub pr_body: String,
}

impl Default for Templates {
    fn default() -> Self {
        Self {
            branch: "aai/{employee_slug}/{task_short}-{slug}".into(),
            commit_message: "{title}\n\nTask: {task_id}\nEmployee: {employee}".into(),
            pr_title: "{title}".into(),
            pr_body: "## Summary\n\n{summary}\n\n## Traceability\n\n- Task: `{task_id}`\n- Prepared by AI employee: {employee}\n\n{closes}".into(),
        }
    }
}

/// Values available to templates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateVars {
    pub task_id: Option<TaskId>,
    pub title: String,
    pub employee: String,
    pub employee_id: Option<EmployeeId>,
    pub issue_number: Option<u64>,
    pub summary: String,
}

impl TemplateVars {
    fn lookup(&self, name: &str) -> Option<String> {
        Some(match name {
            "task_id" => self.task_id.map(|t| t.to_string()).unwrap_or_default(),
            "task_short" => self
                .task_id
                .map(|t| {
                    let s = t.0.simple().to_string();
                    s[s.len() - 8..].to_string()
                })
                .unwrap_or_default(),
            "title" => self.title.clone(),
            "slug" => slugify(&self.title, 40),
            "employee" => self.employee.clone(),
            "employee_slug" => slugify(&self.employee, 30),
            "employee_id" => self.employee_id.map(|e| e.to_string()).unwrap_or_default(),
            "issue" => self.issue_number.map(|n| n.to_string()).unwrap_or_default(),
            "closes" => self
                .issue_number
                .map(|n| format!("Closes #{n}"))
                .unwrap_or_default(),
            "summary" => self.summary.clone(),
            _ => return None,
        })
    }
}

/// Lowercase ASCII slug: letters and digits kept, everything else becomes a
/// single `-`, trimmed, at most `max` characters.
pub fn slugify(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= max {
            break;
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Substitute variables in one pass. Substituted values are never re-scanned,
/// so a title containing `{summary}` stays literal.
pub fn render(template: &str, vars: &TemplateVars) -> GitResult<String> {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut name = String::new();
                let mut closed = false;
                for n in chars.by_ref() {
                    if n == '}' {
                        closed = true;
                        break;
                    }
                    name.push(n);
                }
                if !closed {
                    return Err(GitError::invalid(format!(
                        "unterminated variable in template: {{{name}"
                    )));
                }
                let value = vars.lookup(name.trim()).ok_or_else(|| {
                    GitError::invalid(format!("unknown template variable {{{name}}}"))
                })?;
                out.push_str(&value);
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

/// Make a rendered string a valid, conservative branch name: each `/`-separated
/// segment keeps `[A-Za-z0-9._-]`, empty segments are dropped, and constructs
/// git rejects (`..`, leading `-` or `.`, trailing `.lock`/`.`) are removed.
pub fn sanitize_branch(raw: &str) -> GitResult<String> {
    let mut segments = Vec::new();
    for seg in raw.split('/') {
        let mut s = String::new();
        for c in seg.chars() {
            if c.is_ascii_alphanumeric()
                || matches!(c, '_' | '-')
                || (c == '.' && !s.ends_with('.'))
            {
                s.push(c);
            } else if !s.ends_with('-') {
                s.push('-');
            }
        }
        let mut s = s.trim_matches(['-', '.']).to_string();
        while let Some(stripped) = s.strip_suffix(".lock") {
            s = stripped.trim_end_matches(['-', '.']).to_string();
        }
        if !s.is_empty() {
            segments.push(s);
        }
    }
    let name = segments.join("/");
    if name.is_empty() || name == "HEAD" {
        return Err(GitError::invalid(format!(
            "template produced an unusable branch name from {raw:?}"
        )));
    }
    Ok(crate::error::truncate(&name, 200)
        .trim_end_matches(['…', '/', '-', '.'])
        .to_string())
}

impl Templates {
    pub fn branch_name(&self, vars: &TemplateVars) -> GitResult<String> {
        sanitize_branch(&render(&self.branch, vars)?)
    }

    pub fn commit_message(&self, vars: &TemplateVars) -> GitResult<String> {
        Ok(render(&self.commit_message, vars)?.trim().to_string())
    }

    pub fn pr_title(&self, vars: &TemplateVars) -> GitResult<String> {
        let title = render(&self.pr_title, vars)?;
        Ok(title.lines().next().unwrap_or_default().trim().to_string())
    }

    pub fn pr_body(&self, vars: &TemplateVars) -> GitResult<String> {
        Ok(render(&self.pr_body, vars)?.trim().to_string())
    }

    /// Check that every template only uses known variables.
    pub fn validate(&self) -> GitResult<()> {
        let vars = TemplateVars::default();
        for t in [
            &self.branch,
            &self.commit_message,
            &self.pr_title,
            &self.pr_body,
        ] {
            render(t, &vars)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> TemplateVars {
        TemplateVars {
            task_id: Some("0195d2c8-7a3b-7c4d-8e9f-0123456789ab".parse().unwrap()),
            title: "Fix: login fails on Safari (iOS 18)!".into(),
            employee: "Ada Lovelace".into(),
            employee_id: None,
            issue_number: Some(42),
            summary: "Handles the missing cookie.".into(),
        }
    }

    #[test]
    fn default_templates_render() {
        let t = Templates::default();
        t.validate().unwrap();
        assert_eq!(
            t.branch_name(&vars()).unwrap(),
            "aai/ada-lovelace/456789ab-fix-login-fails-on-safari-ios-18"
        );
        assert_eq!(
            t.commit_message(&vars()).unwrap(),
            "Fix: login fails on Safari (iOS 18)!\n\nTask: 0195d2c8-7a3b-7c4d-8e9f-0123456789ab\nEmployee: Ada Lovelace"
        );
        assert_eq!(
            t.pr_title(&vars()).unwrap(),
            "Fix: login fails on Safari (iOS 18)!"
        );
        let body = t.pr_body(&vars()).unwrap();
        assert!(body.contains("Handles the missing cookie.") && body.ends_with("Closes #42"));
    }

    #[test]
    fn substituted_values_are_not_rescanned_and_braces_escape() {
        let v = TemplateVars {
            title: "{summary} {nope}".into(),
            summary: "S".into(),
            ..TemplateVars::default()
        };
        assert_eq!(
            render("{title} | {{literal}} | {summary}", &v).unwrap(),
            "{summary} {nope} | {literal} | S"
        );
    }

    #[test]
    fn unknown_or_unterminated_variables_are_errors() {
        assert!(render("{tittle}", &vars()).is_err());
        assert!(render("{title", &vars()).is_err());
        assert!(
            Templates {
                branch: "x/{unknown}".into(),
                ..Templates::default()
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn branch_names_are_sanitised() {
        assert_eq!(
            sanitize_branch("aai//Ada L/../--force x.lock").unwrap(),
            "aai/Ada-L/force-x"
        );
        assert_eq!(
            sanitize_branch("feature/naïve café").unwrap(),
            "feature/na-ve-caf"
        );
        assert!(sanitize_branch("///").is_err());
        assert!(sanitize_branch("-").is_err());
        // A hostile title cannot produce an option-looking or traversing ref.
        let v = TemplateVars {
            title: "--upload-pack=evil ../../x".into(),
            employee: "e".into(),
            ..TemplateVars::default()
        };
        let b = Templates::default().branch_name(&v).unwrap();
        assert!(
            !b.starts_with('-') && !b.contains("..") && !b.contains(' '),
            "{b}"
        );
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("  Hello,   World!  ", 40), "hello-world");
        assert_eq!(slugify("abcdefghij", 4), "abcd");
        assert_eq!(slugify("!!!", 10), "");
    }
}
