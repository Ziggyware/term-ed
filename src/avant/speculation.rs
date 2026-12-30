//! AV-01 — Counterfactual Futures Tournament.
//!
//! Instead of committing to one plan, the agent spawns several mutually
//! exclusive *futures* for the same task ("patch it this way" vs "that
//! way"), scores each on predicted risk / cost / coverage, and runs a
//! Pareto tournament: a future is eliminated only when another is at
//! least as good on every axis and strictly better on one. The champion
//! is the highest-scoring survivor on the Pareto frontier.
//!
//! This is deliberately **not** DAG planning (one plan, executed) and
//! **not** speculative decoding (draft tokens inside one model call):
//! it is competition between whole alternative futures before any of
//! them touches the workspace. The [`crate::avant::sliders`] novelty
//! axis controls how many futures enter the tournament.

#[derive(Clone, Debug, PartialEq)]
pub struct Future {
    pub id: String,
    /// Predicted chance of harm / rework, 0.0 (safe) ..= 1.0.
    pub risk: f32,
    /// Predicted resource cost relative to budget, 0.0 ..= 1.0.
    pub cost: f32,
    /// Predicted fraction of the goal covered, 0.0 ..= 1.0.
    pub coverage: f32,
    /// How different this future is from the obvious first attempt.
    /// Informational: divergence never dominates, it only breaks ties
    /// in favour of the more interesting future at equal score.
    pub divergence: f32,
}

impl Future {
    pub fn new(
        id: impl Into<String>,
        risk: f32,
        cost: f32,
        coverage: f32,
        divergence: f32,
    ) -> Self {
        Self {
            id: id.into(),
            risk: risk.clamp(0.0, 1.0),
            cost: cost.clamp(0.0, 1.0),
            coverage: coverage.clamp(0.0, 1.0),
            divergence: divergence.clamp(0.0, 1.0),
        }
    }

    /// Scalar fitness used only to pick a champion *within* the frontier.
    pub fn score(&self) -> f32 {
        self.coverage - self.risk - 0.5 * self.cost + 0.05 * self.divergence
    }

    /// True when `self` is no worse than `other` on risk, cost and
    /// coverage, and strictly better on at least one of them.
    pub fn dominates(&self, other: &Future) -> bool {
        let no_worse = self.risk <= other.risk
            && self.cost <= other.cost
            && self.coverage >= other.coverage;
        let strictly_better = self.risk < other.risk
            || self.cost < other.cost
            || self.coverage > other.coverage;
        no_worse && strictly_better
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tournament {
    /// Highest-scoring non-dominated future, if any entered.
    pub champion: Option<Future>,
    /// Every future not dominated by another entrant, in entry order.
    pub frontier: Vec<Future>,
    /// Ids of futures eliminated by domination, in entry order.
    pub eliminated: Vec<String>,
}

/// Run the tournament over `futures`. Pure and deterministic: ties in
/// [`Future::score`] are broken by entry order, never by hash order.
pub fn tournament(futures: &[Future]) -> Tournament {
    let mut frontier: Vec<Future> = Vec::new();
    let mut eliminated: Vec<String> = Vec::new();
    for (i, candidate) in futures.iter().enumerate() {
        let dominated = futures
            .iter()
            .enumerate()
            .any(|(j, other)| j != i && other.dominates(candidate));
        if dominated {
            eliminated.push(candidate.id.clone());
        } else {
            frontier.push(candidate.clone());
        }
    }
    let mut champion: Option<Future> = None;
    for candidate in &frontier {
        let better = match &champion {
            None => true,
            Some(current) => candidate.score() > current.score(),
        };
        if better {
            champion = Some(candidate.clone());
        }
    }
    Tournament {
        champion,
        frontier,
        eliminated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dominated_futures_are_eliminated_and_champion_comes_from_frontier() {
        let futures = vec![
            Future::new("timid", 0.1, 0.2, 0.4, 0.0),
            Future::new("bold", 0.3, 0.5, 0.95, 0.8),
            // Strictly worse than "timid" on every axis.
            Future::new("worst-of-both", 0.4, 0.6, 0.2, 0.1),
        ];
        let result = tournament(&futures);
        assert_eq!(result.eliminated, vec!["worst-of-both".to_string()]);
        assert_eq!(result.frontier.len(), 2);
        // bold: 0.95 - 0.3 - 0.25 + 0.04 = 0.44 ; timid: 0.4 - 0.1 - 0.1 = 0.20
        assert_eq!(result.champion.unwrap().id, "bold");
    }

    #[test]
    fn equal_futures_do_not_dominate_each_other() {
        let futures = vec![
            Future::new("a", 0.2, 0.2, 0.5, 0.0),
            Future::new("b", 0.2, 0.2, 0.5, 0.9),
        ];
        let result = tournament(&futures);
        assert!(result.eliminated.is_empty());
        assert_eq!(result.frontier.len(), 2);
        // First entry wins the score tie-break by entry order... but b's
        // divergence bonus makes its score strictly higher.
        assert_eq!(result.champion.unwrap().id, "b");
    }

    #[test]
    fn empty_tournament_has_no_champion() {
        let result = tournament(&[]);
        assert!(result.champion.is_none());
        assert!(result.frontier.is_empty());
    }

    #[test]
    fn scores_are_clamped() {
        let f = Future::new("x", 2.0, -1.0, 5.0, 0.5);
        assert_eq!(f.risk, 1.0);
        assert_eq!(f.cost, 0.0);
        assert_eq!(f.coverage, 1.0);
    }
}
