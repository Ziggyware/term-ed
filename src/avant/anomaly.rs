//! AV-67 — Workspace Anomaly Sentinel.
//!
//! Dashboards drown in numbers; what matters is the day the numbers went
//! strange. This core watches a labelled metric series (build failures,
//! agent notices, edits, prompt completions…) with a robust statistic:
//! median plus median absolute deviation (MAD), scored as a modified
//! z-score. MAD keeps one wild day from inflating the yardstick the way
//! mean/stddev would. Constant series use a floor scale so a single
//! departure from a flat line still registers.
//!
//! This is a detector, not a forecaster — workspace prognostics (AV-11)
//! predicts hot files; this flags anomalous days after the fact.

#[derive(Clone, Debug, PartialEq)]
pub struct MetricPoint {
    pub day: u64,
    pub label: String,
    pub value: f64,
}

impl MetricPoint {
    pub fn new(day: u64, label: impl Into<String>, value: f64) -> Self {
        Self {
            day,
            label: label.into(),
            value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Spike,
    Drop,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Anomaly {
    pub day: u64,
    pub label: String,
    pub value: f64,
    pub median: f64,
    pub mad: f64,
    /// Signed modified z-score (positive = spike).
    pub score: f64,
    pub direction: Direction,
}

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    }
}

/// Flag points whose |modified z| reaches `threshold` (3.5 is the usual
/// recommendation). Returned strongest-first, ties by day then label.
pub fn detect(points: &[MetricPoint], threshold: f64) -> Vec<Anomaly> {
    if points.len() < 3 {
        return Vec::new();
    }
    let values: Vec<f64> = points.iter().map(|p| p.value).collect();
    let center = median(values.clone());
    let deviations: Vec<f64> = values.iter().map(|v| (v - center).abs()).collect();
    let mad = median(deviations);
    let scale = mad.max(1.0);
    let mut anomalies: Vec<Anomaly> = points
        .iter()
        .filter_map(|point| {
            let score = 0.6745 * (point.value - center) / scale;
            if score.abs() < threshold {
                return None;
            }
            Some(Anomaly {
                day: point.day,
                label: point.label.clone(),
                value: point.value,
                median: center,
                mad,
                score,
                direction: if point.value >= center {
                    Direction::Spike
                } else {
                    Direction::Drop
                },
            })
        })
        .collect();
    anomalies.sort_by(|a, b| {
        b.score
            .abs()
            .partial_cmp(&a.score.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.day.cmp(&b.day))
            .then_with(|| a.label.cmp(&b.label))
    });
    anomalies
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wild_day_is_flagged_against_the_robust_median() {
        let points: Vec<MetricPoint> = (0..10)
            .map(|day| MetricPoint::new(day, "build-failures", if day == 7 { 60.0 } else { 5.0 }))
            .collect();
        let found = detect(&points, 3.5);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].day, 7);
        assert_eq!(found[0].direction, Direction::Spike);
        assert_eq!(found[0].median, 5.0);
    }

    #[test]
    fn a_silence_day_is_flagged_as_a_drop() {
        let points: Vec<MetricPoint> = (0..8)
            .map(|day| MetricPoint::new(day, "prompts", if day == 3 { 0.0 } else { 40.0 }))
            .collect();
        let found = detect(&points, 3.5);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].direction, Direction::Drop);
    }

    #[test]
    fn steady_series_flag_nothing() {
        let points: Vec<MetricPoint> = (0..9)
            .map(|day| MetricPoint::new(day, "edits", 10.0 + (day % 3) as f64))
            .collect();
        assert!(detect(&points, 3.5).is_empty());
        assert!(detect(&points[..2], 3.5).is_empty());
    }

    #[test]
    fn threshold_controls_sensitivity() {
        let points: Vec<MetricPoint> = (0..10)
            .map(|day| MetricPoint::new(day, "notices", if day == 9 { 24.0 } else { 10.0 }))
            .collect();
        assert!(detect(&points, 20.0).is_empty());
        assert_eq!(detect(&points, 3.5).len(), 1);
    }
}
