//! AV-30 — Contract-Net Auction Delegation (market-based assignment).
//!
//! termed's A2A/supervision layer delegates by fixed profile rules.
//! Auctions add a market: the coordinator announces a task, agents
//! bid with honest capability/load/price signals, and the task awards
//! to the highest combined score at a second-price payment (the
//! runner-up's score) — so agents are paid as if the next-best
//! alternative set the price, which rewards truthful bidding rather
//! than lowballing or boasting. Mechanism design from the classic
//! Contract Net Protocol, as a pure function over bid sets.
//!
//! This is **not** DAG planning (in flight): the auction decides
//! *who* gets a task, not the task graph's shape.

#[derive(Clone, Debug, PartialEq)]
pub struct Bid {
    pub agent: String,
    /// Fit for this task, 0.0..=1.0.
    pub capability: f32,
    /// Current load / busyness, 0.0..=1.0.
    pub load: f32,
    /// Asking price in arbitrary units (>= 0).
    pub price: f32,
}

impl Bid {
    pub fn new(agent: impl Into<String>, capability: f32, load: f32, price: f32) -> Self {
        Self {
            agent: agent.into(),
            capability: capability.clamp(0.0, 1.0),
            load: load.clamp(0.0, 1.0),
            price: price.max(0.0),
        }
    }

    pub fn score(&self, w_capability: f32, w_load: f32, w_price: f32) -> f32 {
        w_capability * self.capability - w_load * self.load - w_price * self.price
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Award {
    pub winner: String,
    pub winning_score: f32,
    /// Second-price payment (runner-up score, 0 for a lone bid).
    pub payment: f32,
    /// All eligible scores, best first (ties by agent name).
    pub scores: Vec<(String, f32)>,
}

/// Run a sealed-bid auction. Bids scoring below `reserve` are
/// ineligible; `None` when nobody clears the reserve. Ties break
/// toward the lexicographically smaller agent id (stable awards).
pub fn run_auction(
    bids: &[Bid],
    w_capability: f32,
    w_load: f32,
    w_price: f32,
    reserve: f32,
) -> Option<Award> {
    let mut scores: Vec<(String, f32)> = bids
        .iter()
        .map(|bid| (bid.agent.clone(), bid.score(w_capability, w_load, w_price)))
        .filter(|(_, score)| *score >= reserve)
        .collect();
    if scores.is_empty() {
        return None;
    }
    scores.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    let (winner, winning_score) = scores[0].clone();
    let payment = scores.get(1).map(|(_, s)| *s).unwrap_or(0.0);
    Some(Award {
        winner,
        winning_score,
        payment,
        scores,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bids() -> Vec<Bid> {
        vec![
            Bid::new("reviewer", 0.9, 0.2, 0.1),
            Bid::new("worker", 0.7, 0.1, 0.05),
            Bid::new("coordinator", 0.5, 0.8, 0.0),
        ]
    }

    #[test]
    fn best_combined_bid_wins_at_second_price() {
        let award = run_auction(&bids(), 1.0, 0.5, 0.5, 0.0).unwrap();
        // reviewer: .9-.1-.05=.75 ; worker: .7-.05-.025=.625 ; coord: .5-.4=0.
        assert_eq!(award.winner, "reviewer");
        assert!((award.winning_score - 0.75).abs() < 1e-5);
        assert!((award.payment - 0.625).abs() < 1e-5);
        assert_eq!(award.scores.len(), 3);
    }

    #[test]
    fn reserve_can_reject_the_whole_field() {
        assert!(run_auction(&bids(), 1.0, 0.5, 0.5, 0.9).is_none());
        let award = run_auction(&bids(), 1.0, 0.5, 0.5, 0.7).unwrap();
        assert_eq!(award.scores.len(), 1);
        assert_eq!(award.payment, 0.0);
    }

    #[test]
    fn empty_bid_set_awards_nothing() {
        assert!(run_auction(&[], 1.0, 1.0, 1.0, 0.0).is_none());
    }

    #[test]
    fn weightings_change_the_winner() {
        // Price-blind but load-hating: busy coordinator still loses;
        // capability-only: reviewer wins big. Load-only penalty with
        // capability zeroed makes the idle worker win.
        let award = run_auction(&bids(), 0.0, 1.0, 0.0, -1.0).unwrap();
        assert_eq!(award.winner, "worker");
    }
}
