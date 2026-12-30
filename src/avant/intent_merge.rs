//! AV-36 — Intent Merge (semantic three-way merge over symbols).
//!
//! Line-based three-way merge sees text; intent merge sees units.
//! Each side is a map from symbol name to body text, with a common
//! ancestor: unchanged symbols pass through, one-sided changes win,
//! identical changes converge, deletions apply unless the other side
//! modified — and only genuinely divergent edits conflict, reported
//! by symbol name. This is the reconciliation layer for termed's
//! concurrent worlds (human edits while the agent edits, AV-18 lanes
//! colliding, agent output landing on a moved-on buffer): merge by
//! *what changed*, not by line hunks that merely overlap.
//!
//! This is **not** polyphonic lanes (AV-18, avoiding collisions) or
//! dry-run patches (in flight): intent merge resolves collisions
//! that already happened, at symbol granularity.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefer {
    Ours,
    Theirs,
    /// Conflicted symbols are omitted from `merged` and listed.
    MarkConflict,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeOutcome {
    pub merged: BTreeMap<String, String>,
    /// Symbol names changed divergently on both sides, sorted.
    pub conflicts: Vec<String>,
}

type Symbols = BTreeMap<String, String>;

/// Three-way merge of symbol tables. Absence of a symbol means it
/// does not exist on that side (deletion or not-yet-added).
pub fn merge(base: &Symbols, ours: &Symbols, theirs: &Symbols, prefer: Prefer) -> MergeOutcome {
    let mut keys: Vec<&String> = base
        .keys()
        .chain(ours.keys())
        .chain(theirs.keys())
        .collect();
    keys.sort();
    keys.dedup();

    let mut merged: BTreeMap<String, String> = BTreeMap::new();
    let mut conflicts: Vec<String> = Vec::new();

    for key in keys {
        let base_v = base.get(key);
        let ours_v = ours.get(key);
        let theirs_v = theirs.get(key);

        let resolved: Option<Option<String>> = if ours_v == theirs_v {
            Some(ours_v.cloned())
        } else if base_v == ours_v {
            Some(theirs_v.cloned()) // only theirs changed
        } else if base_v == theirs_v {
            Some(ours_v.cloned()) // only ours changed
        } else {
            conflicts.push(key.clone());
            match prefer {
                Prefer::Ours => Some(ours_v.cloned()),
                Prefer::Theirs => Some(theirs_v.cloned()),
                Prefer::MarkConflict => None,
            }
        };

        if let Some(Some(value)) = resolved {
            merged.insert(key.clone(), value);
        }
    }
    conflicts.sort();
    MergeOutcome { merged, conflicts }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(pairs: &[(&str, &str)]) -> Symbols {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn one_sided_changes_and_additions_win() {
        let base = table(&[("f", "old"), ("g", "keep")]);
        let ours = table(&[("f", "ours"), ("g", "keep"), ("h", "new")]);
        let theirs = table(&[("f", "old"), ("g", "keep")]);
        let out = merge(&base, &ours, &theirs, Prefer::MarkConflict);
        assert_eq!(out.merged["f"], "ours");
        assert_eq!(out.merged["h"], "new");
        assert!(out.conflicts.is_empty());
    }

    #[test]
    fn divergent_edits_conflict_and_can_prefer_a_side() {
        let base = table(&[("f", "old")]);
        let ours = table(&[("f", "ours")]);
        let theirs = table(&[("f", "theirs")]);

        let marked = merge(&base, &ours, &theirs, Prefer::MarkConflict);
        assert_eq!(marked.conflicts, vec!["f".to_string()]);
        assert!(!marked.merged.contains_key("f"));

        let ours_wins = merge(&base, &ours, &theirs, Prefer::Ours);
        assert_eq!(ours_wins.merged["f"], "ours");
        assert_eq!(ours_wins.conflicts, vec!["f".to_string()]);
    }

    #[test]
    fn identical_changes_and_clean_deletes_converge() {
        let base = table(&[("f", "old"), ("g", "gone")]);
        let ours = table(&[("f", "same")]); // g deleted here
        let theirs = table(&[("f", "same"), ("g", "gone")]);
        let out = merge(&base, &ours, &theirs, Prefer::MarkConflict);
        assert_eq!(out.merged["f"], "same");
        assert!(!out.merged.contains_key("g"));
        assert!(out.conflicts.is_empty());
    }

    #[test]
    fn delete_vs_modify_is_a_conflict() {
        let base = table(&[("f", "old")]);
        let ours = table(&[]); // deleted
        let theirs = table(&[("f", "edited")]);
        let out = merge(&base, &ours, &theirs, Prefer::MarkConflict);
        assert_eq!(out.conflicts, vec!["f".to_string()]);
    }
}
