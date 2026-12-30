//! AV-03 — Intent Lattice Clarifier.
//!
//! A vague prompt ("make it faster") denotes a *lattice* of plausible
//! interpretations, each with a probability. This module measures the
//! entropy of that lattice and — when clarification is worthwhile —
//! picks the single question whose answers maximally reduce entropy
//! (maximum information gain). If the lattice is already peaked, the
//! agent proceeds without interrupting the user at all.
//!
//! This is **not** query planning (how to retrieve context): it plans
//! *dialogue*. It asks rarely, and only when the expected information
//! gain justifies the interruption.

#[derive(Clone, Debug, PartialEq)]
pub struct Interpretation {
    pub id: String,
    pub probability: f32,
}

impl Interpretation {
    pub fn new(id: impl Into<String>, probability: f32) -> Self {
        Self {
            id: id.into(),
            probability: probability.clamp(0.0, 1.0),
        }
    }
}

/// A clarifying question modelled as a partition of interpretations
/// into answer groups. Interpretations in a group become
/// indistinguishable if that answer is chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub id: String,
    pub groups: Vec<Vec<String>>,
}

impl Question {
    pub fn new(id: impl Into<String>, groups: Vec<Vec<String>>) -> Self {
        Self { id: id.into(), groups }
    }
}

/// Shannon entropy in bits of a probability list (normalised inside,
/// so callers may pass unnormalised weights). Empty / all-zero = 0.
pub fn entropy(probabilities: &[f32]) -> f32 {
    let total: f32 = probabilities.iter().sum();
    if total <= 0.0 {
        return 0.0;
    }
    probabilities
        .iter()
        .map(|p| {
            let q = (p / total).clamp(f32::MIN_POSITIVE, 1.0);
            if q <= 0.0 { 0.0 } else { -q * q.log2() }
        })
        .sum()
}

fn probabilities_of(interps: &[Interpretation]) -> Vec<f32> {
    interps.iter().map(|i| i.probability).collect()
}

/// Entropy of the interpretation lattice.
pub fn lattice_entropy(interps: &[Interpretation]) -> f32 {
    entropy(&probabilities_of(interps))
}

/// True when the lattice is too uncertain to act on: entropy above
/// `threshold_bits` *and* no single interpretation dominates.
pub fn should_clarify(interps: &[Interpretation], threshold_bits: f32) -> bool {
    if interps.len() < 2 {
        return false;
    }
    let total: f32 = interps.iter().map(|i| i.probability).sum();
    if total <= 0.0 {
        return false;
    }
    let top = interps
        .iter()
        .map(|i| i.probability / total)
        .fold(0.0f32, f32::max);
    lattice_entropy(interps) > threshold_bits && top < 0.8
}

/// Expected information gain (bits) from asking `question`: prior
/// entropy minus the probability-weighted posterior entropy.
pub fn info_gain(interps: &[Interpretation], question: &Question) -> f32 {
    let total: f32 = interps.iter().map(|i| i.probability).sum();
    if total <= 0.0 {
        return 0.0;
    }
    let mut expected = 0.0f32;
    let mut groups: Vec<Vec<String>> = question.groups.clone();
    // Anything the question forgot to partition forms a leftover group.
    let leftover: Vec<String> = interps
        .iter()
        .filter(|i| {
            !question
                .groups
                .iter()
                .flatten()
                .any(|gid| gid == &i.id)
        })
        .map(|i| i.id.clone())
        .collect();
    if !leftover.is_empty() {
        groups.push(leftover);
    }
    for group in &groups {
        let mut members: Vec<f32> = Vec::new();
        for id in group {
            if let Some(interp) = interps.iter().find(|i| &i.id == id) {
                members.push(interp.probability);
            }
        }
        let mass: f32 = members.iter().sum();
        if mass > 0.0 {
            expected += (mass / total) * entropy(&members);
        }
    }
    let prior = lattice_entropy(interps);
    (prior - expected).max(0.0)
}

/// The question with the highest information gain, if any gains
/// anything. Ties break toward the earliest question in the list.
pub fn best_question(
    interps: &[Interpretation],
    questions: &[Question],
) -> Option<(String, f32)> {
    let mut best: Option<(String, f32)> = None;
    for question in questions {
        let gain = info_gain(interps, question);
        let better = match &best {
            None => gain > 0.0,
            Some((_, best_gain)) => gain > *best_gain,
        };
        if better {
            best = Some((question.id.clone(), gain));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lattice() -> Vec<Interpretation> {
        // Four equally likely readings: entropy exactly 2 bits.
        vec![
            Interpretation::new("speed", 0.25),
            Interpretation::new("memory", 0.25),
            Interpretation::new("startup", 0.25),
            Interpretation::new("battery", 0.25),
        ]
    }

    #[test]
    fn entropy_matches_shannon_bits() {
        assert!((entropy(&[0.5, 0.5]) - 1.0).abs() < 1e-4);
        assert!((entropy(&[1.0, 0.0]) - 0.0).abs() < 1e-4);
        assert!((entropy(&[0.25, 0.25, 0.25, 0.25]) - 2.0).abs() < 1e-4);
        assert_eq!(entropy(&[]), 0.0);
    }

    #[test]
    fn peaked_lattice_needs_no_clarification() {
        let peaked = vec![
            Interpretation::new("speed", 0.9),
            Interpretation::new("memory", 0.1),
        ];
        assert!(!should_clarify(&peaked, 0.5));
        assert!(should_clarify(&lattice(), 1.0));
    }

    #[test]
    fn best_question_maximises_information_gain() {
        let interps = lattice();
        let useless = Question::new(
            "all-same",
            vec![vec![
                "speed".into(),
                "memory".into(),
                "startup".into(),
                "battery".into(),
            ]],
        );
        let perfect = Question::new(
            "which-resource",
            vec![
                vec!["speed".into()],
                vec!["memory".into()],
                vec!["startup".into()],
                vec!["battery".into()],
            ],
        );
        let half = Question::new(
            "cpu-or-not",
            vec![
                vec!["speed".into(), "startup".into()],
                vec!["memory".into(), "battery".into()],
            ],
        );
        assert!((info_gain(&interps, &useless)).abs() < 1e-4);
        assert!((info_gain(&interps, &perfect) - 2.0).abs() < 1e-4);
        let (id, gain) = best_question(&interps, &[useless, half, perfect]).unwrap();
        assert_eq!(id, "which-resource");
        assert!((gain - 2.0).abs() < 1e-4);
    }
}
