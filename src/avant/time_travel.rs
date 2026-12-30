//! AV-02 — Causal Time-Travel Graph.
//!
//! Classic undo is a stack: stepping back destroys the future you came
//! from. Here every edit/command is a node in a causal graph and
//! "undo" simply moves the present pointer — editing from an old node
//! grows a *branch* instead of overwriting history. Any node can be
//! revisited, branches can be compared, and the lowest common ancestor
//! of two nodes is their merge base.
//!
//! This is **not** checkpoints (linear restore points): the history is
//! a branching graph you navigate, and no state is ever thrown away
//! implicitly. Parents must be added before children, which keeps the
//! graph acyclic by construction.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: u64,
    pub parents: Vec<u64>,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct HistoryGraph {
    nodes: Vec<Node>,
}

impl HistoryGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Add a node. Returns `false` (and adds nothing) when the id is a
    /// duplicate or a parent does not exist yet.
    pub fn add(&mut self, id: u64, parents: &[u64], label: &str) -> bool {
        if self.nodes.iter().any(|n| n.id == id) {
            return false;
        }
        if parents
            .iter()
            .any(|p| !self.nodes.iter().any(|n| n.id == *p))
        {
            return false;
        }
        self.nodes.push(Node {
            id,
            parents: parents.to_vec(),
            label: label.to_string(),
        });
        true
    }

    pub fn node(&self, id: u64) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Longest causal chain from a root to `id` (root = depth 0).
    /// Parents always precede children in insertion order, so one pass
    /// in insertion order computes every depth exactly.
    fn depth_of(&self, id: u64) -> usize {
        let mut depths: Vec<(u64, usize)> = Vec::with_capacity(self.nodes.len());
        let mut result = 0;
        for node in &self.nodes {
            let mut depth = 0;
            for parent in &node.parents {
                if let Some((_, parent_depth)) = depths.iter().find(|(pid, _)| pid == parent) {
                    depth = depth.max(parent_depth + 1);
                }
            }
            if node.id == id {
                result = depth;
            }
            depths.push((node.id, depth));
        }
        result
    }

    /// All ancestors of `id` (excluding itself), in deterministic
    /// parent-order traversal with duplicates removed.
    pub fn ancestors(&self, id: u64) -> Vec<u64> {
        let mut out: Vec<u64> = Vec::new();
        let mut stack: Vec<u64> = match self.node(id) {
            Some(node) => node.parents.iter().rev().copied().collect(),
            None => return out,
        };
        while let Some(current) = stack.pop() {
            if out.contains(&current) {
                continue;
            }
            out.push(current);
            if let Some(node) = self.node(current) {
                for parent in node.parents.iter().rev() {
                    stack.push(*parent);
                }
            }
        }
        out
    }

    /// Causal replay order from the root(s) to `id`, inclusive:
    /// ancestors in reverse discovery order is *not* topological in
    /// general, so this walks depth-first and emits post-order.
    pub fn replay_path(&self, id: u64) -> Vec<u64> {
        fn visit(graph: &HistoryGraph, id: u64, seen: &mut Vec<u64>, out: &mut Vec<u64>) {
            if seen.contains(&id) {
                return;
            }
            seen.push(id);
            if let Some(node) = graph.node(id) {
                for parent in &node.parents {
                    visit(graph, *parent, seen, out);
                }
            }
            out.push(id);
        }
        let mut seen = Vec::new();
        let mut out = Vec::new();
        if self.node(id).is_some() {
            visit(self, id, &mut seen, &mut out);
        }
        out
    }

    /// Lowest (deepest) common ancestor of `a` and `b` — the natural
    /// merge base when two time-travel branches are reunited.
    pub fn lowest_common_ancestor(&self, a: u64, b: u64) -> Option<u64> {
        if self.node(a).is_none() || self.node(b).is_none() {
            return None;
        }
        let mut b_side: Vec<u64> = vec![b];
        b_side.extend(self.ancestors(b));
        let mut a_side: Vec<u64> = vec![a];
        a_side.extend(self.ancestors(a));
        let mut best: Option<u64> = None;
        let mut best_depth = 0usize;
        for candidate in a_side {
            if !b_side.contains(&candidate) {
                continue;
            }
            let depth = self.depth_of(candidate);
            if best.is_none() || depth > best_depth {
                best = Some(candidate);
                best_depth = depth;
            }
        }
        best
    }

    /// Branch tips: nodes nothing else points back to — the live heads
    /// of each timeline currently present in the graph.
    pub fn tips(&self) -> Vec<u64> {
        self.nodes
            .iter()
            .filter(|node| {
                !self
                    .nodes
                    .iter()
                    .any(|other| other.parents.contains(&node.id))
            })
            .map(|node| node.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diamond() -> HistoryGraph {
        // 1 -> 2 -> 4 and 1 -> 3 -> 4 (merge node 4 has two parents).
        let mut g = HistoryGraph::new();
        assert!(g.add(1, &[], "root"));
        assert!(g.add(2, &[1], "edit a"));
        assert!(g.add(3, &[1], "edit b"));
        assert!(g.add(4, &[2, 3], "merge"));
        g
    }

    #[test]
    fn replay_path_is_causal_order() {
        let g = diamond();
        assert_eq!(g.replay_path(4), vec![1, 2, 3, 4]);
        assert_eq!(g.replay_path(2), vec![1, 2]);
        assert!(g.replay_path(99).is_empty());
    }

    #[test]
    fn lca_finds_branch_point_and_merge_base() {
        let g = diamond();
        assert_eq!(g.lowest_common_ancestor(2, 3), Some(1));
        assert_eq!(g.lowest_common_ancestor(4, 3), Some(3));
        assert_eq!(g.lowest_common_ancestor(4, 4), Some(4));
        assert_eq!(g.lowest_common_ancestor(4, 99), None);
    }

    #[test]
    fn tips_are_live_branch_heads() {
        let mut g = diamond();
        assert_eq!(g.tips(), vec![4]);
        assert!(g.add(5, &[2], "branch from 2"));
        assert_eq!(g.tips(), vec![4, 5]);
    }

    #[test]
    fn duplicate_ids_and_missing_parents_are_rejected() {
        let mut g = HistoryGraph::new();
        assert!(g.add(1, &[], "root"));
        assert!(!g.add(1, &[], "again"));
        assert!(!g.add(2, &[42], "orphan"));
        assert_eq!(g.len(), 1);
    }

    #[test]
    fn ancestors_exclude_self_and_deduplicate() {
        let g = diamond();
        let ancestors = g.ancestors(4);
        assert_eq!(ancestors.len(), 3);
        assert!(ancestors.contains(&1) && ancestors.contains(&2) && ancestors.contains(&3));
        assert!(!ancestors.contains(&4));
    }
}
