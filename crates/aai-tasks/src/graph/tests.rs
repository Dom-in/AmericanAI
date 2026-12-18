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
