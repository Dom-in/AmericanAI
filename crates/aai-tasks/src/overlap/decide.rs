//! Whether a task may run alongside the work already under way. Pure.
//!
//! Two footprints overlap on a **file** when both name it, and on a
//! **module** when they name the same module or one inside the other. Only a
//! file overlap can hold a task back: modules are coarse (a whole crate or
//! package), and serialising every task in one package would remove most of
//! the parallelism for little gain. A module overlap is always just a warning.

use super::predict::Footprint;
use aai_core::OverlapMode;
use aai_core::id::TaskId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// How two tasks' footprints meet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overlap {
    /// The task being decided on.
    pub task: TaskId,
    /// The task it overlaps with.
    pub other: TaskId,
    /// Files both are expected to change.
    pub files: Vec<String>,
    /// Modules both are expected to touch (the more specific name of each pair).
    pub modules: Vec<String>,
}

impl Overlap {
    /// A shared file, which can hold a task back, rather than only a shared module.
    pub fn on_files(&self) -> bool {
        !self.files.is_empty()
    }

    /// One line for people: what is shared.
    pub fn reason(&self) -> String {
        const SHOWN: usize = 3;
        let list = |items: &[String]| {
            let mut s = items
                .iter()
                .take(SHOWN)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if items.len() > SHOWN {
                s.push_str(&format!(" and {} more", items.len() - SHOWN));
            }
            s
        };
        if self.on_files() {
            format!("both are expected to change {}", list(&self.files))
        } else {
            format!("both are expected to work in {}", list(&self.modules))
        }
    }
}

/// Whether `inner` is `outer` or lies inside it.
fn within(inner: &str, outer: &str) -> bool {
    inner == outer
        || (outer != "."
            && inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with('/')))
}

/// How `a` (task `task`) and `b` (task `other`) overlap, if they do.
pub fn overlap_between(
    task: TaskId,
    a: &Footprint,
    other: TaskId,
    b: &Footprint,
) -> Option<Overlap> {
    let files: Vec<String> = a.files.intersection(&b.files).cloned().collect();
    let mut modules = Vec::new();
    for ma in &a.modules {
        for mb in &b.modules {
            let shared = if within(ma, mb) {
                Some(ma)
            } else if within(mb, ma) {
                Some(mb)
            } else {
                None
            };
            if let Some(m) = shared
                && !modules.contains(m)
            {
                modules.push(m.clone());
            }
        }
    }
    modules.sort();
    (!files.is_empty() || !modules.is_empty()).then_some(Overlap {
        task,
        other,
        files,
        modules,
    })
}

/// The scheduling decision for one task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", content = "overlaps", rename_all = "snake_case")]
pub enum Admission {
    /// No overlap with anything under way.
    Run,
    /// Runs now; the overlaps are reported.
    RunWithWarning(Vec<Overlap>),
    /// Waits until the tasks it shares files with have finished.
    Hold(Vec<Overlap>),
}

impl Admission {
    pub fn overlaps(&self) -> &[Overlap] {
        match self {
            Self::Run => &[],
            Self::RunWithWarning(o) | Self::Hold(o) => o,
        }
    }

    pub fn runs(&self) -> bool {
        !matches!(self, Self::Hold(_))
    }
}

/// Decide whether `task` may start next to `under_way` (other tasks'
/// footprints; the task's own entry, if any, is ignored).
///
/// [`OverlapMode::Serialize`] holds the task when it shares a file with
/// anything under way; [`OverlapMode::Warn`] lets it run and reports the
/// overlap. A shared module alone never holds a task (see the module docs).
/// An empty footprint (nothing could be predicted) never overlaps.
pub fn admit(
    task: TaskId,
    footprint: &Footprint,
    under_way: &[(TaskId, Footprint)],
    mode: OverlapMode,
) -> Admission {
    let overlaps: Vec<Overlap> = under_way
        .iter()
        .filter(|(id, _)| *id != task)
        .filter_map(|(id, f)| overlap_between(task, footprint, *id, f))
        .collect();
    if overlaps.is_empty() {
        Admission::Run
    } else if mode == OverlapMode::Serialize && overlaps.iter().any(Overlap::on_files) {
        Admission::Hold(overlaps)
    } else {
        Admission::RunWithWarning(overlaps)
    }
}

/// Decide a batch of tasks about to be started in parallel, in the order
/// given (the caller's priority order). Each task admitted joins the work
/// under way for the tasks after it, so of two tasks sharing a file only the
/// first starts in `Serialize` mode; a held task does not hold others back.
pub fn plan_parallel(
    batch: &[(TaskId, Footprint)],
    under_way: &[(TaskId, Footprint)],
    mode: OverlapMode,
) -> Vec<(TaskId, Admission)> {
    let mut running: Vec<(TaskId, Footprint)> = under_way.to_vec();
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(batch.len());
    for (id, footprint) in batch {
        if !seen.insert(*id) {
            continue;
        }
        let decision = admit(*id, footprint, &running, mode);
        if decision.runs() {
            running.push((*id, footprint.clone()));
        }
        out.push((*id, decision));
    }
    out
}
