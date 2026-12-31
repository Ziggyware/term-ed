//! Performance profiler: named timing samples with percentile summaries.
//!
//! Shared-core subsystem: editor operations record millisecond samples
//! here once, and both the TUI and the desktop surface render the same
//! [`PerfTracker::report`] / [`PerfSummary`] view-model. std-only.

use std::collections::HashMap;

/// Maximum samples retained per name; older samples are dropped (ring).
pub const MAX_SAMPLES_PER_NAME: usize = 512;

/// Records named duration samples (milliseconds) and summarizes them.
#[derive(Debug, Default)]
pub struct PerfTracker {
    samples: HashMap<String, Vec<f64>>,
    order: Vec<String>,
}

/// Percentile summary for one tracked operation. All times in ms.
#[derive(Debug, Clone, PartialEq)]
pub struct PerfSummary {
    pub name: String,
    pub count: usize,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
}

impl PerfSummary {
    /// One aligned line: `name  count  mean  p50  p95  max` (ms, 2dp).
    pub fn line(&self) -> String {
        format!(
            "{:<24} {:>6} {:>10.2} {:>10.2} {:>10.2} {:>10.2}",
            self.name, self.count, self.mean, self.p50, self.p95, self.max
        )
    }
}

impl PerfTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one sample. Negative and NaN values are ignored. Each name
    /// keeps at most [`MAX_SAMPLES_PER_NAME`] samples, oldest dropped.
    pub fn record(&mut self, name: &str, ms: f64) {
        if ms.is_nan() || ms < 0.0 {
            return;
        }
        if !self.samples.contains_key(name) {
            self.order.push(name.to_string());
        }
        let entry = self.samples.entry(name.to_string()).or_default();
        entry.push(ms);
        if entry.len() > MAX_SAMPLES_PER_NAME {
            let excess = entry.len() - MAX_SAMPLES_PER_NAME;
            entry.drain(..excess);
        }
    }

    /// Summary for one name, or `None` if it has no samples.
    pub fn summary(&self, name: &str) -> Option<PerfSummary> {
        let values = self.samples.get(name)?;
        if values.is_empty() {
            return None;
        }
        Some(summarize(name, values))
    }

    /// The `limit` slowest operations by p95, descending.
    pub fn slowest(&self, limit: usize) -> Vec<PerfSummary> {
        let mut all: Vec<PerfSummary> = self
            .order
            .iter()
            .filter_map(|name| self.summary(name))
            .collect();
        all.sort_by(|a, b| {
            b.p95
                .partial_cmp(&a.p95)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        all.truncate(limit);
        all
    }

    /// Tracked names in first-recorded order.
    pub fn names(&self) -> Vec<String> {
        self.order.clone()
    }

    /// Total retained samples across all names.
    pub fn total_samples(&self) -> usize {
        self.samples.values().map(|v| v.len()).sum()
    }

    /// Drop all samples and names.
    pub fn clear(&mut self) {
        self.samples.clear();
        self.order.clear();
    }

    /// Aligned multi-line report, slowest (p95) first:
    /// header row plus one [`PerfSummary::line`] per name.
    /// With no samples, a single `no samples yet` line.
    pub fn report(&self) -> String {
        if self.total_samples() == 0 {
            return "no samples yet".to_string();
        }
        let mut lines = vec![format!(
            "{:<24} {:>6} {:>10} {:>10} {:>10} {:>10}",
            "name", "count", "mean", "p50", "p95", "max"
        )];
        lines.extend(self.slowest(usize::MAX).iter().map(|s| s.line()));
        lines.join("\n")
    }
}

fn summarize(name: &str, values: &[f64]) -> PerfSummary {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let count = sorted.len();
    let sum: f64 = sorted.iter().sum();
    PerfSummary {
        name: name.to_string(),
        count,
        min: sorted[0],
        max: sorted[count - 1],
        mean: sum / count as f64,
        p50: percentile(&sorted, 50.0),
        p95: percentile(&sorted, 95.0),
    }
}

/// Nearest-rank percentile on an ascending-sorted, non-empty slice:
/// rank = ceil(p/100 * n), clamped to `[1, n]`.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    let rank = ((p / 100.0) * n as f64).ceil() as usize;
    sorted[rank.clamp(1, n) - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker_with(name: &str, values: &[f64]) -> PerfTracker {
        let mut t = PerfTracker::default();
        for &v in values {
            t.record(name, v);
        }
        t
    }

    #[test]
    fn empty_tracker() {
        let t = PerfTracker::default();
        assert_eq!(t.total_samples(), 0);
        assert!(t.names().is_empty());
        assert!(t.summary("nope").is_none());
        assert!(t.slowest(5).is_empty());
        assert_eq!(t.report(), "no samples yet");
    }

    #[test]
    fn record_and_summary_basic() {
        let t = tracker_with("render", &[10.0, 20.0, 30.0]);
        let s = t.summary("render").unwrap();
        assert_eq!(s.name, "render");
        assert_eq!(s.count, 3);
        assert_eq!(s.min, 10.0);
        assert_eq!(s.max, 30.0);
        assert_eq!(s.mean, 20.0);
        assert_eq!(t.total_samples(), 3);
    }

    #[test]
    fn ignores_negative_and_nan() {
        let mut t = PerfTracker::default();
        t.record("x", -1.0);
        t.record("x", f64::NAN);
        assert_eq!(t.total_samples(), 0);
        assert!(t.names().is_empty());
        t.record("x", 0.0);
        assert_eq!(t.total_samples(), 1);
    }

    #[test]
    fn ring_cap_drops_oldest() {
        let mut t = PerfTracker::default();
        for i in 0..(MAX_SAMPLES_PER_NAME + 100) {
            t.record("op", i as f64);
        }
        let s = t.summary("op").unwrap();
        assert_eq!(s.count, MAX_SAMPLES_PER_NAME);
        assert_eq!(s.min, 100.0);
        assert_eq!(s.max, (MAX_SAMPLES_PER_NAME + 99) as f64);
    }

    #[test]
    fn percentiles_nearest_rank() {
        // 1..=100: p50 = 50th value, p95 = 95th value.
        let values: Vec<f64> = (1..=100).map(|i| i as f64).collect();
        let t = tracker_with("op", &values);
        let s = t.summary("op").unwrap();
        assert_eq!(s.p50, 50.0);
        assert_eq!(s.p95, 95.0);
        assert_eq!(s.mean, 50.5);
    }

    #[test]
    fn percentile_single_sample() {
        let t = tracker_with("op", &[7.5]);
        let s = t.summary("op").unwrap();
        assert_eq!(s.p50, 7.5);
        assert_eq!(s.p95, 7.5);
        assert_eq!(s.min, s.max);
    }

    #[test]
    fn slowest_orders_by_p95_and_limits() {
        let mut t = PerfTracker::default();
        t.record("fast", 1.0);
        t.record("slow", 100.0);
        t.record("mid", 50.0);
        let names: Vec<String> = t.slowest(2).into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["slow".to_string(), "mid".to_string()]);
        assert_eq!(t.slowest(0).len(), 0);
        assert_eq!(t.slowest(99).len(), 3);
    }

    #[test]
    fn names_in_first_recorded_order() {
        let mut t = PerfTracker::default();
        t.record("b", 1.0);
        t.record("a", 1.0);
        t.record("b", 2.0);
        assert_eq!(t.names(), vec!["b".to_string(), "a".to_string()]);
        assert_eq!(t.total_samples(), 3);
    }

    #[test]
    fn clear_resets_everything() {
        let mut t = tracker_with("op", &[1.0, 2.0]);
        t.clear();
        assert_eq!(t.total_samples(), 0);
        assert!(t.names().is_empty());
        assert_eq!(t.report(), "no samples yet");
        t.record("op", 3.0);
        assert_eq!(t.summary("op").unwrap().count, 1);
    }

    #[test]
    fn report_has_header_and_rows_slowest_first() {
        let mut t = PerfTracker::default();
        t.record("fast", 1.0);
        t.record("slow", 100.0);
        let report = t.report();
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].contains("name") && lines[0].contains("p95"),
            "{report}"
        );
        assert!(lines[1].starts_with("slow"), "{report}");
        assert!(lines[2].starts_with("fast"), "{report}");
    }

    #[test]
    fn summary_line_contains_values() {
        let t = tracker_with("render", &[10.0, 20.0]);
        let line = t.summary("render").unwrap().line();
        assert!(line.starts_with("render"), "{line}");
        assert!(line.contains("15.00"), "{line}"); // mean
        assert!(line.contains("20.00"), "{line}"); // max / p95
    }

    #[test]
    fn unsorted_input_summarizes_correctly() {
        let t = tracker_with("op", &[30.0, 10.0, 20.0, 20.0]);
        let s = t.summary("op").unwrap();
        assert_eq!(s.min, 10.0);
        assert_eq!(s.max, 30.0);
        assert_eq!(s.mean, 20.0);
        assert_eq!(s.p50, 20.0);
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-296): frame-time graph + startup trace.
// ---------------------------------------------------------------------------

impl PerfTracker {
    /// Raw samples for one name, oldest first.
    pub fn samples(&self, name: &str) -> &[f64] {
        self.samples.get(name).map_or(&[], Vec::as_slice)
    }

    /// UE-296: an ASCII sparkline of the last `width` samples of `name`
    /// (block chars ▁▂▃▄▅▆▇█), scaled to the window max. Empty when no
    /// samples. Both surfaces render this identically.
    pub fn sparkline(&self, name: &str, width: usize) -> String {
        sparkline_of(self.samples(name), width)
    }

    /// UE-296: multi-line frame graph for the slowest operations: name,
    /// sparkline, p95. `budget_ms` marks rows whose p95 exceeds it.
    pub fn graph_report(&self, limit: usize, width: usize, budget_ms: f64) -> Vec<String> {
        self.slowest(limit)
            .iter()
            .map(|s| {
                let mark = if s.p95 > budget_ms {
                    " ⚠ over budget"
                } else {
                    ""
                };
                format!(
                    "{:<24} {} p95 {:>7.2}ms max {:>7.2}ms{}",
                    s.name,
                    self.sparkline(&s.name, width),
                    s.p95,
                    s.max,
                    mark
                )
            })
            .collect()
    }
}

/// Sparkline of arbitrary samples (see [`PerfTracker::sparkline`]).
pub fn sparkline_of(samples: &[f64], width: usize) -> String {
    const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if samples.is_empty() || width == 0 {
        return String::new();
    }
    let window = &samples[samples.len().saturating_sub(width)..];
    let max = window.iter().copied().fold(0.0f64, f64::max);
    window
        .iter()
        .map(|&v| {
            if max <= 0.0 {
                BLOCKS[0]
            } else {
                let idx = ((v / max) * 7.0).round() as usize;
                BLOCKS[idx.min(7)]
            }
        })
        .collect()
}

/// UE-296: startup trace — named phase marks from process start, so
/// "why is startup slow" is answerable in-editor. Phases are recorded
/// once (first mark wins); report is chronological with deltas.
#[derive(Debug, Clone)]
pub struct StartupTrace {
    start: std::time::Instant,
    marks: Vec<(String, f64)>,
}

impl Default for StartupTrace {
    fn default() -> Self {
        Self::new()
    }
}

impl StartupTrace {
    pub fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
            marks: Vec::new(),
        }
    }

    /// Record a phase completion (ms since trace start). Duplicate
    /// phase names keep the first mark.
    pub fn mark(&mut self, phase: &str) {
        if self.marks.iter().any(|(n, _)| n == phase) {
            return;
        }
        let ms = self.start.elapsed().as_secs_f64() * 1000.0;
        self.marks.push((phase.to_string(), ms));
    }

    pub fn marks(&self) -> &[(String, f64)] {
        &self.marks
    }

    pub fn total_ms(&self) -> f64 {
        self.marks.last().map_or(0.0, |(_, ms)| *ms)
    }

    /// Chronological report lines with per-phase delta + bar.
    pub fn report(&self) -> Vec<String> {
        let total = self.total_ms().max(0.001);
        let mut prev = 0.0;
        self.marks
            .iter()
            .map(|(name, ms)| {
                let delta = ms - prev;
                prev = *ms;
                let bar_len = ((delta / total) * 30.0).round() as usize;
                format!(
                    "{:<28} {:>8.2}ms  (+{:>7.2}) {}",
                    name,
                    ms,
                    delta,
                    "█".repeat(bar_len)
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests_r15 {
    use super::*;

    #[test]
    fn sparkline_scales_to_window_max() {
        assert_eq!(sparkline_of(&[0.0, 5.0, 10.0], 10), "▁▅█");
        assert_eq!(sparkline_of(&[], 10), "");
        assert_eq!(sparkline_of(&[1.0, 2.0, 3.0], 2).chars().count(), 2);
    }

    #[test]
    fn startup_trace_first_mark_wins() {
        let mut t = StartupTrace::new();
        t.mark("config");
        t.mark("config");
        t.mark("first-frame");
        assert_eq!(t.marks().len(), 2);
        assert_eq!(t.report().len(), 2);
    }
}
