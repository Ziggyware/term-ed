//! AV-20 — Dwell-to-Invoke Ambient Intent (zero-prompt invocation).
//!
//! On touch phones especially, summoning the agent through panels and
//! prompts is friction. Dwell inference watches a much cheaper
//! signal: the cursor *resting*. A long still dwell means "explain
//! this"; a big selection lingered on means "reshape this"; restless
//! revisiting of the same symbol means "show me everywhere this is
//! used". The inferred intent surfaces as a small ranked menu at the
//! cursor — the prompt box never opens unless the user truly wants
//! words.
//!
//! This is **not** the agent panel or command palette (explicit
//! invocation): dwell is implicit, gestural intent read from timing.

#[derive(Clone, Debug, PartialEq)]
pub struct DwellSample {
    pub symbol: String,
    /// How long the cursor/selection rested here, milliseconds.
    pub dwell_ms: u64,
    /// Length of the current selection, characters (0 = bare cursor).
    pub selection_len: usize,
    /// 0.0 (perfectly still) ..= 1.0 (kept returning to this spot).
    pub oscillation: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicroIntent {
    Explain,
    Refactor,
    Test,
    SearchUses,
}

impl MicroIntent {
    pub fn label(self) -> &'static str {
        match self {
            MicroIntent::Explain => "explain",
            MicroIntent::Refactor => "refactor",
            MicroIntent::Test => "write tests",
            MicroIntent::SearchUses => "find uses",
        }
    }
}

/// Glances below 800 ms are just reading; nothing is inferred.
pub const GLANCE_MS: u64 = 800;

/// Infer the single most likely micro-intent from a dwell sample.
/// Rules are ordered by specificity: a lingered-on large selection
/// says refactor even over a long dwell, and restless oscillation
/// says search even over a moderate one.
pub fn infer(sample: &DwellSample) -> Option<MicroIntent> {
    if sample.dwell_ms < GLANCE_MS {
        return None;
    }
    if sample.selection_len >= 40 && sample.dwell_ms >= 1_200 {
        return Some(MicroIntent::Refactor);
    }
    if sample.oscillation >= 0.6 {
        return Some(MicroIntent::SearchUses);
    }
    if sample.dwell_ms >= 2_500 {
        return Some(MicroIntent::Explain);
    }
    if sample.dwell_ms >= 1_200 {
        return Some(MicroIntent::Test);
    }
    None
}

/// Ranked menu for this dwell: the inferred intent first, then the
/// remaining intents in a fixed sensible order. A mere glance gets
/// the default order (the menu may still be opened manually).
pub fn menu(sample: &DwellSample) -> Vec<MicroIntent> {
    let mut order = vec![
        MicroIntent::Explain,
        MicroIntent::SearchUses,
        MicroIntent::Test,
        MicroIntent::Refactor,
    ];
    if let Some(inferred) = infer(sample) {
        order.retain(|intent| *intent != inferred);
        order.insert(0, inferred);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(dwell_ms: u64, selection_len: usize, oscillation: f32) -> DwellSample {
        DwellSample {
            symbol: "render".into(),
            dwell_ms,
            selection_len,
            oscillation,
        }
    }

    #[test]
    fn glances_infer_nothing() {
        assert_eq!(infer(&sample(300, 0, 0.0)), None);
        assert_eq!(infer(&sample(799, 500, 1.0)), None);
    }

    #[test]
    fn long_still_dwell_means_explain() {
        assert_eq!(infer(&sample(3_000, 0, 0.05)), Some(MicroIntent::Explain));
    }

    #[test]
    fn lingered_selection_means_refactor() {
        assert_eq!(infer(&sample(1_500, 120, 0.1)), Some(MicroIntent::Refactor));
    }

    #[test]
    fn restless_revisiting_means_search_uses() {
        assert_eq!(infer(&sample(1_000, 0, 0.9)), Some(MicroIntent::SearchUses));
    }

    #[test]
    fn moderate_dwell_means_test_and_menu_ranks_inference_first() {
        let resting = sample(1_600, 0, 0.0);
        assert_eq!(infer(&resting), Some(MicroIntent::Test));
        let menu = menu(&resting);
        assert_eq!(menu[0], MicroIntent::Test);
        assert_eq!(menu.len(), 4);
    }
}
