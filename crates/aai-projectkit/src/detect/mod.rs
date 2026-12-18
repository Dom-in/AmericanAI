//! Project profile detection for a checked-out repository. Reads files as
//! data (bounded, links not followed) and asks git only read-only questions.

mod contributing;
mod markdown;
mod meta;
mod toolchains;

pub use contributing::DocCommand;
pub(crate) use meta::conventional_parts;

use crate::error::{KitResult, ProjectKitError};
use crate::plan::{CheckPlan, PlanInputs, build_plan};
use crate::profile::ProjectProfile;
use crate::source::{HostOs, RepoFiles, read_repo_text};
use crate::workflow::{WorkflowReport, parse_workflow};
use serde::{Deserialize, Serialize};
use std::path::Path;

const WALK_DEPTH: usize = 8;
const WALK_ENTRIES: usize = 60_000;
const CONTRIBUTING_CAP: usize = 256 * 1024;
const WORKFLOW_CAP: usize = 512 * 1024;
const MAX_WORKFLOWS: usize = 50;
const HISTORY: usize = 50;

const CONTRIBUTING_NAMES: &[&str] = &[
    "CONTRIBUTING.md",
    ".github/CONTRIBUTING.md",
    "docs/CONTRIBUTING.md",
    "CONTRIBUTING",
    "CONTRIBUTING.txt",
];

/// What git says about the checkout (read-only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFacts {
    /// The remote's default branch: `origin/HEAD`, or the connected repository's record.
    pub remote_default_branch: Option<String>,
    /// Subjects of recent commits on HEAD, newest first.
    pub recent_subjects: Vec<String>,
    /// HEAD commit, recorded with the stored profile.
    pub head_commit: Option<String>,
    pub notes: Vec<String>,
}

/// Read `GitFacts` for the checkout at `root`. A repository with no commits
/// or no remote is not an error; what could not be read is noted.
pub async fn read_git_facts(cli: &aai_git::GitCli, root: &Path) -> KitResult<GitFacts> {
    let repo = cli.open(root).await?;
    let mut facts = GitFacts::default();
    match meta::origin_head(root) {
        Ok(b) => facts.remote_default_branch = b,
        Err(e) => facts.notes.push(format!("origin/HEAD: {e}")),
    }
    match repo.log("HEAD", HISTORY).await {
        Ok(commits) => {
            facts.head_commit = commits.first().map(|c| c.id.clone());
            facts.recent_subjects = commits.into_iter().map(|c| c.subject).collect();
        }
        Err(e) => facts
            .notes
            .push(format!("recent commits could not be read: {e}")),
    }
    Ok(facts)
}

/// A detected profile, the plan derived from it, and the parsed workflows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    pub profile: ProjectProfile,
    pub plan: CheckPlan,
    pub workflows: Vec<WorkflowReport>,
}

/// Detect the profile and the check plan of the checkout at `root`.
pub fn detect_project(root: &Path, git: &GitFacts, host: HostOs) -> KitResult<Detection> {
    if !root.is_dir() {
        return Err(ProjectKitError::NotFound(format!(
            "repository folder {}",
            root.display()
        )));
    }
    let files = RepoFiles::walk(root, WALK_DEPTH, WALK_ENTRIES);
    let mut p = ProjectProfile {
        notes: git.notes.clone(),
        ..ProjectProfile::default()
    };
    p.notes.extend(
        files
            .unreadable
            .iter()
            .map(|u| format!("could not list {u}")),
    );
    if files.capped {
        p.notes.push(format!(
            "the repository has more than {WALK_ENTRIES} files; counts are lower bounds"
        ));
    }
    let top_dirs = files.top_dirs();
    p.toolchains = toolchains::detect_toolchains(root, &files, &mut p.notes);

    let mut facts = None;
    for name in CONTRIBUTING_NAMES {
        match read_repo_text(root, name, CONTRIBUTING_CAP) {
            Ok(Some(t)) => {
                if t.truncated {
                    p.notes.push(format!(
                        "{} is longer than {CONTRIBUTING_CAP} bytes; only its beginning was read",
                        t.rel
                    ));
                }
                p.contributing_file = Some(t.rel.clone());
                facts = Some(contributing::read_contributing(&t.text, &t.rel, &top_dirs));
                break;
            }
            Ok(None) => {}
            Err(e) => p.notes.push(e.to_string()),
        }
    }
    let facts = facts.unwrap_or_default();
    p.branches.default_branch = git.remote_default_branch.clone();
    p.branches.contribution_branch = facts.target_branch.clone();
    p.commit_convention = meta::commit_convention(
        facts.conventional_documented,
        facts.commit_template.clone(),
        facts.commit_example.clone(),
        &git.recent_subjects,
    );
    p.pr_templates = meta::pr_templates(&files);
    p.codeowners = meta::codeowners(root, &mut p.notes);
    p.licences = facts.licences.clone();
    for l in meta::licence_files(root, &files, &mut p.notes) {
        if !p.licences.iter().any(|x| x.folder == l.folder) {
            p.licences.push(l);
        }
    }
    p.contribution_rules = facts.rules.clone();
    p.style_rules = facts.style.clone();
    p.setup_commands = facts.setup.clone();

    let mut workflows = Vec::new();
    let wf_files: Vec<&String> = files
        .files
        .iter()
        .filter(|f| {
            f.starts_with(".github/workflows/")
                && f.matches('/').count() == 2
                && (f.ends_with(".yml") || f.ends_with(".yaml"))
        })
        .collect();
    if wf_files.len() > MAX_WORKFLOWS {
        p.notes.push(format!(
            "{} workflow files found; only the first {MAX_WORKFLOWS} were read",
            wf_files.len()
        ));
    }
    for wf in wf_files.into_iter().take(MAX_WORKFLOWS) {
        match read_repo_text(root, wf, WORKFLOW_CAP) {
            Ok(Some(t)) if t.truncated => {
                p.notes.push(format!(
                    "{wf} is larger than {WORKFLOW_CAP} bytes and was not read"
                ));
            }
            Ok(Some(t)) => match parse_workflow(&t.rel, &t.text, host) {
                Ok(r) => workflows.push(r),
                Err(e) => p.notes.push(e.to_string()),
            },
            Ok(None) => {}
            Err(e) => p.notes.push(e.to_string()),
        }
    }
    let plan = build_plan(&PlanInputs {
        host,
        doc_commands: &facts.commands,
        workflows: &workflows,
    });
    Ok(Detection {
        profile: p,
        plan,
        workflows,
    })
}
