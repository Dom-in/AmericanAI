use crate::error::TaskError;
use crate::graph::{DependencyGraph, GraphNode};
use crate::model::Task;
use aai_core::id::TaskId;
use std::collections::HashMap;

/// A company's tasks and dependency edges loaded into memory.
pub(crate) struct Snapshot {
    /// Oldest first.
    pub tasks: Vec<Task>,
    /// `(task, depends_on)`.
    pub edges: Vec<(TaskId, TaskId)>,
}

impl Snapshot {
    /// Build the dependency graph. Fails if stored edges are corrupt (cyclic or cross-company).
    pub fn graph(&self) -> Result<DependencyGraph, TaskError> {
        graph_of(self.tasks.iter(), self.edges.iter().copied())
    }

    pub fn by_id(&self) -> HashMap<TaskId, &Task> {
        self.tasks.iter().map(|t| (t.id, t)).collect()
    }
}

/// Graph over the given tasks; edges touching tasks outside the set are ignored.
pub(crate) fn graph_of<'a>(
    tasks: impl Iterator<Item = &'a Task> + Clone,
    edges: impl Iterator<Item = (TaskId, TaskId)>,
) -> Result<DependencyGraph, TaskError> {
    let nodes = tasks.map(|t| GraphNode {
        id: t.id,
        company: t.company,
        status: t.status,
        effort: t.spec.estimated_effort,
    });
    let mut g = DependencyGraph::new();
    for n in nodes {
        g.add_node(n);
    }
    for (task, depends_on) in edges {
        if g.contains(task) && g.contains(depends_on) {
            g.add_dependency(task, depends_on)?;
        }
    }
    Ok(g)
}
