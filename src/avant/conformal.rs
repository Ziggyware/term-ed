//! AV-33 — Conformal Prediction Sets (coverage-guaranteed confidence).
//!
//! A bare confidence score ("this hunk probably breaks nothing: 0.8")
//! has no guarantee attached. Split-conformal prediction attaches
//! one with distribution-free maths: calibrate nonconformity scores
//! on held-out examples, take the `ceil((n+1)(1−α))`-th smallest as
//! the quantile q̂, and emit *sets* of candidates whose scores clear
//! q̂. The guarantee: at least `1−α` of future true answers land in
//! the set, whatever the underlying scorer. For termed this turns
//! Jev risk scores and review triage into sets with a contract —
//! "the safe set" is safe at a stated level, not vibes.
//!
//! This is **not** evaluation (in flight): evaluation measures a
//! model after the fact; conformal wraps any scorer with a finite-
//! sample coverage guarantee before deployment.

/// Split-conformal quantile of calibration `scores` at level
/// `alpha` (target coverage `1 − alpha`). Empty calibration yields
/// +∞ (admit everything), the honest degenerate answer.
pub fn conformal_quantile(scores: &[f32], alpha: f32) -> f32 {
    if scores.is_empty() {
        return f32::INFINITY;
    }
    let mut sorted: Vec<f32> = scores.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    let alpha = alpha.clamp(0.0, 1.0);
    // k = ceil((n + 1) * (1 - alpha)), clamped to [1, n].
    let k = (((n + 1) as f32) * (1.0 - alpha)).ceil() as usize;
    let k = k.clamp(1, n);
    sorted[k - 1]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConformalSet {
    pub qhat: f32,
    pub alpha: f32,
}

impl ConformalSet {
    pub fn calibrate(scores: &[f32], alpha: f32) -> Self {
        Self {
            qhat: conformal_quantile(scores, alpha),
            alpha: alpha.clamp(0.0, 1.0),
        }
    }

    /// Is `score` inside the calibrated set?
    pub fn includes(&self, score: f32) -> bool {
        score <= self.qhat
    }

    /// Empirical coverage of fresh scores against this calibration.
    pub fn empirical_coverage(&self, scores: &[f32]) -> f32 {
        if scores.is_empty() {
            return 0.0;
        }
        let inside = scores.iter().filter(|s| self.includes(**s)).count();
        inside as f32 / scores.len() as f32
    }
}

/// Labels (with nonconformity `score`) admitted into the set,
/// preserving candidate order.
pub fn prediction_set<'a>(candidates: &[(&'a str, f32)], set: &ConformalSet) -> Vec<&'a str> {
    candidates
        .iter()
        .filter(|(_, score)| set.includes(*score))
        .map(|(label, _)| *label)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scores_1_to_10() -> Vec<f32> {
        (1..=10).map(|i| i as f32).collect()
    }

    #[test]
    fn quantile_hits_the_conformal_index() {
        // n=10, alpha=0.1 -> k=ceil(11*0.9)=10 -> largest score.
        assert_eq!(conformal_quantile(&scores_1_to_10(), 0.1), 10.0);
        // alpha=0.5 -> k=ceil(11*0.5)=6 -> 6th smallest.
        assert_eq!(conformal_quantile(&scores_1_to_10(), 0.5), 6.0);
        // alpha=0 -> everything: k clamped to n.
        assert_eq!(conformal_quantile(&scores_1_to_10(), 0.0), 10.0);
    }

    #[test]
    fn empty_calibration_admits_everything() {
        assert_eq!(conformal_quantile(&[], 0.1), f32::INFINITY);
        let set = ConformalSet::calibrate(&[], 0.1);
        assert!(set.includes(1_000_000.0));
    }

    #[test]
    fn coverage_on_calibration_is_at_least_nominal() {
        let scores = scores_1_to_10();
        let set = ConformalSet::calibrate(&scores, 0.2);
        // k = ceil(11*0.8) = 9 -> qhat 9 -> coverage 90% on calibration.
        assert!((set.empirical_coverage(&scores) - 0.9).abs() < 1e-6);
        assert!(set.includes(9.0));
        assert!(!set.includes(10.0));
    }

    #[test]
    fn prediction_set_filters_candidates() {
        let set = ConformalSet::calibrate(&scores_1_to_10(), 0.5);
        let candidates = [("safe", 3.0), ("risky", 9.0), ("borderline", 6.0)];
        assert_eq!(
            prediction_set(&candidates, &set),
            vec!["safe", "borderline"]
        );
    }
}
