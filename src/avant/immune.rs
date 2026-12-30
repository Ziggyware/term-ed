//! AV-04 — Failure Museum (immune memory).
//!
//! Every tool failure the workspace has ever seen is preserved in a
//! museum as a normalised signature (tool + error kind + message
//! tokens, digits masked). Before a new plan runs, each step is
//! matched against the museum: near-matches raise a warning whose
//! severity decays as the remembered failure ages and grows as it
//! repeats. The workspace develops something like an immune system —
//! it recognises pathogens it has survived before.
//!
//! This is **not** evaluation (scoring one model's output): the museum
//! is cross-run episodic memory of *environmental* failure, consulted
//! before action rather than to grade a result afterwards.

use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
pub struct FailureRecord {
    pub signature: String,
    pub tool: String,
    pub kind: String,
    pub first_seen_day: u64,
    pub last_seen_day: u64,
    pub times: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub step: String,
    pub signature: String,
    /// 0.0 ..= ~2.0; similarity × recency-decay × repetition weight.
    pub risk: f32,
}

/// Normalise a failure into a stable signature:
/// `tool|kind|token token ...` with lowercase alphanumeric tokens,
/// pure numbers masked to `#`, duplicates removed, capped at six
/// tokens. Two runs of the same underlying failure — different line
/// numbers, different addresses — produce the same signature.
pub fn signature(tool: &str, kind: &str, message: &str) -> String {
    let mut tokens: Vec<String> = Vec::new();
    for raw in message.split(|c: char| !c.is_ascii_alphanumeric()) {
        // Pure numbers mask to "#" at any length (line 97 and line 420
        // are the same failure); short words are noise and skipped.
        if raw.len() < 3 && !raw.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if raw.is_empty() {
            continue;
        }
        let token = if raw.chars().all(|c| c.is_ascii_digit()) {
            "#".to_string()
        } else {
            raw.to_ascii_lowercase()
        };
        if !tokens.contains(&token) {
            tokens.push(token);
        }
        if tokens.len() >= 6 {
            break;
        }
    }
    format!(
        "{}|{}|{}",
        tool.to_ascii_lowercase(),
        kind.to_ascii_lowercase(),
        tokens.join(" ")
    )
}

/// Token-set Jaccard similarity over alphanumeric tokens. Shared by
/// the museum (failure matching) and cross-project pollination.
pub fn token_jaccard(a: &str, b: &str) -> f32 {
    let set = |text: &str| -> BTreeSet<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| t.len() >= 2)
            .map(|t| t.to_ascii_lowercase())
            .collect()
    };
    let left = set(a);
    let right = set(b);
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let intersection = left.intersection(&right).count() as f32;
    let union = left.union(&right).count() as f32;
    intersection / union
}

#[derive(Clone, Debug, Default)]
pub struct Museum {
    records: Vec<FailureRecord>,
}

impl Museum {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn records(&self) -> &[FailureRecord] {
        &self.records
    }

    /// Memorise a failure, merging repeats into one record.
    pub fn record(&mut self, tool: &str, kind: &str, message: &str, day: u64) {
        let signature = signature(tool, kind, message);
        if let Some(existing) = self.records.iter_mut().find(|r| r.signature == signature) {
            existing.times += 1;
            existing.last_seen_day = existing.last_seen_day.max(day);
            existing.first_seen_day = existing.first_seen_day.min(day);
        } else {
            self.records.push(FailureRecord {
                signature,
                tool: tool.to_string(),
                kind: kind.to_string(),
                first_seen_day: day,
                last_seen_day: day,
                times: 1,
            });
        }
    }

    /// Immunity risk for one planned `step` text on `day`: the strongest
    /// museum match, decayed with a 30-day half-life and amplified by
    /// repetition (capped). 0.0 means the step resembles nothing tragic.
    pub fn risk_for(&self, step: &str, day: u64) -> f32 {
        let mut best = 0.0f32;
        for record in &self.records {
            let similarity = token_jaccard(step, &record.signature);
            if similarity <= 0.0 {
                continue;
            }
            let age = day.saturating_sub(record.last_seen_day) as f32;
            let decay = 0.5f32.powf(age / 30.0);
            let repetition = 1.0 + (record.times.saturating_sub(1) as f32 * 0.25).min(1.0);
            best = best.max(similarity * decay * repetition);
        }
        best
    }

    /// Warn about every step resembling a remembered failure, riskiest
    /// first. Steps below `floor` are not reported.
    pub fn warn(&self, steps: &[String], day: u64, floor: f32) -> Vec<Warning> {
        let mut warnings: Vec<Warning> = Vec::new();
        for step in steps {
            let risk = self.risk_for(step, day);
            if risk < floor {
                continue;
            }
            // Attach the closest museum signature for explainability.
            let mut best_signature = String::new();
            let mut best_similarity = -1.0f32;
            for record in &self.records {
                let similarity = token_jaccard(step, &record.signature);
                if similarity > best_similarity {
                    best_similarity = similarity;
                    best_signature = record.signature.clone();
                }
            }
            warnings.push(Warning {
                step: step.clone(),
                signature: best_signature,
                risk,
            });
        }
        warnings.sort_by(|a, b| {
            b.risk
                .partial_cmp(&a.risk)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.step.cmp(&b.step))
        });
        warnings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_mask_numbers_and_deduplicate() {
        let a = signature("Bash", "Timeout", "compile failed at line 420 build");
        let b = signature("bash", "timeout", "Compile failed at line 97 build build");
        assert_eq!(a, b);
        assert!(a.contains('#') || !a.contains("420"));
    }

    #[test]
    fn repeats_merge_into_one_record() {
        let mut museum = Museum::new();
        museum.record("bash", "timeout", "compile failed quickly", 1);
        museum.record("bash", "timeout", "compile failed quickly", 5);
        assert_eq!(museum.len(), 1);
        assert_eq!(museum.records()[0].times, 2);
        assert_eq!(museum.records()[0].last_seen_day, 5);
    }

    #[test]
    fn similar_steps_warn_and_old_failures_decay() {
        let mut museum = Museum::new();
        museum.record(
            "bash",
            "timeout",
            "compile failed after minutes waiting network",
            0,
        );
        let steps = vec![
            "run bash compile and wait".to_string(),
            "open a file".to_string(),
        ];
        let fresh = museum.warn(&steps, 1, 0.05);
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].step, "run bash compile and wait");
        // Same step a year later: similarity largely decayed away.
        let stale = museum.risk_for("run bash compile and wait", 365);
        assert!(
            stale < fresh[0].risk * 0.1,
            "stale {stale} vs fresh {}",
            fresh[0].risk
        );
    }
}
