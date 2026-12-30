//! AV-53 — Capture Inbox (catch the thought, triage it later).
//!
//! Ideas arrive mid-task and evaporate if they must be filed
//! perfectly on the spot. The inbox is the editor's capture tray:
//! one keystroke parks any text (selection, clipboard, typed
//! fragment); a shape heuristic offers a kind (task, snippet, link,
//! question, note) and a priority; the user triages the tray at
//! leisure — complete, snooze, or send each item to its destination.
//! Duplicate captures of still-open items collapse instead of
//! piling up. Days are host-supplied logical time.
//!
//! This is **not** the agent session scratchpad (a bounded
//! key/value memory for agent turns) and not the TODO-marker plugin
//! (which *finds* markers in code): the inbox captures the user's
//! own fleeting intent before it is lost.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CaptureKind {
    Note,
    Task,
    Snippet,
    Link,
    Question,
}

impl CaptureKind {
    pub fn label(self) -> &'static str {
        match self {
            CaptureKind::Note => "note",
            CaptureKind::Task => "task",
            CaptureKind::Snippet => "snippet",
            CaptureKind::Link => "link",
            CaptureKind::Question => "question",
        }
    }

    /// Where triage sends this kind by default.
    pub fn destination(self) -> &'static str {
        match self {
            CaptureKind::Note => "notes",
            CaptureKind::Task => "task list",
            CaptureKind::Snippet => "snippet deck",
            CaptureKind::Link => "reading queue",
            CaptureKind::Question => "ask / investigate",
        }
    }
}

/// Heuristic kind for a captured fragment (the user can override).
pub fn classify_kind(text: &str) -> CaptureKind {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
        return CaptureKind::Link;
    }
    if trimmed.contains("```")
        || trimmed.starts_with("fn ")
        || trimmed.starts_with("pub ")
        || trimmed.starts_with("let ")
        || trimmed.starts_with("class ")
        || trimmed.starts_with("import ")
        || trimmed.ends_with(';')
    {
        return CaptureKind::Snippet;
    }
    if lower.contains("todo")
        || lower.contains("fixme")
        || trimmed.starts_with("- [ ]")
        || trimmed.starts_with("[] ")
    {
        return CaptureKind::Task;
    }
    if trimmed.ends_with('?')
        || lower.starts_with("ask ")
        || lower.starts_with("why ")
        || lower.starts_with("how ")
    {
        return CaptureKind::Question;
    }
    CaptureKind::Note
}

pub fn classify_priority(text: &str) -> Priority {
    let lower = text.to_ascii_lowercase();
    if lower.contains("urgent") || lower.contains("asap") || lower.contains("!!!") {
        Priority::Urgent
    } else if lower.contains("important") || lower.contains("!!") {
        Priority::High
    } else if lower.contains("someday") || lower.contains("low priority") {
        Priority::Low
    } else {
        Priority::Normal
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub id: String,
    pub text: String,
    pub kind: CaptureKind,
    pub priority: Priority,
    pub created_day: u64,
    pub due_day: Option<u64>,
    pub snoozed_until: Option<u64>,
    pub done: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Inbox {
    items: BTreeMap<String, Capture>,
    counter: u64,
}

impl Inbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Capture> {
        self.items.get(id)
    }

    /// Park a fragment. An identical still-open capture returns its
    /// existing id with `created == false`.
    pub fn capture(&mut self, text: &str, today: u64) -> (String, bool) {
        let trimmed = text.trim();
        if let Some(existing) = self
            .items
            .values()
            .find(|item| !item.done && item.text == trimmed)
        {
            return (existing.id.clone(), false);
        }
        self.counter += 1;
        let id = format!("cap-{}", self.counter);
        let item = Capture {
            id: id.clone(),
            text: trimmed.to_string(),
            kind: classify_kind(trimmed),
            priority: classify_priority(trimmed),
            created_day: today,
            due_day: None,
            snoozed_until: None,
            done: false,
        };
        self.items.insert(id.clone(), item);
        (id, true)
    }

    pub fn complete(&mut self, id: &str) -> bool {
        match self.items.get_mut(id) {
            Some(item) => {
                item.done = true;
                true
            }
            None => false,
        }
    }

    pub fn snooze(&mut self, id: &str, until_day: u64) -> bool {
        match self.items.get_mut(id) {
            Some(item) => {
                item.snoozed_until = Some(until_day);
                true
            }
            None => false,
        }
    }

    pub fn set_due(&mut self, id: &str, due_day: Option<u64>) -> bool {
        match self.items.get_mut(id) {
            Some(item) => {
                item.due_day = due_day;
                true
            }
            None => false,
        }
    }

    /// Open, unsnoozed items in triage order: priority (high first),
    /// then earliest due day, then oldest capture, then id.
    pub fn next(&self, today: u64, limit: usize) -> Vec<&Capture> {
        let mut open: Vec<&Capture> = self
            .items
            .values()
            .filter(|item| {
                !item.done
                    && item
                        .snoozed_until
                        .map(|until| until <= today)
                        .unwrap_or(true)
            })
            .collect();
        open.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.due_day.cmp(&b.due_day))
                .then_with(|| a.created_day.cmp(&b.created_day))
                .then_with(|| a.id.cmp(&b.id))
        });
        open.truncate(limit);
        open
    }

    pub fn open_count(&self, today: u64) -> usize {
        self.next(today, usize::MAX).len()
    }

    pub fn kind_counts(&self) -> BTreeMap<CaptureKind, usize> {
        let mut counts: BTreeMap<CaptureKind, usize> = BTreeMap::new();
        for item in self.items.values() {
            if !item.done {
                *counts.entry(item.kind).or_default() += 1;
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_priorities_are_guessed_from_shape() {
        assert_eq!(classify_kind("https://example.com/a"), CaptureKind::Link);
        assert_eq!(classify_kind("TODO: ship it"), CaptureKind::Task);
        assert_eq!(classify_kind("fn go() {}"), CaptureKind::Snippet);
        assert_eq!(
            classify_kind("why is the cache cold?"),
            CaptureKind::Question
        );
        assert_eq!(classify_kind("a stray thought"), CaptureKind::Note);
        assert_eq!(classify_priority("URGENT: outage"), Priority::Urgent);
        assert_eq!(classify_priority("important cleanup"), Priority::High);
        assert_eq!(classify_priority("someday maybe"), Priority::Low);
        assert_eq!(classify_priority("ordinary"), Priority::Normal);
    }

    #[test]
    fn duplicates_collapse_while_open() {
        let mut inbox = Inbox::new();
        let (first, created) = inbox.capture("  call Ana  ", 1);
        assert!(created);
        let (second, created) = inbox.capture("call Ana", 2);
        assert!(!created);
        assert_eq!(first, second);
        assert_eq!(inbox.len(), 1);
        inbox.complete(&first);
        // After completion, capturing the same text is a new item.
        let (_, created) = inbox.capture("call Ana", 3);
        assert!(created);
        assert_eq!(inbox.len(), 2);
    }

    #[test]
    fn triage_orders_priority_then_due_and_hides_snoozes() {
        let mut inbox = Inbox::new();
        let (low, _) = inbox.capture("someday polish", 1);
        let (urgent, _) = inbox.capture("URGENT outage", 1);
        let (task, _) = inbox.capture("TODO write docs", 1);
        inbox.set_due(&task, Some(2));
        inbox.snooze(&low, 5);
        let next = inbox.next(3, 10);
        let ids: Vec<&str> = next.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec![urgent.as_str(), task.as_str()]);
        assert_eq!(inbox.open_count(3), 2);
        assert_eq!(inbox.open_count(5), 3);
        assert_eq!(inbox.kind_counts().get(&CaptureKind::Task), Some(&1));
    }
}
