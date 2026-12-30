//! AV-31 — Digital Pheromones (stigmergic coordination trails).
//!
//! Ants coordinate without meetings: whoever passes a path deposits
//! chemical signal; strong trails attract more traffic, weak ones
//! evaporate. This module gives termed's agents the same medium:
//! visits to files deposit strength, successes reinforce, failures
//! penalise, and everything evaporates on a decay pass. Routing
//! scores (which file to open, which agent to ask, which search to
//! run first) then bias toward collectively-proven paths —
//! coordination through the environment rather than through messages.
//!
//! This is **not** workspace prognostics (AV-11, forecasting hot
//! files from churn): pheromone trails are a *signalling medium*
//! agents write to and read from, with evaporation as forgetting.

use std::collections::BTreeMap;

pub const PRUNE_EPSILON: f32 = 1e-4;

#[derive(Clone, Debug, Default)]
pub struct Trails {
    strength: BTreeMap<String, f32>,
}

impl Trails {
    pub fn new() -> Self {
        Self::default()
    }

    /// Deposit signal on a path (a visit, a success).
    pub fn deposit(&mut self, path: &str, amount: f32) {
        if amount <= 0.0 {
            return;
        }
        *self.strength.entry(path.to_string()).or_insert(0.0) += amount;
    }

    /// Negative reinforcement (a failure on this path), floored at 0.
    pub fn penalise(&mut self, path: &str, amount: f32) {
        if amount <= 0.0 {
            return;
        }
        let current = self.strength.entry(path.to_string()).or_insert(0.0);
        *current = (*current - amount).max(0.0);
    }

    /// Evaporation: scale every trail by `factor` (0..=1) and prune
    /// what falls below [`PRUNE_EPSILON`]. Returns pruned count.
    pub fn decay(&mut self, factor: f32) -> usize {
        let factor = factor.clamp(0.0, 1.0);
        let mut pruned = 0;
        self.strength.retain(|_, value| {
            *value *= factor;
            if *value < PRUNE_EPSILON {
                pruned += 1;
                false
            } else {
                true
            }
        });
        pruned
    }

    pub fn strength(&self, path: &str) -> f32 {
        self.strength.get(path).copied().unwrap_or(0.0)
    }

    pub fn tracked(&self) -> usize {
        self.strength.len()
    }

    /// Strongest `k` trails, best first (ties by path).
    pub fn strongest(&self, k: usize) -> Vec<(String, f32)> {
        let mut trails: Vec<(String, f32)> = self
            .strength
            .iter()
            .map(|(path, value)| (path.clone(), *value))
            .collect();
        trails.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        trails.truncate(k);
        trails
    }

    /// Add `weight × trail strength` to host scores and re-rank:
    /// the stigmergic bias a router applies before choosing.
    pub fn bias(&self, scores: &[(String, f32)], weight: f32) -> Vec<(String, f32)> {
        let mut biased: Vec<(String, f32)> = scores
            .iter()
            .map(|(name, score)| (name.clone(), score + weight * self.strength(name)))
            .collect();
        biased.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        biased
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deposits_accumulate_and_penalise_floors() {
        let mut trails = Trails::new();
        trails.deposit("src/a.rs", 0.5);
        trails.deposit("src/a.rs", 0.25);
        assert!((trails.strength("src/a.rs") - 0.75).abs() < 1e-6);
        trails.penalise("src/a.rs", 2.0);
        assert_eq!(trails.strength("src/a.rs"), 0.0);
        assert_eq!(trails.strength("never-seen"), 0.0);
    }

    #[test]
    fn decay_evaprates_and_prunes() {
        let mut trails = Trails::new();
        trails.deposit("strong", 1.0);
        trails.deposit("weak", 0.001);
        let pruned = trails.decay(0.05);
        // weak: 0.001*0.05 = 0.00005 < eps -> pruned. strong: 0.05 stays.
        assert_eq!(pruned, 1);
        assert_eq!(trails.tracked(), 1);
        assert!((trails.strength("strong") - 0.05).abs() < 1e-6);
    }

    #[test]
    fn bias_can_rerank_host_scores() {
        let mut trails = Trails::new();
        trails.deposit("proven-path", 2.0);
        let scores = vec![
            ("proven-path".to_string(), 0.5),
            ("shiny-new".to_string(), 0.9),
        ];
        let biased = trails.bias(&scores, 0.5);
        assert_eq!(biased[0].0, "proven-path");
        assert!((biased[0].1 - 1.5).abs() < 1e-6);
    }
}
