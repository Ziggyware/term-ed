//! AV-37 — Move-Aware Diff (assignment-based move detection).
//!
//! Line diffs report "one block deleted, one block added" when code
//! was actually *moved* (and slightly edited en route) — hiding the
//! real story from reviewers and from AV-11's twin. This layer runs
//! after exact matching: lines present verbatim on both sides are
//! consumed first, then the leftovers are matched by token
//! similarity with a greedy best-first assignment above a threshold.
//! Matched pairs become moves with their original indices; the rest
//! are honest additions/removals. Reviewers see "moved and tweaked"
//! instead of unrelated churn.
//!
//! This is **not** the AEP line differ in `src/aep/diff.rs` (which
//! renders hunks): move detection is the semantic layer over it.

use crate::avant::immune::token_jaccard;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    /// Index in the old text.
    pub from: usize,
    /// Index in the new text.
    pub to: usize,
    pub similarity: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MoveDiff {
    pub moves: Vec<Move>,
    pub removed: Vec<usize>,
    pub added: Vec<usize>,
}

/// Detect moved (possibly edited) lines between `old` and `new`.
/// Exact-text matches are consumed positionally first; remaining
/// lines pair up greedily by descending token-Jaccard similarity
/// while similarity >= `threshold`.
pub fn move_diff(old: &[String], new: &[String], threshold: f32) -> MoveDiff {
    // Phase 1: exact matches in order (multiset queues per line text).
    let mut new_by_text: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, line) in new.iter().enumerate() {
        new_by_text.entry(line.as_str()).or_default().push(index);
    }
    let mut old_used: Vec<bool> = vec![false; old.len()];
    let mut new_used: Vec<bool> = vec![false; new.len()];
    for (index, line) in old.iter().enumerate() {
        if let Some(queue) = new_by_text.get_mut(line.as_str()) {
            if !queue.is_empty() {
                let matched = queue.remove(0);
                old_used[index] = true;
                new_used[matched] = true;
            }
        }
    }

    // Phase 2: greedy similarity assignment over the leftovers.
    let mut candidates: Vec<(f32, usize, usize)> = Vec::new();
    for i in 0..old.len() {
        if old_used[i] {
            continue;
        }
        for j in 0..new.len() {
            if new_used[j] {
                continue;
            }
            let similarity = token_jaccard(&old[i], &new[j]);
            if similarity >= threshold {
                candidates.push((similarity, i, j));
            }
        }
    }
    candidates.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let mut moves: Vec<Move> = Vec::new();
    for (similarity, i, j) in candidates {
        if !old_used[i] && !new_used[j] {
            old_used[i] = true;
            new_used[j] = true;
            moves.push(Move {
                from: i,
                to: j,
                similarity,
            });
        }
    }
    moves.sort_by(|a, b| a.from.cmp(&b.from));

    MoveDiff {
        moves,
        removed: (0..old.len()).filter(|&i| !old_used[i]).collect(),
        added: (0..new.len()).filter(|&j| !new_used[j]).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn edited_block_moved_elsewhere_is_detected() {
        let old = lines(&[
            "fn header() {",
            "    render_title_bar(window);",
            "}",
            "fn footer() {",
            "    render_status_line(window);",
            "}",
        ]);
        // Footer block moved above header, one token edited.
        let new = lines(&[
            "fn footer() {",
            "    render_statusbar(window);",
            "}",
            "fn header() {",
            "    render_title_bar(window);",
            "}",
        ]);
        let diff = move_diff(&old, &new, 0.3);
        // Only the edited line is a "move"; identical lines consumed.
        assert_eq!(diff.moves.len(), 1);
        assert_eq!(diff.moves[0].from, 4);
        assert_eq!(diff.moves[0].to, 1);
        assert!(diff.removed.is_empty() && diff.added.is_empty());
    }

    #[test]
    fn pure_additions_and_removals_have_no_moves() {
        let old = lines(&["alpha one", "beta two"]);
        let new = lines(&["alpha one", "gamma three", "delta four"]);
        let diff = move_diff(&old, &new, 0.5);
        assert!(diff.moves.is_empty());
        assert_eq!(diff.removed, vec![1]);
        assert_eq!(diff.added, vec![1, 2]);
    }

    #[test]
    fn dissimilar_replacements_stay_remove_add() {
        let old = lines(&["completely old content here"]);
        let new = lines(&["something else entirely different"]);
        let diff = move_diff(&old, &new, 0.5);
        assert!(diff.moves.is_empty());
        assert_eq!(diff.removed, vec![0]);
        assert_eq!(diff.added, vec![0]);
    }
}
