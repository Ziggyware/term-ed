//! AV-26 — Dynamic Invariant Miner (Daikon-style, editor edition).
//!
//! From observed execution samples — variable values at program
//! points, and pairwise comparisons — mine the properties that held
//! *every* time: constants, ranges, non-zeroness, positivity, and
//! relations between variables (always equal, always less). The
//! output is a set of candidate invariants with support counts and
//! confidences, ready to become assertions, documentation, or
//! agent-facing facts about a codebase's actual behaviour. This is
//! the analysis 2026 repair-agent studies call out as missing from
//! agent tooling [4](https://www.cs.columbia.edu/~junfeng/papers/apr-agents/):
//! agents reason better with mined program facts than with raw text.
//!
//! This is **not** a verification gate (in flight): the miner
//! proposes facts; it blocks nothing and proves nothing.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub point: String,
    pub var: String,
    pub value: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairSample {
    pub point: String,
    pub left: String,
    pub right: String,
    pub left_value: i64,
    pub right_value: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InvariantKind {
    Constant(i64),
    Range { min: i64, max: i64 },
    NonZero,
    Positive,
    AlwaysEqual { other: String },
    AlwaysLess { other: String },
    AlwaysLessOrEqual { other: String },
}

impl InvariantKind {
    pub fn label(&self) -> String {
        match self {
            InvariantKind::Constant(v) => format!("== {v}"),
            InvariantKind::Range { min, max } => format!("in [{min}, {max}]"),
            InvariantKind::NonZero => "!= 0".to_string(),
            InvariantKind::Positive => "> 0".to_string(),
            InvariantKind::AlwaysEqual { other } => format!("== {other}"),
            InvariantKind::AlwaysLess { other } => format!("< {other}"),
            InvariantKind::AlwaysLessOrEqual { other } => format!("<= {other}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invariant {
    pub point: String,
    pub subject: String,
    pub kind: InvariantKind,
    pub confidence: f32,
    pub support: usize,
}

/// Mine invariants supported by at least `min_support` samples.
/// Confidence is `n / (n + 1)` for observational kinds (range,
/// nonzero, positivity — all could break on the next run) and 1.0
/// for exact constants/relations seen without exception... in
/// practice all are reported with their support so hosts can rank.
pub fn mine(samples: &[Sample], pair_samples: &[PairSample], min_support: usize) -> Vec<Invariant> {
    let min_support = min_support.max(1);
    let mut out: Vec<Invariant> = Vec::new();

    let mut grouped: BTreeMap<(String, String), Vec<i64>> = BTreeMap::new();
    for sample in samples {
        grouped
            .entry((sample.point.clone(), sample.var.clone()))
            .or_default()
            .push(sample.value);
    }
    for ((point, var), values) in &grouped {
        let n = values.len();
        if n < min_support {
            continue;
        }
        let confidence = n as f32 / (n as f32 + 1.0);
        let all_equal = values.iter().all(|v| *v == values[0]);
        if all_equal {
            out.push(Invariant {
                point: point.clone(),
                subject: var.clone(),
                kind: InvariantKind::Constant(values[0]),
                confidence: 1.0,
                support: n,
            });
            continue;
        }
        let (min, max) = (*values.iter().min().unwrap(), *values.iter().max().unwrap());
        out.push(Invariant {
            point: point.clone(),
            subject: var.clone(),
            kind: InvariantKind::Range { min, max },
            confidence,
            support: n,
        });
        if values.iter().all(|v| *v != 0) {
            out.push(Invariant {
                point: point.clone(),
                subject: var.clone(),
                kind: InvariantKind::NonZero,
                confidence,
                support: n,
            });
        }
        if values.iter().all(|v| *v > 0) {
            out.push(Invariant {
                point: point.clone(),
                subject: var.clone(),
                kind: InvariantKind::Positive,
                confidence,
                support: n,
            });
        }
    }

    let mut pairs: BTreeMap<(String, String, String), Vec<(i64, i64)>> = BTreeMap::new();
    for pair in pair_samples {
        pairs
            .entry((pair.point.clone(), pair.left.clone(), pair.right.clone()))
            .or_default()
            .push((pair.left_value, pair.right_value));
    }
    for ((point, left, right), values) in &pairs {
        let n = values.len();
        if n < min_support {
            continue;
        }
        let confidence = n as f32 / (n as f32 + 1.0);
        let kinds: Vec<InvariantKind> = if values.iter().all(|(l, r)| l == r) {
            vec![InvariantKind::AlwaysEqual {
                other: right.clone(),
            }]
        } else if values.iter().all(|(l, r)| l < r) {
            vec![InvariantKind::AlwaysLess {
                other: right.clone(),
            }]
        } else if values.iter().all(|(l, r)| l <= r) {
            vec![InvariantKind::AlwaysLessOrEqual {
                other: right.clone(),
            }]
        } else {
            Vec::new()
        };
        for kind in kinds {
            out.push(Invariant {
                point: point.clone(),
                subject: left.clone(),
                kind,
                confidence,
                support: n,
            });
        }
    }

    out.sort_by(|a, b| {
        a.point
            .cmp(&b.point)
            .then_with(|| a.subject.cmp(&b.subject))
            .then_with(|| a.kind.label().cmp(&b.kind.label()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(point: &str, var: &str, value: i64) -> Sample {
        Sample {
            point: point.into(),
            var: var.into(),
            value,
        }
    }

    #[test]
    fn constants_ranges_and_signs_are_mined() {
        let samples = vec![
            sample("render", "width", 80),
            sample("render", "width", 80),
            sample("render", "width", 80),
            sample("render", "scroll", 3),
            sample("render", "scroll", 9),
            sample("render", "scroll", 5),
            sample("rare", "once", 1),
        ];
        let mined = mine(&samples, &[], 2);
        assert!(mined.iter().any(|i| i.kind == InvariantKind::Constant(80)));
        assert!(
            mined
                .iter()
                .any(|i| i.kind == InvariantKind::Range { min: 3, max: 9 })
        );
        assert!(mined.iter().any(|i| i.kind == InvariantKind::Positive));
        assert!(mined.iter().any(|i| i.kind == InvariantKind::NonZero));
        // Below min_support: not mined.
        assert!(!mined.iter().any(|i| i.subject == "once"));
    }

    #[test]
    fn pairwise_relations_are_mined() {
        let pairs: Vec<PairSample> = (0..4)
            .map(|i| PairSample {
                point: "loop".into(),
                left: "idx".into(),
                right: "len".into(),
                left_value: i,
                right_value: 10,
            })
            .collect();
        let mined = mine(&[], &pairs, 2);
        assert!(mined.iter().any(|i| i.kind
            == InvariantKind::AlwaysLess {
                other: "len".into()
            }));
    }

    #[test]
    fn zero_crossing_suppresses_nonzero_and_positive() {
        let samples = vec![
            sample("p", "v", -2),
            sample("p", "v", 0),
            sample("p", "v", 5),
        ];
        let mined = mine(&samples, &[], 2);
        assert!(!mined.iter().any(|i| i.kind == InvariantKind::NonZero));
        assert!(!mined.iter().any(|i| i.kind == InvariantKind::Positive));
        assert!(
            mined
                .iter()
                .any(|i| i.kind == InvariantKind::Range { min: -2, max: 5 })
        );
    }
}
