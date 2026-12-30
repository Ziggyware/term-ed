//! AV-11 — Workspace Prognostics (the digital twin looks ahead).
//!
//! A twin of the workspace is maintained from edit history: recency-
//! weighted churn says which files are *hot*, co-change pairs say
//! which files travel together, and failing-test adjacency says where
//! breakage is likely to surface. The forecast is a watchlist —
//! pre-warm the index and language server for hot files, warn before
//! touching a file whose usual partner is also hot — issued *before*
//! anyone asks.
//!
//! This is **not** query planning: nothing here answers a question.
//! It predicts the next few questions and prepares for them.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct FileEvent {
    pub path: String,
    pub day: u64,
    pub edits: u32,
    pub failed_tests: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CoChange {
    pub a: String,
    pub b: String,
    pub times: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    pub path: String,
    /// Recency-weighted edit mass (7-day half-life).
    pub hotness: f32,
    /// Hotness amplified by hot partners and failing tests.
    pub risk: f32,
    pub reasons: Vec<String>,
}

fn recency_weight(age_days: u64) -> f32 {
    0.5f32.powf(age_days as f32 / 7.0)
}

/// Forecast the `limit` most pressing files as of `today`.
pub fn forecast(
    events: &[FileEvent],
    co_changes: &[CoChange],
    today: u64,
    limit: usize,
) -> Vec<Forecast> {
    let mut hotness: BTreeMap<String, f32> = BTreeMap::new();
    let mut failures: BTreeMap<String, f32> = BTreeMap::new();
    let mut last_day: BTreeMap<String, u64> = BTreeMap::new();
    for event in events {
        let weight = recency_weight(today.saturating_sub(event.day));
        *hotness.entry(event.path.clone()).or_insert(0.0) += event.edits as f32 * weight;
        *failures.entry(event.path.clone()).or_insert(0.0) += event.failed_tests as f32 * weight;
        let entry = last_day.entry(event.path.clone()).or_insert(0);
        *entry = (*entry).max(event.day);
    }

    let mut out: Vec<Forecast> = Vec::new();
    for (path, hot) in &hotness {
        let mut risk = *hot;
        let mut partner_pressure = 0.0f32;
        for pair in co_changes {
            let partner = if &pair.a == path {
                Some(&pair.b)
            } else if &pair.b == path {
                Some(&pair.a)
            } else {
                None
            };
            if let Some(partner) = partner
                && let Some(partner_hot) = hotness.get(partner)
            {
                partner_pressure += (*partner_hot * pair.times as f32).min(50.0) * 0.02;
            }
        }
        let failed = failures.get(path).copied().unwrap_or(0.0);
        risk += partner_pressure + failed * 2.0;

        let mut reasons = Vec::new();
        let age = today.saturating_sub(last_day.get(path).copied().unwrap_or(today));
        if age == 0 {
            reasons.push("edited today".to_string());
        } else if age == 1 {
            reasons.push("edited yesterday".to_string());
        } else {
            reasons.push(format!("last edited {age}d ago"));
        }
        if partner_pressure > 0.5 {
            reasons.push("co-changes with other hot files".to_string());
        }
        if failed > 0.0 {
            reasons.push("failing tests nearby".to_string());
        }

        out.push(Forecast {
            path: path.clone(),
            hotness: *hot,
            risk,
            reasons,
        });
    }
    out.sort_by(|a, b| {
        b.risk
            .partial_cmp(&a.risk)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.hotness
                    .partial_cmp(&a.hotness)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.path.cmp(&b.path))
    });
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(path: &str, day: u64, edits: u32, failed_tests: u32) -> FileEvent {
        FileEvent {
            path: path.into(),
            day,
            edits,
            failed_tests,
        }
    }

    #[test]
    fn recent_edits_outweigh_old_edits() {
        let events = vec![event("old.rs", 0, 10, 0), event("hot.rs", 100, 10, 0)];
        let forecasts = forecast(&events, &[], 100, 10);
        assert_eq!(forecasts[0].path, "hot.rs");
        assert_eq!(forecasts[0].reasons[0], "edited today");
    }

    #[test]
    fn hot_partners_raise_risk() {
        let events = vec![event("a.rs", 10, 4, 0), event("b.rs", 10, 4, 0)];
        let alone = forecast(&events, &[], 10, 10);
        let paired = forecast(
            &events,
            &[CoChange {
                a: "a.rs".into(),
                b: "b.rs".into(),
                times: 5,
            }],
            10,
            10,
        );
        let risk_alone = alone.iter().find(|f| f.path == "a.rs").unwrap().risk;
        let risk_paired = paired.iter().find(|f| f.path == "a.rs").unwrap().risk;
        assert!(risk_paired > risk_alone);
    }

    #[test]
    fn limit_is_respected() {
        let events = vec![
            event("a.rs", 1, 1, 0),
            event("b.rs", 1, 2, 0),
            event("c.rs", 1, 3, 0),
        ];
        assert_eq!(forecast(&events, &[], 1, 2).len(), 2);
    }
}
