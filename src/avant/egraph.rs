//! AV-23 — Equality-Saturation Engine (e-graph, extraction-grade).
//!
//! Rewrite-based optimizers usually commit to one rewrite order and
//! destroy the alternatives. Equality saturation keeps *every*
//! equivalent form alive in an e-graph: terms are interned in an
//! arena, union-find classes collect all terms known equal, and a
//! saturation loop applies algebraic laws (identity, constants,
//! commutativity, associativity) as unions — never destructive
//! rewrites. At the end, extraction picks the cheapest term in a
//! class under a cost model: `x + 0` collapses to `x`, `(a+b)+c`
//! and `c+(b+a)` are recognised as the same class, arithmetic folds
//! to constants. This is the machinery behind egg-style optimizers,
//! pointed at termed's refactors and expression simplification.
//!
//! This is **not** DAG planning (in flight): the graph here is over
//! expression equivalence, not task execution order.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermKind {
    Var(String),
    Const(i64),
    Add(usize, usize),
    Mul(usize, usize),
    Neg(usize),
}

impl TermKind {
    fn children(&self) -> Vec<usize> {
        match self {
            TermKind::Var(_) | TermKind::Const(_) => Vec::new(),
            TermKind::Add(a, b) | TermKind::Mul(a, b) => vec![*a, *b],
            TermKind::Neg(a) => vec![*a],
        }
    }

    fn render(&self, parts: &[String]) -> String {
        match self {
            TermKind::Var(name) => name.clone(),
            TermKind::Const(value) => value.to_string(),
            TermKind::Add(_, _) => format!("({} + {})", parts[0], parts[1]),
            TermKind::Mul(_, _) => format!("({} * {})", parts[0], parts[1]),
            TermKind::Neg(_) => format!("(-{})", parts[0]),
        }
    }

    /// Cost charged for the node itself during extraction; children
    /// add their own. Node cost dwarfs leaf cost so smaller forms win.
    fn node_cost(&self) -> i64 {
        match self {
            TermKind::Var(_) | TermKind::Const(_) => 1,
            TermKind::Neg(_) => 4,
            TermKind::Add(_, _) | TermKind::Mul(_, _) => 10,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EGraph {
    terms: Vec<TermKind>,
    parent: Vec<usize>,
}

impl EGraph {
    pub fn new() -> Self {
        Self {
            terms: Vec::new(),
            parent: Vec::new(),
        }
    }

    pub fn term_count(&self) -> usize {
        self.terms.len()
    }

    /// Intern a term, deduplicating structurally identical terms.
    pub fn intern(&mut self, kind: TermKind) -> usize {
        if let Some(existing) = self.terms.iter().position(|t| *t == kind) {
            return existing;
        }
        let id = self.terms.len();
        self.terms.push(kind);
        self.parent.push(id);
        id
    }

    pub fn var(&mut self, name: &str) -> usize {
        self.intern(TermKind::Var(name.to_string()))
    }

    pub fn constant(&mut self, value: i64) -> usize {
        self.intern(TermKind::Const(value))
    }

    pub fn add(&mut self, a: usize, b: usize) -> usize {
        self.intern(TermKind::Add(a, b))
    }

    pub fn mul(&mut self, a: usize, b: usize) -> usize {
        self.intern(TermKind::Mul(a, b))
    }

    pub fn neg(&mut self, a: usize) -> usize {
        self.intern(TermKind::Neg(a))
    }

    /// Union-find root (no path compression: readers stay &self).
    pub fn root(&self, id: usize) -> usize {
        let mut current = id;
        while self.parent[current] != current {
            current = self.parent[current];
        }
        current
    }

    pub fn same_class(&self, a: usize, b: usize) -> bool {
        self.root(a) == self.root(b)
    }

    pub fn union(&mut self, a: usize, b: usize) -> bool {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra == rb {
            return false;
        }
        let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
        self.parent[hi] = lo;
        true
    }

    fn members(&self, id: usize) -> Vec<usize> {
        let root = self.root(id);
        (0..self.terms.len())
            .filter(|&i| self.root(i) == root)
            .collect()
    }

    fn const_value(&self, id: usize) -> Option<i64> {
        self.members(id)
            .into_iter()
            .find_map(|m| match &self.terms[m] {
                TermKind::Const(v) => Some(*v),
                _ => None,
            })
    }

    /// Saturate with algebraic laws until a fixpoint or `max_rounds`.
    /// Returns rounds actually executed.
    pub fn saturate(&mut self, max_rounds: usize) -> usize {
        let mut rounds = 0;
        while rounds < max_rounds {
            rounds += 1;
            let mut changed = false;
            let snapshot: Vec<TermKind> = self.terms.clone();
            for (id, kind) in snapshot.iter().enumerate() {
                changed |= self.apply_rules(id, kind);
            }
            changed |= self.congruence();
            if !changed {
                break;
            }
        }
        rounds
    }

    /// Congruence closure: parents of equivalent children are equivalent.
    /// Without this, commutativity unions `x+y` with `y+x` but never
    /// propagates to `(x+y)+z` vs `(y+x)+z`, so associativity classes
    /// stay split. Creates no new terms, so saturation still terminates.
    fn congruence(&mut self) -> bool {
        let snapshot = self.terms.clone();
        let mut changed = false;
        for i in 0..snapshot.len() {
            for j in 0..i {
                let congruent = match (&snapshot[i], &snapshot[j]) {
                    (TermKind::Add(a, b), TermKind::Add(c, d))
                    | (TermKind::Mul(a, b), TermKind::Mul(c, d)) => {
                        self.same_class(*a, *c) && self.same_class(*b, *d)
                    }
                    (TermKind::Neg(a), TermKind::Neg(b)) => self.same_class(*a, *b),
                    _ => false,
                };
                if congruent {
                    changed |= self.union(i, j);
                }
            }
        }
        changed
    }

    fn apply_rules(&mut self, id: usize, kind: &TermKind) -> bool {
        match *kind {
            TermKind::Add(a, b) => {
                let mut changed = false;
                if let (Some(x), Some(y)) = (self.const_value(a), self.const_value(b)) {
                    let folded = self.constant(x.wrapping_add(y));
                    changed |= self.union(id, folded);
                }
                if self.const_value(a) == Some(0) {
                    changed |= self.union(id, b);
                }
                if self.const_value(b) == Some(0) {
                    changed |= self.union(id, a);
                }
                let swapped = self.add(b, a);
                changed |= self.union(id, swapped);
                changed |= self.assoc(id, a, b, true);
                changed
            }
            TermKind::Mul(a, b) => {
                let mut changed = false;
                if let (Some(x), Some(y)) = (self.const_value(a), self.const_value(b)) {
                    let folded = self.constant(x.wrapping_mul(y));
                    changed |= self.union(id, folded);
                }
                if self.const_value(a) == Some(1) {
                    changed |= self.union(id, b);
                }
                if self.const_value(b) == Some(1) {
                    changed |= self.union(id, a);
                }
                if self.const_value(a) == Some(0) || self.const_value(b) == Some(0) {
                    let zero = self.constant(0);
                    changed |= self.union(id, zero);
                }
                let swapped = self.mul(b, a);
                changed |= self.union(id, swapped);
                changed |= self.assoc(id, a, b, false);
                changed
            }
            TermKind::Neg(inner) => {
                if let TermKind::Neg(grandchild) = self.terms[inner] {
                    self.union(id, grandchild)
                } else {
                    false
                }
            }
            TermKind::Var(_) | TermKind::Const(_) => false,
        }
    }

    /// (a op b) op c ≡ a op (b op c) when the left child is itself
    /// the same operator — reassociate one level per application.
    fn assoc(&mut self, id: usize, a: usize, b: usize, is_add: bool) -> bool {
        let left = match self.terms[a].clone() {
            TermKind::Add(x, y) if is_add => Some((x, y)),
            TermKind::Mul(x, y) if !is_add => Some((x, y)),
            _ => None,
        };
        if let Some((x, y)) = left {
            let right = if is_add {
                self.add(y, b)
            } else {
                self.mul(y, b)
            };
            let regrouped = if is_add {
                self.add(x, right)
            } else {
                self.mul(x, right)
            };
            self.union(id, regrouped)
        } else {
            false
        }
    }

    /// Cheapest rendering of the class containing `id`, if extractable.
    pub fn extract(&self, id: usize) -> Option<String> {
        let mut memo: BTreeMap<usize, Option<(i64, String)>> = BTreeMap::new();
        let mut visiting: BTreeSet<usize> = BTreeSet::new();
        self.best(id, &mut memo, &mut visiting)
            .map(|(_, rendered)| rendered)
    }

    fn best(
        &self,
        id: usize,
        memo: &mut BTreeMap<usize, Option<(i64, String)>>,
        visiting: &mut BTreeSet<usize>,
    ) -> Option<(i64, String)> {
        let root = self.root(id);
        if let Some(cached) = memo.get(&root) {
            return cached.clone();
        }
        if !visiting.insert(root) {
            return None; // extraction cycle: this path is not viable
        }
        let mut best: Option<(i64, String)> = None;
        for member in self.members(root) {
            let kind = self.terms[member].clone();
            let mut cost = kind.node_cost();
            let mut parts: Vec<String> = Vec::new();
            let mut viable = true;
            for child in kind.children() {
                match self.best(child, memo, visiting) {
                    Some((child_cost, rendered)) => {
                        cost += child_cost;
                        parts.push(rendered);
                    }
                    None => {
                        viable = false;
                        break;
                    }
                }
            }
            if !viable {
                continue;
            }
            let rendered = kind.render(&parts);
            let better = match &best {
                None => true,
                Some((best_cost, best_rendered)) => {
                    cost < *best_cost || (cost == *best_cost && rendered < *best_rendered)
                }
            };
            if better {
                best = Some((cost, rendered));
            }
        }
        visiting.remove(&root);
        memo.insert(root, best.clone());
        best
    }
}

impl Default for EGraph {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_laws_collapse_during_extraction() {
        let mut g = EGraph::new();
        let x = g.var("x");
        let zero = g.constant(0);
        let one = g.constant(1);
        let t = g.add(x, zero);
        let u = g.mul(one, x);
        g.saturate(10);
        assert_eq!(g.extract(t).as_deref(), Some("x"));
        assert_eq!(g.extract(u).as_deref(), Some("x"));
    }

    #[test]
    fn constants_fold() {
        let mut g = EGraph::new();
        let two = g.constant(2);
        let three = g.constant(3);
        let t = g.add(two, three);
        g.saturate(10);
        assert_eq!(g.extract(t).as_deref(), Some("5"));
    }

    #[test]
    fn commutativity_and_associativity_unify_classes() {
        let mut g = EGraph::new();
        let (x, y, z) = (g.var("x"), g.var("y"), g.var("z"));
        let xy = g.add(x, y);
        let left = g.add(xy, z);
        let yx = g.add(y, x);
        let right = g.add(z, yx);
        g.saturate(20);
        assert!(g.same_class(left, right));
        assert_eq!(g.extract(left), g.extract(right));
    }

    #[test]
    fn double_negation_cancels_and_zero_absorbs() {
        let mut g = EGraph::new();
        let x = g.var("x");
        let zero = g.constant(0);
        let neg_x = g.neg(x);
        let nn = g.neg(neg_x);
        let prod = g.mul(x, zero);
        g.saturate(10);
        assert_eq!(g.extract(nn).as_deref(), Some("x"));
        assert_eq!(g.extract(prod).as_deref(), Some("0"));
    }
}
