//! AV-10 — Serendipity Engine (deliberate useful tangents).
//!
//! Retrieval optimised purely for the current intent builds a filter
//! bubble: you only ever see what you already asked for. The
//! serendipity engine spends a small, explicit budget on the opposite
//! — forgotten TODOs, dormant utilities, patterns from distant files —
//! ranked by usefulness × novelty and *penalised by exposure*, so the
//! same tangent never nags twice. Items arrive in quiet moments via
//! the AV-07 thermostat at Ambient urgency, never mid-flow.
//!
//! This is **not** query planning (serving the stated intent): its
//! whole point is a bounded, budgeted deviation from intent.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Curiosity {
    pub id: String,
    /// How valuable the item would be if noticed, 0.0..=1.0.
    pub usefulness: f32,
    /// How unlike anything recently engaged with it is, 0.0..=1.0.
    pub novelty: f32,
}

impl Curiosity {
    pub fn new(id: impl Into<String>, usefulness: f32, novelty: f32) -> Self {
        Self {
            id: id.into(),
            usefulness: usefulness.clamp(0.0, 1.0),
            novelty: novelty.clamp(0.0, 1.0),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Serendipity {
    shown: BTreeMap<String, usize>,
}

impl Serendipity {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn times_shown(&self, id: &str) -> usize {
        self.shown.get(id).copied().unwrap_or(0)
    }

    /// usefulness × novelty, discounted by how often already shown.
    pub fn score(&self, item: &Curiosity) -> f32 {
        let exposure = 1.0 + self.times_shown(&item.id) as f32;
        item.usefulness * item.novelty / exposure
    }

    /// Pick up to `budget` items, best score first (ties by id), and
    /// remember that they were shown. Returns them in pick order.
    pub fn pick(&mut self, items: &[Curiosity], budget: usize) -> Vec<Curiosity> {
        let mut scored: Vec<(f32, Curiosity)> = items
            .iter()
            .map(|item| (self.score(item), item.clone()))
            .collect();
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.id.cmp(&b.1.id))
        });
        let mut picked: Vec<Curiosity> = scored
            .into_iter()
            .take(budget)
            .map(|(_, item)| item)
            .collect();
        for item in &picked {
            *self.shown.entry(item.id.clone()).or_insert(0) += 1;
        }
        picked.dedup_by(|a, b| a.id == b.id);
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_is_respected_and_best_items_win() {
        let mut engine = Serendipity::new();
        let items = vec![
            Curiosity::new("dormant-todo", 0.9, 0.9),
            Curiosity::new("old-util", 0.5, 0.5),
            Curiosity::new("noise", 0.95, 0.05),
        ];
        let picked = engine.pick(&items, 1);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].id, "dormant-todo");
        assert_eq!(engine.times_shown("dormant-todo"), 1);
    }

    #[test]
    fn shown_items_are_penalised_next_time() {
        let mut engine = Serendipity::new();
        let items = vec![
            Curiosity::new("a", 0.8, 0.8),
            Curiosity::new("b", 0.7, 0.7),
        ];
        let first = engine.pick(&items, 1);
        assert_eq!(first[0].id, "a");
        // a's score is now halved (0.32) — b (0.49) should win round two.
        let second = engine.pick(&items, 1);
        assert_eq!(second[0].id, "b");
    }

    #[test]
    fn zero_budget_picks_nothing() {
        let mut engine = Serendipity::new();
        let items = vec![Curiosity::new("a", 1.0, 1.0)];
        assert!(engine.pick(&items, 0).is_empty());
        assert_eq!(engine.times_shown("a"), 0);
    }
}
