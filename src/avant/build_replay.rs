//! AV-62 — Hermetic Build Replay Planner.
//!
//! When a handful of inputs change, which build steps must replay, and in
//! what order? Given a static node graph (each node names its input files
//! and its dependency nodes), this core computes the affected set by
//! reverse reachability from changed inputs and emits a deterministic
//! topological replay order — dependencies always before dependents.
//! Cycles and missing dependencies are reported, never panicked on, so a
//! host can surface a broken graph instead of hanging a build.
//!
//! This is **not** DAG planning (in flight): that schedules agent work;
//! this computes cache invalidation over build-shaped graphs.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildNode {
    pub id: String,
    pub inputs: Vec<String>,
    pub deps: Vec<String>,
}

impl BuildNode {
    pub fn new(id: impl Into<String>, inputs: Vec<String>, deps: Vec<String>) -> Self {
        Self {
            id: id.into(),
            inputs,
            deps,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuildPlan {
    /// Affected nodes in replay order (dependencies first).
    pub order: Vec<String>,
    /// The affected set, sorted.
    pub affected: Vec<String>,
    /// Graph problems: `duplicate node: x`, `x depends on missing y`,
    /// or `cycle involving: a, b`.
    pub errors: Vec<String>,
}

/// Plan a replay for `changed_inputs` over `nodes`.
pub fn plan(nodes: &[BuildNode], changed_inputs: &BTreeSet<String>) -> BuildPlan {
    let mut errors = Vec::new();
    let mut by_id: BTreeMap<&str, &BuildNode> = BTreeMap::new();
    for node in nodes {
        if by_id.insert(node.id.as_str(), node).is_some() {
            errors.push(format!("duplicate node: {}", node.id));
        }
    }
    // Reverse adjacency (dependency -> dependents) and missing-dep report.
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in by_id.values() {
        for dep in &node.deps {
            if by_id.contains_key(dep.as_str()) {
                dependents
                    .entry(dep.as_str())
                    .or_default()
                    .push(node.id.as_str());
            } else {
                errors.push(format!("{} depends on missing {}", node.id, dep));
            }
        }
    }
    // Affected = nodes reading a changed input, plus transitive dependents.
    let mut affected: BTreeSet<&str> = BTreeSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    for node in by_id.values() {
        if node
            .inputs
            .iter()
            .any(|input| changed_inputs.contains(input))
        {
            queue.push_back(node.id.as_str());
        }
    }
    while let Some(id) = queue.pop_front() {
        if !affected.insert(id) {
            continue;
        }
        if let Some(next) = dependents.get(id) {
            for dependent in next {
                queue.push_back(dependent);
            }
        }
    }
    // Kahn topological order over the affected subgraph, lexicographic
    // among ready nodes so the plan is byte-for-byte reproducible.
    let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
    let mut ready: BTreeSet<&str> = BTreeSet::new();
    for id in &affected {
        let degree = by_id[*id]
            .deps
            .iter()
            .filter(|dep| affected.contains(dep.as_str()))
            .count();
        indegree.insert(id, degree);
        if degree == 0 {
            ready.insert(id);
        }
    }
    let mut order: Vec<String> = Vec::new();
    while let Some(id) = ready.iter().next().copied() {
        ready.remove(id);
        order.push(id.to_string());
        if let Some(next) = dependents.get(id) {
            for dependent in next {
                if !affected.contains(dependent) {
                    continue;
                }
                let degree = indegree.get_mut(dependent).expect("tracked node");
                *degree = degree.saturating_sub(1);
                if *degree == 0 {
                    ready.insert(dependent);
                }
            }
        }
    }
    if order.len() < affected.len() {
        let placed: BTreeSet<&str> = order.iter().map(|id| id.as_str()).collect();
        let stuck: Vec<&str> = affected
            .iter()
            .filter(|id| !placed.contains(**id))
            .copied()
            .collect();
        errors.push(format!("cycle involving: {}", stuck.join(", ")));
    }
    errors.sort();
    errors.dedup();
    BuildPlan {
        order,
        affected: affected.iter().map(|id| id.to_string()).collect(),
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<BuildNode> {
        vec![
            BuildNode::new("lexer", vec!["lexer.rs".into()], vec![]),
            BuildNode::new("parser", vec!["parser.rs".into()], vec!["lexer".into()]),
            BuildNode::new("codegen", vec!["codegen.rs".into()], vec!["parser".into()]),
            BuildNode::new("docs", vec!["README.md".into()], vec![]),
        ]
    }

    #[test]
    fn changed_input_replays_its_dependents_in_order() {
        let changed: BTreeSet<String> = ["lexer.rs".to_string()].into_iter().collect();
        let plan = plan(&fixture(), &changed);
        assert_eq!(plan.order, vec!["lexer", "parser", "codegen"]);
        assert_eq!(plan.affected, vec!["codegen", "lexer", "parser"]);
        assert!(plan.errors.is_empty());
    }

    #[test]
    fn untouched_subgraphs_stay_out_of_the_plan() {
        let changed: BTreeSet<String> = ["README.md".to_string()].into_iter().collect();
        let plan = plan(&fixture(), &changed);
        assert_eq!(plan.order, vec!["docs"]);
    }

    #[test]
    fn cycles_are_reported_not_hung_on() {
        let nodes = vec![
            BuildNode::new("a", vec!["a.in".into()], vec!["b".into()]),
            BuildNode::new("b", vec!["b.in".into()], vec!["a".into()]),
        ];
        let changed: BTreeSet<String> = ["a.in".to_string()].into_iter().collect();
        let plan = plan(&nodes, &changed);
        assert!(plan.order.is_empty());
        assert_eq!(plan.errors.len(), 1);
        assert!(plan.errors[0].starts_with("cycle involving:"));
    }

    #[test]
    fn missing_dependencies_are_reported() {
        let nodes = vec![BuildNode::new(
            "app",
            vec!["app.rs".into()],
            vec!["ghost".into()],
        )];
        let changed: BTreeSet<String> = ["app.rs".to_string()].into_iter().collect();
        let plan = plan(&nodes, &changed);
        assert_eq!(plan.order, vec!["app"]);
        assert_eq!(plan.errors, vec!["app depends on missing ghost"]);
    }
}
