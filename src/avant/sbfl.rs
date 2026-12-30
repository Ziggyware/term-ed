//! AV-38 — Spectrum-Based Fault Localisation (Ochiai ranking).
//!
//! 2026 repair-agent studies converge on one bottleneck: agents
//! cannot localise faults — localisation success varies from 40% to
//! 75% across frontier agents [2](https://dl.acm.org/doi/10.1145/3860529),
//! and agents lack program-analyser tooling altogether
//! [4](https://www.cs.columbia.edu/~junfeng/papers/apr-agents/). The
//! spectrum localiser is the missing instrument panel: from each
//! test's pass/fail verdict and covered-line set, Ochiai suspiciousness
//! ranks lines by `ef / sqrt(tf · (ef + ep))` — lines covered by many
//! failing and few passing tests rise to the top. Pure counting, no
//! model calls: the agent (or the editor's squiggle layer) starts
//! where the maths points.
//!
//! This is **not** review/test feedback (in flight): SBFL does not
//! judge a patch; it localises suspicion in the *existing* code from
//! execution spectra before any fix is attempted.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Execution {
    pub test: String,
    pub passed: bool,
    pub covered: Vec<String>,
}

impl Execution {
    pub fn new(test: impl Into<String>, passed: bool, covered: &[&str]) -> Self {
        Self {
            test: test.into(),
            passed,
            covered: covered.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// Ochiai suspiciousness per line covered by at least one failing
/// test, ranked best-first (ties by line name). Empty when no test
/// failed — spectra without failures localise nothing.
pub fn ochiai_ranking(executions: &[Execution]) -> Vec<(String, f32)> {
    let total_failed = executions.iter().filter(|e| !e.passed).count() as f32;
    if total_failed == 0.0 {
        return Vec::new();
    }
    // line -> (failed covering ef, passed covering ep)
    let mut counts: BTreeMap<String, (f32, f32)> = BTreeMap::new();
    for execution in executions {
        let mut covered = execution.covered.clone();
        covered.sort();
        covered.dedup();
        for line in covered {
            let entry = counts.entry(line).or_insert((0.0, 0.0));
            if execution.passed {
                entry.1 += 1.0;
            } else {
                entry.0 += 1.0;
            }
        }
    }
    let mut ranking: Vec<(String, f32)> = counts
        .into_iter()
        .filter(|(_, (ef, _))| *ef > 0.0)
        .map(|(line, (ef, ep))| {
            let score = ef / (total_failed * (ef + ep)).sqrt();
            (line, score)
        })
        .collect();
    ranking.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    ranking
}

/// The `n` most suspicious lines.
pub fn suspicious_lines(executions: &[Execution], n: usize) -> Vec<String> {
    ochiai_ranking(executions)
        .into_iter()
        .take(n)
        .map(|(line, _)| line)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn executions() -> Vec<Execution> {
        vec![
            Execution::new("t1", false, &["a", "b", "c"]),
            Execution::new("t2", false, &["a", "b", "d"]),
            Execution::new("t3", true, &["a", "e"]),
            Execution::new("t4", true, &["b", "e"]),
        ]
    }

    #[test]
    fn ochiai_orders_by_suspiciousness() {
        let ranking = ochiai_ranking(&executions());
        // a: ef2 ep1 -> 2/sqrt(2*3)=0.816 ; b: ef2 ep1 -> 0.816 (tie, name asc)
        // c: ef1 ep0 -> 1/sqrt(2)=0.707 ; d: ef1 ep0 -> 0.707
        assert_eq!(ranking[0].0, "a");
        assert_eq!(ranking[1].0, "b");
        assert!((ranking[0].1 - 0.8165).abs() < 1e-3);
        assert!((ranking[2].1 - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
        // e covered only by passing tests: not ranked.
        assert!(!ranking.iter().any(|(line, _)| line == "e"));
    }

    #[test]
    fn perfect_suspects_score_one() {
        let execs = vec![
            Execution::new("f1", false, &["buggy"]),
            Execution::new("f2", false, &["buggy"]),
            Execution::new("p1", true, &["clean"]),
        ];
        let ranking = ochiai_ranking(&execs);
        assert_eq!(ranking[0].0, "buggy");
        assert!((ranking[0].1 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn all_passing_spectra_localise_nothing() {
        let execs = vec![Execution::new("p1", true, &["a"])];
        assert!(ochiai_ranking(&execs).is_empty());
        assert!(suspicious_lines(&execs, 5).is_empty());
    }
}
