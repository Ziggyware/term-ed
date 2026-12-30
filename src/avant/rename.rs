//! AV-56 — Batch Rename Planner (filesystem renames that cannot collide).
//!
//! Renaming one file is trivial; renaming fifty (prefix swaps, date
//! normalisation, case fixes) is where collisions eat afternoons.
//! This planner takes (from → to) requests plus the set of existing
//! paths and produces an ordered step list the host can execute
//! blindly: chains run destination-first (`a→b`, `b→c` executes
//! `b→c` then `a→b`), cycles detour through a collision-free
//! temporary name, and every source conflict, duplicate destination
//! or overwrite of an unmoved file is reported before anything
//! moves. Comparison can be case-sensitive or folded, matching the
//! host filesystem's rules.
//!
//! This is **not** symbol rename (code intelligence over buffers)
//! and not a dry-run patch: no file *contents* change here — only
//! names, planned so the plan itself is safe to execute.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct RenameRequest {
    pub from: String,
    pub to: String,
}

impl RenameRequest {
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenameStep {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenamePlan {
    /// Execution-safe order; empty when `problems` is non-empty.
    pub steps: Vec<RenameStep>,
    pub problems: Vec<String>,
    /// Requests skipped because from == to.
    pub noops: Vec<RenameRequest>,
}

impl RenamePlan {
    pub fn is_valid(&self) -> bool {
        self.problems.is_empty()
    }
}

fn key(path: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        path.to_string()
    } else {
        path.to_lowercase()
    }
}

/// Plan `requests` against the `existing` paths on disk.
pub fn plan(requests: &[RenameRequest], existing: &[&str], case_sensitive: bool) -> RenamePlan {
    let existing_keys: std::collections::BTreeSet<String> =
        existing.iter().map(|p| key(p, case_sensitive)).collect();

    let mut problems: Vec<String> = Vec::new();
    let mut noops: Vec<RenameRequest> = Vec::new();
    let mut active: Vec<RenameRequest> = Vec::new();
    for request in requests {
        if key(&request.from, case_sensitive) == key(&request.to, case_sensitive) {
            noops.push(request.clone());
        } else {
            active.push(request.clone());
        }
    }

    let mut source_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut dest_counts: BTreeMap<String, usize> = BTreeMap::new();
    for request in &active {
        *source_counts
            .entry(key(&request.from, case_sensitive))
            .or_default() += 1;
        *dest_counts
            .entry(key(&request.to, case_sensitive))
            .or_default() += 1;
    }
    for (name, count) in &source_counts {
        if *count > 1 {
            problems.push(format!("duplicate rename source: {name}"));
        }
    }
    for (name, count) in &dest_counts {
        if *count > 1 {
            problems.push(format!("duplicate rename destination: {name}"));
        }
    }
    let source_keys: std::collections::BTreeSet<String> = source_counts.keys().cloned().collect();
    for request in &active {
        if !existing_keys.contains(&key(&request.from, case_sensitive)) {
            problems.push(format!("rename source does not exist: {}", request.from));
        }
        let dest_key = key(&request.to, case_sensitive);
        if existing_keys.contains(&dest_key) && !source_keys.contains(&dest_key) {
            problems.push(format!(
                "rename destination exists and is not being moved: {}",
                request.to
            ));
        }
    }
    problems.sort();
    problems.dedup();

    if !problems.is_empty() {
        return RenamePlan {
            steps: Vec::new(),
            problems,
            noops,
        };
    }

    // Order execution: repeatedly run any rename whose destination
    // is not itself a pending source. When only cycles remain, park
    // one source under a fresh temporary name to break the cycle.
    let mut pending: Vec<RenameRequest> = active;
    let mut steps: Vec<RenameStep> = Vec::new();
    let mut temp_counter = 0u32;
    let mut used_keys: std::collections::BTreeSet<String> = existing_keys.clone();
    for request in &pending {
        used_keys.insert(key(&request.from, case_sensitive));
        used_keys.insert(key(&request.to, case_sensitive));
    }
    while !pending.is_empty() {
        let pending_sources: std::collections::BTreeSet<String> = pending
            .iter()
            .map(|r| key(&r.from, case_sensitive))
            .collect();
        let executable = pending
            .iter()
            .position(|r| !pending_sources.contains(&key(&r.to, case_sensitive)));
        match executable {
            Some(index) => {
                let request = pending.remove(index);
                steps.push(RenameStep {
                    from: request.from,
                    to: request.to,
                });
            }
            None => {
                // Pure cycle(s): park the first pending source.
                let request = pending[0].clone();
                let temp = loop {
                    temp_counter += 1;
                    let candidate = format!("{}.termed-tmp-{temp_counter}", request.from);
                    if !used_keys.contains(&key(&candidate, case_sensitive)) {
                        break candidate;
                    }
                };
                used_keys.insert(key(&temp, case_sensitive));
                steps.push(RenameStep {
                    from: request.from.clone(),
                    to: temp.clone(),
                });
                pending[0] = RenameRequest {
                    from: temp,
                    to: request.to,
                };
            }
        }
    }

    RenamePlan {
        steps,
        problems,
        noops,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reqs(pairs: &[(&str, &str)]) -> Vec<RenameRequest> {
        pairs
            .iter()
            .map(|(from, to)| RenameRequest::new(*from, *to))
            .collect()
    }

    fn pairs(plan: &RenamePlan) -> Vec<(&str, &str)> {
        plan.steps
            .iter()
            .map(|s| (s.from.as_str(), s.to.as_str()))
            .collect()
    }

    #[test]
    fn chains_run_destination_first() {
        let plan = plan(
            &reqs(&[("a.txt", "b.txt"), ("b.txt", "c.txt")]),
            &["a.txt", "b.txt"],
            true,
        );
        assert!(plan.is_valid(), "{:?}", plan.problems);
        assert_eq!(pairs(&plan), vec![("b.txt", "c.txt"), ("a.txt", "b.txt")]);
    }

    #[test]
    fn swaps_detour_through_a_temporary_name() {
        let plan = plan(
            &reqs(&[("a.txt", "b.txt"), ("b.txt", "a.txt")]),
            &["a.txt", "b.txt"],
            true,
        );
        assert!(plan.is_valid(), "{:?}", plan.problems);
        assert_eq!(plan.steps.len(), 3);
        assert!(plan.steps[0].to.ends_with(".termed-tmp-1"));
        assert_eq!(plan.steps[1].from, "b.txt");
        assert_eq!(plan.steps[1].to, "a.txt");
        assert_eq!(plan.steps[2].from, plan.steps[0].to);
        assert_eq!(plan.steps[2].to, "b.txt");
    }

    #[test]
    fn collisions_and_duplicates_are_reported_without_steps() {
        // Destination exists and is not being moved.
        let plan = plan(&reqs(&[("a.txt", "b.txt")]), &["a.txt", "b.txt"], true);
        assert!(!plan.is_valid());
        assert!(plan.steps.is_empty());
        assert!(plan.problems.iter().any(|p| p.contains("not being moved")));

        // Missing source.
        let plan = super::plan(&reqs(&[("ghost.txt", "x.txt")]), &["a.txt"], true);
        assert!(plan.problems.iter().any(|p| p.contains("does not exist")));

        // Duplicate destination (also under case folding).
        let plan = super::plan(
            &reqs(&[("a.txt", "X.txt"), ("b.txt", "x.txt")]),
            &["a.txt", "b.txt"],
            false,
        );
        assert!(
            plan.problems
                .iter()
                .any(|p| p.contains("duplicate rename destination"))
        );
    }

    #[test]
    fn noops_are_skipped_not_executed() {
        let plan = plan(
            &reqs(&[("a.txt", "a.txt"), ("b.txt", "c.txt")]),
            &["a.txt", "b.txt"],
            true,
        );
        assert!(plan.is_valid(), "{:?}", plan.problems);
        assert_eq!(plan.noops.len(), 1);
        assert_eq!(pairs(&plan), vec![("b.txt", "c.txt")]);
    }

    #[test]
    fn final_state_matches_the_request() {
        // Simulate executing the swap plan over a tiny filesystem.
        let plan = plan(
            &reqs(&[("a.txt", "b.txt"), ("b.txt", "a.txt"), ("c.txt", "d.txt")]),
            &["a.txt", "b.txt", "c.txt"],
            true,
        );
        assert!(plan.is_valid(), "{:?}", plan.problems);
        let mut fs: std::collections::BTreeMap<String, String> = [
            ("a.txt".to_string(), "A".to_string()),
            ("b.txt".to_string(), "B".to_string()),
            ("c.txt".to_string(), "C".to_string()),
        ]
        .into_iter()
        .collect();
        for step in &plan.steps {
            let value = fs.remove(&step.from).expect("step source must exist");
            assert!(
                !fs.contains_key(&step.to),
                "step would overwrite {}",
                step.to
            );
            fs.insert(step.to.clone(), value);
        }
        assert_eq!(fs["a.txt"], "B");
        assert_eq!(fs["b.txt"], "A");
        assert_eq!(fs["d.txt"], "C");
    }
}
