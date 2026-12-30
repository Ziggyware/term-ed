//! AV-65 — Code Archaeology Excavator.
//!
//! "Why does this symbol exist, and when did anyone last care?" Given a
//! symbol's history events (introduced / modified / removed / renamed,
//! each with a logical day and a commit message), this core excavates a
//! compact biography: first and last touch, active-day count, intent
//! mix inferred from messages, and long dormancy gaps. It turns commit
//! archaeology into an answerable question instead of a `git log` scroll.
//!
//! This is **not** the causal time-travel graph (AV-02): that navigates
//! this editor's own edit sessions; this reads project history over
//! days. Intent here is a coarse message heuristic, labelled as such.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryKind {
    Introduced,
    Modified,
    Removed,
    Renamed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Feature,
    Fix,
    Refactor,
    Test,
    Docs,
    Other,
}

impl Intent {
    pub fn as_str(self) -> &'static str {
        match self {
            Intent::Feature => "feature",
            Intent::Fix => "fix",
            Intent::Refactor => "refactor",
            Intent::Test => "test",
            Intent::Docs => "docs",
            Intent::Other => "other",
        }
    }
}

/// Coarse intent guess from a commit message: fixes first, then tests
/// and docs, then refactors/new work. Deliberately simple — hosts with
/// trailer parsing can supply intent directly.
pub fn parse_intent(message: &str) -> Intent {
    let m = message.to_ascii_lowercase();
    if m.contains("fix") || m.contains("bug") || m.contains("regression") {
        Intent::Fix
    } else if m.contains("test") {
        Intent::Test
    } else if m.contains("doc") || m.contains("readme") {
        Intent::Docs
    } else if m.contains("refactor") || m.contains("cleanup") || m.contains("rename") {
        Intent::Refactor
    } else if m.contains("feat")
        || m.contains("add")
        || m.contains("introduce")
        || m.contains("new")
    {
        Intent::Feature
    } else {
        Intent::Other
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEvent {
    pub day: u64,
    pub symbol: String,
    pub kind: HistoryKind,
    pub intent: Intent,
    pub message: String,
}

impl HistoryEvent {
    pub fn new(
        day: u64,
        symbol: impl Into<String>,
        kind: HistoryKind,
        message: impl Into<String>,
    ) -> Self {
        let message = message.into();
        let intent = parse_intent(&message);
        Self {
            day,
            symbol: symbol.into(),
            kind,
            intent,
            message,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Excavation {
    pub symbol: String,
    pub first_day: Option<u64>,
    pub last_day: Option<u64>,
    pub active_days: usize,
    pub introductions: usize,
    pub removals: usize,
    pub intent_counts: BTreeMap<String, usize>,
    /// Gaps between consecutive active days longer than `gap_threshold`
    /// (see [`excavate`] — fixed at 180 logical days here).
    pub dormancy_gaps: Vec<(u64, u64)>,
    pub summary: String,
}

/// Excavate one symbol's biography from `events` (any order).
pub fn excavate(symbol: &str, events: &[HistoryEvent]) -> Excavation {
    let mut mine: Vec<&HistoryEvent> = events.iter().filter(|e| e.symbol == symbol).collect();
    mine.sort_by_key(|e| e.day);
    if mine.is_empty() {
        return Excavation {
            symbol: symbol.to_string(),
            summary: format!("{symbol} has no recorded history."),
            ..Default::default()
        };
    }
    let mut days: Vec<u64> = mine.iter().map(|e| e.day).collect();
    days.dedup();
    let mut intent_counts: BTreeMap<String, usize> = BTreeMap::new();
    for event in &mine {
        *intent_counts
            .entry(event.intent.as_str().to_string())
            .or_insert(0) += 1;
    }
    let mut gaps = Vec::new();
    for pair in days.windows(2) {
        if pair[1].saturating_sub(pair[0]) > 180 {
            gaps.push((pair[0], pair[1]));
        }
    }
    let first = days.first().copied();
    let last = days.last().copied();
    let introductions = mine
        .iter()
        .filter(|e| e.kind == HistoryKind::Introduced)
        .count();
    let removals = mine
        .iter()
        .filter(|e| e.kind == HistoryKind::Removed)
        .count();
    let summary = format!(
        "{symbol} first appeared on day {}, was touched on {} active day{}, \
         with {} introduction{} and {} removal{}.",
        first.unwrap_or_default(),
        days.len(),
        if days.len() == 1 { "" } else { "s" },
        introductions,
        if introductions == 1 { "" } else { "s" },
        removals,
        if removals == 1 { "" } else { "s" },
    );
    Excavation {
        symbol: symbol.to_string(),
        first_day: first,
        last_day: last,
        active_days: days.len(),
        introductions,
        removals,
        intent_counts,
        dormancy_gaps: gaps,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history() -> Vec<HistoryEvent> {
        vec![
            HistoryEvent::new(300, "render", HistoryKind::Modified, "fix: nil node crash"),
            HistoryEvent::new(1, "render", HistoryKind::Introduced, "feat: initial render"),
            HistoryEvent::new(
                10,
                "render",
                HistoryKind::Modified,
                "refactor: split passes",
            ),
            HistoryEvent::new(12, "parse", HistoryKind::Introduced, "add parser"),
        ]
    }

    #[test]
    fn intents_are_guessed_from_messages() {
        assert_eq!(parse_intent("fix: crash on empty input"), Intent::Fix);
        assert_eq!(parse_intent("add tests for render"), Intent::Test);
        assert_eq!(parse_intent("update docs"), Intent::Docs);
        assert_eq!(parse_intent("refactor internals"), Intent::Refactor);
        assert_eq!(parse_intent("feat: export pdf"), Intent::Feature);
        assert_eq!(parse_intent("misc"), Intent::Other);
    }

    #[test]
    fn excavation_reports_lifespan_activity_and_intent_mix() {
        let dig = excavate("render", &history());
        assert_eq!(dig.first_day, Some(1));
        assert_eq!(dig.last_day, Some(300));
        assert_eq!(dig.active_days, 3);
        assert_eq!(dig.introductions, 1);
        assert_eq!(dig.intent_counts.get("fix"), Some(&1));
        assert_eq!(dig.intent_counts.get("feature"), Some(&1));
        assert!(dig.summary.contains("first appeared on day 1"));
    }

    #[test]
    fn long_silences_become_dormancy_gaps() {
        let dig = excavate("render", &history());
        assert_eq!(dig.dormancy_gaps, vec![(10, 300)]);
    }

    #[test]
    fn unknown_symbols_say_so() {
        let dig = excavate("nope", &history());
        assert_eq!(dig.first_day, None);
        assert!(dig.summary.contains("no recorded history"));
    }
}
