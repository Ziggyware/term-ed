//! AV-78 — Version Matrix Solver.
//!
//! "Newest everything" is rarely a legal combination: component A's new
//! version needs capability X, component B dropped X in its new version.
//! Given components with version options (each providing capabilities
//! and requiring others), this core finds the highest-rank assignment —
//! one version per component — whose union of provides covers every
//! requirement and every capability the host asked for. Exhaustive
//! branch-and-bound with an optimistic rank bound; ties resolve to the
//! lexicographically smallest assignment so plans are reproducible.
//! Hosts bound the component count; the solver is exact for small matrices.
//!
//! This is **not** model routing (in flight): that picks an inference
//! backend per request; this solves static version compatibility.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionOption {
    pub version: String,
    /// Higher is newer/preferred.
    pub rank: u32,
    pub provides: BTreeSet<String>,
    pub requires: BTreeSet<String>,
}

impl VersionOption {
    pub fn new(
        version: impl Into<String>,
        rank: u32,
        provides: &[&str],
        requires: &[&str],
    ) -> Self {
        Self {
            version: version.into(),
            rank,
            provides: provides.iter().map(|s| s.to_string()).collect(),
            requires: requires.iter().map(|s| s.to_string()).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    pub name: String,
    pub options: Vec<VersionOption>,
}

impl Component {
    pub fn new(name: impl Into<String>, options: Vec<VersionOption>) -> Self {
        Self {
            name: name.into(),
            options,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixSolution {
    pub assignment: BTreeMap<String, String>,
    pub total_rank: u32,
    pub provided: BTreeSet<String>,
}

struct Search {
    best: Option<MatrixSolution>,
    suffix_max: Vec<u32>,
}

impl Search {
    fn better(&self, candidate: &MatrixSolution) -> bool {
        match &self.best {
            None => true,
            Some(best) => {
                candidate.total_rank > best.total_rank
                    || (candidate.total_rank == best.total_rank
                        && candidate
                            .assignment
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect::<Vec<_>>()
                            < best
                                .assignment
                                .iter()
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect::<Vec<_>>())
            }
        }
    }
}

/// Find the highest-rank compatible assignment covering `required`
/// capabilities, if one exists.
pub fn solve(components: &[Component], required: &BTreeSet<String>) -> Option<MatrixSolution> {
    // Deterministic option order: rank desc, then version asc.
    let ordered: Vec<Vec<&VersionOption>> = components
        .iter()
        .map(|component| {
            let mut options: Vec<&VersionOption> = component.options.iter().collect();
            options.sort_by(|a, b| b.rank.cmp(&a.rank).then_with(|| a.version.cmp(&b.version)));
            options
        })
        .collect();
    let mut suffix_max = vec![0u32; components.len() + 1];
    for i in (0..components.len()).rev() {
        let top = ordered[i].iter().map(|o| o.rank).max().unwrap_or(0);
        suffix_max[i] = suffix_max[i + 1].saturating_add(top);
    }
    let mut search = Search {
        best: None,
        suffix_max,
    };
    let mut assignment: BTreeMap<String, String> = BTreeMap::new();
    #[allow(
        clippy::too_many_arguments,
        reason = "recursive search state; bundling would obscure the bound check"
    )]
    fn walk(
        search: &mut Search,
        components: &[Component],
        ordered: &[Vec<&VersionOption>],
        required: &BTreeSet<String>,
        index: usize,
        rank: u32,
        provided: &BTreeSet<String>,
        needed: &BTreeSet<String>,
        assignment: &mut BTreeMap<String, String>,
    ) {
        // Bound: even taking every remaining top rank cannot beat best.
        if let Some(best) = &search.best
            && rank.saturating_add(search.suffix_max[index]) < best.total_rank
        {
            return;
        }
        if index == components.len() {
            if required.iter().all(|cap| provided.contains(cap))
                && needed.iter().all(|cap| provided.contains(cap))
            {
                let candidate = MatrixSolution {
                    assignment: assignment.clone(),
                    total_rank: rank,
                    provided: provided.clone(),
                };
                if search.better(&candidate) {
                    search.best = Some(candidate);
                }
            }
            return;
        }
        let component = &components[index];
        for option in &ordered[index] {
            let mut next_provided = provided.clone();
            next_provided.extend(option.provides.iter().cloned());
            let mut next_needed = needed.clone();
            next_needed.extend(option.requires.iter().cloned());
            assignment.insert(component.name.clone(), option.version.clone());
            walk(
                search,
                components,
                ordered,
                required,
                index + 1,
                rank.saturating_add(option.rank),
                &next_provided,
                &next_needed,
                assignment,
            );
            assignment.remove(&component.name);
        }
    }
    walk(
        &mut search,
        components,
        &ordered,
        required,
        0,
        0,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &mut assignment,
    );
    search.best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix() -> Vec<Component> {
        vec![
            Component::new(
                "runtime",
                vec![
                    VersionOption::new("2.0", 20, &["ep-cuda"], &["driver-v2"]),
                    VersionOption::new("1.0", 10, &["ep-cpu"], &[]),
                ],
            ),
            Component::new(
                "driver",
                vec![
                    VersionOption::new("2.0", 20, &["driver-v2"], &[]),
                    VersionOption::new("1.0", 10, &[], &[]),
                ],
            ),
        ]
    }

    #[test]
    fn newest_compatible_combination_wins() {
        let required: BTreeSet<String> = ["ep-cuda".to_string()].into_iter().collect();
        let solution = solve(&matrix(), &required).unwrap();
        assert_eq!(solution.total_rank, 40);
        assert_eq!(solution.assignment.get("runtime").unwrap(), "2.0");
        assert!(solution.provided.contains("driver-v2"));
    }

    #[test]
    fn incompatible_newest_versions_backtrack_to_compatible_ones() {
        let components = vec![
            Component::new(
                "a",
                vec![
                    VersionOption::new("2", 20, &["new-api"], &["legacy"]),
                    VersionOption::new("1", 10, &["old-api"], &[]),
                ],
            ),
            Component::new(
                "b",
                vec![
                    VersionOption::new("2", 15, &["new-api"], &[]),
                    VersionOption::new("1", 10, &["legacy"], &[]),
                ],
            ),
        ];
        // a=2 needs legacy (only b=1 provides it), so the best legal
        // assignment is a2+b1 (30), ahead of a1+b2 (25):
        let required: BTreeSet<String> = ["new-api".to_string()].into_iter().collect();
        let solution = solve(&components, &required).unwrap();
        assert_eq!(solution.total_rank, 30);
        assert_eq!(solution.assignment.get("a").unwrap(), "2");
        assert_eq!(solution.assignment.get("b").unwrap(), "1");
    }

    #[test]
    fn unsatisfiable_requirements_return_none() {
        let required: BTreeSet<String> = ["teleport".to_string()].into_iter().collect();
        assert!(solve(&matrix(), &required).is_none());
    }

    #[test]
    fn empty_matrix_solves_only_an_empty_requirement() {
        assert!(solve(&[], &BTreeSet::new()).is_some());
        let required: BTreeSet<String> = ["x".to_string()].into_iter().collect();
        assert!(solve(&[], &required).is_none());
    }
}
