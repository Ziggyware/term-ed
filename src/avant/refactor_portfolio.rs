//! AV-70 — Refactor Portfolio Optimizer.
//!
//! Refactorings compete for a finite week. This core treats them as a
//! portfolio: each item has expected value, cost, and blast-radius risk;
//! selection maximises total value subject to a cost budget and a risk
//! cap — a small exact knapsack over (cost, risk) states with dominance
//! pruning, deterministic tie-breaking (value ↓, risk ↑, cost ↑, then
//! lexicographic ids). It answers "which five refactors this sprint?"
//! with arithmetic a host can show, not a vibe.
//!
//! This is **not** the what-if sliders (AV-06): those set agent posture;
//! this packs concrete engineering items under hard budgets.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefactorItem {
    pub id: String,
    pub value: u32,
    pub cost: u32,
    pub risk: u32,
}

impl RefactorItem {
    pub fn new(id: impl Into<String>, value: u32, cost: u32, risk: u32) -> Self {
        Self {
            id: id.into(),
            value,
            cost,
            risk,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Portfolio {
    pub selected: Vec<String>,
    pub total_value: u32,
    pub total_cost: u32,
    pub total_risk: u32,
}

type State = (u32, u32); // (cost, risk)

fn better(
    candidate: &(u32, Vec<String>),
    incumbent: &(u32, Vec<String>),
    candidate_state: State,
    incumbent_state: State,
) -> bool {
    // Higher value wins; ties: lower risk, lower cost, lexicographic ids.
    candidate.0 > incumbent.0
        || (candidate.0 == incumbent.0
            && (candidate_state.1 < incumbent_state.1
                || (candidate_state.1 == incumbent_state.1
                    && (candidate_state.0 < incumbent_state.0
                        || (candidate_state.0 == incumbent_state.0 && candidate.1 < incumbent.1)))))
}

fn prune(states: &mut BTreeMap<State, (u32, Vec<String>)>) {
    // Drop states dominated by another with <=cost, <=risk, >=value.
    let keys: Vec<State> = states.keys().copied().collect();
    let mut dominated: Vec<State> = Vec::new();
    for a in &keys {
        for b in &keys {
            if a == b {
                continue;
            }
            let (value_a, _) = &states[a];
            let (value_b, _) = &states[b];
            if b.0 <= a.0
                && b.1 <= a.1
                && value_b >= value_a
                && (b.0 < a.0 || b.1 < a.1 || value_b > value_a)
            {
                dominated.push(*a);
                break;
            }
        }
    }
    for state in dominated {
        states.remove(&state);
    }
}

/// Choose the highest-value feasible subset of `items` within `budget`
/// cost and `risk_cap` total risk. Empty input yields the empty portfolio.
pub fn optimize(items: &[RefactorItem], budget: u32, risk_cap: u32) -> Portfolio {
    let mut states: BTreeMap<State, (u32, Vec<String>)> = BTreeMap::new();
    states.insert((0, 0), (0, Vec::new()));
    for item in items {
        let snapshot: Vec<(State, (u32, Vec<String>))> =
            states.iter().map(|(s, v)| (*s, v.clone())).collect();
        for (state, (value, selected)) in snapshot {
            let cost = state.0.saturating_add(item.cost);
            let risk = state.1.saturating_add(item.risk);
            if cost > budget || risk > risk_cap {
                continue;
            }
            let mut next_selected = selected.clone();
            if !next_selected.contains(&item.id) {
                next_selected.push(item.id.clone());
            }
            let candidate = (value.saturating_add(item.value), next_selected);
            let key = (cost, risk);
            match states.get(&key) {
                None => {
                    states.insert(key, candidate);
                }
                Some(incumbent) => {
                    if better(&candidate, incumbent, key, key) {
                        states.insert(key, candidate);
                    }
                }
            }
        }
        prune(&mut states);
    }
    let mut best_state: State = (0, 0);
    let mut best: (u32, Vec<String>) = (0, Vec::new());
    for (state, candidate) in &states {
        if better(candidate, &best, *state, best_state) {
            best_state = *state;
            best = candidate.clone();
        }
    }
    let mut selected = best.1.clone();
    selected.sort();
    Portfolio {
        selected,
        total_value: best.0,
        total_cost: best_state.0,
        total_risk: best_state.1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_the_best_combination_under_both_budgets() {
        let items = vec![
            RefactorItem::new("big-win", 100, 60, 10),
            RefactorItem::new("small-a", 40, 30, 5),
            RefactorItem::new("small-b", 40, 30, 5),
            RefactorItem::new("risky", 90, 10, 95),
        ];
        let chosen = optimize(&items, 60, 50);
        // big-win alone (100) beats small-a+small-b (80); risky breaches risk.
        assert_eq!(chosen.selected, vec!["big-win"]);
        assert_eq!(chosen.total_value, 100);
        assert_eq!(chosen.total_cost, 60);
    }

    #[test]
    fn risk_cap_can_exclude_the_highest_value_item() {
        let items = vec![
            RefactorItem::new("safe", 10, 5, 0),
            RefactorItem::new("dangerous", 50, 5, 100),
        ];
        let chosen = optimize(&items, 10, 10);
        assert_eq!(chosen.selected, vec!["safe"]);
        assert_eq!(chosen.total_risk, 0);
    }

    #[test]
    fn ties_break_toward_lower_risk_then_cost() {
        let items = vec![
            RefactorItem::new("cheap", 20, 5, 5),
            RefactorItem::new("pricey", 20, 9, 9),
        ];
        let chosen = optimize(&items, 9, 10);
        assert_eq!(chosen.selected, vec!["cheap"]);
    }

    #[test]
    fn empty_and_infeasible_inputs_yield_empty_portfolio() {
        assert_eq!(optimize(&[], 10, 10), Portfolio::default());
        let items = vec![RefactorItem::new("too-big", 5, 100, 0)];
        assert!(optimize(&items, 10, 10).selected.is_empty());
    }
}
