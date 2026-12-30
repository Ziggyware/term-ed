//! AV-09 — Apprenticeship Scaffolding Decay.
//!
//! When the agent edits code the user may not know yet, it should
//! teach *just enough*: a full walkthrough for a novice concept, a
//! hint for a familiar one, silence for a mastered one. Mastery per
//! concept is tracked from observed successes and failures, decays
//! with disuse, and drives the explanation depth the agent (and the
//! editor's inline annotations) should use. Scaffolding that never
//! fades breeds dependence; scaffolding that fades too fast breeds
//! confusion — decay here is deliberately slow (30-day half-life).
//!
//! This is **not** persistent conversations: what persists is a model
//! of the *user's skill*, not a transcript.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    /// Explain everything, step by step.
    Walkthrough,
    /// Short guided notes alongside the change.
    Guided,
    /// A single hint; the user likely knows the rest.
    Hint,
    /// Say nothing; the user has demonstrated mastery.
    Silent,
}

impl Depth {
    pub fn label(self) -> &'static str {
        match self {
            Depth::Walkthrough => "walkthrough",
            Depth::Guided => "guided",
            Depth::Hint => "hint",
            Depth::Silent => "silent",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Apprentice {
    scores: BTreeMap<String, f32>,
}

impl Apprentice {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current mastery of `concept` in 0.0..=1.0; unknown concepts = 0.
    pub fn score(&self, concept: &str) -> f32 {
        self.scores.get(concept).copied().unwrap_or(0.0)
    }

    /// Record an observation: the user (or their code) succeeded or
    /// struggled with `concept`. Success closes a quarter of the
    /// remaining gap; failure cuts the score back substantially.
    pub fn observe(&mut self, concept: &str, success: bool) {
        let current = self.score(concept);
        let next = if success {
            current + (1.0 - current) * 0.25
        } else {
            current * 0.6
        };
        self.scores
            .insert(concept.to_string(), next.clamp(0.0, 1.0));
    }

    /// Fade all mastery after `days` without practice (30-day
    /// half-life), so returning users get scaffolding back.
    pub fn decay(&mut self, days: f32) {
        if days <= 0.0 {
            return;
        }
        let factor = 0.5f32.powf(days / 30.0);
        for value in self.scores.values_mut() {
            *value *= factor;
        }
    }

    /// Explanation depth appropriate for `concept` right now.
    pub fn depth(&self, concept: &str) -> Depth {
        let score = self.score(concept);
        if score < 0.2 {
            Depth::Walkthrough
        } else if score < 0.5 {
            Depth::Guided
        } else if score < 0.8 {
            Depth::Hint
        } else {
            Depth::Silent
        }
    }

    /// Blend the concept-driven depth with an AV-06 slider posture:
    /// a brevity-leaning user gets one notch terser, a correctness-
    /// leaning user one notch more thorough (bounded at both ends).
    pub fn adjusted_depth(&self, concept: &str, explain_depth: f32) -> Depth {
        let rank = |d: Depth| d as u8;
        let from_rank = |r: u8| match r {
            0 => Depth::Walkthrough,
            1 => Depth::Guided,
            2 => Depth::Hint,
            _ => Depth::Silent,
        };
        let base = rank(self.depth(concept)) as i32;
        let shift = if explain_depth < 0.35 {
            -1
        } else if explain_depth > 0.65 {
            1
        } else {
            0
        };
        from_rank((base + shift).clamp(0, 3) as u8)
    }

    pub fn concepts(&self) -> Vec<String> {
        self.scores.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mastery_climbs_through_all_depths() {
        let mut apprentice = Apprentice::new();
        assert_eq!(apprentice.depth("lifetimes"), Depth::Walkthrough);
        // 0 -> .25 -> .4375 -> .578 -> .684 -> .763 -> .822
        for _ in 0..6 {
            apprentice.observe("lifetimes", true);
        }
        assert_eq!(apprentice.depth("lifetimes"), Depth::Silent);
        apprentice.observe("lifetimes", false);
        // 0.822 * 0.6 = 0.493: back to Guided until it climbs again.
        assert_eq!(apprentice.depth("lifetimes"), Depth::Guided);
    }

    #[test]
    fn decay_restores_scaffolding() {
        let mut apprentice = Apprentice::new();
        for _ in 0..6 {
            apprentice.observe("borrowck", true);
        }
        apprentice.decay(120.0); // four half-lives: score / 16
        assert!(apprentice.score("borrowck") < 0.1);
        assert_eq!(apprentice.depth("borrowck"), Depth::Walkthrough);
    }

    #[test]
    fn posture_adjustment_is_bounded() {
        let mut apprentice = Apprentice::new();
        // Unknown concept + brevity posture still floors at Walkthrough.
        assert_eq!(
            apprentice.adjusted_depth("new-thing", 0.0),
            Depth::Walkthrough
        );
        apprentice.observe("new-thing", true);
        apprentice.observe("new-thing", true);
        // Score 0.4375 = Guided; a thoroughness posture (+1 notch) = Hint.
        assert_eq!(apprentice.depth("new-thing"), Depth::Guided);
        assert_eq!(apprentice.adjusted_depth("new-thing", 1.0), Depth::Hint);
    }
}
