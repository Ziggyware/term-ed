//! AV-35 — Rejection-Sampling Trace Harvester (RFT dataset builder).
//!
//! Post-training's workhorse since 2023: sample many attempts, keep
//! the verified successes, fine-tune on those (rejection sampling
//! fine-tuning). termed sits on a goldmine for exactly this — every
//! agent episode ends with a verdict. This harvester turns raw
//! traces into a training-ready set: failures dropped (counted),
//! near-duplicates merged by normalised instruction + response head,
//! quality scored by efficiency (shorter successes teach better
//! habits), and a deterministic hash split into train/eval so the
//! same trace never straddles both. The output feeds on-device
//! adapter training for termed's small local models — self-
//! improvement from the user's own verified work, no datacenter.
//!
//! This is **not** dreaming (AV-05, mining textual skill recipes)
//! or persistent conversations (storage): the output here is
//! weighted training pairs, not procedures or transcripts.

#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub instruction: String,
    pub response: String,
    pub success: bool,
    pub steps: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrainingPair {
    pub instruction: String,
    pub response: String,
    /// Efficiency quality in (0, 1]: shorter successes score higher.
    pub quality: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Harvest {
    /// All kept pairs, quality-descending.
    pub pairs: Vec<TrainingPair>,
    pub train: Vec<TrainingPair>,
    pub eval: Vec<TrainingPair>,
    pub skipped_failed: usize,
    pub skipped_duplicate: usize,
}

fn normalise(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Stable bucket in [0, 100) for deterministic splitting (djb2).
fn bucket(key: &str) -> u64 {
    let mut hash: u64 = 5381;
    for byte in key.bytes() {
        hash = hash.wrapping_mul(33).wrapping_add(byte as u64);
    }
    hash % 100
}

/// Build the harvest. `eval_fraction` in [0, 1] (clamped); a trace
/// lands in eval iff its key bucket < `eval_fraction * 100`.
pub fn harvest(traces: &[Trace], eval_fraction: f32) -> Harvest {
    let eval_fraction = eval_fraction.clamp(0.0, 1.0);
    let mut pairs: Vec<TrainingPair> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut skipped_failed = 0usize;
    let mut skipped_duplicate = 0usize;
    for trace in traces {
        if !trace.success {
            skipped_failed += 1;
            continue;
        }
        let head: String = trace.response.chars().take(80).collect();
        let key = format!("{}\u{0}{}", normalise(&trace.instruction), normalise(&head));
        if seen.contains(&key) {
            skipped_duplicate += 1;
            continue;
        }
        seen.push(key);
        let quality = 1.0 / (1.0 + trace.steps as f32 * 0.05);
        pairs.push(TrainingPair {
            instruction: trace.instruction.clone(),
            response: trace.response.clone(),
            quality,
        });
    }
    pairs.sort_by(|a, b| {
        b.quality
            .partial_cmp(&a.quality)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.instruction.cmp(&b.instruction))
    });
    let threshold = (eval_fraction * 100.0) as u64;
    let mut train: Vec<TrainingPair> = Vec::new();
    let mut eval: Vec<TrainingPair> = Vec::new();
    for pair in &pairs {
        let key = format!(
            "{}\u{0}{}",
            normalise(&pair.instruction),
            normalise(&pair.response.chars().take(80).collect::<String>())
        );
        if bucket(&key) < threshold {
            eval.push(pair.clone());
        } else {
            train.push(pair.clone());
        }
    }
    Harvest {
        pairs,
        train,
        eval,
        skipped_failed,
        skipped_duplicate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(instruction: &str, response: &str, success: bool, steps: u32) -> Trace {
        Trace {
            instruction: instruction.into(),
            response: response.into(),
            success,
            steps,
        }
    }

    #[test]
    fn failures_and_duplicates_are_skipped_and_counted() {
        let traces = vec![
            trace("fix parser", "done", true, 3),
            trace("Fix   Parser", "done", true, 3), // normalised duplicate
            trace("break things", "boom", false, 9),
        ];
        let result = harvest(&traces, 0.0);
        assert_eq!(result.pairs.len(), 1);
        assert_eq!(result.skipped_failed, 1);
        assert_eq!(result.skipped_duplicate, 1);
    }

    #[test]
    fn shorter_successes_outrank_longer_ones() {
        let traces = vec![
            trace("long way", "ok", true, 40),
            trace("short way", "ok", true, 2),
        ];
        let result = harvest(&traces, 0.0);
        assert_eq!(result.pairs[0].instruction, "short way");
        assert!(result.pairs[0].quality > result.pairs[1].quality);
    }

    #[test]
    fn split_partitions_without_overlap() {
        let traces: Vec<Trace> = (0..40)
            .map(|i| trace(&format!("task-{i}"), "ok", true, 2))
            .collect();
        let result = harvest(&traces, 0.25);
        assert_eq!(result.train.len() + result.eval.len(), result.pairs.len());
        assert!(!result.eval.is_empty() && !result.train.is_empty());
        // Deterministic: same input, same split.
        let again = harvest(&traces, 0.25);
        assert_eq!(again.eval.len(), result.eval.len());
        assert_eq!(again.train, result.train);
    }

    #[test]
    fn zero_eval_fraction_puts_everything_in_train() {
        let traces = vec![trace("a", "b", true, 1)];
        let result = harvest(&traces, 0.0);
        assert!(result.eval.is_empty());
        assert_eq!(result.train.len(), 1);
    }
}
