//! Dependency-graph helpers over string keys. Pure.

use std::collections::{HashMap, HashSet};

/// A dependency graph: `edges[k]` are the nodes `k` depends on. `order`
/// fixes the iteration order so results are deterministic.
pub(crate) struct Graph<'a> {
    pub order: Vec<&'a str>,
    pub edges: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Graph<'a> {
    pub fn new() -> Self {
        Self {
            order: Vec::new(),
            edges: HashMap::new(),
        }
    }

    /// Add a node (once) and its dependencies. Self-references are ignored
    /// here; they are reported separately.
    pub fn add(&mut self, node: &'a str, deps: impl IntoIterator<Item = &'a str>) {
        if !self.edges.contains_key(node) {
            self.order.push(node);
        }
        let entry = self.edges.entry(node).or_default();
        for d in deps {
            if d != node && !entry.contains(&d) {
                entry.push(d);
            }
        }
    }

    /// Every dependency cycle found by a depth-first walk, each as the path
    /// `a, b, c, a`. Edges to unknown nodes are ignored.
    pub fn cycles(&self) -> Vec<Vec<String>> {
        const GREY: u8 = 1;
        const BLACK: u8 = 2;
        let mut colour: HashMap<&str, u8> = HashMap::new();
        let mut found: Vec<Vec<String>> = Vec::new();
        let mut seen: HashSet<Vec<&str>> = HashSet::new();
        let none: Vec<&str> = Vec::new();

        for &start in &self.order {
            if colour.contains_key(start) {
                continue;
            }
            let mut stack: Vec<(&str, usize)> = vec![(start, 0)];
            let mut path: Vec<&str> = vec![start];
            colour.insert(start, GREY);
            while let Some((node, idx)) = stack.last_mut() {
                let deps = self.edges.get(*node).unwrap_or(&none);
                if let Some(&next) = deps.get(*idx) {
                    *idx += 1;
                    if !self.edges.contains_key(next) {
                        continue;
                    }
                    match colour.get(next).copied() {
                        None => {
                            colour.insert(next, GREY);
                            stack.push((next, 0));
                            path.push(next);
                        }
                        Some(GREY) => {
                            if let Some(pos) = path.iter().position(|p| *p == next) {
                                let mut members: Vec<&str> = path[pos..].to_vec();
                                let mut canonical = members.clone();
                                canonical.sort_unstable();
                                if seen.insert(canonical) {
                                    members.push(next);
                                    found.push(members.into_iter().map(str::to_string).collect());
                                }
                            }
                        }
                        Some(_) => {}
                    }
                } else {
                    colour.insert(*node, BLACK);
                    stack.pop();
                    path.pop();
                }
            }
        }
        found
    }

    /// Nodes ordered so that every node comes after what it depends on, ties
    /// broken by insertion order. `None` when the graph has a cycle.
    pub fn topological(&self) -> Option<Vec<&'a str>> {
        let mut done: HashSet<&str> = HashSet::new();
        let mut out: Vec<&'a str> = Vec::with_capacity(self.order.len());
        let none: Vec<&str> = Vec::new();
        while out.len() < self.order.len() {
            let next = self.order.iter().copied().find(|n| {
                !done.contains(n)
                    && self
                        .edges
                        .get(n)
                        .unwrap_or(&none)
                        .iter()
                        .all(|d| done.contains(d) || !self.edges.contains_key(d))
            })?;
            done.insert(next);
            out.push(next);
        }
        Some(out)
    }

    /// The longest dependency chain, as the nodes on it from first to last.
    /// `None` when the graph has a cycle.
    pub fn longest_chain(&self) -> Option<Vec<String>> {
        let order = self.topological()?;
        let mut depth: HashMap<&str, (usize, Option<&str>)> = HashMap::new();
        let none: Vec<&str> = Vec::new();
        let mut deepest: Option<&str> = None;
        for node in order {
            let mut best: (usize, Option<&str>) = (1, None);
            for d in self.edges.get(node).unwrap_or(&none) {
                if let Some((dd, _)) = depth.get(d)
                    && dd + 1 > best.0
                {
                    best = (dd + 1, Some(d));
                }
            }
            depth.insert(node, best);
            if deepest.is_none_or(|cur| depth.get(cur).is_some_and(|c| best.0 > c.0)) {
                deepest = Some(node);
            }
        }
        let mut chain: Vec<String> = Vec::new();
        let mut cursor = deepest;
        while let Some(node) = cursor {
            chain.push(node.to_string());
            cursor = depth.get(node).and_then(|(_, prev)| *prev);
        }
        chain.reverse();
        Some(chain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph<'a>(edges: &[(&'a str, &[&'a str])]) -> Graph<'a> {
        let mut g = Graph::new();
        for (n, deps) in edges {
            g.add(n, deps.iter().copied());
        }
        g
    }

    #[test]
    fn finds_the_cycle_path() {
        let g = graph(&[("a", &["c"]), ("b", &["a"]), ("c", &["b"]), ("d", &["a"])]);
        let cycles = g.cycles();
        assert_eq!(cycles, vec![vec!["a", "c", "b", "a"]]);
        assert!(g.topological().is_none());
        assert!(g.longest_chain().is_none());
    }

    #[test]
    fn orders_and_measures_an_acyclic_graph() {
        let g = graph(&[
            ("ship", &["test"]),
            ("test", &["build"]),
            ("build", &[]),
            ("docs", &[]),
        ]);
        assert!(g.cycles().is_empty());
        assert_eq!(
            g.topological().unwrap(),
            vec!["build", "test", "ship", "docs"]
        );
        assert_eq!(g.longest_chain().unwrap(), vec!["build", "test", "ship"]);
    }

    #[test]
    fn unknown_targets_and_self_edges_are_ignored() {
        let g = graph(&[("a", &["a", "ghost"])]);
        assert!(g.cycles().is_empty());
        assert_eq!(g.topological().unwrap(), vec!["a"]);
    }
}
