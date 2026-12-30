//! AV-15 — Cross-Project Pollination (pattern transplant proposals).
//!
//! Good patterns rarely stay where they were invented. Pollination
//! treats a proven pattern as a *card* (name, structural shape
//! tokens, applicability tags) mined in one project, and looks for
//! *gaps* in another: places whose shape already resembles the card's
//! home ground but which lack the pattern. Matches above a fit floor
//! become transplant proposals, ranked by fit, ready for a human or
//! agent to adapt deliberately.
//!
//! This is **not** persistent conversations: knowledge here moves
//! between repositories as distilled patterns, not as chat history.

use crate::avant::immune::token_jaccard;

#[derive(Clone, Debug, PartialEq)]
pub struct PatternCard {
    pub name: String,
    /// Structural tokens, e.g. `["retry", "backoff", "timeout"]`.
    pub shape: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub path: String,
    pub shape: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Proposal {
    pub pattern: String,
    pub gap_path: String,
    /// 0.0..=1.0; shape similarity weighted above tag similarity.
    pub fit: f32,
}

fn fit(card: &PatternCard, gap: &Gap) -> f32 {
    let shape = token_jaccard(&card.shape.join(" "), &gap.shape.join(" "));
    let tags = token_jaccard(&card.tags.join(" "), &gap.tags.join(" "));
    0.7 * shape + 0.3 * tags
}

/// All transplants with fit >= `min_fit`, best first (ties by pattern
/// then path, so output is stable across runs).
pub fn propose(cards: &[PatternCard], gaps: &[Gap], min_fit: f32) -> Vec<Proposal> {
    let mut proposals: Vec<Proposal> = Vec::new();
    for card in cards {
        for gap in gaps {
            let score = fit(card, gap);
            if score >= min_fit {
                proposals.push(Proposal {
                    pattern: card.name.clone(),
                    gap_path: gap.path.clone(),
                    fit: score,
                });
            }
        }
    }
    proposals.sort_by(|a, b| {
        b.fit
            .partial_cmp(&a.fit)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.pattern.cmp(&b.pattern))
            .then_with(|| a.gap_path.cmp(&b.gap_path))
    });
    proposals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> PatternCard {
        PatternCard {
            name: "retry-with-backoff".into(),
            shape: vec!["retry".into(), "backoff".into(), "timeout".into()],
            tags: vec!["network".into(), "io".into()],
        }
    }

    #[test]
    fn matching_gap_gets_a_high_fit_proposal() {
        let gaps = vec![
            Gap {
                path: "src/net/client.rs".into(),
                shape: vec!["retry".into(), "timeout".into(), "socket".into()],
                tags: vec!["network".into()],
            },
            Gap {
                path: "src/ui/theme.rs".into(),
                shape: vec!["color".into(), "font".into()],
                tags: vec!["graphics".into()],
            },
        ];
        let proposals = propose(&[card()], &gaps, 0.3);
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].gap_path, "src/net/client.rs");
        // shape jaccard 2/4=0.5, tag jaccard 1/2=0.5 -> fit 0.5
        assert!((proposals[0].fit - 0.5).abs() < 1e-4);
    }

    #[test]
    fn identical_shape_is_a_perfect_fit() {
        let gaps = vec![Gap {
            path: "x.rs".into(),
            shape: vec!["retry".into(), "backoff".into(), "timeout".into()],
            tags: vec!["network".into(), "io".into()],
        }];
        let proposals = propose(&[card()], &gaps, 0.3);
        assert!((proposals[0].fit - 1.0).abs() < 1e-4);
    }
}
