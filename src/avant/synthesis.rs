//! AV-24 — Type-Directed Component Synthesis (fill-the-hole search).
//!
//! Given a goal type and a library of components (name, argument
//! types, result type, cost), enumerate well-typed programs by
//! increasing size — bottom-up inhabitation in the spirit of
//! component-based synthesis (SyGuS / Synquid lineage), bounded and
//! cost-ranked. "I need an `Int -> Bool` here, from these helpers":
//! the editor can offer real, type-correct completions instead of
//! token guesses. Size is counted in nodes; per-(type, size) result
//! lists are pruned to the cheapest few so enumeration stays sane
//! on a phone-class CPU.
//!
//! This is **not** query planning (in flight): nothing is retrieved;
//! programs are constructed and type-checked by construction.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ty {
    Atom(String),
    Fun(Box<Ty>, Box<Ty>),
}

impl Ty {
    pub fn atom(name: &str) -> Self {
        Ty::Atom(name.to_string())
    }

    pub fn fun(arg: Ty, ret: Ty) -> Self {
        Ty::Fun(Box::new(arg), Box::new(ret))
    }

    pub fn render(&self) -> String {
        match self {
            Ty::Atom(name) => name.clone(),
            Ty::Fun(arg, ret) => format!("({} -> {})", arg.render(), ret.render()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub name: String,
    pub args: Vec<Ty>,
    pub ret: Ty,
    pub cost: u32,
}

impl Component {
    pub fn new(name: impl Into<String>, args: Vec<Ty>, ret: Ty, cost: u32) -> Self {
        Self {
            name: name.into(),
            args,
            ret,
            cost,
        }
    }

    pub fn nullary(name: impl Into<String>, ret: Ty, cost: u32) -> Self {
        Self::new(name, Vec::new(), ret, cost)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Solution {
    pub expr: String,
    pub cost: u32,
    pub size: usize,
}

const KEEP_PER_TYPE_SIZE: usize = 8;

/// All ways to write `total` as an ordered sum of `parts` positive
/// integers (size distribution across arguments).
fn compositions(total: usize, parts: usize) -> Vec<Vec<usize>> {
    if parts == 0 {
        return if total == 0 {
            vec![Vec::new()]
        } else {
            Vec::new()
        };
    }
    if parts == 1 {
        return vec![vec![total]];
    }
    let mut out = Vec::new();
    for first in 1..=(total + 1 - parts) {
        for mut rest in compositions(total - first, parts - 1) {
            let mut row = vec![first];
            row.append(&mut rest);
            out.push(row);
        }
    }
    out
}

/// Enumerate inhabitants of `goal` with size ≤ `max_size`, cheapest
/// (then smallest, then lexicographic) first within each size class;
/// overall order is by size, then cost, then expression.
pub fn synthesize(goal: &Ty, components: &[Component], max_size: usize) -> Vec<Solution> {
    // memo[(type, size)] -> cheapest solutions of exactly that size.
    let mut memo: BTreeMap<(Ty, usize), Vec<Solution>> = BTreeMap::new();
    let mut all: Vec<Solution> = Vec::new();
    for size in 1..=max_size {
        let sols = inhabit(goal, size, components, &mut memo);
        all.extend(sols);
    }
    all.sort_by(|a, b| {
        a.size
            .cmp(&b.size)
            .then_with(|| a.cost.cmp(&b.cost))
            .then_with(|| a.expr.cmp(&b.expr))
    });
    all.dedup_by(|a, b| a.expr == b.expr);
    all
}

fn inhabit(
    goal: &Ty,
    size: usize,
    components: &[Component],
    memo: &mut BTreeMap<(Ty, usize), Vec<Solution>>,
) -> Vec<Solution> {
    if let Some(cached) = memo.get(&(goal.clone(), size)) {
        return cached.clone();
    }
    let mut out: Vec<Solution> = Vec::new();
    for comp in components.iter().filter(|c| &c.ret == goal) {
        if comp.args.is_empty() {
            if size == 1 {
                out.push(Solution {
                    expr: comp.name.clone(),
                    cost: comp.cost,
                    size: 1,
                });
            }
            continue;
        }
        let rest = size.saturating_sub(1);
        if rest < comp.args.len() {
            continue;
        }
        for distribution in compositions(rest, comp.args.len()) {
            // Cartesian product over argument solutions, pruned.
            let mut combos: Vec<(Vec<String>, u32)> = vec![(Vec::new(), comp.cost)];
            for (arg_ty, arg_size) in comp.args.iter().zip(distribution.iter()) {
                let arg_sols = inhabit(arg_ty, *arg_size, components, memo);
                if arg_sols.is_empty() {
                    combos.clear();
                    break;
                }
                let mut next: Vec<(Vec<String>, u32)> = Vec::new();
                for (exprs, cost) in &combos {
                    for sol in &arg_sols {
                        let mut exprs2 = exprs.clone();
                        exprs2.push(sol.expr.clone());
                        next.push((exprs2, cost + sol.cost));
                    }
                }
                next.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                next.truncate(KEEP_PER_TYPE_SIZE);
                combos = next;
            }
            for (exprs, cost) in combos {
                out.push(Solution {
                    expr: format!("{}({})", comp.name, exprs.join(", ")),
                    cost,
                    size,
                });
            }
        }
    }
    out.sort_by(|a, b| a.cost.cmp(&b.cost).then_with(|| a.expr.cmp(&b.expr)));
    out.dedup_by(|a, b| a.expr == b.expr);
    out.truncate(KEEP_PER_TYPE_SIZE);
    memo.insert((goal.clone(), size), out.clone());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int() -> Ty {
        Ty::atom("Int")
    }
    fn nat() -> Ty {
        Ty::atom("Nat")
    }

    fn library() -> Vec<Component> {
        vec![
            Component::nullary("one", int(), 1),
            Component::new("inc", vec![int()], int(), 2),
            Component::new("double", vec![int()], int(), 5),
            Component::new("to_nat", vec![int()], nat(), 1),
        ]
    }

    #[test]
    fn synthesizes_smallest_programs_first() {
        let sols = synthesize(&int(), &library(), 3);
        assert_eq!(sols[0].expr, "one");
        assert!(sols.iter().any(|s| s.expr == "inc(one)"));
        assert!(sols.iter().any(|s| s.expr == "inc(inc(one))"));
        assert!(sols.iter().any(|s| s.expr == "double(one)"));
        // No duplicates.
        let mut exprs: Vec<&str> = sols.iter().map(|s| s.expr.as_str()).collect();
        exprs.sort();
        exprs.dedup();
        assert_eq!(exprs.len(), sols.len());
    }

    #[test]
    fn reachability_through_other_types() {
        let sols = synthesize(&nat(), &library(), 4);
        assert!(sols.iter().any(|s| s.expr == "to_nat(one)"));
        assert!(sols.iter().any(|s| s.expr == "to_nat(inc(one))"));
    }

    #[test]
    fn uninhabited_goal_yields_nothing() {
        let sols = synthesize(&Ty::atom("Bool"), &library(), 4);
        assert!(sols.is_empty());
    }

    #[test]
    fn two_argument_components_compose() {
        let mut lib = library();
        lib.push(Component::new("plus", vec![int(), int()], int(), 3));
        let sols = synthesize(&int(), &lib, 3);
        assert!(sols.iter().any(|s| s.expr == "plus(one, one)"));
    }
}
