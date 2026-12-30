//! AV-06 — What-If Trade-off Sliders (preference geometry).
//!
//! Five sliders — speed, correctness, brevity, autonomy, novelty —
//! describe the user's *posture* toward a task as a point in a unit
//! hypercube. Named presets (Cautious, Balanced, Bold) are corners of
//! the space the user can blend between freely, and the vector maps
//! deterministically onto concrete agent conduct: how many futures
//! enter the AV-01 tournament, how terse reports are, and how readily
//! the agent interrupts (feeding the AV-07 thermostat).
//!
//! This is **not** model routing or adaptive sampling (both already
//! in flight): those choose *which model with what sampling* runs.
//! Sliders choose *how the whole agent behaves* while it runs, in
//! terms a user can reason about mid-task.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreferenceVector {
    pub speed: f32,
    pub correctness: f32,
    pub brevity: f32,
    pub autonomy: f32,
    pub novelty: f32,
}

/// Concrete conduct derived from a preference vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conduct {
    /// Futures to enter in the AV-01 tournament (1..=5).
    pub speculation_branches: usize,
    /// Target length of the final report, in words (200..=2000).
    pub report_words: usize,
    /// Interrupt eagerness for the AV-07 thermostat, 0.0 (never) ..= 1.0.
    pub interrupt_threshold: f32,
    /// How deep explanations go before assuming expertise (AV-09).
    pub explain_depth: f32,
}

impl PreferenceVector {
    pub const CAUTIOUS: Self = Self {
        speed: 0.2,
        correctness: 1.0,
        brevity: 0.2,
        autonomy: 0.1,
        novelty: 0.0,
    };
    pub const BALANCED: Self = Self {
        speed: 0.5,
        correctness: 0.5,
        brevity: 0.5,
        autonomy: 0.5,
        novelty: 0.5,
    };
    pub const BOLD: Self = Self {
        speed: 0.7,
        correctness: 0.4,
        brevity: 0.8,
        autonomy: 0.9,
        novelty: 1.0,
    };

    pub fn new(speed: f32, correctness: f32, brevity: f32, autonomy: f32, novelty: f32) -> Self {
        Self {
            speed: speed.clamp(0.0, 1.0),
            correctness: correctness.clamp(0.0, 1.0),
            brevity: brevity.clamp(0.0, 1.0),
            autonomy: autonomy.clamp(0.0, 1.0),
            novelty: novelty.clamp(0.0, 1.0),
        }
    }

    /// Linear blend toward `other`; `t = 0` is self, `t = 1` is other.
    pub fn blend(&self, other: &PreferenceVector, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self::new(
            mix(self.speed, other.speed),
            mix(self.correctness, other.correctness),
            mix(self.brevity, other.brevity),
            mix(self.autonomy, other.autonomy),
            mix(self.novelty, other.novelty),
        )
    }

    /// Average of the five axes: a rough "boldness" of the posture.
    pub fn boldness(&self) -> f32 {
        (self.speed + self.correctness + self.brevity + self.autonomy + self.novelty) / 5.0
    }

    pub fn conduct(&self) -> Conduct {
        let branches = (1.0 + self.novelty * 4.0).round() as usize;
        Conduct {
            speculation_branches: branches.clamp(1, 5),
            report_words: (((1.0 - self.brevity) * 1800.0) + 200.0).round() as usize,
            interrupt_threshold: self.autonomy,
            explain_depth: (self.correctness + self.brevity) / 2.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_map_to_sane_conduct() {
        let cautious = PreferenceVector::CAUTIOUS.conduct();
        assert_eq!(cautious.speculation_branches, 1);
        assert!(cautious.report_words > 1500);

        let bold = PreferenceVector::BOLD.conduct();
        assert_eq!(bold.speculation_branches, 5);
        assert!(bold.report_words < 700);
        assert!(bold.interrupt_threshold > cautious.interrupt_threshold);
    }

    #[test]
    fn blend_interpolates_and_clamps() {
        let mid = PreferenceVector::CAUTIOUS.blend(&PreferenceVector::BOLD, 0.5);
        assert!((mid.novelty - 0.5).abs() < 1e-4);
        assert!((mid.autonomy - 0.5).abs() < 1e-4);
        let wild = PreferenceVector::new(9.0, -2.0, 0.5, 0.5, 0.5);
        assert_eq!(wild.speed, 1.0);
        assert_eq!(wild.correctness, 0.0);
    }

    #[test]
    fn brevity_shrinks_reports_monotonically() {
        let terse = PreferenceVector::new(0.5, 0.5, 1.0, 0.5, 0.5).conduct();
        let verbose = PreferenceVector::new(0.5, 0.5, 0.0, 0.5, 0.5).conduct();
        assert_eq!(terse.report_words, 200);
        assert_eq!(verbose.report_words, 2000);
    }
}
