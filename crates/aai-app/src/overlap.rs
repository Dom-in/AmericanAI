//! Overlap detection for tasks run in parallel (FG-10).
//!
//! Before a task starts ([`AppCore::start_task_work`], which every path that
//! runs work goes through: the board, the boss's company start, wake timers,
//! automations and recovery) its footprint is predicted from its text,
//! refined with the code index of its company workspace, and compared with
//! the leases of the work under way. With the company's
//! [`aai_core::OverlapMode::Serialize`] (the default) a task that shares a file waits
//! and is started again when the other one ends; with `Warn`
//! it runs and the overlap is reported. A started task leases its
//! footprint, renews the leases while it works and releases them when its
//! run ends; a crash leaves them to lapse (see `aai_tasks::overlap::leases`).
//! While runs are going, [`crate::overlap_tools::LeaseTools`] checks every
//! file write against the leases.
//!
//! Overlaps are shown on the task board through [`AppCore::work_overlaps`].
//! Coordination only: none of this grants or removes a permission.

use crate::AppCore;
use aai_codeindex::{CodeIndex, IndexOptions, RepoMapOptions, SymbolQuery};
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreResult, Event, EventKind};
use aai_tasks::Task;
use aai_tasks::overlap::{
    Admission, Footprint, OverlapNotices, WorkLeases, admit, overlap_between,
};
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Folder inside a company workspace that holds its git worktrees
/// (`aai_workforce::WORKTREES_DIR`), as `worktrees/<repository>/<branch>/`
/// (see `aai_git::WorktreeManager::create`). Paths inside a worktree are
/// compared without that prefix, so two worktrees of one repository overlap.
const WORKTREES_PREFIX: &str = "worktrees/";

/// Longest the code index may take before the text-only prediction is used.
const INDEX_WAIT: Duration = Duration::from_secs(20);

/// A text mention matching more files than this is too vague to lease.
const MAX_MATCHES_PER_MENTION: usize = 4;

pub use aai_tasks::overlap::{OverlapKind, OverlapNotice};

/// Overlap state of the work layer that is not in the database. The
/// notices are (see [`aai_tasks::overlap::OverlapNotices`]).
#[derive(Clone, Default)]
pub(crate) struct OverlapState {
    /// Decide-and-lease runs one task at a time, so two tasks starting at
    /// once cannot both miss each other.
    pub(crate) gate: Arc<tokio::sync::Mutex<()>>,
}

/// A company-workspace-relative path as compared between tasks: without the
/// `worktrees/<repository>/<branch>/` prefix of the worktree it is in.
pub(crate) fn repo_relative(rel: &str) -> String {
    let rel = rel.trim_start_matches('/');
    rel.strip_prefix(WORKTREES_PREFIX)
        .and_then(|rest| rest.splitn(3, '/').nth(2))
        .filter(|inside| !inside.is_empty())
        .unwrap_or(rel)
        .to_string()
}

/// Refine a text prediction with the code index of `root`. Blocking.
fn predict_with_index(root: &Path, cache: &Path, text: &str) -> Footprint {
    let base = aai_tasks::overlap::predict_from_text(text);
    // One index file per root: predictions for two starts must not save it at once.
    static INDEX_LOCK: Mutex<()> = Mutex::new(());
    let _one_at_a_time = INDEX_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let index = match CodeIndex::open(root, cache, IndexOptions::default()) {
        Ok((index, _)) => index,
        Err(e) => {
            tracing::warn!(root = %root.display(), error = %e, "no code index for overlap prediction; using the task text only");
            return base;
        }
    };
    let packages: Vec<String> =
        aai_codeindex::build_repo_map(root, &index, RepoMapOptions::default())
            .packages
            .into_iter()
            .map(|p| repo_relative(&p.dir))
            .filter(|d| !d.is_empty() && d != ".")
            .collect();
    let module_of = |file: &str| {
        packages
            .iter()
            .filter(|d| file.starts_with(&format!("{d}/")))
            .max_by_key(|d| d.len())
            .cloned()
    };
    let files: Vec<String> = index.files().keys().map(|k| repo_relative(k)).collect();
    let mut out = Footprint::default();
    for wanted in &base.files {
        let suffix = format!("/{wanted}");
        let mut found: Vec<&String> = files
            .iter()
            .filter(|f| *f == wanted || f.ends_with(&suffix))
            .collect();
        found.sort();
        found.dedup();
        if found.is_empty() || found.len() > MAX_MATCHES_PER_MENTION {
            // Not in the tree yet (a file to create), or too vague: as written.
            out.add_file(wanted, module_of(wanted).as_deref());
        } else {
            for f in found {
                out.add_file(f, module_of(f).as_deref());
            }
        }
    }
    for m in &base.modules {
        if !out.modules.iter().any(|have| have == m) {
            out.add_module(m);
        }
    }
    for name in aai_tasks::overlap::symbol_mentions(text) {
        let q = SymbolQuery {
            name: Some(name),
            exact: true,
            ..Default::default()
        };
        let hits: HashSet<String> = aai_codeindex::search_symbols(&index, &q)
            .into_iter()
            .map(|h| repo_relative(h.path))
            .collect();
        if !hits.is_empty() && hits.len() <= MAX_MATCHES_PER_MENTION {
            for f in hits {
                out.add_file(&f, module_of(&f).as_deref());
            }
        }
    }
    out
}

impl AppCore {
    pub(crate) fn leases(&self) -> WorkLeases {
        WorkLeases::new(&self.db)
    }

    pub(crate) fn overlap_notices(&self) -> OverlapNotices {
        OverlapNotices::new(&self.db)
    }

    fn company_root(&self, company: CompanyId) -> PathBuf {
        aai_workforce::company_workspace(self.workspaces_dir(), Some(company))
    }

    /// The files and modules a task is expected to touch. Uses the code
    /// index of its company workspace when there is one; the task text alone
    /// otherwise (or when indexing takes too long).
    pub async fn predict_footprint(&self, task: &Task) -> Footprint {
        let text = aai_tasks::overlap::task_text(task);
        let root = self.company_root(task.company);
        // Nothing to look up: no need to index the workspace.
        let nothing_named = aai_tasks::overlap::path_mentions(&text).is_empty()
            && aai_tasks::overlap::symbol_mentions(&text).is_empty();
        if nothing_named || !root.is_dir() {
            return aai_tasks::overlap::predict_from_text(&text);
        }
        let cache = self
            .workspaces_dir()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir)
            .join("cache")
            .join("codeindex-overlap");
        let fallback = text.clone();
        let job = tokio::task::spawn_blocking(move || predict_with_index(&root, &cache, &text));
        match tokio::time::timeout(INDEX_WAIT, job).await {
            Ok(Ok(f)) => f,
            Ok(Err(e)) => {
                tracing::warn!(task = %task.id, error = %e, "overlap prediction failed; using the task text only");
                aai_tasks::overlap::predict_from_text(&fallback)
            }
            Err(_) => {
                tracing::warn!(task = %task.id, "code index too slow for overlap prediction; using the task text only");
                aai_tasks::overlap::predict_from_text(&fallback)
            }
        }
    }

    async fn title_of(&self, task: TaskId) -> String {
        self.tasks
            .get_task(task)
            .await
            .map_or_else(|_| "another task".to_string(), |t| t.title)
    }

    /// Decide whether `task` may start next to the work under way. Call with
    /// [`OverlapState::gate`] held. `Err(Conflict)` means it waits.
    pub(crate) async fn admit_overlap(&self, task: &Task, footprint: &Footprint) -> CoreResult<()> {
        let mode = self
            .org
            .get_company(task.company)
            .await?
            .policy
            .parallel_overlap;
        let under_way = self
            .leases()
            .footprints(task.company, aai_core::now())
            .await?;
        let decision = admit(task.id, footprint, &under_way, mode);
        let held = !decision.runs();
        let mut notices = Vec::new();
        for o in decision.overlaps() {
            let other_title = self.title_of(o.other).await;
            let reason = if held {
                format!(
                    "Waits for \"{other_title}\": {}. It starts when that work ends.",
                    o.reason()
                )
            } else {
                format!("Runs next to \"{other_title}\": {}.", o.reason())
            };
            notices.push(OverlapNotice {
                company_id: task.company,
                task_id: task.id,
                other_task_id: o.other,
                other_title,
                kind: if held {
                    OverlapKind::Held
                } else {
                    OverlapKind::Warned
                },
                files: o.files.clone(),
                modules: o.modules.clone(),
                reason,
                at: aai_core::now(),
            });
        }
        let message = notices
            .iter()
            .map(|n| n.reason.clone())
            .collect::<Vec<_>>()
            .join(" ");
        let changed = !notices.is_empty();
        if let Err(e) = self.overlap_notices().set_start(task.id, &notices).await {
            // The decision stands; only the board misses it.
            tracing::warn!(task = %task.id, error = %e, "could not store a task's overlap notices");
        }
        if changed {
            self.publish_overlap(task, &message, held);
        }
        match decision {
            Admission::Hold(_) => {
                let mut r = aai_core::Refusal::new(
                    aai_core::RefusalCode::TaskOverlaps,
                    format!(
                        "\"{}\" was not started because it overlaps with work under way. {message} (Company setting: run overlapping tasks one after the other.)",
                        task.title
                    ),
                );
                if let Some(first) = notices.first() {
                    r = r
                        .fact("other", first.other_title.clone())
                        .about("task", first.other_task_id);
                }
                Err(r.into())
            }
            _ => Ok(()),
        }
    }

    fn publish_overlap(&self, task: &Task, message: &str, held: bool) {
        self.bus.publish(Event::new(
            EventKind::TaskUpdated,
            format!("Overlap for \"{}\": {message}", task.title),
            json!({
                "task_id": task.id, "company_id": task.company,
                "change": if held { "overlap_held" } else { "overlap_warning" },
            }),
        ));
    }

    /// Lease a started task's footprint. A failure is logged: leases are
    /// coordination, and the write check still sees the files it writes.
    pub(crate) async fn lease_started(&self, task: &Task, footprint: &Footprint) {
        if footprint.is_empty() {
            return;
        }
        let run = self
            .dispatcher
            .open_run(task.id)
            .await
            .ok()
            .flatten()
            .map(|r| r.id);
        if let Err(e) = self
            .leases()
            .lease_footprint(task.company, task.id, run, footprint, aai_core::now())
            .await
        {
            tracing::warn!(task = %task.id, error = %e, "could not lease a task's predicted files");
        }
    }

    /// Renew a task's leases while its worker runs. Ends with the worker.
    pub(crate) fn spawn_lease_renewal(&self, task: TaskId) {
        let core = self.clone();
        let every = (core.leases().ttl() / 3)
            .to_std()
            .unwrap_or(Duration::from_secs(60));
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                if !core.is_task_running(task) {
                    break;
                }
                if let Err(e) = core.leases().renew(task, aai_core::now()).await {
                    tracing::warn!(task = %task, error = %e, "could not renew a task's leases");
                }
            }
        });
    }

    /// A worker ended. `release` when its run is over (finished, failed,
    /// cancelled) or could not be driven; a run left waiting keeps its leases
    /// until they lapse. Tasks held behind this one are started again.
    ///
    /// Boxed: it starts workers, whose workers call it again when they end.
    pub(crate) fn overlap_work_ended(
        &self,
        task: TaskId,
        release: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if !release {
                return;
            }
            if let Err(e) = self.leases().release_task(task).await {
                tracing::warn!(task = %task, error = %e, "could not release a task's leases; they lapse on their own");
            }
            let waiting = match self.overlap_notices().ended(task).await {
                Ok(w) => w,
                Err(e) => {
                    // Those tasks are decided again at their next start.
                    tracing::warn!(task = %task, error = %e, "could not read the tasks held behind a task that ended");
                    Vec::new()
                }
            };
            for waiting in waiting {
                if self.is_task_running(waiting) || self.is_stopped() {
                    continue;
                }
                if let Err(e) = self.start_task_work(waiting).await {
                    tracing::info!(task = %waiting, error = %e, "a task held for an overlap was not started yet");
                }
            }
        })
    }

    /// Startup: no run is working yet, so leases of tasks without a worker
    /// were left by a crash. Cleared now instead of waiting for them to lapse.
    pub(crate) async fn clear_stale_leases(&self) -> CoreResult<()> {
        let keep: HashSet<TaskId> = self.work_running().into_iter().map(|w| w.task_id).collect();
        self.leases().release_all_except(&keep).await?;
        Ok(())
    }

    /// Overlaps to show on the company's task board: tasks held or warned
    /// at start, file writes held or warned, and tasks under way whose
    /// leases meet.
    pub async fn work_overlaps(&self, company: CompanyId) -> CoreResult<Vec<OverlapNotice>> {
        let mut out = self.overlap_notices().for_company(company).await?;
        let under_way = self.leases().footprints(company, aai_core::now()).await?;
        let running: HashSet<TaskId> = self.work_running().into_iter().map(|w| w.task_id).collect();
        for (i, (a, fa)) in under_way.iter().enumerate() {
            for (b, fb) in &under_way[i + 1..] {
                if !(running.contains(a) && running.contains(b)) {
                    continue;
                }
                let Some(o) = overlap_between(*a, fa, *b, fb) else {
                    continue;
                };
                for (me, other) in [(*a, *b), (*b, *a)] {
                    if out
                        .iter()
                        .any(|n| n.task_id == me && n.other_task_id == other)
                    {
                        continue;
                    }
                    let other_title = self.title_of(other).await;
                    out.push(OverlapNotice {
                        company_id: company,
                        task_id: me,
                        other_task_id: other,
                        reason: format!(
                            "Under way together with \"{other_title}\": {}.",
                            o.reason()
                        ),
                        other_title,
                        kind: OverlapKind::RunningTogether,
                        files: o.files.clone(),
                        modules: o.modules.clone(),
                        at: aai_core::now(),
                    });
                }
            }
        }
        out.sort_by_key(|n| (n.task_id, n.at));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_prefixes_are_dropped() {
        assert_eq!(
            repo_relative("worktrees/bank/feat-a/src/lib.rs"),
            "src/lib.rs"
        );
        assert_eq!(
            repo_relative("worktrees/bank/feat-b/README.md"),
            "README.md"
        );
        assert_eq!(repo_relative("src/lib.rs"), "src/lib.rs");
        assert_eq!(repo_relative("worktrees/only"), "worktrees/only");
        assert_eq!(
            repo_relative("worktrees/bank/feat-a"),
            "worktrees/bank/feat-a"
        );
        assert_eq!(repo_relative("/AmericasM/src/a.lua"), "AmericasM/src/a.lua");
    }

    #[test]
    fn the_index_resolves_names_and_symbols_to_files_and_packages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        let wt = root
            .join("worktrees")
            .join("bank")
            .join("feat")
            .join("crates")
            .join("bank");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::write(wt.join("Cargo.toml"), "[package]\nname = \"bank\"\n").unwrap();
        std::fs::write(
            wt.join("src").join("deposit.rs"),
            "pub struct DepositQueue;\npub fn settle_all() {}\n",
        )
        .unwrap();
        std::fs::write(wt.join("src").join("lib.rs"), "pub mod deposit;\n").unwrap();
        let cache = dir.path().join("cache");

        let f = predict_with_index(&root, &cache, "Fix deposit.rs and new_file.rs");
        assert!(f.files.contains("crates/bank/src/deposit.rs"), "{f:?}");
        assert!(
            f.files.contains("new_file.rs"),
            "unknown files stay as written: {f:?}"
        );
        assert!(
            f.modules.contains("crates/bank"),
            "module is the package: {f:?}"
        );

        let f = predict_with_index(&root, &cache, "Speed up the DepositQueue");
        assert_eq!(
            f.files.iter().cloned().collect::<Vec<_>>(),
            vec!["crates/bank/src/deposit.rs"]
        );
    }
}
