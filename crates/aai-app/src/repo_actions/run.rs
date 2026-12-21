//! Running an approved action: one process tree, through the shell guard,
//! with live output, stopped by the owner, the time limit or the emergency
//! stop.

use super::{Guarded, approval_problem, clone_of};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::TaskId;
use aai_core::{CoreError, CoreResult};
use aai_projectkit::ProjectKitError;
use aai_projectkit::actions::{
    ActionKind, ActionRun, ChangedFile, CodeState, PinnedFile, RunEnd, RunStatus, TreeState,
    code_state, folder_changes, tree_state,
};
use aai_projectkit::testruns::read_counts;
use aai_security::{Actor, redact};
use aai_tools::process::{OutputTap, employee_home, run_process_tapped};
use aai_tools::{CancellationToken, ToolError};
use serde_json::json;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

/// Output kept per run (the end of it).
const OUTPUT_BYTES: usize = 128 * 1024;
/// Actions running at the same time, servers included.
const MAX_LIVE: usize = 6;

struct Live {
    action: Uuid,
    folder: PathBuf,
    cancel: CancellationToken,
    tap: OutputTap,
}

/// The action runs in progress in this app.
#[derive(Clone, Default)]
pub struct LiveRuns {
    inner: Arc<Mutex<HashMap<Uuid, Live>>>,
}

/// Takes the run off the list when it ends, also if its task panics.
struct Tracked {
    runs: LiveRuns,
    id: Uuid,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.runs.lock().remove(&self.id);
    }
}

impl LiveRuns {
    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, Live>> {
        // The map stays valid after a panic; stopping must keep working.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Emergency stop: every action run ends, servers too.
    pub fn stop_all(&self) {
        self.lock().values().for_each(|l| l.cancel.cancel());
    }

    /// The runs in progress in `folder`.
    pub(crate) fn in_folder(&self, folder: &Path) -> Vec<Uuid> {
        let runs = self.lock();
        let mut ids: Vec<Uuid> = runs
            .iter()
            .filter(|(_, l)| l.folder == folder)
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        ids
    }

    pub(crate) fn any(&self) -> bool {
        !self.lock().is_empty()
    }

    fn track(&self, id: Uuid, live: Live) -> CoreResult<Tracked> {
        let mut runs = self.lock();
        if runs
            .values()
            .any(|l| l.action == live.action && l.folder == live.folder)
        {
            return Err(CoreError::Conflict(
                "this action is already running there; stop it first".into(),
            ));
        }
        if runs.len() >= MAX_LIVE {
            return Err(CoreError::Conflict(format!(
                "{MAX_LIVE} actions are already running; stop one first"
            )));
        }
        runs.insert(id, live);
        Ok(Tracked {
            runs: self.clone(),
            id,
        })
    }
}

impl AppCore {
    /// Runs still recorded as running that this app does not run: it closed
    /// meanwhile, and their processes ended with it.
    pub(crate) async fn settle_interrupted_actions(&self) -> CoreResult<()> {
        let store = self.repo_action_store();
        for id in store.running().await? {
            if self.repo_action_runs.lock().contains_key(&id) {
                continue;
            }
            let end = RunEnd {
                status: RunStatus::Interrupted,
                exit_code: None,
                output: String::new(),
                output_cut: false,
                error: Some("the app closed before it finished".into()),
                tree_digest: None,
                counts: None,
                code_kept: false,
            };
            match store.finish_run(id, &end, aai_core::now()).await {
                // Conflict: it ended by itself between the two looks.
                Ok(()) | Err(ProjectKitError::Conflict(_)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Run an approved action in the repository's own folder, or in the
    /// folder of one of its tasks. `sha256` is the hash on the button that
    /// was clicked. `confirmed`: in a task's folder, every difference the
    /// person was shown (see [`AppCore::repo_action_folder_changes`]), each
    /// with the hash it had then; the folder is hashed again just before the
    /// start, and the run is refused if anything differs from that list.
    /// Returns as soon as the run is recorded; it goes on in the background.
    pub async fn repo_action_run(
        &self,
        actor: &Actor,
        action_id: Uuid,
        sha256: &str,
        task: Option<TaskId>,
        confirmed: &[PinnedFile],
    ) -> CoreResult<ActionRun> {
        let store = self.repo_action_store();
        let action = store.get(action_id).await?;
        let repo = self.git.get_repository(action.repository_id).await?;
        // Allowed to look first: a refusal must not tell whether the task exists.
        self.repo_action_require_view(actor, repo.company_id)
            .await?;
        let (folder, company, commit) = self.repo_action_folder(actor, &repo, task).await?;
        let clone = clone_of(&repo)?;
        let by = self
            .repo_action_authorise(
                actor,
                company,
                action_id,
                json!({
                    "repo_action": "run",
                    "repository_id": repo.id.to_string(),
                    "name": action.draft.name,
                    "command": action.draft.command,
                    "sha256": action.sha256,
                    "task_id": task.map(|t| t.to_string()),
                    "confirmed_files": confirmed,
                }),
            )
            .await?;
        if action.sha256 != sha256 {
            return Err(CoreError::Conflict(
                "this action was changed since you opened this screen; look at it again".into(),
            ));
        }
        approval_problem(&folder, &action, &self.repo_action_seal_key()?)?;
        // Asked again for this folder: project files and the owner's own
        // "always ask" patterns may differ from when it was approved.
        let guarded = self.repo_action_guard(company, &folder, &action.draft)?;
        if let Some(why) = &guarded.refused {
            return Err(CoreError::PermissionDenied(format!(
                "\"{}\" was not started: {why}",
                action.draft.name
            )));
        }
        let before = tree_state(&clone, &folder, &commit).await?;
        // What a test ran on, so its result can be told out of date later.
        let is_test = action.draft.kind == ActionKind::Test;
        let code = if is_test {
            read_code(&clone, &folder).await
        } else {
            None
        };
        // Last, right before the start: the task's folder is exactly what
        // the person looked at.
        if task.is_some() {
            let now: BTreeSet<PinnedFile> = folder_changes(&clone, &folder, &commit)
                .await?
                .iter()
                .map(ChangedFile::pin)
                .collect();
            let seen: BTreeSet<PinnedFile> = confirmed.iter().cloned().collect();
            if now != seen {
                let differ: BTreeSet<&str> = now
                    .symmetric_difference(&seen)
                    .map(|p| p.path.as_str())
                    .collect();
                return Err(CoreError::Conflict(format!(
                    "the task's folder is not what you looked at ({} changed); look at it again before running \"{}\"",
                    differ.into_iter().take(5).collect::<Vec<_>>().join(", "),
                    action.draft.name
                )));
            }
        }

        let run = ActionRun {
            id: Uuid::now_v7(),
            action_id: Some(action.id),
            repository_id: repo.id,
            task_id: task,
            kind: action.draft.kind,
            name: action.draft.name.clone(),
            command: action.draft.command.clone(),
            sha256: action.sha256.clone(),
            folder: folder.display().to_string(),
            status: RunStatus::Running,
            exit_code: None,
            output: String::new(),
            output_cut: false,
            error: None,
            head_commit: Some(before.head.clone()),
            tree_digest: None,
            uncommitted: before.uncommitted,
            started_by: by,
            started_at: aai_core::now(),
            finished_at: None,
            proof_criterion: None,
        };
        let cancel = CancellationToken::new();
        let tap = OutputTap::new(OUTPUT_BYTES);
        let tracked = self.repo_action_runs.track(
            run.id,
            Live {
                action: action.id,
                folder: folder.clone(),
                cancel: cancel.clone(),
                tap: tap.clone(),
            },
        )?;
        // Looked at after the run is on the list: a stop engaged from here
        // on cancels it, one engaged before is seen now.
        if self.is_stopped() {
            return Err(CoreError::Conflict(
                "the emergency stop is on; nothing runs until you release it".into(),
            ));
        }
        self.require_no_program_update()?;
        store.start_run(&run, code.as_ref()).await?;
        let core = self.clone();
        let id = run.id;
        tokio::spawn(async move {
            let end = execute(
                guarded,
                clone,
                folder,
                before,
                (is_test, code),
                &cancel,
                &tap,
            )
            .await;
            // Off the list only after the end is stored, or it would be
            // taken for a run the app lost.
            if let Err(e) = core
                .repo_action_store()
                .finish_run(id, &end, aai_core::now())
                .await
            {
                tracing::error!(run = %id, error = %e, "the end of a repository action could not be stored");
            }
            drop(tracked);
        });
        Ok(run)
    }

    /// One run with its output so far.
    pub async fn repo_action_run_get(&self, actor: &Actor, run_id: Uuid) -> CoreResult<ActionRun> {
        let run = self.repo_action_run_visible(actor, run_id).await?;
        if run.status != RunStatus::Running {
            return Ok(run);
        }
        let live = self
            .repo_action_runs
            .lock()
            .get(&run_id)
            .map(|l| l.tap.clone());
        match live {
            Some(tap) => {
                let (output, output_cut) = readable(&tap);
                Ok(ActionRun {
                    output,
                    output_cut,
                    ..run
                })
            }
            // It ended since the row was read, or the app closed under it.
            None => {
                self.settle_interrupted_actions().await?;
                Ok(self.repo_action_store().run(run_id).await?)
            }
        }
    }

    /// Stop a run and everything it started. Stopping is open to whoever can
    /// see it, like the emergency stop.
    pub async fn repo_action_run_stop(&self, actor: &Actor, run_id: Uuid) -> CoreResult<()> {
        let run = self.repo_action_run_visible(actor, run_id).await?;
        let found = match self.repo_action_runs.lock().get(&run_id) {
            Some(l) => {
                l.cancel.cancel();
                true
            }
            None => false,
        };
        // Already over: nothing to stop and nothing to record.
        if found {
            self.record_change(
                actor,
                ChangeRecord::new("repo_action.stop", "repository_action_run")
                    .id(run_id)
                    .details(json!({
                        "name": run.name,
                        "repository_id": run.repository_id.to_string(),
                    })),
            )
            .await;
        }
        Ok(())
    }

    pub(super) async fn repo_action_run_visible(
        &self,
        actor: &Actor,
        run_id: Uuid,
    ) -> CoreResult<ActionRun> {
        let run = self.repo_action_store().run(run_id).await?;
        let company = match run.task_id {
            Some(t) => Some(self.tasks.get_task(t).await?.company),
            None => {
                let repo = self.git.get_repository(run.repository_id).await?;
                repo.company_id
            }
        };
        self.repo_action_require_view(actor, company).await?;
        Ok(run)
    }
}

/// The output as it may be shown and stored: no secrets, no colour codes.
fn readable(tap: &OutputTap) -> (String, bool) {
    let (text, cut) = tap.snapshot();
    (clean_output(&text), cut)
}

/// Output of a program as it may be shown and stored.
pub(crate) fn clean_output(text: &str) -> String {
    redact(&without_escapes(text))
}

/// Drop terminal escape sequences (colours, cursor moves, titles) and the
/// control characters left over.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || matches!(c, '\n' | '\t') {
                out.push(c);
            }
            continue;
        }
        match chars.next() {
            // CSI: up to its final letter.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: up to BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{1b}' {
                        chars.next_if_eq(&'\\');
                    }
                    if matches!(c, '\u{1b}' | '\u{7}') {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

async fn execute(
    guarded: Guarded,
    clone: PathBuf,
    folder: PathBuf,
    before: TreeState,
    (is_test, code): (bool, Option<CodeState>),
    cancel: &CancellationToken,
    tap: &OutputTap,
) -> RunEnd {
    let result = match guarded.tool.prepare(&guarded.ctx, &guarded.args) {
        Ok(p) => {
            let ran = run_process_tapped(p.spec, cancel, Some(tap)).await;
            // The run had a home folder of its own (made up for this run, see
            // `repo_action_guard`); nothing in it is kept for the next run.
            remove_home(&guarded.ctx.employee_id.to_string());
            ran
        }
        Err(e) => Err(e),
    };
    let (status, exit_code, error) = match result {
        Ok(o) if o.timed_out => (RunStatus::TimedOut, None, None),
        Ok(o) if o.exit_code == Some(0) => (RunStatus::Passed, o.exit_code, None),
        Ok(o) => (RunStatus::Failed, o.exit_code, None),
        Err(ToolError::Cancelled) => (RunStatus::Stopped, None, None),
        Err(e) => (RunStatus::NotStarted, None, Some(e.to_string())),
    };
    // Only a good run can become proof, and only for files that stayed the
    // same while it ran.
    let tree_digest = if status == RunStatus::Passed {
        match tree_state(&clone, &folder, &before.head).await {
            Ok(after) if after.tracked.is_some() && after.tracked == before.tracked => after.all,
            Ok(_) => None,
            Err(e) => {
                tracing::warn!(error = %e, "the folder's files could not be read after an action; the run cannot be used as proof");
                None
            }
        }
    } else {
        None
    };
    let (output, output_cut) = readable(tap);
    let code_kept = match &code {
        Some(c) => read_code(&clone, &folder).await.map(|now| now.digest) == Some(c.digest.clone()),
        None => false,
    };
    // Of a complete output only: a cut one may miss a summary.
    let counts = (is_test && !output_cut)
        .then(|| read_counts(&output))
        .flatten();
    RunEnd {
        status,
        exit_code,
        output,
        output_cut,
        error,
        tree_digest,
        counts,
        code_kept,
    }
}

/// The code in `folder`, or `None` (logged) when it cannot be read: the run
/// goes on, and its result is then never called up to date.
pub(crate) async fn read_code(clone: &Path, folder: &Path) -> Option<CodeState> {
    match code_state(clone, folder).await {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(error = %e, "the code a test runs on could not be read");
            None
        }
    }
}

/// Remove the home folder made for one run. A program the run left behind
/// may still hold a file in it; that is logged, and the folder stays.
fn remove_home(employee: &str) {
    match employee_home(employee) {
        Ok(home) => {
            if let Err(e) = std::fs::remove_dir_all(&home) {
                tracing::warn!(error = %e, home = %home.display(), "an action's home folder could not be removed");
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "an action's home folder could not be found to remove")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_titles_are_dropped() {
        assert_eq!(
            without_escapes(
                "\u{1b}[1;32mok\u{1b}[0m\r\n\u{1b}]0;title\u{7}a\tb\u{1b}]0;t\u{1b}\\c"
            ),
            "ok\na\tbc"
        );
    }
}
