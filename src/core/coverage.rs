//! Code-coverage engine: LCOV and Cobertura XML parsing, per-file and
//! total summaries, uncovered ranges, gutter marks, worst-file ranking,
//! and report merging.
//!
//! Shared-core subsystem: both the TUI and the desktop surface consume
//! [`CoverageReport`] and its view-model helpers; neither surface
//! re-implements report parsing. Std-only: Cobertura XML is hand-parsed
//! (attribute scanning, no XML crate) and malformed records are skipped
//! rather than failing the whole report.
//!
//! Percentages follow the usual convention: a file (or total) with zero
//! instrumented lines reports 100% — there is nothing uncovered — which
//! also keeps empty files at the bottom of the worst-files ranking.

use std::collections::BTreeMap;
use std::fmt;

/// Coverage for one executable line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineCoverage {
    /// One-based line number.
    pub line: u32,
    /// Execution count (0 = never ran).
    pub hits: u64,
    /// Optional LCOV checksum for the line.
    pub checksum: Option<String>,
}

impl LineCoverage {
    /// True when the line executed at least once.
    pub fn is_covered(&self) -> bool {
        self.hits > 0
    }
}

/// Coverage for one branch (LCOV `BRDA`, Cobertura `condition-coverage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchCoverage {
    /// One-based line number the branch sits on.
    pub line: u32,
    /// Block id within the line (LCOV); 0 for Cobertura-derived branches.
    pub block: u32,
    /// Branch id within the block.
    pub branch: u32,
    /// Times taken; `None` when the tool recorded `-` (not evaluated).
    pub taken: Option<u64>,
}

impl BranchCoverage {
    /// True when the branch was taken at least once.
    pub fn is_covered(&self) -> bool {
        self.taken.map(|taken| taken > 0).unwrap_or(false)
    }
}

/// Coverage for one function/method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionCoverage {
    /// Function or method name.
    pub name: String,
    /// Declaration line, when the report carries one.
    pub start_line: Option<u32>,
    /// Execution count.
    pub hits: u64,
}

impl FunctionCoverage {
    /// True when the function executed at least once.
    pub fn is_covered(&self) -> bool {
        self.hits > 0
    }
}

/// A contiguous run of lines, inclusive on both ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    /// First line (one-based).
    pub start: u32,
    /// Last line (one-based, >= start).
    pub end: u32,
}

impl LineRange {
    /// Number of lines in the range.
    pub fn len(&self) -> u32 {
        self.end.saturating_sub(self.start) + 1
    }

    /// Always false for a well-formed range; present for clippy parity
    /// with `len`.
    pub fn is_empty(&self) -> bool {
        self.end < self.start
    }

    /// True when `line` falls inside the range.
    pub fn contains(&self, line: u32) -> bool {
        line >= self.start && line <= self.end
    }
}

impl fmt::Display for LineRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            write!(f, "{}", self.start)
        } else {
            write!(f, "{}-{}", self.start, self.end)
        }
    }
}

/// Per-file (or total) coverage totals.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageSummary {
    /// File path; empty for a whole-report total.
    pub path: String,
    /// Instrumented lines.
    pub lines_found: usize,
    /// Lines executed at least once.
    pub lines_hit: usize,
    /// Instrumented branches.
    pub branches_found: usize,
    /// Branches taken at least once.
    pub branches_hit: usize,
    /// Instrumented functions.
    pub functions_found: usize,
    /// Functions executed at least once.
    pub functions_hit: usize,
}

impl CoverageSummary {
    /// Line coverage percentage (100.0 when nothing is instrumented).
    pub fn line_percent(&self) -> f64 {
        percent(self.lines_hit, self.lines_found)
    }

    /// Branch coverage percentage (100.0 when nothing is instrumented).
    pub fn branch_percent(&self) -> f64 {
        percent(self.branches_hit, self.branches_found)
    }

    /// Function coverage percentage (100.0 when nothing is instrumented).
    pub fn function_percent(&self) -> f64 {
        percent(self.functions_hit, self.functions_found)
    }

    /// One-line summary, e.g.
    /// `src/main.rs: 82.4% lines (140/170), 61.0% branches, 90.0% functions`.
    /// Branch/function parts are omitted when the report has none.
    pub fn summary_line(&self) -> String {
        let mut out = String::new();
        if !self.path.is_empty() {
            out.push_str(&self.path);
            out.push_str(": ");
        }
        out.push_str(&format!(
            "{:.1}% lines ({}/{})",
            self.line_percent(),
            self.lines_hit,
            self.lines_found
        ));
        if self.branches_found > 0 {
            out.push_str(&format!(", {:.1}% branches", self.branch_percent()));
        }
        if self.functions_found > 0 {
            out.push_str(&format!(", {:.1}% functions", self.function_percent()));
        }
        out
    }
}

/// Percentage helper with the vacuous-100% convention.
fn percent(hit: usize, found: usize) -> f64 {
    if found == 0 {
        100.0
    } else {
        hit as f64 * 100.0 / found as f64
    }
}

/// What to paint in the editor gutter for one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GutterMark {
    /// Line executed, all branches on it taken.
    Covered,
    /// Line never executed.
    Uncovered,
    /// Line executed but at least one branch on it was not taken.
    PartialBranch,
}

impl GutterMark {
    /// Single-character gutter glyph.
    pub fn glyph(&self) -> char {
        match self {
            GutterMark::Covered => '▎',
            GutterMark::Uncovered => '▎',
            GutterMark::PartialBranch => '▎',
        }
    }

    /// Stable paint code shared by surfaces (desktop session view
    /// already encodes covered=1, uncovered=2, partial=3).
    pub fn paint_code(&self) -> u8 {
        match self {
            GutterMark::Covered => 1,
            GutterMark::Uncovered => 2,
            GutterMark::PartialBranch => 3,
        }
    }

    /// Semantic theme color role a painter resolves against its
    /// palette (never a hard-coded color in core).
    pub fn color_role(&self) -> &'static str {
        match self {
            GutterMark::Covered => "success",
            GutterMark::Uncovered => "error",
            GutterMark::PartialBranch => "warning",
        }
    }

    /// Label for legends / accessibility text.
    pub fn label(&self) -> &'static str {
        match self {
            GutterMark::Covered => "covered",
            GutterMark::Uncovered => "uncovered",
            GutterMark::PartialBranch => "partial branch",
        }
    }
}

/// One paint-ready gutter row: everything a TUI/desktop painter
/// needs for a visible line, precomputed in core (UE-313).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GutterPaintRow {
    /// One-based line number.
    pub line: u32,
    /// The mark for that line.
    pub mark: GutterMark,
    /// Gutter glyph to paint.
    pub glyph: char,
    /// Stable paint code (see [`GutterMark::paint_code`]).
    pub paint_code: u8,
    /// Semantic color role (see [`GutterMark::color_role`]).
    pub color_role: &'static str,
}

/// Coverage for one source file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileCoverage {
    /// Source path as recorded in the report.
    pub path: String,
    /// Per-line coverage keyed by one-based line number.
    pub lines: BTreeMap<u32, LineCoverage>,
    /// Branch records.
    pub branches: Vec<BranchCoverage>,
    /// Function records.
    pub functions: Vec<FunctionCoverage>,
}

impl FileCoverage {
    /// An empty file record for `path`.
    pub fn new(path: impl Into<String>) -> Self {
        FileCoverage {
            path: path.into(),
            ..FileCoverage::default()
        }
    }

    /// Record (or accumulate) hits for a line. Repeated records for the
    /// same line sum, matching how merged runs behave.
    pub fn add_line(&mut self, line: u32, hits: u64, checksum: Option<String>) {
        let entry = self.lines.entry(line).or_insert_with(|| LineCoverage {
            line,
            hits: 0,
            checksum: None,
        });
        entry.hits = entry.hits.saturating_add(hits);
        if entry.checksum.is_none() {
            entry.checksum = checksum;
        }
    }

    /// Instrumented line count.
    pub fn lines_found(&self) -> usize {
        self.lines.len()
    }

    /// Lines executed at least once.
    pub fn lines_hit(&self) -> usize {
        self.lines.values().filter(|line| line.is_covered()).count()
    }

    /// Line coverage percentage.
    pub fn line_percent(&self) -> f64 {
        percent(self.lines_hit(), self.lines_found())
    }

    /// Branch coverage percentage.
    pub fn branch_percent(&self) -> f64 {
        percent(
            self.branches
                .iter()
                .filter(|branch| branch.is_covered())
                .count(),
            self.branches.len(),
        )
    }

    /// Function coverage percentage.
    pub fn function_percent(&self) -> f64 {
        percent(
            self.functions
                .iter()
                .filter(|function| function.is_covered())
                .count(),
            self.functions.len(),
        )
    }

    /// Totals for this file.
    pub fn summary(&self) -> CoverageSummary {
        CoverageSummary {
            path: self.path.clone(),
            lines_found: self.lines_found(),
            lines_hit: self.lines_hit(),
            branches_found: self.branches.len(),
            branches_hit: self
                .branches
                .iter()
                .filter(|branch| branch.is_covered())
                .count(),
            functions_found: self.functions.len(),
            functions_hit: self
                .functions
                .iter()
                .filter(|function| function.is_covered())
                .count(),
        }
    }

    /// Uncovered line numbers, ascending.
    pub fn uncovered_lines(&self) -> Vec<u32> {
        self.lines
            .values()
            .filter(|line| !line.is_covered())
            .map(|line| line.line)
            .collect()
    }

    /// Uncovered lines merged into contiguous ranges, e.g. `12-18, 24`.
    pub fn uncovered_ranges(&self) -> Vec<LineRange> {
        merge_ranges(&self.uncovered_lines())
    }

    /// Covered lines merged into contiguous ranges.
    pub fn covered_ranges(&self) -> Vec<LineRange> {
        let covered: Vec<u32> = self
            .lines
            .values()
            .filter(|line| line.is_covered())
            .map(|line| line.line)
            .collect();
        merge_ranges(&covered)
    }

    /// Functions never executed, in report order.
    pub fn uncovered_functions(&self) -> Vec<&FunctionCoverage> {
        self.functions
            .iter()
            .filter(|function| !function.is_covered())
            .collect()
    }

    /// Gutter marks for every instrumented line. A covered line with an
    /// untaken branch is [`GutterMark::PartialBranch`].
    pub fn gutter_marks(&self) -> BTreeMap<u32, GutterMark> {
        let mut marks: BTreeMap<u32, GutterMark> = self
            .lines
            .values()
            .map(|line| {
                (
                    line.line,
                    if line.is_covered() {
                        GutterMark::Covered
                    } else {
                        GutterMark::Uncovered
                    },
                )
            })
            .collect();
        for branch in &self.branches {
            if !branch.is_covered() {
                if let Some(mark) = marks.get_mut(&branch.line) {
                    if *mark == GutterMark::Covered {
                        *mark = GutterMark::PartialBranch;
                    }
                }
            }
        }
        marks
    }

    /// Mark for one one-based line, if instrumented.
    pub fn mark_for_line(&self, line: u32) -> Option<GutterMark> {
        self.gutter_marks().get(&line).copied()
    }

    /// Paint-ready rows in the visible one-based range (see
    /// [`CoverageReport::gutter_paint_rows`]).
    pub fn gutter_paint_rows(&self, first: u32, last: u32) -> Vec<GutterPaintRow> {
        if first > last {
            return Vec::new();
        }
        self.gutter_marks()
            .range(first..=last)
            .map(|(line, mark)| GutterPaintRow {
                line: *line,
                mark: *mark,
                glyph: mark.glyph(),
                paint_code: mark.paint_code(),
                color_role: mark.color_role(),
            })
            .collect()
    }

    /// Merge another record for the same file into this one: line and
    /// function hits sum, branches sum by (line, block, branch) identity.
    pub fn merge(&mut self, other: &FileCoverage) {
        for line in other.lines.values() {
            self.add_line(line.line, line.hits, line.checksum.clone());
        }
        for branch in &other.branches {
            match self.branches.iter_mut().find(|existing| {
                existing.line == branch.line
                    && existing.block == branch.block
                    && existing.branch == branch.branch
            }) {
                Some(existing) => {
                    existing.taken = match (existing.taken, branch.taken) {
                        (Some(a), Some(b)) => Some(a.saturating_add(b)),
                        (Some(a), None) => Some(a),
                        (None, taken) => taken,
                    };
                }
                None => self.branches.push(branch.clone()),
            }
        }
        for function in &other.functions {
            match self
                .functions
                .iter_mut()
                .find(|existing| existing.name == function.name)
            {
                Some(existing) => {
                    existing.hits = existing.hits.saturating_add(function.hits);
                    if existing.start_line.is_none() {
                        existing.start_line = function.start_line;
                    }
                }
                None => self.functions.push(function.clone()),
            }
        }
    }
}

/// Merge sorted line numbers into contiguous ranges.
fn merge_ranges(lines: &[u32]) -> Vec<LineRange> {
    let mut ranges: Vec<LineRange> = Vec::new();
    for &line in lines {
        match ranges.last_mut() {
            Some(last) if line == last.end + 1 => last.end = line,
            _ => ranges.push(LineRange {
                start: line,
                end: line,
            }),
        }
    }
    ranges
}

/// One rendered row of the coverage file list, shared by both surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageRow {
    /// File path.
    pub path: String,
    /// Line coverage percentage.
    pub line_percent: f64,
    /// Lines hit / found.
    pub lines_hit: usize,
    /// Instrumented lines.
    pub lines_found: usize,
    /// Uncovered ranges, pre-formatted (`12-18, 24`), possibly empty.
    pub uncovered: String,
}

impl CoverageRow {
    /// Render as one text line with a proportional bar, e.g.
    /// ` 82.4% ████████░░ 140/170 src/main.rs  uncovered: 12-18, 24`.
    pub fn render_line(&self, bar_width: usize) -> String {
        let filled = ((self.line_percent / 100.0) * bar_width as f64).round() as usize;
        let filled = filled.min(bar_width);
        let bar: String = "█".repeat(filled) + &"░".repeat(bar_width - filled);
        let mut out = format!(
            "{:>6.1}% {} {}/{} {}",
            self.line_percent, bar, self.lines_hit, self.lines_found, self.path
        );
        if !self.uncovered.is_empty() {
            out.push_str(&format!("  uncovered: {}", self.uncovered));
        }
        out
    }
}

/// How rows are ordered in [`CoverageReport::render_rows`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageSort {
    /// Lowest line coverage first (default triage order).
    WorstFirst,
    /// Highest line coverage first.
    BestFirst,
    /// Path alphabetical.
    Path,
    /// Most uncovered lines first.
    MostUncovered,
}

/// A whole coverage report: one record per source file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageReport {
    /// Per-file records, in first-seen order.
    pub files: Vec<FileCoverage>,
}

impl CoverageReport {
    /// An empty report.
    pub fn new() -> Self {
        CoverageReport::default()
    }

    /// File record by exact path.
    pub fn file(&self, path: &str) -> Option<&FileCoverage> {
        self.files.iter().find(|file| file.path == path)
    }

    /// File record whose path ends with `suffix` (reports often record
    /// paths relative to a different root than the editor's).
    pub fn file_by_suffix(&self, suffix: &str) -> Option<&FileCoverage> {
        self.files
            .iter()
            .find(|file| file.path == suffix || file.path.ends_with(&format!("/{suffix}")))
    }

    /// Whole-report totals.
    pub fn summary(&self) -> CoverageSummary {
        let mut total = CoverageSummary {
            path: String::new(),
            lines_found: 0,
            lines_hit: 0,
            branches_found: 0,
            branches_hit: 0,
            functions_found: 0,
            functions_hit: 0,
        };
        for file in &self.files {
            let summary = file.summary();
            total.lines_found += summary.lines_found;
            total.lines_hit += summary.lines_hit;
            total.branches_found += summary.branches_found;
            total.branches_hit += summary.branches_hit;
            total.functions_found += summary.functions_found;
            total.functions_hit += summary.functions_hit;
        }
        total
    }

    /// True when total line coverage meets `threshold_percent`.
    pub fn meets_threshold(&self, threshold_percent: f64) -> bool {
        self.summary().line_percent() >= threshold_percent
    }

    /// The `n` worst-covered files (lowest line %, ties broken by most
    /// uncovered lines, then path).
    pub fn worst_files(&self, n: usize) -> Vec<&FileCoverage> {
        let mut files: Vec<&FileCoverage> = self.files.iter().collect();
        files.sort_by(|a, b| {
            a.line_percent()
                .partial_cmp(&b.line_percent())
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    (b.lines_found() - b.lines_hit()).cmp(&(a.lines_found() - a.lines_hit()))
                })
                .then_with(|| a.path.cmp(&b.path))
        });
        files.truncate(n);
        files
    }

    /// Files below `threshold_percent` line coverage, worst first.
    pub fn files_below(&self, threshold_percent: f64) -> Vec<&FileCoverage> {
        self.worst_files(self.files.len())
            .into_iter()
            .filter(|file| file.line_percent() < threshold_percent)
            .collect()
    }

    /// Gutter marks for one file by exact path (empty when absent).
    pub fn gutter_marks(&self, path: &str) -> BTreeMap<u32, GutterMark> {
        self.file(path)
            .map(FileCoverage::gutter_marks)
            .unwrap_or_default()
    }

    /// Paint-ready gutter rows for `path` restricted to the visible
    /// one-based range `first..=last` (inclusive; empty when the
    /// range is inverted or the file is absent). Painters iterate
    /// this instead of rebuilding mark maps per frame; path matching
    /// is exact — callers with report-relative paths resolve via
    /// [`Self::file_by_suffix`] and [`FileCoverage::gutter_paint_rows`].
    pub fn gutter_paint_rows(&self, path: &str, first: u32, last: u32) -> Vec<GutterPaintRow> {
        self.file(path)
            .map(|file| file.gutter_paint_rows(first, last))
            .unwrap_or_default()
    }

    /// File-list rows in the requested order.
    pub fn render_rows(&self, sort: CoverageSort) -> Vec<CoverageRow> {
        let mut files: Vec<&FileCoverage> = self.files.iter().collect();
        match sort {
            CoverageSort::WorstFirst => {
                files = self.worst_files(self.files.len());
            }
            CoverageSort::BestFirst => {
                files.sort_by(|a, b| {
                    b.line_percent()
                        .partial_cmp(&a.line_percent())
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.path.cmp(&b.path))
                });
            }
            CoverageSort::Path => files.sort_by(|a, b| a.path.cmp(&b.path)),
            CoverageSort::MostUncovered => {
                files.sort_by(|a, b| {
                    (b.lines_found() - b.lines_hit())
                        .cmp(&(a.lines_found() - a.lines_hit()))
                        .then_with(|| a.path.cmp(&b.path))
                });
            }
        }
        files
            .into_iter()
            .map(|file| CoverageRow {
                path: file.path.clone(),
                line_percent: file.line_percent(),
                lines_hit: file.lines_hit(),
                lines_found: file.lines_found(),
                uncovered: file
                    .uncovered_ranges()
                    .iter()
                    .map(LineRange::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            })
            .collect()
    }

    /// The file list as text lines, worst first, with a total header.
    pub fn render_text(&self, bar_width: usize) -> String {
        let mut out = self.summary().summary_line();
        for row in self.render_rows(CoverageSort::WorstFirst) {
            out.push('\n');
            out.push_str(&row.render_line(bar_width));
        }
        out
    }

    /// Merge `other` into a new report (hits sum per line/branch/
    /// function; files present in only one report carry over).
    pub fn merge(&self, other: &CoverageReport) -> CoverageReport {
        let mut merged = self.clone();
        merged.merge_into(other);
        merged
    }

    /// Merge `other` into this report in place.
    pub fn merge_into(&mut self, other: &CoverageReport) {
        for file in &other.files {
            match self
                .files
                .iter_mut()
                .find(|existing| existing.path == file.path)
            {
                Some(existing) => existing.merge(file),
                None => self.files.push(file.clone()),
            }
        }
    }
}

/// Change in coverage between two reports.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageDelta {
    /// Total line % before.
    pub before_percent: f64,
    /// Total line % after.
    pub after_percent: f64,
    /// Per-file line-% change for files present in both, worst drop
    /// first: `(path, before_percent, after_percent)`.
    pub file_changes: Vec<(String, f64, f64)>,
    /// Files only in the after report.
    pub added_files: Vec<String>,
    /// Files only in the before report.
    pub removed_files: Vec<String>,
}

impl CoverageDelta {
    /// Total percentage-point change (positive = improved).
    pub fn percent_delta(&self) -> f64 {
        self.after_percent - self.before_percent
    }

    /// One-line summary, e.g. `coverage 71.2% -> 74.0% (+2.8 pts)`.
    pub fn summary_line(&self) -> String {
        format!(
            "coverage {:.1}% -> {:.1}% ({:+.1} pts)",
            self.before_percent,
            self.after_percent,
            self.percent_delta()
        )
    }
}

/// Compare two reports (e.g. before/after a test run).
pub fn compare_reports(before: &CoverageReport, after: &CoverageReport) -> CoverageDelta {
    let mut file_changes: Vec<(String, f64, f64)> = Vec::new();
    let mut added_files: Vec<String> = Vec::new();
    for file in &after.files {
        match before.file(&file.path) {
            Some(previous) => {
                let (before_pct, after_pct) = (previous.line_percent(), file.line_percent());
                if (before_pct - after_pct).abs() > f64::EPSILON {
                    file_changes.push((file.path.clone(), before_pct, after_pct));
                }
            }
            None => added_files.push(file.path.clone()),
        }
    }
    let removed_files: Vec<String> = before
        .files
        .iter()
        .filter(|file| after.file(&file.path).is_none())
        .map(|file| file.path.clone())
        .collect();
    file_changes.sort_by(|a, b| {
        (a.2 - a.1)
            .partial_cmp(&(b.2 - b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    CoverageDelta {
        before_percent: before.summary().line_percent(),
        after_percent: after.summary().line_percent(),
        file_changes,
        added_files,
        removed_files,
    }
}

/// Which report format a text blob is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageFormat {
    /// LCOV tracefile (`SF:`/`DA:` records).
    Lcov,
    /// Cobertura XML (`<coverage>` with `<class filename=...>`).
    Cobertura,
    /// Neither recognized.
    Unknown,
}

/// Sniff the report format from its content.
pub fn detect_format(text: &str) -> CoverageFormat {
    let mut head_end = text.len().min(4096);
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let head = &text[..head_end];
    if head.contains("<coverage") || head.contains("cobertura") {
        return CoverageFormat::Cobertura;
    }
    for line in text.lines().take(50) {
        let line = line.trim();
        if line.starts_with("SF:") || line.starts_with("TN:") || line.starts_with("DA:") {
            return CoverageFormat::Lcov;
        }
        if line.starts_with('<') {
            return CoverageFormat::Cobertura;
        }
    }
    CoverageFormat::Unknown
}

/// Why a coverage report could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverageError {
    /// Format not recognized by [`detect_format`].
    UnknownFormat,
    /// Recognized format but no file records were found.
    NoRecords(CoverageFormat),
}

impl fmt::Display for CoverageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoverageError::UnknownFormat => write!(f, "unrecognized coverage report format"),
            CoverageError::NoRecords(format) => {
                write!(f, "no file records in {format:?} coverage report")
            }
        }
    }
}

impl std::error::Error for CoverageError {}

/// Parse a coverage report in either supported format (auto-detected).
pub fn parse_coverage(text: &str) -> Result<CoverageReport, CoverageError> {
    let format = detect_format(text);
    let report = match format {
        CoverageFormat::Lcov => parse_lcov(text),
        CoverageFormat::Cobertura => parse_cobertura(text),
        CoverageFormat::Unknown => return Err(CoverageError::UnknownFormat),
    };
    if report.files.is_empty() {
        return Err(CoverageError::NoRecords(format));
    }
    Ok(report)
}

/// Parse an LCOV tracefile.
///
/// Handles `SF`, `DA` (with optional checksum), `BRDA` (`-` = not
/// evaluated), `FN`/`FNDA`, and ignores `LF`/`LH`/`BRF`/`BRH`/`FNF`/`FNH`
/// summary counters (totals are recomputed from the detail records, so a
/// stale summary cannot lie). Malformed records are skipped; a repeated
/// `SF` for the same path merges into the first record.
pub fn parse_lcov(text: &str) -> CoverageReport {
    let mut report = CoverageReport::new();
    let mut current: Option<FileCoverage> = None;

    let mut flush = |report: &mut CoverageReport, current: &mut Option<FileCoverage>| {
        if let Some(file) = current.take() {
            match report
                .files
                .iter_mut()
                .find(|existing| existing.path == file.path)
            {
                Some(existing) => existing.merge(&file),
                None => report.files.push(file),
            }
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "end_of_record" {
            flush(&mut report, &mut current);
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key {
            "SF" => {
                flush(&mut report, &mut current);
                current = Some(FileCoverage::new(value.trim()));
            }
            "DA" => {
                if let Some(file) = current.as_mut() {
                    let mut parts = value.split(',');
                    let line_no = parts
                        .next()
                        .and_then(|part| part.trim().parse::<u32>().ok());
                    let hits = parts
                        .next()
                        .and_then(|part| part.trim().parse::<u64>().ok());
                    if let (Some(line_no), Some(hits)) = (line_no, hits) {
                        let checksum = parts
                            .next()
                            .map(str::trim)
                            .filter(|part| !part.is_empty())
                            .map(str::to_string);
                        file.add_line(line_no, hits, checksum);
                    }
                }
            }
            "BRDA" => {
                if let Some(file) = current.as_mut() {
                    let parts: Vec<&str> = value.split(',').collect();
                    if parts.len() >= 4 {
                        let parsed = (
                            parts[0].trim().parse::<u32>(),
                            parts[1].trim().parse::<u32>(),
                            parts[2].trim().parse::<u32>(),
                        );
                        if let (Ok(line_no), Ok(block), Ok(branch)) = parsed {
                            let taken = parts[3].trim();
                            file.branches.push(BranchCoverage {
                                line: line_no,
                                block,
                                branch,
                                taken: if taken == "-" {
                                    None
                                } else {
                                    taken.parse::<u64>().ok()
                                },
                            });
                        }
                    }
                }
            }
            "FN" => {
                if let Some(file) = current.as_mut() {
                    // FN:<start line>,<name> — name may contain commas.
                    if let Some((start, name)) = value.split_once(',') {
                        let name = name.trim().to_string();
                        if !name.is_empty() {
                            file.functions.push(FunctionCoverage {
                                name,
                                start_line: start.trim().parse::<u32>().ok(),
                                hits: 0,
                            });
                        }
                    }
                }
            }
            "FNDA" => {
                if let Some(file) = current.as_mut() {
                    // FNDA:<hits>,<name>
                    if let Some((hits, name)) = value.split_once(',') {
                        if let Ok(hits) = hits.trim().parse::<u64>() {
                            let name = name.trim();
                            match file
                                .functions
                                .iter_mut()
                                .find(|function| function.name == name)
                            {
                                Some(function) => {
                                    function.hits = function.hits.saturating_add(hits)
                                }
                                None => file.functions.push(FunctionCoverage {
                                    name: name.to_string(),
                                    start_line: None,
                                    hits,
                                }),
                            }
                        }
                    }
                }
            }
            // TN, LF, LH, BRF, BRH, FNF, FNH, VER, ... : summaries and
            // metadata we recompute or do not need.
            _ => {}
        }
    }
    flush(&mut report, &mut current);
    report
}

/// Parse a Cobertura XML report (hand-scanned, no XML crate).
///
/// Reads `<class filename="...">` records: class-level `<line number=
/// hits=>` entries become line coverage, `condition-coverage="50% (1/2)"`
/// becomes branch records, and `<method name=>` entries become function
/// records (hits from the method's first line). XML entities in attribute
/// values are decoded. Classes sharing a filename merge.
pub fn parse_cobertura(text: &str) -> CoverageReport {
    let mut report = CoverageReport::new();
    let mut current: Option<FileCoverage> = None;
    let mut current_method: Option<FunctionCoverage> = None;
    let mut method_line_seen = false;

    let mut rest = text;
    while let Some(tag_start) = rest.find('<') {
        let after = &rest[tag_start + 1..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let tag = &after[..tag_end];
        rest = &after[tag_end + 1..];

        let tag = tag.trim();
        if tag.starts_with('?') || tag.starts_with('!') {
            continue; // XML declaration, DOCTYPE, comments (approx.)
        }
        let closing = tag.starts_with('/');
        let tag_body = tag.trim_start_matches('/').trim_end_matches('/').trim();
        let (name, attrs) = parse_tag(tag_body);

        match (name.as_str(), closing) {
            ("class", false) => {
                if let Some(file) = current.take() {
                    push_or_merge(&mut report, file);
                }
                let filename = attr(&attrs, "filename").unwrap_or_default();
                current = Some(FileCoverage::new(filename));
                current_method = None;
            }
            ("class", true) => {
                if let Some(file) = current.take() {
                    push_or_merge(&mut report, file);
                }
                current_method = None;
            }
            ("method", false) => {
                let method_name = attr(&attrs, "name").unwrap_or_default();
                current_method = Some(FunctionCoverage {
                    name: method_name,
                    start_line: None,
                    hits: 0,
                });
                method_line_seen = false;
            }
            ("method", true) => {
                if let (Some(file), Some(method)) = (current.as_mut(), current_method.take()) {
                    if !method.name.is_empty() {
                        file.functions.push(method);
                    }
                }
            }
            ("line", false) => {
                let line_no = attr(&attrs, "number").and_then(|value| value.parse::<u32>().ok());
                let hits = attr(&attrs, "hits").and_then(|value| value.parse::<u64>().ok());
                let (Some(line_no), Some(hits)) = (line_no, hits) else {
                    continue;
                };
                if let Some(method) = current_method.as_mut() {
                    if !method_line_seen {
                        method.start_line = Some(line_no);
                        method.hits = hits;
                        method_line_seen = true;
                    }
                    continue;
                }
                if let Some(file) = current.as_mut() {
                    file.add_line(line_no, hits, None);
                    if let Some(condition) = attr(&attrs, "condition-coverage") {
                        if let Some((taken, total)) = parse_condition_coverage(&condition) {
                            for branch in 0..total {
                                file.branches.push(BranchCoverage {
                                    line: line_no,
                                    block: 0,
                                    branch,
                                    taken: Some(if branch < taken { 1 } else { 0 }),
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(file) = current.take() {
        push_or_merge(&mut report, file);
    }
    report
}

/// Insert a file record, merging into an existing same-path record.
fn push_or_merge(report: &mut CoverageReport, file: FileCoverage) {
    if file.path.is_empty() {
        return;
    }
    match report
        .files
        .iter_mut()
        .find(|existing| existing.path == file.path)
    {
        Some(existing) => existing.merge(&file),
        None => report.files.push(file),
    }
}

/// Parse `50% (1/2)` condition-coverage into `(taken, total)`.
fn parse_condition_coverage(value: &str) -> Option<(u32, u32)> {
    let open = value.find('(')?;
    let close = value.find(')')?;
    if close <= open {
        return None;
    }
    let (taken, total) = value[open + 1..close].split_once('/')?;
    Some((taken.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// Split a tag body into its name and `(attribute, value)` pairs.
/// Attribute values may be single- or double-quoted; entities decoded.
fn parse_tag(body: &str) -> (String, Vec<(String, String)>) {
    let mut name_end = body.len();
    for (index, ch) in body.char_indices() {
        if ch.is_whitespace() {
            name_end = index;
            break;
        }
    }
    let name = body[..name_end].to_string();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let bytes = body.as_bytes();
    let mut index = name_end;
    while index < bytes.len() {
        // Skip whitespace and stray slashes.
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let attr_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'/'
        {
            index += 1;
        }
        let attr_name = &body[attr_start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut attr_value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                attr_value = decode_entities(&body[value_start..index]);
                index = (index + 1).min(bytes.len());
            } else {
                let value_start = index;
                while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                attr_value = decode_entities(&body[value_start..index]);
            }
        }
        if !attr_name.is_empty() {
            attrs.push((attr_name.to_string(), attr_value));
        }
    }
    (name, attrs)
}

/// Look up an attribute value by name.
fn attr(attrs: &[(String, String)], name: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

/// Decode the five predefined XML entities plus numeric references.
fn decode_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let Some(semi) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(ch) => out.push(ch),
            None => out.push_str(&tail[..=semi]),
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LCOV: &str = "\
TN:
SF:src/main.rs
FN:3,main
FN:10,helper
FNDA:5,main
FNDA:0,helper
DA:3,5
DA:4,5
DA:5,0
DA:6,0
DA:7,0
DA:10,0
BRDA:4,0,0,5
BRDA:4,0,1,-
LF:6
LH:2
end_of_record
SF:src/lib.rs
DA:1,10,abc123
DA:2,10
LF:2
LH:2
end_of_record
";

    const COBERTURA: &str = r#"<?xml version="1.0" ?>
<coverage version="7.0" line-rate="0.75">
  <packages><package name="src"><classes>
    <class name="main" filename="src/main.rs" line-rate="0.5">
      <methods>
        <method name="main" signature="()" line-rate="1">
          <lines><line number="3" hits="5"/></lines>
        </method>
        <method name="helper" signature="()" line-rate="0">
          <lines><line number="10" hits="0"/></lines>
        </method>
      </methods>
      <lines>
        <line number="3" hits="5"/>
        <line number="4" hits="5" branch="true" condition-coverage="50% (1/2)"/>
        <line number="5" hits="0"/>
        <line number="10" hits="0"/>
      </lines>
    </class>
    <class name="util" filename="src/a&amp;b.rs" line-rate="1">
      <methods/>
      <lines><line number="1" hits="2"/></lines>
    </class>
  </classes></package></packages>
</coverage>"#;

    #[test]
    fn parses_lcov_detail_records() {
        let report = parse_lcov(LCOV);
        assert_eq!(report.files.len(), 2);
        let main = report.file("src/main.rs").unwrap();
        assert_eq!(main.lines_found(), 6);
        assert_eq!(main.lines_hit(), 2);
        assert_eq!(main.uncovered_lines(), vec![5, 6, 7, 10]);
        assert_eq!(
            main.uncovered_ranges(),
            vec![
                LineRange { start: 5, end: 7 },
                LineRange { start: 10, end: 10 }
            ]
        );
        assert_eq!(main.functions.len(), 2);
        assert_eq!(main.uncovered_functions()[0].name, "helper");
        assert_eq!(main.branches.len(), 2);
        assert_eq!(main.branches[1].taken, None);
        let lib = report.file("src/lib.rs").unwrap();
        assert_eq!(lib.line_percent(), 100.0);
        assert_eq!(lib.lines[&1].checksum.as_deref(), Some("abc123"));
    }

    #[test]
    fn gutter_marks_flag_partial_branches() {
        let report = parse_lcov(LCOV);
        let marks = report.gutter_marks("src/main.rs");
        assert_eq!(marks[&3], GutterMark::Covered);
        assert_eq!(marks[&4], GutterMark::PartialBranch);
        assert_eq!(marks[&5], GutterMark::Uncovered);
        assert!(report.gutter_marks("missing.rs").is_empty());
    }

    #[test]
    fn parses_cobertura_classes_methods_and_branches() {
        let report = parse_cobertura(COBERTURA);
        assert_eq!(report.files.len(), 2);
        let main = report.file("src/main.rs").unwrap();
        assert_eq!(main.lines_found(), 4);
        assert_eq!(main.lines_hit(), 2);
        assert_eq!(main.branches.len(), 2);
        assert_eq!(main.branch_percent(), 50.0);
        assert_eq!(main.functions.len(), 2);
        assert_eq!(main.functions[0].hits, 5);
        assert_eq!(main.functions[1].start_line, Some(10));
        assert!(report.file("src/a&b.rs").is_some());
    }

    #[test]
    fn detects_format_and_dispatches() {
        assert_eq!(detect_format(LCOV), CoverageFormat::Lcov);
        assert_eq!(detect_format(COBERTURA), CoverageFormat::Cobertura);
        assert_eq!(detect_format("hello"), CoverageFormat::Unknown);
        assert!(parse_coverage(LCOV).is_ok());
        assert!(matches!(
            parse_coverage("hello"),
            Err(CoverageError::UnknownFormat)
        ));
    }

    #[test]
    fn summary_worst_and_render() {
        let report = parse_lcov(LCOV);
        let summary = report.summary();
        assert_eq!(summary.lines_found, 8);
        assert_eq!(summary.lines_hit, 4);
        assert_eq!(summary.line_percent(), 50.0);
        assert!(!report.meets_threshold(80.0));
        assert_eq!(report.worst_files(1)[0].path, "src/main.rs");
        assert_eq!(report.files_below(90.0).len(), 1);
        let rows = report.render_rows(CoverageSort::WorstFirst);
        assert_eq!(rows[0].uncovered, "5-7, 10");
        assert!(rows[0].render_line(10).contains("src/main.rs"));
        assert!(report.render_text(10).contains("50.0% lines (4/8)"));
    }

    #[test]
    fn merge_sums_hits() {
        let first = parse_lcov(LCOV);
        let second = parse_lcov(
            "SF:src/main.rs\nDA:5,3\nDA:6,0\nFNDA:2,helper\nend_of_record\n\
             SF:src/new.rs\nDA:1,1\nend_of_record\n",
        );
        let merged = first.merge(&second);
        let main = merged.file("src/main.rs").unwrap();
        assert!(main.lines[&5].is_covered());
        assert!(!main.lines[&6].is_covered());
        assert!(
            main.functions
                .iter()
                .find(|function| function.name == "helper")
                .unwrap()
                .is_covered()
        );
        assert!(merged.file("src/new.rs").is_some());
    }

    #[test]
    fn compare_reports_delta() {
        let before = parse_lcov(LCOV);
        let after = parse_lcov(
            "SF:src/main.rs\nDA:3,5\nDA:4,5\nDA:5,1\nDA:6,1\nDA:7,1\nDA:10,1\nend_of_record\n",
        );
        let delta = compare_reports(&before, &after);
        assert!(delta.percent_delta() > 0.0);
        assert_eq!(delta.removed_files, vec!["src/lib.rs".to_string()]);
        assert!(delta.summary_line().contains("->"));
    }

    #[test]
    fn malformed_records_are_skipped() {
        let report = parse_lcov("SF:x.rs\nDA:banana\nDA:1,2\nBRDA:bad\nend_of_record\n");
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].lines_found(), 1);
        assert!(parse_cobertura("<coverage><class").files.is_empty());
    }

    #[test]
    fn gutter_paint_rows_visible_range_and_codes() {
        let report = parse_lcov(LCOV);
        let rows = report.gutter_paint_rows("src/main.rs", 4, 5);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].mark, GutterMark::PartialBranch);
        assert_eq!(rows[0].paint_code, 3);
        assert_eq!(rows[0].color_role, "warning");
        assert_eq!(rows[1].mark, GutterMark::Uncovered);
        assert_eq!(rows[1].paint_code, 2);
        assert_eq!(rows[1].color_role, "error");
        assert!(report.gutter_paint_rows("src/main.rs", 5, 4).is_empty());
        assert!(report.gutter_paint_rows("missing.rs", 1, 99).is_empty());
        let file = report.file("src/main.rs").unwrap();
        assert_eq!(file.mark_for_line(3), Some(GutterMark::Covered));
        assert_eq!(file.mark_for_line(999), None);
        // Cobertura parses into the same paint model.
        let cob = parse_cobertura(COBERTURA);
        assert!(!cob.files.is_empty());
        assert!(
            cob.files
                .iter()
                .any(|f| !f.gutter_paint_rows(1, 10_000).is_empty())
        );
    }
}
