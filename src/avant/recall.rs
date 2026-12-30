//! AV-52 — Spaced Recall Deck (learn the codebase by heart).
//!
//! Editors help you write code; this helps you *retain* it. Any
//! fact worth remembering — an API signature, why a retry exists, a
//! keyboard chord, a colleague's convention — becomes a card with a
//! prompt and an answer. Reviews are graded (`Again` … `Easy`) and
//! an SM-2-style schedule (first interval 1 day, second 6 days,
//! then ease-scaled growth; lapses reset and lower the ease, floored
//! at 1.3) puts each card back in front of the user just before it
//! would be forgotten. Days are host-supplied logical time, so the
//! deck is deterministic and testable.
//!
//! This is **not** apprenticeship decay (AV-09, which fades the
//! *agent's* explanations as the user masters a concept): the deck
//! is the user's own memory practice, on the user's own cards.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    Again,
    Hard,
    Good,
    Easy,
}

impl Grade {
    pub fn quality(self) -> u32 {
        match self {
            Grade::Again => 1,
            Grade::Hard => 3,
            Grade::Good => 4,
            Grade::Easy => 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    pub prompt: String,
    pub answer: String,
    pub tags: Vec<String>,
    pub reps: u32,
    /// SM-2 ease factor; starts at 2.5, bounded [1.3, 2.8].
    pub ease: f32,
    pub interval_days: u32,
    pub due_day: u64,
    pub lapses: u32,
    pub suspended: bool,
}

impl Card {
    pub fn new(
        id: impl Into<String>,
        prompt: impl Into<String>,
        answer: impl Into<String>,
        created_day: u64,
    ) -> Self {
        Self {
            id: id.into(),
            prompt: prompt.into(),
            answer: answer.into(),
            tags: Vec::new(),
            reps: 0,
            ease: 2.5,
            interval_days: 0,
            due_day: created_day,
            lapses: 0,
            suspended: false,
        }
    }

    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReviewOutcome {
    pub card_id: String,
    pub due_day: u64,
    pub interval_days: u32,
    pub ease: f32,
    pub reps: u32,
    pub lapses: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Deck {
    cards: BTreeMap<String, Card>,
}

impl Deck {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a card. Returns `false` (keeping the original) when the
    /// id is already taken.
    pub fn add(&mut self, card: Card) -> bool {
        if self.cards.contains_key(&card.id) {
            return false;
        }
        self.cards.insert(card.id.clone(), card);
        true
    }

    pub fn get(&self, id: &str) -> Option<&Card> {
        self.cards.get(id)
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn suspend(&mut self, id: &str, suspended: bool) -> bool {
        match self.cards.get_mut(id) {
            Some(card) => {
                card.suspended = suspended;
                true
            }
            None => false,
        }
    }

    /// Grade a review and reschedule the card (SM-2-lite).
    pub fn review(&mut self, id: &str, grade: Grade, today: u64) -> Option<ReviewOutcome> {
        let card = self.cards.get_mut(id)?;
        if grade.quality() < 3 {
            card.reps = 0;
            card.lapses += 1;
            card.ease = (card.ease - 0.2).max(1.3);
            card.interval_days = 0;
            card.due_day = today; // relearn today
        } else {
            let previous_interval = card.interval_days.max(1);
            card.ease = match grade {
                Grade::Hard => (card.ease - 0.15).max(1.3),
                Grade::Easy => (card.ease + 0.15).min(2.8),
                _ => card.ease,
            };
            card.reps += 1;
            card.interval_days = match card.reps {
                1 => 1,
                2 => 6,
                _ => {
                    let factor = match grade {
                        Grade::Hard => 1.2,
                        Grade::Easy => 1.3,
                        _ => 1.0,
                    };
                    (previous_interval as f32 * card.ease * factor)
                        .round()
                        .max(1.0) as u32
                }
            };
            card.due_day = today + u64::from(card.interval_days);
        }
        Some(ReviewOutcome {
            card_id: card.id.clone(),
            due_day: card.due_day,
            interval_days: card.interval_days,
            ease: card.ease,
            reps: card.reps,
            lapses: card.lapses,
        })
    }

    /// Cards due today or earlier (most overdue first, then hardest,
    /// then id for determinism), suspended cards excluded.
    pub fn due(&self, today: u64) -> Vec<&Card> {
        let mut due: Vec<&Card> = self
            .cards
            .values()
            .filter(|card| !card.suspended && card.due_day <= today)
            .collect();
        due.sort_by(|a, b| {
            a.due_day
                .cmp(&b.due_day)
                .then_with(|| {
                    a.ease
                        .partial_cmp(&b.ease)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.id.cmp(&b.id))
        });
        due
    }

    pub fn due_count(&self, today: u64) -> usize {
        self.due(today).len()
    }

    /// Workload forecast: one count per day for the next `days` days
    /// (overdue cards count toward today).
    pub fn forecast(&self, today: u64, days: usize) -> Vec<usize> {
        let mut counts = vec![0usize; days];
        if days == 0 {
            return counts;
        }
        for card in self.cards.values() {
            if card.suspended {
                continue;
            }
            let offset = card.due_day.saturating_sub(today) as usize;
            counts[offset.min(days - 1)] += 1;
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck_with_card() -> Deck {
        let mut deck = Deck::new();
        deck.add(Card::new("chord", "Save all files?", "Ctrl+K S", 0));
        deck
    }

    #[test]
    fn good_reviews_follow_the_sm2_ladder() {
        let mut deck = deck_with_card();
        let first = deck.review("chord", Grade::Good, 0).unwrap();
        assert_eq!((first.interval_days, first.due_day), (1, 1));
        let second = deck.review("chord", Grade::Good, 1).unwrap();
        assert_eq!((second.interval_days, second.due_day), (6, 7));
        // Third: round(6 × 2.5) = 15.
        let third = deck.review("chord", Grade::Good, 7).unwrap();
        assert_eq!((third.interval_days, third.due_day), (15, 22));
        assert_eq!(third.reps, 3);
    }

    #[test]
    fn lapses_reset_and_lower_ease_to_the_floor() {
        let mut deck = deck_with_card();
        deck.review("chord", Grade::Good, 0).unwrap();
        let lapsed = deck.review("chord", Grade::Again, 1).unwrap();
        assert_eq!(lapsed.reps, 0);
        assert_eq!(lapsed.lapses, 1);
        assert_eq!(lapsed.due_day, 1); // relearn today
        assert!((lapsed.ease - 2.3).abs() < 1e-6);
        for _ in 0..10 {
            deck.review("chord", Grade::Again, 1);
        }
        assert!((deck.get("chord").unwrap().ease - 1.3).abs() < 1e-6);
    }

    #[test]
    fn hard_and_easy_tune_ease_and_interval() {
        let mut deck = deck_with_card();
        deck.review("chord", Grade::Good, 0).unwrap();
        deck.review("chord", Grade::Good, 1).unwrap();
        let hard = deck.review("chord", Grade::Hard, 7).unwrap();
        assert!((hard.ease - 2.35).abs() < 1e-6);
        assert_eq!(hard.interval_days, 17); // round(6 × 2.35 × 1.2)
        let easy = deck.review("chord", Grade::Easy, 24).unwrap();
        assert!((easy.ease - 2.5).abs() < 1e-6);
        assert_eq!(easy.interval_days, 55); // round(17 × 2.5 × 1.3) = 55.25 -> 55
    }

    #[test]
    fn due_queue_orders_by_overdueness_and_skips_suspended() {
        let mut deck = Deck::new();
        let mut older = Card::new("older", "p", "a", 0);
        older.due_day = 2;
        let mut newer = Card::new("newer", "p", "a", 0);
        newer.due_day = 9;
        let mut hidden = Card::new("hidden", "p", "a", 0);
        hidden.due_day = 0;
        hidden.suspended = true;
        deck.add(older);
        deck.add(newer);
        deck.add(hidden);
        let due = deck.due(10);
        let ids: Vec<&str> = due.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["older", "newer"]);
        assert_eq!(deck.forecast(10, 3), vec![2, 0, 0]);
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let mut deck = deck_with_card();
        assert!(!deck.add(Card::new("chord", "x", "y", 0)));
        assert_eq!(deck.len(), 1);
    }
}
