//! AV-73 — Codebase Tour Director.
//!
//! Onboarding by `tree` output is archaeology, not a tour. Given nodes
//! (entry points, modules, tests, docs) with dependency edges and a set
//! of roots, this core directs a breadth-first walk: roots first, then
//! what they depend on, layer by layer, each stop carrying its kind,
//! depth, and one-line summary. Missing references and never-reached
//! nodes are reported separately so the host can show "the tour doesn't
//! cover these yet" instead of silently omitting them.
//!
//! This is **not** the skeleton reader (AV-13): that folds one file for
//! skimming; this orders a whole workspace for a newcomer.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TourNode {
    pub id: String,
    pub kind: String,
    pub summary: String,
    pub deps: Vec<String>,
}

impl TourNode {
    pub fn new(
        id: impl Into<String>,
        kind: impl Into<String>,
        summary: impl Into<String>,
        deps: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: kind.into(),
            summary: summary.into(),
            deps,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TourStop {
    pub id: String,
    pub kind: String,
    pub depth: usize,
    pub summary: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tour {
    pub stops: Vec<TourStop>,
    /// Referenced ids (roots or deps) with no node.
    pub missing: Vec<String>,
    /// Nodes the walk never reached.
    pub unreached: Vec<String>,
}

/// Breadth-first tour from `roots` following `deps` edges. Duplicate
/// roots and re-encountered nodes (including cycles) are visited once.
pub fn tour(nodes: &[TourNode], roots: &[&str]) -> Tour {
    let by_id: BTreeMap<&str, &TourNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut visited: BTreeSet<&str> = BTreeSet::new();
    let mut missing: BTreeSet<String> = BTreeSet::new();
    let mut stops: Vec<TourStop> = Vec::new();
    let mut queue: VecDeque<(&str, usize)> = VecDeque::new();
    for root in roots {
        if by_id.contains_key(root) {
            if visited.insert(root) {
                queue.push_back((root, 0));
            }
        } else {
            missing.insert(root.to_string());
        }
    }
    while let Some((id, depth)) = queue.pop_front() {
        let node = by_id[id];
        stops.push(TourStop {
            id: id.to_string(),
            kind: node.kind.clone(),
            depth,
            summary: node.summary.clone(),
        });
        for dep in &node.deps {
            if by_id.contains_key(dep.as_str()) {
                if visited.insert(dep.as_str()) {
                    queue.push_back((dep.as_str(), depth + 1));
                }
            } else {
                missing.insert(dep.clone());
            }
        }
    }
    let unreached: Vec<String> = by_id
        .keys()
        .filter(|id| !visited.contains(**id))
        .map(|id| id.to_string())
        .collect();
    Tour {
        stops,
        missing: missing.into_iter().collect(),
        unreached,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<TourNode> {
        vec![
            TourNode::new(
                "main",
                "entry",
                "process entry",
                vec!["app".into(), "cli".into()],
            ),
            TourNode::new("app", "module", "editor shell", vec!["editor".into()]),
            TourNode::new(
                "cli",
                "module",
                "argument parsing",
                vec!["editor".into(), "ghost".into()],
            ),
            TourNode::new("editor", "module", "document model", vec![]),
            TourNode::new("orphan", "module", "never wired in", vec![]),
        ]
    }

    #[test]
    fn tour_is_breadth_first_from_the_roots() {
        let tour = tour(&fixture(), &["main"]);
        let ids: Vec<&str> = tour.stops.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "app", "cli", "editor"]);
        assert_eq!(tour.stops[0].depth, 0);
        assert_eq!(tour.stops[3].depth, 2);
    }

    #[test]
    fn missing_and_unreached_are_reported_separately() {
        let tour = tour(&fixture(), &["main", "nowhere"]);
        assert_eq!(tour.missing, vec!["ghost", "nowhere"]);
        assert_eq!(tour.unreached, vec!["orphan"]);
    }

    #[test]
    fn cycles_terminate_and_duplicate_roots_visit_once() {
        let nodes = vec![
            TourNode::new("a", "module", "a", vec!["b".into()]),
            TourNode::new("b", "module", "b", vec!["a".into()]),
        ];
        let tour = tour(&nodes, &["a", "a", "b"]);
        assert_eq!(tour.stops.len(), 2);
        assert!(tour.unreached.is_empty());
    }
}
