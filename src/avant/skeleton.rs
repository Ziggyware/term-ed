//! AV-13 — Semantic Skeleton Reader (importance folding).
//!
//! Brace folding hides code by syntax; the skeleton reader folds by
//! *importance*. Given a file's symbols with importance scores, it
//! produces the reading skeleton that fits a line budget: entry
//! points and the symbol under the cursor always survive, the rest
//! compete on importance per line. On a phone screen this turns a
//! 4,000-line file into the 40 lines that matter, expandable in place
//! as comprehension grows — comprehension-first navigation.
//!
//! This is **not** adaptive context compaction: that shrinks what a
//! *model* sees. The skeleton shapes what a *human* reads, in the
//! editor, interactively.

use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub lines: u32,
    /// 0.0..=1.0 editorial importance of this symbol.
    pub importance: f32,
    /// Entry points (main, handlers, public API) are never folded.
    pub entry_point: bool,
}

impl Symbol {
    pub fn new(name: impl Into<String>, lines: u32, importance: f32, entry_point: bool) -> Self {
        Self {
            name: name.into(),
            lines: lines.max(1),
            importance: importance.clamp(0.0, 1.0),
            entry_point,
        }
    }

    fn density(&self) -> f32 {
        self.importance / self.lines as f32
    }
}

/// Names (in original file order) making up the skeleton that fits
/// `budget_lines`. Entry points are always included — if they alone
/// exceed the budget the budget is exceeded rather than dropping the
/// program's front door. `focus` (the symbol under the cursor) is
/// included next, then remaining budget goes to the densest symbols.
pub fn skeleton(symbols: &[Symbol], budget_lines: u32, focus: Option<&str>) -> Vec<String> {
    if symbols.is_empty() || budget_lines == 0 {
        return Vec::new();
    }
    let mut chosen: BTreeSet<usize> = BTreeSet::new();
    let mut spent: u32 = 0;

    // 1. Entry points, unconditionally.
    for (index, symbol) in symbols.iter().enumerate() {
        if symbol.entry_point {
            chosen.insert(index);
            spent += symbol.lines;
        }
    }
    // 2. The focused symbol, next.
    if let Some(focus_name) = focus {
        if let Some(index) = symbols.iter().position(|s| s.name == focus_name) {
            if chosen.insert(index) {
                spent += symbols[index].lines;
            }
        }
    }
    // 3. Greedy by importance density, name-stable on ties.
    let mut candidates: Vec<usize> = (0..symbols.len())
        .filter(|index| !chosen.contains(index))
        .collect();
    candidates.sort_by(|a, b| {
        symbols[*b]
            .density()
            .partial_cmp(&symbols[*a].density())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| symbols[*a].name.cmp(&symbols[*b].name))
    });
    for index in candidates {
        if spent + symbols[index].lines <= budget_lines {
            chosen.insert(index);
            spent += symbols[index].lines;
        }
    }

    // Emit in original file order regardless of selection order.
    symbols
        .iter()
        .enumerate()
        .filter(|(index, _)| chosen.contains(index))
        .map(|(_, symbol)| symbol.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Symbol> {
        vec![
            Symbol::new("main", 40, 1.0, true),
            Symbol::new("parse_config", 25, 0.6, false),
            Symbol::new("helper_a", 10, 0.9, false),
            Symbol::new("helper_b", 10, 0.2, false),
            Symbol::new("legacy_blob", 200, 0.3, false),
        ]
    }

    #[test]
    fn entry_points_and_focus_always_survive() {
        let names = skeleton(&sample(), 60, Some("legacy_blob"));
        assert!(names.contains(&"main".to_string()));
        assert!(names.contains(&"legacy_blob".to_string()));
        // Original order preserved.
        assert_eq!(names[0], "main");
    }

    #[test]
    fn budget_limits_nonessential_symbols() {
        let names = skeleton(&sample(), 55, None);
        // main (40) + helper_a (10) = 50; parse_config (25) would bust.
        assert_eq!(
            names,
            vec!["main".to_string(), "helper_a".to_string()]
        );
    }

    #[test]
    fn dense_symbols_beat_long_ones_at_equal_importance() {
        let symbols = vec![
            Symbol::new("short", 5, 0.5, false),
            Symbol::new("long", 100, 0.9, false),
        ];
        let names = skeleton(&symbols, 10, None);
        assert_eq!(names, vec!["short".to_string()]);
    }

    #[test]
    fn empty_inputs_yield_empty_skeleton() {
        assert!(skeleton(&[], 100, None).is_empty());
        assert!(skeleton(&sample(), 0, None).is_empty());
    }
}
