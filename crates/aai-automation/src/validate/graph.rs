//! Graph checks: cycles and unreachable steps.

use super::*;

/// Cycles and unreachable steps.
pub(super) fn check_graph(r: &mut Report, spec: &WorkflowSpec) {
    let graph: BTreeMap<&str, Vec<&str>> = spec
        .steps
        .iter()
        .map(|s| {
            (
                s.id.as_str(),
                s.exits().into_iter().filter_map(|(_, t)| t).collect(),
            )
        })
        .collect();

    // Iterative three-colour depth-first search from every node, so cycles in
    // unreachable parts are found too.
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        InProgress,
        Done,
    }
    let mut marks: BTreeMap<&str, Mark> = BTreeMap::new();
    let mut cyclic: BTreeSet<&str> = BTreeSet::new();
    for start in graph.keys().copied() {
        if marks.contains_key(start) {
            continue;
        }
        let mut stack: Vec<(&str, usize)> = vec![(start, 0)];
        marks.insert(start, Mark::InProgress);
        while let Some((node, next_child)) = stack.last().copied() {
            let children = graph.get(node).map(Vec::as_slice).unwrap_or_default();
            match children.get(next_child) {
                Some(child) => {
                    if let Some(top) = stack.last_mut() {
                        top.1 += 1;
                    }
                    match marks.get(child) {
                        Some(Mark::InProgress) => {
                            cyclic.insert(child);
                        }
                        Some(Mark::Done) => {}
                        None if graph.contains_key(child) => {
                            marks.insert(child, Mark::InProgress);
                            stack.push((child, 0));
                        }
                        None => {}
                    }
                }
                None => {
                    marks.insert(node, Mark::Done);
                    stack.pop();
                }
            }
        }
    }
    for id in &cyclic {
        r.error(
            format!("steps[{id}]"),
            "cycle",
            format!("step '{id}' can be reached from itself; loops inside a run are not supported"),
        );
    }

    let mut reachable: BTreeSet<&str> = BTreeSet::new();
    let mut todo = vec![spec.entry.as_str()];
    while let Some(id) = todo.pop() {
        if graph.contains_key(id) && reachable.insert(id) {
            todo.extend(graph.get(id).into_iter().flatten().copied());
        }
    }
    if graph.contains_key(spec.entry.as_str()) {
        for id in graph.keys().filter(|id| !reachable.contains(**id)) {
            r.warning(
                format!("steps[{id}]"),
                "unreachable",
                format!("step '{id}' is never reached from the entry step"),
            );
        }
    }
}
