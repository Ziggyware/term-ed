//! AV-32 — Bradley–Terry Preference Harvest (implicit RLHF-lite).
//!
//! Every accepted patch, rejected hunk and kept edit is a preference
//! signal the editor currently throws away. This module harvests
//! them online: each outcome (style A kept over style B) updates
//! Bradley–Terry ratings by gradient ascent on the pairwise
//! likelihood, so the workspace learns *this user's* taste — terse
//! over verbose, inline over helper-extracting, tests-first over
//! code-first — and can rank future proposals by predicted
//! acceptance. Online updates only: no batch training, no network,
//! ratings are a small map a phone can keep forever.
//!
//! This is **not** apprenticeship (AV-09, modelling user skill) and
//! **not** evaluation (in flight): the harvest models preference
//! between alternatives from outcomes the user already produced.

use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct BradleyTerry {
    ratings: BTreeMap<String, f32>,
    lr: f32,
}

impl BradleyTerry {
    pub fn new(learning_rate: f32) -> Self {
        Self {
            ratings: BTreeMap::new(),
            lr: learning_rate.clamp(0.01, 2.0),
        }
    }

    /// Build from a stream of `(winner, loser)` outcomes.
    pub fn from_outcomes(outcomes: &[(String, String)], learning_rate: f32) -> Self {
        let mut model = Self::new(learning_rate);
        for (winner, loser) in outcomes {
            model.record_win(winner, loser);
        }
        model
    }

    pub fn rating(&self, style: &str) -> f32 {
        self.ratings.get(style).copied().unwrap_or(0.0)
    }

    /// Predicted probability that `a` is preferred over `b`.
    pub fn expected(&self, a: &str, b: &str) -> f32 {
        let diff = self.rating(a) - self.rating(b);
        1.0 / (1.0 + (-diff).exp())
    }

    /// One pairwise outcome: `winner` was kept/preferred over `loser`.
    /// Gradient step on log-likelihood: surprise moves ratings more.
    pub fn record_win(&mut self, winner: &str, loser: &str) {
        if winner == loser {
            return;
        }
        let p = self.expected(winner, loser);
        let surprise = 1.0 - p;
        *self.ratings.entry(winner.to_string()).or_insert(0.0) += self.lr * surprise;
        *self.ratings.entry(loser.to_string()).or_insert(0.0) -= self.lr * surprise;
    }

    /// Styles ranked best-first (ties by name).
    pub fn ranking(&self) -> Vec<(String, f32)> {
        let mut ranked: Vec<(String, f32)> = self
            .ratings
            .iter()
            .map(|(style, rating)| (style.clone(), *rating))
            .collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        ranked
    }

    pub fn styles(&self) -> usize {
        self.ratings.len()
    }
}

impl Default for BradleyTerry {
    fn default() -> Self {
        Self::new(0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_wins_rank_first() {
        let outcomes: Vec<(String, String)> = (0..12)
            .map(|_| ("terse".to_string(), "verbose".to_string()))
            .collect();
        let model = BradleyTerry::from_outcomes(&outcomes, 0.5);
        let ranking = model.ranking();
        assert_eq!(ranking[0].0, "terse");
        assert!(model.rating("terse") > 0.0);
        assert!(model.rating("verbose") < 0.0);
        assert!(model.expected("terse", "verbose") > 0.8);
    }

    #[test]
    fn upset_wins_move_ratings_more_than_expected_wins() {
        // Fresh pair: first win is maximally surprising.
        let mut fresh = BradleyTerry::new(0.5);
        fresh.record_win("a", "b");
        let first_delta = fresh.rating("a");
        // Second identical win: expected now, smaller delta.
        let before = fresh.rating("a");
        fresh.record_win("a", "b");
        let second_delta = fresh.rating("a") - before;
        assert!(second_delta < first_delta);
        assert!((first_delta - 0.25).abs() < 1e-5); // lr * (1 - 0.5)
    }

    #[test]
    fn unknown_styles_start_neutral_and_self_wins_are_ignored() {
        let mut model = BradleyTerry::new(0.5);
        assert_eq!(model.rating("new-style"), 0.0);
        assert!((model.expected("new-style", "other") - 0.5).abs() < 1e-6);
        model.record_win("x", "x");
        assert_eq!(model.styles(), 0);
    }
}
