//! The repository's own agent instruction files (AGENTS.md, CLAUDE.md,
//! Copilot instructions, Cursor rules, `.agents/skills`) for an employee
//! working in a checkout, as untrusted project notes in the run's
//! instructions.
//!
//! [`ProjectNotesPreparer`] finds the run's checkout through
//! [`RunCheckouts`] (by default the task's active worktree, see
//! [`TaskWorktrees`]), has `aai-projectkit` read and fence the files, writes
//! the block into the stored run's role instructions on every activation,
//! and records which files were used ([`ProjectNotesStore`]) for the run
//! screen.
//!
//! What the notes cannot do: they are text in the prompt and nothing else.
//! No code reads them for permissions, grants, approval rules or policy; the
//! tool gate (`RegistryTools`, the grant check, the approval flow) decides
//! every call from the organisation's stored grants exactly as without
//! them. The block says so to the model, and its fence cannot be closed
//! from inside.

mod store;

pub use store::{ProjectNotesStore, RunProjectNotes};

use crate::blocks;
use crate::dispatch::RunPreparer;
use crate::learning::{LESSONS_BEGIN, LESSONS_END};
use crate::skill_tools::{SKILLS_BEGIN, SKILLS_END};
use aai_core::{CoreError, CoreResult};
use aai_git::WorktreeManager;
use aai_git::worktree::WorktreeStatus;
use aai_projectkit::{
    AGENT_NOTES_BEGIN, AGENT_NOTES_END, AgentNotes, AgentNotesConfig, collect_agent_notes,
};
use aai_runtime::{Run, RunStore};
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::Arc;

/// Where a run works: a checkout, and the folder in it the work is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCheckout {
    pub root: PathBuf,
    /// Repository-relative folder; `None` for the root.
    pub focus: Option<String>,
}

/// Finds the checkout a run works in, if any.
#[async_trait]
pub trait RunCheckouts: Send + Sync {
    async fn checkout_for(&self, run: &Run) -> CoreResult<Option<RunCheckout>>;
}

/// A run works in the oldest active worktree registered for its task.
pub struct TaskWorktrees {
    worktrees: WorktreeManager,
}

impl TaskWorktrees {
    /// `worktrees` is used for lookups only (its registry of worktrees).
    pub fn new(worktrees: WorktreeManager) -> Self {
        Self { worktrees }
    }
}

#[async_trait]
impl RunCheckouts for TaskWorktrees {
    async fn checkout_for(&self, run: &Run) -> CoreResult<Option<RunCheckout>> {
        let Some(task) = run.task_id else {
            return Ok(None);
        };
        let found = self.worktrees.for_task(task).await.map_err(|e| {
            CoreError::Internal(format!("could not look up the task's worktree: {e}"))
        })?;
        Ok(found
            .into_iter()
            .find(|w| w.status == WorktreeStatus::Active && w.path.is_dir())
            .map(|w| RunCheckout {
                root: w.path,
                focus: None,
            }))
    }
}

/// `instructions` without the project notes block(s), wherever they are.
pub fn strip_project_notes(instructions: &str) -> String {
    blocks::strip_block(instructions, AGENT_NOTES_BEGIN, AGENT_NOTES_END)
}

/// `instructions` with `block` as its project notes, replacing any earlier
/// block. The notes go after the owner's own instructions and before the
/// skills and lessons blocks (the first of those found), or at the end.
pub fn with_project_notes(instructions: &str, block: &str) -> String {
    let base = strip_project_notes(instructions);
    let block = block.trim_end();
    if block.is_empty() {
        return base;
    }
    let before = blocks::find_block(&base, SKILLS_BEGIN, SKILLS_END)
        .into_iter()
        .chain(blocks::find_block(&base, LESSONS_BEGIN, LESSONS_END))
        .map(|r| r.start)
        .min();
    match before {
        Some(at) => blocks::join(&blocks::join(&base[..at], block), &base[at..]),
        None => blocks::join(&base, block),
    }
}

/// A [`RunPreparer`] that gives each activation in a checkout the
/// repository's project notes, and otherwise delegates to the preparer it
/// wraps. Failing to read the notes never stops the work: it is logged, the
/// block is removed, and the run proceeds without it.
pub struct ProjectNotesPreparer {
    checkouts: Arc<dyn RunCheckouts>,
    runs: RunStore,
    store: ProjectNotesStore,
    config: AgentNotesConfig,
    inner: Option<Arc<dyn RunPreparer>>,
}

impl ProjectNotesPreparer {
    pub fn new(checkouts: Arc<dyn RunCheckouts>, runs: RunStore, store: ProjectNotesStore) -> Self {
        Self {
            checkouts,
            runs,
            store,
            config: AgentNotesConfig::default(),
            inner: None,
        }
    }

    pub fn with_config(mut self, config: AgentNotesConfig) -> Self {
        self.config = config;
        self
    }

    /// Run `inner` first on every activation (and its `finished` after).
    pub fn wrapping(mut self, inner: Arc<dyn RunPreparer>) -> Self {
        self.inner = Some(inner);
        self
    }

    async fn collect(&self, checkout: &RunCheckout) -> CoreResult<AgentNotes> {
        let root = checkout.root.clone();
        let focus = checkout.focus.clone();
        let config = self.config;
        tokio::task::spawn_blocking(move || collect_agent_notes(&root, focus.as_deref(), &config))
            .await
            .map_err(|e| CoreError::Internal(format!("reading project notes stopped: {e}")))?
            .map_err(|e| CoreError::Internal(format!("could not read project notes: {e}")))
    }

    /// Write the current notes into the stored run and record them.
    /// Returns what was written (`None` when the run has no checkout).
    pub async fn apply(&self, run: &Run) -> CoreResult<Option<AgentNotes>> {
        let checkout = self.checkouts.checkout_for(run).await?;
        let notes = match &checkout {
            Some(c) => match self.collect(c).await {
                Ok(n) => Some(n),
                Err(e) => {
                    self.write_block(run, "").await?;
                    self.store.clear(run.id).await?;
                    return Err(e);
                }
            },
            None => None,
        };
        let block = notes.as_ref().map(|n| n.block.as_str()).unwrap_or("");
        self.write_block(run, block).await?;
        match (&checkout, &notes) {
            (Some(c), Some(n)) if !n.is_empty() => {
                self.store
                    .save(run.id, &c.root.to_string_lossy(), n)
                    .await?
            }
            _ => self.store.clear(run.id).await?,
        }
        Ok(notes)
    }

    async fn write_block(&self, run: &Run, block: &str) -> CoreResult<()> {
        let mut stored = self.runs.get(run.id).await?;
        let updated = with_project_notes(&stored.state.identity.instructions, block);
        if updated != stored.state.identity.instructions {
            stored.state.identity.instructions = updated;
            self.runs.save(&mut stored).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl RunPreparer for ProjectNotesPreparer {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        if let Some(inner) = &self.inner {
            inner.prepare(run).await?;
        }
        match self.apply(run).await {
            Ok(Some(notes)) => {
                for w in &notes.warnings {
                    tracing::warn!(run = %run.id, warning = %w, "project notes");
                }
                tracing::debug!(run = %run.id, files = notes.files.len(), skills = notes.skills.len(), "project notes added to the run's context");
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(run = %run.id, error = %e, "could not add project notes to the run's context; continuing without them");
            }
        }
        Ok(())
    }

    async fn finished(&self, run: &Run) {
        if let Some(inner) = &self.inner {
            inner.finished(run).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_go_before_skills_and_lessons_and_are_replaced_in_place() {
        let skills = format!("{SKILLS_BEGIN}\nS\n{SKILLS_END}");
        let lessons = format!("{LESSONS_BEGIN}\n- l\n{LESSONS_END}");
        let base = format!("Be precise.\n\n{skills}\n\n{lessons}");
        let a = format!("{AGENT_NOTES_BEGIN}\nA\n{AGENT_NOTES_END}\n");
        let once = with_project_notes(&base, &a);
        let at = |s: &str, m: &str| s.find(m).unwrap();
        assert!(at(&once, AGENT_NOTES_BEGIN) < at(&once, SKILLS_BEGIN));
        assert!(once.starts_with("Be precise.\n\n"));
        let b = format!("{AGENT_NOTES_BEGIN}\nB\n{AGENT_NOTES_END}\n");
        let twice = with_project_notes(&once, &b);
        assert_eq!(twice.matches(AGENT_NOTES_BEGIN).count(), 1);
        assert!(twice.contains("\nB\n") && !twice.contains("\nA\n"));
        assert_eq!(with_project_notes(&twice, ""), base);
        // Skills rewritten afterwards keep the notes where they are.
        let reskilled = crate::with_skills(&twice, &format!("{SKILLS_BEGIN}\nT\n{SKILLS_END}\n"));
        assert!(at(&reskilled, AGENT_NOTES_BEGIN) < at(&reskilled, SKILLS_BEGIN));
        assert_eq!(reskilled.matches(AGENT_NOTES_BEGIN).count(), 1);
        // No other block: at the end.
        assert_eq!(
            with_project_notes("Be precise.", &a),
            format!("Be precise.\n\n{}", a.trim_end())
        );
    }
}
