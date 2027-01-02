//! UE-237/238: indent-based code folding and sticky scope headers.
//!
//! Pure functions over a line slice plus a small [`FoldState`]; no UI, no
//! I/O, so both surfaces (TUI and desktop) share one definition of what
//! folds and what sticks. Lines are generic over `AsRef<str>`, so callers
//! may pass `&[String]`, `&[&str]`, or any other string-like slice without
//! converting.
//!
//! Indentation is measured in columns: a space is one column and a tab
//! advances to the next multiple-of-4 tab stop. Blank lines (empty or all
//! whitespace) have no indentation and never start or end a region.
//!
//! This is deliberately a heuristic, not a parser: it knows nothing about
//! braces, brackets, or strings. A region is simply "a line followed by
//! more-indented lines", which is how indent folding behaves in VS Code
//! and friends, closing-brace lines included (they dedent, so they stay
//! visible below a folded header).

use std::collections::BTreeSet;

/// Columns per tab stop when measuring indentation.
const TAB_STOP: usize = 4;

/// Indentation of `line` in columns, or `None` if the line is blank.
fn indent_of(line: &str) -> Option<usize> {
    let mut col = 0;
    for ch in line.chars() {
        match ch {
            ' ' => col += 1,
            '\t' => col += TAB_STOP - (col % TAB_STOP),
            _ => return Some(col),
        }
    }
    None
}

/// Every foldable region in `lines` as `(header, last_hidden)` line
/// indices, sorted by header. Folding `header` hides lines
/// `header + 1 ..= last_hidden`; the header itself stays visible.
///
/// A header is any non-blank line whose next non-blank line is indented
/// further. The region extends over following blank lines and
/// more-indented lines, ending at the last non-blank line before the
/// first line indented at or below the header — so trailing blank lines
/// before a dedent stay visible, and a dedented closing brace is not
/// hidden. Regions nest: an inner header inside an outer region produces
/// its own range, and both are returned.
///
/// Runs in O(n): one pass with a stack of open headers.
pub fn fold_ranges<S: AsRef<str>>(lines: &[S]) -> Vec<(usize, usize)> {
    // Open potential headers, strictly increasing indent. A header is
    // finalized when a non-blank line at or below its indent appears; its
    // region then ends at the previous non-blank line. Headers finalized
    // with end == header never had a deeper line and are discarded.
    let mut open: Vec<(usize, usize)> = Vec::new(); // (header, indent)
    let mut ranges = Vec::new();
    let mut prev_nonblank: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        let Some(indent) = indent_of(line.as_ref()) else {
            continue;
        };
        while open
            .last()
            .is_some_and(|&(_, open_indent)| open_indent >= indent)
        {
            let (header, _) = open.pop().expect("checked by is_some_and");
            if let Some(end) = prev_nonblank
                && end > header
            {
                ranges.push((header, end));
            }
        }
        open.push((i, indent));
        prev_nonblank = Some(i);
    }
    while let Some((header, _)) = open.pop() {
        if let Some(end) = prev_nonblank
            && end > header
        {
            ranges.push((header, end));
        }
    }
    ranges.sort_unstable();
    ranges
}

/// Header lines of the scopes enclosing line `top` (typically the first
/// visible line), outermost first, for sticky-scroll rendering. At most
/// `max` headers are returned; when the chain is longer the outermost
/// `max` win, since those carry the most context.
///
/// The chain is found by scanning upward from `top` for non-blank lines
/// of strictly decreasing indent, so sibling and inner blocks above are
/// skipped. `top` itself is never included: when `top` is a header line,
/// the result is the scopes around it, not it. A blank `top` takes the
/// deeper of its neighbouring non-blank indents as its level, so a blank
/// line just inside a scope still reports that scope. Returns empty when
/// `top` is out of range, `max` is 0, or nothing encloses `top`.
pub fn sticky_scopes<S: AsRef<str>>(lines: &[S], top: usize, max: usize) -> Vec<usize> {
    if top >= lines.len() || max == 0 {
        return Vec::new();
    }
    let level = match indent_of(lines[top].as_ref()) {
        Some(indent) => indent,
        None => {
            // Blank line: use the deeper neighbour so blanks at either
            // edge of a scope (after its header, before its closing line)
            // still count as inside it.
            let prev = (0..top).rev().find_map(|i| indent_of(lines[i].as_ref()));
            let next = (top + 1..lines.len()).find_map(|i| indent_of(lines[i].as_ref()));
            match (prev, next) {
                (Some(a), Some(b)) => a.max(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => return Vec::new(),
            }
        }
    };
    if level == 0 {
        return Vec::new();
    }
    let mut chain = Vec::new();
    let mut ceiling = level;
    for i in (0..top).rev() {
        let Some(indent) = indent_of(lines[i].as_ref()) else {
            continue;
        };
        if indent < ceiling {
            chain.push(i);
            if indent == 0 {
                break;
            }
            ceiling = indent;
        }
    }
    chain.reverse();
    chain.truncate(max);
    chain
}

/// Which fold headers are currently folded, by header line index.
///
/// The state is just a set of header lines; it does not validate them
/// against the buffer. After edits, call [`FoldState::retain_valid`] with
/// fresh [`fold_ranges`] to prune headers that no longer fold. Ranges are
/// passed in (rather than stored) so the caller controls when they are
/// recomputed and both surfaces can share one computation per frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldState {
    folded: BTreeSet<usize>,
}

impl FoldState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fold `header` if it is open, unfold it if it is folded. Returns
    /// whether it is folded afterwards.
    pub fn toggle(&mut self, header: usize) -> bool {
        if self.folded.remove(&header) {
            false
        } else {
            self.folded.insert(header);
            true
        }
    }

    /// Fold `header` (no-op if already folded).
    pub fn fold(&mut self, header: usize) {
        self.folded.insert(header);
    }

    /// Unfold `header` (no-op if not folded).
    pub fn unfold(&mut self, header: usize) {
        self.folded.remove(&header);
    }

    pub fn is_folded(&self, header: usize) -> bool {
        self.folded.contains(&header)
    }

    /// The folded header lines, ascending.
    pub fn folded_headers(&self) -> &BTreeSet<usize> {
        &self.folded
    }

    pub fn is_empty(&self) -> bool {
        self.folded.is_empty()
    }

    /// Fold every header in `ranges`.
    pub fn fold_all(&mut self, ranges: &[(usize, usize)]) {
        self.folded.extend(ranges.iter().map(|&(header, _)| header));
    }

    /// Unfold everything.
    pub fn unfold_all(&mut self) {
        self.folded.clear();
    }

    /// Drop folded headers that are not headers in `ranges` any more
    /// (after an edit shifted or removed them).
    pub fn retain_valid(&mut self, ranges: &[(usize, usize)]) {
        let valid: BTreeSet<usize> = ranges.iter().map(|&(header, _)| header).collect();
        self.folded.retain(|header| valid.contains(header));
    }

    /// True when `line` is hidden by some folded region in `ranges`. A
    /// header is never hidden by its own fold, but an outer fold hides
    /// inner headers along with everything else in its region.
    pub fn is_hidden(&self, line: usize, ranges: &[(usize, usize)]) -> bool {
        ranges
            .iter()
            .any(|&(header, end)| header < line && line <= end && self.folded.contains(&header))
    }

    /// Every line hidden by the folded regions in `ranges`, ascending.
    /// Equivalent to filtering all lines through [`FoldState::is_hidden`],
    /// computed in one pass over the folded ranges.
    pub fn hidden_lines(&self, ranges: &[(usize, usize)]) -> BTreeSet<usize> {
        let mut hidden = BTreeSet::new();
        for &(header, end) in ranges {
            if self.folded.contains(&header) {
                hidden.extend(header + 1..=end);
            }
        }
        hidden
    }

    /// UE-238/278: the folded header hiding `line`, if any. When folds
    /// nest, the outermost folded header wins — it is the visible line
    /// the user can unfold to reveal `line`.
    pub fn hiding_header(&self, line: usize, ranges: &[(usize, usize)]) -> Option<usize> {
        ranges
            .iter()
            .filter(|&&(header, end)| header < line && line <= end && self.folded.contains(&header))
            .map(|&(header, _)| header)
            .min()
    }

    /// UE-238/278: snap a landing line out of a folded region. Cursor
    /// movement that is not line-by-line (PageUp/PageDown, go-to-line,
    /// mouse click, search jump) must never leave the caret on a
    /// hidden line: it lands on the hiding header instead, which is
    /// visible and one toggle away from the target. Visible lines
    /// (including headers) pass through unchanged.
    pub fn snap_to_visible(&self, line: usize, ranges: &[(usize, usize)]) -> usize {
        self.hiding_header(line, ranges).unwrap_or(line)
    }

    /// UE-238: directional snap for PageUp/PageDown and other jumps.
    /// Moving down (`dir > 0`) past a folded region lands on the first
    /// visible line after it (never inside, never back on the header
    /// the user just left); moving up lands on the hiding header.
    /// `dir == 0` is [`snap_to_visible`](Self::snap_to_visible).
    /// `total` bounds the down-landing to the last line.
    pub fn snap_dir(
        &self,
        line: usize,
        ranges: &[(usize, usize)],
        dir: isize,
        total: usize,
    ) -> usize {
        if total == 0 {
            return 0;
        }
        let line = line.min(total - 1);
        let Some(header) = self.hiding_header(line, ranges) else {
            return line;
        };
        if dir > 0 {
            // First line after every folded region hiding `line`;
            // nested/overlapping regions can extend past the outer end.
            let mut end = line;
            for &(h, e) in ranges {
                if self.folded.contains(&h) && h < line && line <= e {
                    end = end.max(e);
                }
            }
            // That landing may itself be hidden by a later fold: recurse
            // is bounded because `end + 1 > line` strictly increases.
            let next = (end + 1).min(total - 1);
            if next == line || !self.is_hidden(next, ranges) {
                next
            } else {
                self.snap_dir(next, ranges, dir, total)
            }
        } else {
            let _ = header;
            header
        }
    }

    /// UE-238/278: next visible line strictly after (`dir > 0`) or
    /// before `line`, skipping folded regions whole; `None` at the
    /// document edge. Line-by-line cursor movement uses this so the
    /// caret can never step into a hidden line.
    pub fn next_visible(
        &self,
        line: usize,
        ranges: &[(usize, usize)],
        dir: isize,
        total: usize,
    ) -> Option<usize> {
        if total == 0 || dir == 0 {
            return None;
        }
        if dir > 0 {
            let mut next = line.checked_add(1)?;
            while next < total && self.is_hidden(next, ranges) {
                next = self.snap_dir(next, ranges, 1, total);
                if next <= line {
                    return None;
                }
                if !self.is_hidden(next, ranges) {
                    break;
                }
                next += 1;
            }
            (next < total).then_some(next)
        } else {
            let mut prev = line.checked_sub(1)?;
            while self.is_hidden(prev, ranges) {
                prev = self.snap_to_visible(prev, ranges);
                if prev >= line {
                    return None;
                }
                break;
            }
            Some(prev)
        }
    }

    /// UE-238: unfold every folded region hiding `line`, returning
    /// the headers unfolded (outermost first). This is the reveal
    /// counterpart to [`snap_to_visible`](Self::snap_to_visible):
    /// surfaces snap a go-to/search landing to the header by
    /// default, and call this when the user explicitly asks to see
    /// the target (e.g. toggling the fold the caret snapped to).
    /// A visible line unfolds nothing.
    pub fn unfold_hiding(&mut self, line: usize, ranges: &[(usize, usize)]) -> Vec<usize> {
        let mut headers: Vec<usize> = ranges
            .iter()
            .filter(|&&(header, end)| header < line && line <= end && self.folded.contains(&header))
            .map(|&(header, _)| header)
            .collect();
        headers.sort_unstable();
        headers.dedup();
        for header in &headers {
            self.folded.remove(header);
        }
        headers
    }

    /// UE-278: gutter chevron for `line`: `Some('▸')` folded header,
    /// `Some('▾')` foldable-but-open header, `None` otherwise. One
    /// definition for both surfaces; callers cap painting to the
    /// first visual row of the line and yield the cell to breakpoint /
    /// bookmark markers when those share the gutter column.
    pub fn chevron(&self, line: usize, ranges: &[(usize, usize)]) -> Option<char> {
        if !ranges.iter().any(|&(header, _)| header == line) {
            return None;
        }
        Some(if self.folded.contains(&line) {
            '▸'
        } else {
            '▾'
        })
    }
}

/// UE-238: parse an LSP `textDocument/foldingRange` result into
/// this module's `(header, last_hidden)` ranges. Per the LSP spec
/// `endLine` is the last line of the folded range, so folding
/// hides `startLine + 1 ..= endLine` — the same shape
/// [`fold_ranges`] returns, letting both sources share
/// [`FoldState`] unchanged. `null`, non-array, malformed entries,
/// empty ranges (`endLine <= startLine`), and ranges past the end
/// of a `total`-line document are dropped/clamped, never trusted;
/// `kind` (`comment`/`imports`/`region`) is accepted and ignored
/// for now — every kind folds the same way. Sorted, deduped,
/// same-header ranges merged to the widest end.
pub fn parse_lsp_folding_ranges(value: &serde_json::Value, total: usize) -> Vec<(usize, usize)> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    if total == 0 {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = items
        .iter()
        .filter_map(|item| {
            let start = item.get("startLine")?.as_u64()? as usize;
            let end = item.get("endLine")?.as_u64()? as usize;
            let end = end.min(total - 1);
            (start < total && end > start).then_some((start, end))
        })
        .collect();
    ranges.sort_unstable();
    ranges.dedup();
    // Same header from overlapping server ranges: keep the widest.
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (header, end) in ranges {
        match merged.last_mut() {
            Some((h, e)) if *h == header => *e = (*e).max(end),
            _ => merged.push((header, end)),
        }
    }
    merged
}

/// UE-238: union of indent-based and LSP folding ranges — the
/// effective range set when a language server is connected. LSP
/// ranges add the regions indentation cannot see (imports,
/// comments, `#region`, brace blocks at one indent level); indent
/// ranges keep folding where the server is silent. Same-header
/// collisions keep the widest end so neither source shrinks the
/// other's region. Sorted by header, exact duplicates removed.
pub fn merge_fold_ranges(indent: &[(usize, usize)], lsp: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut all: Vec<(usize, usize)> = indent
        .iter()
        .chain(lsp.iter())
        .copied()
        .filter(|&(header, end)| end > header)
        .collect();
    all.sort_unstable();
    all.dedup();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(all.len());
    for (header, end) in all {
        match merged.last_mut() {
            Some((h, e)) if *h == header => *e = (*e).max(end),
            _ => merged.push((header, end)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    const NESTED: &[&str] = &[
        "fn main() {",     // 0
        "    if x {",      // 1
        "        body();", // 2
        "        more();", // 3
        "    }",           // 4
        "    tail();",     // 5
        "}",               // 6
    ];

    #[test]
    fn nested_regions_and_closing_lines_stay_visible() {
        // Inner region ends before its closing brace (4); outer ends
        // before the final brace (6) but includes the tail (5).
        assert_eq!(fold_ranges(NESTED), vec![(0, 5), (1, 3)]);
    }

    #[test]
    fn blank_lines_inside_region_hidden_trailing_blanks_not() {
        let lines = [
            "fn f() {",  // 0
            "    a();",  // 1
            "",          // 2 blank inside
            "    b();",  // 3
            "   ",       // 4 trailing blank before dedent
            "",          // 5 trailing blank
            "}",         // 6
            "",          // 7
            "fn g() {}", // 8 no deeper line, not a header
        ];
        assert_eq!(fold_ranges(&lines), vec![(0, 3)]);
    }

    #[test]
    fn blank_lines_alone_do_not_make_a_header() {
        let lines = ["header", "", "   ", "same level", "", "    deeper"];
        // Only "same level" is followed by a deeper line.
        assert_eq!(fold_ranges(&lines), vec![(3, 5)]);
    }

    #[test]
    fn tabs_measure_as_tab_stops() {
        let lines = [
            "fn f() {",       // 0 indent 0
            "\tif x {",       // 1 indent 4 (one tab)
            "\t\tbody();",    // 2 indent 8 (two tabs)
            "        spaces", // 3 indent 8, same level as 2
            "\t}",            // 4 indent 4
            "}",              // 5
        ];
        assert_eq!(fold_ranges(&lines), vec![(0, 4), (1, 3)]);
        // A tab after two spaces still lands on column 4.
        assert_eq!(indent_of("  \tx"), Some(4));
        assert_eq!(indent_of("\tx"), Some(4));
        assert_eq!(indent_of("    \tx"), Some(8));
        assert_eq!(indent_of(""), None);
        assert_eq!(indent_of(" \t "), None);
    }

    #[test]
    fn degenerate_inputs_have_no_ranges() {
        assert_eq!(fold_ranges::<&str>(&[]), vec![]);
        assert_eq!(fold_ranges(&["only"]), vec![]);
        assert_eq!(fold_ranges(&["a", "b", "c"]), vec![]);
        assert_eq!(fold_ranges(&["", "  ", ""]), vec![]);
        // Indented first line still folds over deeper lines.
        assert_eq!(fold_ranges(&["    a", "        b"]), vec![(0, 1)]);
    }

    #[test]
    fn works_over_owned_strings() {
        let lines: Vec<String> = NESTED.iter().map(|s| s.to_string()).collect();
        assert_eq!(fold_ranges(&lines), vec![(0, 5), (1, 3)]);
        assert_eq!(sticky_scopes(&lines, 2, 4), vec![0, 1]);
    }

    #[test]
    fn sticky_chain_is_outermost_first_and_capped() {
        assert_eq!(sticky_scopes(NESTED, 2, 4), vec![0, 1], "body line");
        assert_eq!(sticky_scopes(NESTED, 3, 4), vec![0, 1]);
        assert_eq!(
            sticky_scopes(NESTED, 5, 4),
            vec![0],
            "tail: inner scope closed"
        );
        assert_eq!(sticky_scopes(NESTED, 2, 1), vec![0], "cap keeps outermost");
        assert_eq!(sticky_scopes(NESTED, 2, 0), vec![], "max 0");
    }

    #[test]
    fn sticky_excludes_top_itself_and_handles_edges() {
        assert_eq!(
            sticky_scopes(NESTED, 0, 4),
            vec![],
            "top is the outer header"
        );
        assert_eq!(
            sticky_scopes(NESTED, 1, 4),
            vec![0],
            "top is the inner header"
        );
        assert_eq!(
            sticky_scopes(NESTED, 6, 4),
            vec![],
            "closing brace at column 0"
        );
        assert_eq!(sticky_scopes(NESTED, 99, 4), vec![], "out of range");
        assert_eq!(sticky_scopes::<&str>(&[], 0, 4), vec![]);
    }

    #[test]
    fn sticky_skips_sibling_blocks_above() {
        let lines = [
            "fn a() {",     // 0
            "    if x {",   // 1
            "        a();", // 2
            "    }",        // 3
            "    if y {",   // 4
            "        b();", // 5
            "    }",        // 6
            "}",            // 7
        ];
        assert_eq!(sticky_scopes(&lines, 5, 4), vec![0, 4], "not the first if");
    }

    #[test]
    fn sticky_for_blank_top_line() {
        let lines = [
            "fn f() {", // 0
            "",         // 1 blank just inside
            "    a();", // 2
            "",         // 3 blank before closing
            "}",        // 4
            "",         // 5 blank between functions
            "fn g() {", // 6
        ];
        assert_eq!(sticky_scopes(&lines, 1, 4), vec![0]);
        assert_eq!(sticky_scopes(&lines, 3, 4), vec![0]);
        assert_eq!(sticky_scopes(&lines, 5, 4), vec![]);
    }

    #[test]
    fn toggle_and_hidden_lines() {
        let ranges = fold_ranges(NESTED);
        let mut state = FoldState::new();
        assert!(state.is_empty());
        assert_eq!(state.hidden_lines(&ranges), BTreeSet::new());

        assert!(state.toggle(1), "now folded");
        assert!(state.is_folded(1));
        assert_eq!(state.hidden_lines(&ranges), BTreeSet::from([2, 3]));
        assert!(state.is_hidden(2, &ranges));
        assert!(!state.is_hidden(1, &ranges), "header stays visible");
        assert!(!state.is_hidden(4, &ranges), "closing brace stays visible");

        assert!(!state.toggle(1), "toggled back open");
        assert_eq!(state.hidden_lines(&ranges), BTreeSet::new());
    }

    #[test]
    fn outer_fold_hides_inner_header() {
        let ranges = fold_ranges(NESTED);
        let mut state = FoldState::new();
        state.fold(0);
        assert_eq!(state.hidden_lines(&ranges), BTreeSet::from([1, 2, 3, 4, 5]));
        assert!(state.is_hidden(1, &ranges), "inner header hidden by outer");
        assert!(!state.is_hidden(0, &ranges));
        assert!(!state.is_hidden(6, &ranges));
        state.unfold(0);
        assert!(state.is_empty());
    }

    #[test]
    fn fold_all_unfold_all_and_retain_valid() {
        let ranges = fold_ranges(NESTED);
        let mut state = FoldState::new();
        state.fold_all(&ranges);
        assert_eq!(state.folded_headers(), &BTreeSet::from([0, 1]));
        assert_eq!(state.hidden_lines(&ranges), BTreeSet::from([1, 2, 3, 4, 5]));

        // Simulate an edit after which only line 0 still folds, plus a
        // stale header that was never in the ranges.
        state.fold(42);
        state.retain_valid(&[(0, 5)]);
        assert_eq!(state.folded_headers(), &BTreeSet::from([0]));

        state.unfold_all();
        assert!(state.is_empty());
        assert_eq!(state.hidden_lines(&ranges), BTreeSet::new());
    }

    #[test]
    fn snap_to_visible_lands_on_outermost_hiding_header() {
        let ranges = fold_ranges(NESTED); // (0,5), (1,3)
        let mut state = FoldState::new();
        // Nothing folded: every line is its own landing.
        assert_eq!(state.snap_to_visible(2, &ranges), 2);
        assert_eq!(state.chevron(0, &ranges), Some('▾'));
        assert_eq!(state.chevron(2, &ranges), None);

        state.fold(1);
        assert_eq!(state.snap_to_visible(2, &ranges), 1, "hidden body");
        assert_eq!(state.snap_to_visible(3, &ranges), 1);
        assert_eq!(state.snap_to_visible(1, &ranges), 1, "header visible");
        assert_eq!(state.snap_to_visible(4, &ranges), 4, "closing visible");
        assert_eq!(state.chevron(1, &ranges), Some('▸'));

        // Nested folds: outermost header is the visible landing.
        state.fold(0);
        assert_eq!(state.hiding_header(2, &ranges), Some(0));
        assert_eq!(state.snap_to_visible(5, &ranges), 0);
        assert_eq!(state.snap_to_visible(6, &ranges), 6);
    }
    #[test]
    fn snap_dir_and_next_visible_never_land_inside_fold() {
        let ranges = fold_ranges(NESTED); // (0,5), (1,3)
        let mut state = FoldState::default();
        state.fold(1);
        // Down into the fold: land after it, not on header 1.
        assert_eq!(state.snap_dir(2, &ranges, 1, NESTED.len()), 4);
        // Up into the fold: land on the header.
        assert_eq!(state.snap_dir(2, &ranges, -1, NESTED.len()), 1);
        assert_eq!(state.snap_dir(0, &ranges, 1, NESTED.len()), 0);
        assert_eq!(state.next_visible(1, &ranges, 1, NESTED.len()), Some(4));
        assert_eq!(state.next_visible(4, &ranges, -1, NESTED.len()), Some(1));
        assert_eq!(state.next_visible(0, &ranges, -1, NESTED.len()), None);
        state.fold(0);
        assert_eq!(state.next_visible(0, &ranges, 1, NESTED.len()), Some(6));
        assert_eq!(state.snap_dir(3, &ranges, 1, NESTED.len()), 6);
    }

    #[test]
    fn lsp_folding_ranges_parse_clamp_and_merge() {
        let value = serde_json::json!([
            {"startLine": 0, "startCharacter": 10, "endLine": 5, "endCharacter": 1},
            {"startLine": 1, "endLine": 3, "kind": "region"},
            {"startLine": 1, "endLine": 2},
            {"startLine": 8, "endLine": 99, "kind": "imports"},
            {"startLine": 4, "endLine": 4},
            {"startLine": "x", "endLine": 9},
            {"endLine": 9},
            null
        ]);
        // Widest end wins per header; end clamped to last line (9).
        assert_eq!(
            parse_lsp_folding_ranges(&value, 10),
            vec![(0, 5), (1, 3), (8, 9)]
        );
        assert_eq!(
            parse_lsp_folding_ranges(&serde_json::Value::Null, 10),
            vec![]
        );
        assert_eq!(parse_lsp_folding_ranges(&value, 0), vec![]);

        // Union with indent ranges: LSP-only region survives, the
        // shared header keeps the widest end from either source.
        let merged = merge_fold_ranges(&[(0, 5), (1, 3)], &[(0, 6), (8, 9)]);
        assert_eq!(merged, vec![(0, 6), (1, 3), (8, 9)]);
        // The merged set drives FoldState exactly like indent ranges.
        let mut state = FoldState::default();
        state.fold(8);
        assert_eq!(state.snap_to_visible(9, &merged), 8);
    }

    #[test]
    fn unfold_hiding_reveals_nested_target_only() {
        let ranges = fold_ranges(NESTED); // (0,5), (1,3)
        let mut state = FoldState::default();
        state.fold_all(&ranges);
        assert_eq!(state.unfold_hiding(2, &ranges), vec![0, 1]);
        assert!(state.is_empty());
        // Visible line: nothing unfolds.
        state.fold(1);
        assert_eq!(state.unfold_hiding(5, &ranges), Vec::<usize>::new());
        assert!(state.is_folded(1));
    }
}
