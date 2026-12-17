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
mod tests {
    use super::*;
    use TaskStatus::*;

    struct Fixture {
        g: DependencyGraph,
        company: CompanyId,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                g: DependencyGraph::new(),
                company: CompanyId::new(),
            }
        }

        fn task(&mut self, status: TaskStatus, effort: Option<f64>) -> TaskId {
            let id = TaskId::new();
            self.g.add_node(GraphNode {
                id,
                company: self.company,
                status,
                effort,
            });
            id
        }

        fn tasks<const N: usize>(&mut self, status: TaskStatus) -> [TaskId; N] {
            std::array::from_fn(|_| self.task(status, None))
        }

        fn set(&mut self, id: TaskId, status: TaskStatus) {
            let mut n = self.g.node(id).unwrap().clone();
            n.status = status;
            self.g.add_node(n);
        }
    }

    #[test]
    fn self_dependency_is_rejected() {
        let mut f = Fixture::new();
        let a = f.task(Backlog, None);
        assert_eq!(
            f.g.add_dependency(a, a),
            Err(GraphError::Cycle { path: vec![a, a] })
        );
    }

    #[test]
    fn two_cycle_is_rejected_with_its_path() {
        let mut f = Fixture::new();
        let [a, b] = f.tasks(Backlog);
        assert_eq!(f.g.add_dependency(a, b), Ok(true));
        assert_eq!(
            f.g.add_dependency(b, a),
            Err(GraphError::Cycle {
                path: vec![b, a, b]
            })
        );
        // The rejected edge left no trace.
        assert!(f.g.dependencies(b).is_empty());
        assert_eq!(f.g.dependents(b), vec![a]);
    }

    #[test]
    fn long_cycle_is_rejected_with_the_full_path() {
        let mut f = Fixture::new();
        let [a, b, c, d, e] = f.tasks(Backlog);
        // a -> b -> c -> d -> e ("depends on")
        for (x, y) in [(a, b), (b, c), (c, d), (d, e)] {
            f.g.add_dependency(x, y).unwrap();
        }
        let err = f.g.add_dependency(e, a).unwrap_err();
        assert_eq!(
            err,
            GraphError::Cycle {
                path: vec![e, a, b, c, d, e]
            }
        );
        let msg = err.to_string();
        assert!(
            msg.starts_with("dependency cycle: ") && msg.matches(" -> ").count() == 5,
            "{msg}"
        );
        // A shortcut that does not close a loop is fine.
        assert_eq!(f.g.add_dependency(a, e), Ok(true));
    }

    #[test]
    fn cycle_path_is_the_shortest_loop() {
        let mut f = Fixture::new();
        let [a, b, c, d] = f.tasks(Backlog);
        // Two routes from a to d: a->b->c->d and a->d.
        for (x, y) in [(a, b), (b, c), (c, d), (a, d)] {
            f.g.add_dependency(x, y).unwrap();
        }
        assert_eq!(
            f.g.add_dependency(d, a),
            Err(GraphError::Cycle {
                path: vec![d, a, d]
            })
        );
    }

    #[test]
    fn duplicate_edges_are_idempotent() {
        let mut f = Fixture::new();
        let [a, b] = f.tasks(Backlog);
        assert_eq!(f.g.add_dependency(a, b), Ok(true));
        assert_eq!(f.g.add_dependency(a, b), Ok(false));
        assert_eq!(f.g.dependencies(a), vec![b]);
    }

    #[test]
    fn unknown_and_cross_company_edges_are_rejected() {
        let mut f = Fixture::new();
        let a = f.task(Backlog, None);
        let ghost = TaskId::new();
        assert_eq!(
            f.g.add_dependency(a, ghost),
            Err(GraphError::UnknownTask(ghost))
        );
        assert_eq!(
            f.g.add_dependency(ghost, a),
            Err(GraphError::UnknownTask(ghost))
        );

        let foreign = TaskId::new();
        f.g.add_node(GraphNode {
            id: foreign,
            company: CompanyId::new(),
            status: Backlog,
            effort: None,
        });
        assert_eq!(
            f.g.add_dependency(a, foreign),
            Err(GraphError::CrossCompany {
                task: a,
                depends_on: foreign
            })
        );
    }

    #[test]
    fn from_parts_rejects_corrupt_cyclic_data() {
        let company = CompanyId::new();
        let [a, b] = [TaskId::new(), TaskId::new()];
        let nodes = [a, b].map(|id| GraphNode {
            id,
            company,
            status: Backlog,
            effort: None,
        });
        assert!(matches!(
            DependencyGraph::from_parts(nodes, [(a, b), (b, a)]),
            Err(GraphError::Cycle { .. })
        ));
    }

    #[test]
    fn remove_dependency_updates_both_directions() {
        let mut f = Fixture::new();
        let [a, b] = f.tasks(Backlog);
        f.g.add_dependency(a, b).unwrap();
        assert!(f.g.remove_dependency(a, b));
        assert!(!f.g.remove_dependency(a, b));
        assert!(f.g.dependencies(a).is_empty() && f.g.dependents(b).is_empty());
        // With the edge gone the reverse edge is now legal.
        assert_eq!(f.g.add_dependency(b, a), Ok(true));
    }

    #[test]
    fn topological_order_puts_dependencies_first() {
        let mut f = Fixture::new();
        let [a, b, c, d, e] = f.tasks(Backlog);
        // Diamond: d depends on b and c, which depend on a. e is unrelated.
        for (x, y) in [(d, b), (d, c), (b, a), (c, a)] {
            f.g.add_dependency(x, y).unwrap();
        }
        let order = f.g.topological_order();
        assert_eq!(order.len(), 5);
        let pos = |id| order.iter().position(|x| *x == id).unwrap();
        assert!(pos(a) < pos(b) && pos(a) < pos(c) && pos(b) < pos(d) && pos(c) < pos(d));
        assert!(order.contains(&e));
        assert_eq!(
            order,
            f.g.topological_order(),
            "order must be deterministic"
        );
    }

    #[test]
    fn ready_set_requires_all_dependencies_completed() {
        let mut f = Fixture::new();
        let [a, b, c] = f.tasks(Planned);
        let free = f.task(Backlog, None);
        let running = f.task(InProgress, None);
        f.g.add_dependency(c, a).unwrap();
        f.g.add_dependency(c, b).unwrap();
        assert_eq!(f.g.ready_set(), vec![a, b, free]);

        f.set(a, Completed);
        assert_eq!(f.g.ready_set(), vec![b, free], "c still waits for b");
        f.set(b, Completed);
        assert_eq!(f.g.ready_set(), vec![c, free]);
        assert!(
            !f.g.ready_set().contains(&running),
            "started tasks are not in the ready set"
        );

        // A failed or cancelled dependency does not satisfy anyone.
        f.set(b, Cancelled);
        assert_eq!(f.g.ready_set(), vec![free]);
        assert_eq!(f.g.incomplete_dependencies(c), vec![b]);
    }

    #[test]
    fn transitive_blockers_are_the_incomplete_upstream_tasks() {
        let mut f = Fixture::new();
        let [a, b, c, d] = f.tasks(Planned);
        // d -> c -> b -> a, and d -> a directly.
        for (x, y) in [(d, c), (c, b), (b, a), (d, a)] {
            f.g.add_dependency(x, y).unwrap();
        }
        assert_eq!(f.g.transitive_dependencies(d), vec![a, b, c]);
        assert_eq!(f.g.transitive_blockers(d), vec![a, b, c]);
        f.set(a, Completed);
        assert_eq!(f.g.transitive_blockers(d), vec![b, c]);
        assert_eq!(f.g.transitive_blockers(b), Vec::<TaskId>::new());
        assert_eq!(f.g.transitive_dependents(a), vec![b, c, d]);
        assert!(f.g.transitive_dependents(d).is_empty());
    }

    #[test]
    fn broken_dependencies_poison_everything_downstream() {
        let mut f = Fixture::new();
        let [a, b, c, d] = f.tasks(Planned);
        let unrelated = f.task(Planned, None);
        for (x, y) in [(b, a), (c, b), (d, c)] {
            f.g.add_dependency(x, y).unwrap();
        }
        assert!(f.g.blocked_by_broken().is_empty());

        f.set(a, Failed);
        let blocked = f.g.blocked_by_broken();
        assert_eq!(
            blocked.iter().map(|b| b.task).collect::<Vec<_>>(),
            vec![b, c, d]
        );
        assert!(blocked.iter().all(|x| x.broken == vec![a]));
        assert!(!blocked.iter().any(|x| x.task == unrelated));

        // Two broken ancestors are both reported; finished tasks are not "blocked".
        f.set(c, Cancelled);
        let blocked = f.g.blocked_by_broken();
        assert_eq!(
            blocked.iter().map(|b| b.task).collect::<Vec<_>>(),
            vec![b, d]
        );
        assert_eq!(blocked[1].broken, vec![a, c]);
    }

    #[test]
    fn critical_path_follows_the_heaviest_chain() {
        let mut f = Fixture::new();
        let a = f.task(Planned, Some(2.0));
        let b = f.task(Planned, Some(10.0));
        let c = f.task(Planned, Some(1.0));
        let d = f.task(Planned, Some(3.0));
        // d depends on b and c; b and c depend on a. Heaviest: a(2) b(10) d(3) = 15.
        for (x, y) in [(d, b), (d, c), (b, a), (c, a)] {
            f.g.add_dependency(x, y).unwrap();
        }
        let cp = f.g.critical_path(1.0).unwrap();
        assert_eq!(cp.tasks, vec![a, b, d]);
        assert_eq!(cp.total_effort, 15.0);
        assert_eq!(cp.unestimated, 0);

        // Completed work drops off the path.
        f.set(a, Completed);
        let cp = f.g.critical_path(1.0).unwrap();
        assert_eq!(cp.tasks, vec![b, d]);
        assert_eq!(cp.total_effort, 13.0);
    }

    #[test]
    fn critical_path_counts_unestimated_tasks_at_the_default() {
        let mut f = Fixture::new();
        let [a, b, c] = f.tasks(Planned);
        let big = f.task(Planned, Some(2.5));
        f.g.add_dependency(b, a).unwrap();
        f.g.add_dependency(c, b).unwrap();
        let cp = f.g.critical_path(1.0).unwrap();
        assert_eq!(cp.tasks, vec![a, b, c]);
        assert_eq!(cp.total_effort, 3.0);
        assert_eq!(cp.unestimated, 3);
        // With a zero default the single estimated task wins.
        assert_eq!(f.g.critical_path(0.0).unwrap().tasks, vec![big]);
    }

    #[test]
    fn critical_path_is_none_when_nothing_remains() {
        let mut f = Fixture::new();
        assert!(f.g.critical_path(1.0).is_none());
        f.task(Completed, Some(5.0));
        f.task(Cancelled, Some(5.0));
        assert!(f.g.critical_path(1.0).is_none());
    }
}
