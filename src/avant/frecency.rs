//! AV-50 — Recall Ranker (frecency for commands and saved searches).
//!
//! Quick-open and the command palette surface hundreds of items; the
//! handful the user actually reaches for should float up. Frecency —
//! frequency × recency decay, the scoring Firefox popularised for
//! history — ranks whatever the host tracks (commands invoked,
//! saved searches re-run, files opened) by summed exponentially
//! decayed use counts. Ticks are host-supplied logical time (seconds,
//! days, a monotonic counter — the decay only needs consistency).
//! Pure scoring: the palette stays instant and the ranking stays
//! explainable ("used 14 times, last yesterday").
//!
//! This is **not** query planning (in flight): the ranker orders
//! known items by habit; it does not plan searches.

use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct Frecency {
    uses: BTreeMap<String, Vec<u64>>,
}

impl Frecency {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, item: impl Into<String>, tick: u64) {
        self.uses.entry(item.into()).or_default().push(tick);
    }

    pub fn uses_count(&self, item: &str) -> usize {
        self.uses.get(item).map(|v| v.len()).unwrap_or(0)
    }

    pub fn items(&self) -> usize {
        self.uses.len()
    }

    /// Decayed score: each use contributes `0.5 ^ (age / half_life)`.
    /// Future ticks (clock skew) count as age 0. `half_life` of 0 is
    /// treated as 1.
    pub fn score(&self, item: &str, now: u64, half_life: u64) -> f32 {
        let half_life = half_life.max(1) as f32;
        match self.uses.get(item) {
            None => 0.0,
            Some(ticks) => ticks
                .iter()
                .map(|tick| 0.5f32.powf(now.saturating_sub(*tick) as f32 / half_life))
                .sum(),
        }
    }

    /// All items ranked best-first (ties by name).
    pub fn rank(&self, now: u64, half_life: u64) -> Vec<(String, f32)> {
        let mut ranked: Vec<(String, f32)> = self
            .uses
            .keys()
            .map(|item| (item.clone(), self.score(item, now, half_life)))
            .collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        ranked
    }

    /// Drop items scoring below `floor` at `now`; returns removed count.
    pub fn prune_below(&mut self, now: u64, half_life: u64, floor: f32) -> usize {
        let before = self.uses.len();
        let mut doomed: Vec<String> = Vec::new();
        for item in self.uses.keys() {
            if self.score(item, now, half_life) < floor {
                doomed.push(item.clone());
            }
        }
        for item in doomed {
            self.uses.remove(&item);
        }
        before - self.uses.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_use_beats_stale_use_at_equal_counts() {
        let mut frecency = Frecency::new();
        for tick in [10, 11, 12] {
            frecency.record("stale-favourite", tick);
        }
        for tick in [98, 99, 100] {
            frecency.record("current-task", tick);
        }
        let ranked = frecency.rank(100, 10);
        assert_eq!(ranked[0].0, "current-task");
        assert!(ranked[0].1 > ranked[1].1);
    }

    #[test]
    fn score_halves_every_half_life() {
        let mut frecency = Frecency::new();
        frecency.record("once", 90);
        let fresh = frecency.score("once", 90, 10);
        let aged = frecency.score("once", 100, 10);
        assert!((fresh - 1.0).abs() < 1e-6);
        assert!((aged - 0.5).abs() < 1e-6);
        assert_eq!(frecency.score("never", 100, 10), 0.0);
    }

    #[test]
    fn frequency_compounds_within_recency() {
        let mut frecency = Frecency::new();
        for _ in 0..5 {
            frecency.record("often", 50);
        }
        frecency.record("once", 50);
        let ranked = frecency.rank(50, 10);
        assert_eq!(ranked[0].0, "often");
        assert!((ranked[0].1 - 5.0).abs() < 1e-5);
    }

    #[test]
    fn prune_drops_decayed_items() {
        let mut frecency = Frecency::new();
        frecency.record("ancient", 0);
        frecency.record("alive", 100);
        assert_eq!(frecency.prune_below(100, 10, 0.1), 1);
        assert_eq!(frecency.items(), 1);
        assert_eq!(frecency.uses_count("alive"), 1);
    }
}
