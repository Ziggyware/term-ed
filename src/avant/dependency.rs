//! AV-28 — Dependency Lens: program slicing + taint tracking.
//!
//! One def/use graph, two classic analyses over it:
//! - **Slicing** (Weiser): the backward slice of a criterion — every
//!   statement that can influence these variables at this point —
//!   and the forward slice of a change — everything it can affect.
//!   "Show me only code that matters to this output" as an editor
//!   command, dependency-precise rather than importance-guessed.
//! - **Taint**: mark source variables, propagate taint through
//!   assignments flow-sensitively (reassignment from clean data
//!   clears), and report when taint reaches a sink. The security
//!   lens over the same graph the agent edits.
//!
//! This is **not** the semantic skeleton reader (AV-13, importance
//! folding) and **not** scoped permissions (in flight): slices and
//! taint are dataflow facts, computed not guessed.

use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
pub struct DefUse {
    /// Variables assigned by this statement.
    pub defs: Vec<String>,
    /// Variables read by this statement.
    pub uses: Vec<String>,
}

impl DefUse {
    pub fn new(defs: &[&str], uses: &[&str]) -> Self {
        Self {
            defs: defs.iter().map(|s| s.to_string()).collect(),
            uses: uses.iter().map(|s| s.to_string()).collect(),
        }
    }
}

fn intersects(a: &[String], set: &BTreeSet<String>) -> bool {
    a.iter().any(|v| set.contains(v))
}

/// Backward slice: statements (indices ≤ `at_stmt`) that can
/// influence `criterion` variables at `at_stmt`, inclusive.
pub fn backward_slice(stmts: &[DefUse], criterion: &[String], at_stmt: usize) -> BTreeSet<usize> {
    let mut needed: BTreeSet<String> = criterion.iter().cloned().collect();
    let mut included: BTreeSet<usize> = BTreeSet::new();
    let end = (at_stmt + 1).min(stmts.len());
    for index in (0..end).rev() {
        if needed.is_empty() {
            break;
        }
        let stmt = &stmts[index];
        if intersects(&stmt.defs, &needed) {
            included.insert(index);
            for def in &stmt.defs {
                needed.remove(def);
            }
            for use_var in &stmt.uses {
                needed.insert(use_var.clone());
            }
        }
    }
    included
}

/// Forward slice: statements (indices ≥ `from_stmt`) affected by the
/// initial `live` variables entering at `from_stmt`.
pub fn forward_slice(stmts: &[DefUse], from_stmt: usize, live: &[String]) -> BTreeSet<usize> {
    let mut live_set: BTreeSet<String> = live.iter().cloned().collect();
    let mut included: BTreeSet<usize> = BTreeSet::new();
    for (index, stmt) in stmts.iter().enumerate().skip(from_stmt) {
        if intersects(&stmt.uses, &live_set) {
            included.insert(index);
            for def in &stmt.defs {
                live_set.insert(def.clone());
            }
        }
    }
    included
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaintHit {
    pub stmt: usize,
    /// The sink variable reached at this statement.
    pub sink: String,
}

/// Flow-sensitive taint propagation. `sources` start tainted;
/// a statement whose uses touch taint taints its defs, otherwise its
/// defs become clean (reassignment clears). A hit is recorded when
/// a statement *defines* a sink while tainted, or *uses* a sink
/// while taint is live.
pub fn taint(
    stmts: &[DefUse],
    sources: &[String],
    sinks: &[String],
) -> Vec<TaintHit> {
    let mut tainted: BTreeSet<String> = sources.iter().cloned().collect();
    let sink_set: BTreeSet<String> = sinks.iter().cloned().collect();
    let mut hits: Vec<TaintHit> = Vec::new();
    for (index, stmt) in stmts.iter().enumerate() {
        let is_tainted = intersects(&stmt.uses, &tainted);
        if is_tainted {
            for use_var in &stmt.uses {
                if sink_set.contains(use_var) {
                    hits.push(TaintHit {
                        stmt: index,
                        sink: use_var.clone(),
                    });
                }
            }
            for def in &stmt.defs {
                if sink_set.contains(def) {
                    hits.push(TaintHit {
                        stmt: index,
                        sink: def.clone(),
                    });
                }
            }
        }
        for def in &stmt.defs {
            if is_tainted {
                tainted.insert(def.clone());
            } else {
                tainted.remove(def);
            }
        }
    }
    hits.sort_by(|a, b| a.stmt.cmp(&b.stmt).then_with(|| a.sink.cmp(&b.sink)));
    hits.dedup();
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program() -> Vec<DefUse> {
        vec![
            DefUse::new(&["a"], &["input"]),      // 0
            DefUse::new(&["b"], &["a"]),          // 1
            DefUse::new(&["noise"], &["clock"]),  // 2 unrelated
            DefUse::new(&["c"], &["b", "const2"]),// 3
            DefUse::new(&["out"], &["c"]),        // 4
        ]
    }

    #[test]
    fn backward_slice_follows_transitive_defs() {
        let slice = backward_slice(&program(), &["out".into()], 4);
        assert_eq!(slice, BTreeSet::from([0, 1, 3, 4]));
        // Criterion mid-program stops there.
        let mid = backward_slice(&program(), &["b".into()], 2);
        assert_eq!(mid, BTreeSet::from([0, 1]));
    }

    #[test]
    fn forward_slice_follows_dependents() {
        let slice = forward_slice(&program(), 0, &["a".into()]);
        assert_eq!(slice, BTreeSet::from([1, 3, 4]));
    }

    #[test]
    fn taint_reaches_sink_through_chain() {
        let hits = taint(
            &program(),
            &["input".into()],
            &["out".into()],
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].stmt, 4);
        assert_eq!(hits[0].sink, "out");
    }

    #[test]
    fn clean_reassignment_clears_taint() {
        let stmts = vec![
            DefUse::new(&["x"], &["user_input"]),
            DefUse::new(&["x"], &["trusted_const"]),
            DefUse::new(&["y"], &["x"]),
        ];
        let hits = taint(&stmts, &["user_input".into()], &["y".into()]);
        assert!(hits.is_empty());
    }
}
