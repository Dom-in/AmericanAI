//! The task dependency graph. Pure data structure: no I/O, no clock.
//!
//! An edge `task -> depends_on` means `task` cannot start until `depends_on`
//! is Completed. The graph is kept acyclic by construction: the only way to
//! add an edge is [`DependencyGraph::add_dependency`], which rejects cycles.

use crate::status::TaskStatus;
use aai_core::id::{CompanyId, TaskId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use thiserror::Error;

/// What the graph needs to know about a task.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    pub id: TaskId,
    pub company: CompanyId,
    pub status: TaskStatus,
    /// Estimated effort, when the task has one.
    pub effort: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GraphError {
    #[error("unknown task {0}")]
    UnknownTask(TaskId),
    /// The rejected edge would close this loop. The path starts and ends with
    /// the same task and reads "depends on" left to right.
    #[error("dependency cycle: {}", .path.iter().map(ToString::to_string).collect::<Vec<_>>().join(" -> "))]
    Cycle { path: Vec<TaskId> },
    #[error("task {task} and dependency {depends_on} belong to different companies")]
    CrossCompany { task: TaskId, depends_on: TaskId },
}

/// A task that cannot proceed because something upstream failed or was cancelled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenChain {
    pub task: TaskId,
    /// The failed/cancelled tasks it (transitively) depends on.
    pub broken: Vec<TaskId>,
}

/// The longest remaining chain of dependent work.
#[derive(Debug, Clone, PartialEq)]
pub struct CriticalPath {
    /// Tasks in execution order (dependencies first).
    pub tasks: Vec<TaskId>,
    pub total_effort: f64,
    /// How many tasks on the path had no estimate and were counted at the default effort.
    pub unestimated: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DependencyGraph {
    nodes: BTreeMap<TaskId, GraphNode>,
    /// task -> what it depends on.
    deps: BTreeMap<TaskId, BTreeSet<TaskId>>,
    /// task -> what depends on it.
    dependents: BTreeMap<TaskId, BTreeSet<TaskId>>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a graph from stored nodes and `(task, depends_on)` edges,
    /// validating every edge exactly as [`add_dependency`](Self::add_dependency) does.
    pub fn from_parts(
        nodes: impl IntoIterator<Item = GraphNode>,
        edges: impl IntoIterator<Item = (TaskId, TaskId)>,
    ) -> Result<Self, GraphError> {
        let mut g = Self::new();
        for n in nodes {
            g.add_node(n);
        }
        for (task, depends_on) in edges {
            g.add_dependency(task, depends_on)?;
        }
        Ok(g)
    }

    /// Insert a task, or replace its status/effort if already present (edges are kept).
    pub fn add_node(&mut self, node: GraphNode) {
        self.nodes.insert(node.id, node);
    }

    pub fn node(&self, id: TaskId) -> Option<&GraphNode> {
        self.nodes.get(&id)
    }

    pub fn contains(&self, id: TaskId) -> bool {
        self.nodes.contains_key(&id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Record that `task` depends on `depends_on`.
    ///
    /// Returns `Ok(true)` when the edge was added and `Ok(false)` when it
    /// already existed. Rejects unknown tasks, cross-company edges and any
    /// edge that would create a cycle (including a task depending on itself).
    pub fn add_dependency(&mut self, task: TaskId, depends_on: TaskId) -> Result<bool, GraphError> {
        let a = self.nodes.get(&task).ok_or(GraphError::UnknownTask(task))?;
        let b = self
            .nodes
            .get(&depends_on)
            .ok_or(GraphError::UnknownTask(depends_on))?;
        if task == depends_on {
            return Err(GraphError::Cycle {
                path: vec![task, task],
            });
        }
        if a.company != b.company {
            return Err(GraphError::CrossCompany { task, depends_on });
        }
        if self
            .deps
            .get(&task)
            .is_some_and(|d| d.contains(&depends_on))
        {
            return Ok(false);
        }
        // If `depends_on` already (transitively) depends on `task`, the new edge closes a loop.
        if let Some(back) = self.dependency_path(depends_on, task) {
            let mut path = Vec::with_capacity(back.len() + 1);
            path.push(task);
            path.extend(back);
            return Err(GraphError::Cycle { path });
        }
        self.deps.entry(task).or_default().insert(depends_on);
        self.dependents.entry(depends_on).or_default().insert(task);
        Ok(true)
    }

    /// Remove an edge. Returns whether it existed.
    pub fn remove_dependency(&mut self, task: TaskId, depends_on: TaskId) -> bool {
        let removed = self
            .deps
            .get_mut(&task)
            .is_some_and(|d| d.remove(&depends_on));
        if removed && let Some(r) = self.dependents.get_mut(&depends_on) {
            r.remove(&task);
        }
        removed
    }

    /// Direct dependencies of a task, in id order.
    pub fn dependencies(&self, task: TaskId) -> Vec<TaskId> {
        self.deps
            .get(&task)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Tasks that directly depend on this one, in id order.
    pub fn dependents(&self, task: TaskId) -> Vec<TaskId> {
        self.dependents
            .get(&task)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Shortest chain `from -> ... -> to` following "depends on" edges, if one exists.
    pub fn dependency_path(&self, from: TaskId, to: TaskId) -> Option<Vec<TaskId>> {
        if from == to {
            return Some(vec![from]);
        }
        let mut prev: BTreeMap<TaskId, TaskId> = BTreeMap::new();
        let mut queue = VecDeque::from([from]);
        while let Some(cur) = queue.pop_front() {
            for &next in self.deps.get(&cur).into_iter().flatten() {
                if next == from || prev.contains_key(&next) {
                    continue;
                }
                prev.insert(next, cur);
                if next == to {
                    let mut path = vec![to];
                    let mut at = to;
                    while let Some(&p) = prev.get(&at) {
                        path.push(p);
                        at = p;
                    }
                    path.reverse();
                    return Some(path);
                }
                queue.push_back(next);
            }
        }
        None
    }

    /// All tasks ordered so that every task comes after its dependencies.
    /// Deterministic: ties are broken by id (creation order, as ids are UUIDv7).
    pub fn topological_order(&self) -> Vec<TaskId> {
        let mut pending: BTreeMap<TaskId, usize> = self
            .nodes
            .keys()
            .map(|id| (*id, self.deps.get(id).map_or(0, BTreeSet::len)))
            .collect();
        let mut available: BTreeSet<TaskId> = pending
            .iter()
            .filter(|(_, n)| **n == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = available.pop_first() {
            order.push(id);
            for &d in self.dependents.get(&id).into_iter().flatten() {
                if let Some(n) = pending.get_mut(&d) {
                    *n -= 1;
                    if *n == 0 {
                        available.insert(d);
                    }
                }
            }
        }
        debug_assert_eq!(
            order.len(),
            self.nodes.len(),
            "graph is acyclic by construction"
        );
        order
    }

    /// Whether every direct dependency of the task is Completed (true when it has none).
    pub fn dependencies_complete(&self, task: TaskId) -> bool {
        self.incomplete_dependencies(task).is_empty()
    }

    /// Direct dependencies that are not Completed.
    pub fn incomplete_dependencies(&self, task: TaskId) -> Vec<TaskId> {
        self.deps
            .get(&task)
            .into_iter()
            .flatten()
            .copied()
            .filter(|d| !self.is_completed(*d))
            .collect()
    }

    /// Tasks on which work could start now: not yet started (Backlog, Planned,
    /// Ready, Waiting or Blocked) with every dependency Completed.
    pub fn ready_set(&self) -> Vec<TaskId> {
        self.nodes
            .values()
            .filter(|n| n.status.is_pre_work() && self.dependencies_complete(n.id))
            .map(|n| n.id)
            .collect()
    }

    /// Everything the task depends on, directly or indirectly, in id order.
    pub fn transitive_dependencies(&self, task: TaskId) -> Vec<TaskId> {
        Self::reach(&self.deps, task)
    }

    /// Everything that depends on the task, directly or indirectly, in id order.
    pub fn transitive_dependents(&self, task: TaskId) -> Vec<TaskId> {
        Self::reach(&self.dependents, task)
    }

    /// Every upstream task that still stands between this task and being
    /// startable: its transitive dependencies that are not Completed.
    pub fn transitive_blockers(&self, task: TaskId) -> Vec<TaskId> {
        self.transitive_dependencies(task)
            .into_iter()
            .filter(|d| !self.is_completed(*d))
            .collect()
    }

    /// Unfinished tasks that (transitively) depend on a Failed or Cancelled
    /// task, with the broken tasks responsible. These cannot finish until
    /// someone retries, replaces or removes the broken dependency.
    pub fn blocked_by_broken(&self) -> Vec<BrokenChain> {
        self.nodes
            .values()
            .filter(|n| !n.status.is_terminal())
            .filter_map(|n| {
                let broken: Vec<TaskId> = self
                    .transitive_dependencies(n.id)
                    .into_iter()
                    .filter(|d| self.nodes.get(d).is_some_and(|x| x.status.is_broken()))
                    .collect();
                (!broken.is_empty()).then_some(BrokenChain { task: n.id, broken })
            })
            .collect()
    }

    /// The longest chain of remaining work, weighted by estimated effort.
    ///
    /// Completed and Cancelled tasks are done or gone and are left out.
    /// Tasks without an estimate count as `default_effort` (and are tallied in
    /// `unestimated`) so that unestimated chains do not vanish from the answer.
    /// Returns `None` when no work remains.
    pub fn critical_path(&self, default_effort: f64) -> Option<CriticalPath> {
        let remaining = |id: &TaskId| self.nodes.get(id).is_some_and(|n| !n.status.is_terminal());
        let weight = |id: &TaskId| {
            self.nodes
                .get(id)
                .and_then(|n| n.effort)
                .unwrap_or(default_effort)
                .max(0.0)
        };

        // Longest distance ending at each node, with the predecessor that achieved it.
        let mut best: BTreeMap<TaskId, (f64, Option<TaskId>)> = BTreeMap::new();
        for id in self
            .topological_order()
            .into_iter()
            .filter(|id| remaining(id))
        {
            let mut via: Option<(f64, TaskId)> = None;
            for d in self
                .deps
                .get(&id)
                .into_iter()
                .flatten()
                .filter(|d| remaining(d))
            {
                if let Some((dist, _)) = best.get(d)
                    && via.is_none_or(|(cur, _)| *dist > cur)
                {
                    via = Some((*dist, *d));
                }
            }
            best.insert(
                id,
                (
                    weight(&id) + via.map_or(0.0, |(d, _)| d),
                    via.map(|(_, p)| p),
                ),
            );
        }

        let mut end: Option<(TaskId, f64)> = None;
        for (id, (dist, _)) in &best {
            if end.is_none_or(|(_, cur)| *dist > cur) {
                end = Some((*id, *dist));
            }
        }
        let (end, total_effort) = end?;
        let mut tasks = vec![end];
        let mut at = end;
        while let Some((_, Some(p))) = best.get(&at) {
            tasks.push(*p);
            at = *p;
        }
        tasks.reverse();
        let unestimated = tasks
            .iter()
            .filter(|id| self.nodes.get(id).is_some_and(|n| n.effort.is_none()))
            .count();
        Some(CriticalPath {
            tasks,
            total_effort,
            unestimated,
        })
    }

    fn is_completed(&self, id: TaskId) -> bool {
        self.nodes
            .get(&id)
            .is_some_and(|n| n.status == TaskStatus::Completed)
    }

    fn reach(edges: &BTreeMap<TaskId, BTreeSet<TaskId>>, start: TaskId) -> Vec<TaskId> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<TaskId> = edges.get(&start).into_iter().flatten().copied().collect();
        while let Some(id) = stack.pop() {
            if seen.insert(id) {
                stack.extend(edges.get(&id).into_iter().flatten().copied());
            }
        }
        seen.into_iter().collect()
    }
}

#[cfg(test)]
mod tests;
