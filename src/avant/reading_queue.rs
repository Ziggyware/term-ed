//! AV-55 — Reading Queue (the later list, with a metabolism).
//!
//! Tabs die at browser close; intentions shouldn't. The queue holds
//! files, URLs and books the user means to read, each with a
//! reading-time estimate and a progress fraction. `suggested_next`
//! picks by value density — priority first, then shortest remaining
//! time — while queue order stays the user's own until they promote
//! an item. `estimate_minutes` turns any text into minutes at a
//! words-per-minute rate, so saved-for-later actually gets planned.
//!
//! This is **not** the wiki-link graph (AV-49, connections between
//! notes): the queue is a runway of unread things, links are how
//! finished things connect.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QueuePriority {
    Low,
    Normal,
    High,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueueItem {
    pub id: String,
    pub title: String,
    /// Path or URL — the dedupe key.
    pub source: String,
    pub minutes: u32,
    /// 0.0..=1.0 read so far.
    pub progress: f32,
    pub priority: QueuePriority,
    pub added_day: u64,
    pub deadline_day: Option<u64>,
    pub finished: bool,
}

impl QueueItem {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        source: impl Into<String>,
        minutes: u32,
        added_day: u64,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            source: source.into(),
            minutes,
            progress: 0.0,
            priority: QueuePriority::Normal,
            added_day,
            deadline_day: None,
            finished: false,
        }
    }

    pub fn priority(mut self, priority: QueuePriority) -> Self {
        self.priority = priority;
        self
    }

    pub fn deadline(mut self, day: u64) -> Self {
        self.deadline_day = Some(day);
        self
    }

    /// Estimated minutes still unread.
    pub fn remaining_minutes(&self) -> u32 {
        if self.finished {
            return 0;
        }
        let left = self.minutes as f32 * (1.0 - self.progress.clamp(0.0, 1.0));
        left.ceil() as u32
    }
}

/// Rough reading-time estimate for `text` at `words_per_minute`
/// (0 treated as 200). Always at least one minute for non-empty text.
pub fn estimate_minutes(text: &str, words_per_minute: u32) -> u32 {
    let rate = if words_per_minute == 0 {
        200
    } else {
        words_per_minute
    };
    let words = text.split_whitespace().count() as u32;
    if words == 0 {
        0
    } else {
        words.div_ceil(rate).max(1)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReadingQueue {
    items: Vec<QueueItem>, // user order
}

impl ReadingQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&QueueItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Enqueue unless the source (trimmed) is already queued;
    /// returns the existing item's id in that case.
    pub fn enqueue(&mut self, item: QueueItem) -> String {
        let source = item.source.trim().to_string();
        if let Some(existing) = self.items.iter().find(|i| i.source.trim() == source) {
            return existing.id.clone();
        }
        let id = item.id.clone();
        self.items.push(item);
        id
    }

    pub fn set_progress(&mut self, id: &str, progress: f32) -> bool {
        match self.items.iter_mut().find(|item| item.id == id) {
            Some(item) => {
                item.progress = progress.clamp(0.0, 1.0);
                item.finished = item.progress >= 1.0;
                true
            }
            None => false,
        }
    }

    /// Move an item to the front of the queue (next up, by hand).
    pub fn promote(&mut self, id: &str) -> bool {
        match self.items.iter().position(|item| item.id == id) {
            Some(pos) => {
                let item = self.items.remove(pos);
                self.items.insert(0, item);
                true
            }
            None => false,
        }
    }

    /// Unfinished items in queue order.
    pub fn next(&self, limit: usize) -> Vec<&QueueItem> {
        self.items
            .iter()
            .filter(|item| !item.finished)
            .take(limit)
            .collect()
    }

    /// Unfinished items by value density: priority (high first),
    /// then least remaining minutes, then earliest deadline added.
    pub fn suggested(&self, limit: usize) -> Vec<&QueueItem> {
        let mut open: Vec<&QueueItem> = self.items.iter().filter(|item| !item.finished).collect();
        open.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.remaining_minutes().cmp(&b.remaining_minutes()))
                .then_with(|| a.deadline_day.cmp(&b.deadline_day))
                .then_with(|| a.added_day.cmp(&b.added_day))
                .then_with(|| a.id.cmp(&b.id))
        });
        open.truncate(limit);
        open
    }

    pub fn total_remaining_minutes(&self) -> u32 {
        self.items.iter().map(|i| i.remaining_minutes()).sum()
    }

    pub fn finished_count(&self) -> usize {
        self.items.iter().filter(|i| i.finished).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_turn_words_into_minutes() {
        let text = "word ".repeat(400);
        assert_eq!(estimate_minutes(&text, 200), 2);
        assert_eq!(estimate_minutes(&text, 0), 2); // rate 0 means the 200 wpm default
    }

    #[test]
    fn enqueue_dedupes_by_source() {
        let mut queue = ReadingQueue::new();
        let first = queue.enqueue(QueueItem::new("a", "Doc A", " docs/a.md ", 10, 1));
        let second = queue.enqueue(QueueItem::new("b", "Doc A again", "docs/a.md", 10, 2));
        assert_eq!(first, second);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn progress_finishes_and_remaining_shrinks() {
        let mut queue = ReadingQueue::new();
        queue.enqueue(QueueItem::new("x", "Long chapter", "book.md", 40, 1));
        assert!(queue.set_progress("x", 0.5));
        assert_eq!(queue.get("x").unwrap().remaining_minutes(), 20);
        assert!(queue.set_progress("x", 1.7)); // clamps to 1.0
        assert!(queue.get("x").unwrap().finished);
        assert_eq!(queue.total_remaining_minutes(), 0);
        assert_eq!(queue.finished_count(), 1);
    }

    #[test]
    fn suggested_orders_by_priority_then_shortest() {
        let mut queue = ReadingQueue::new();
        queue.enqueue(
            QueueItem::new("long-low", "Huge", "huge.md", 300, 1).priority(QueuePriority::Low),
        );
        queue.enqueue(
            QueueItem::new("short-high", "Memo", "memo.md", 5, 2).priority(QueuePriority::High),
        );
        queue.enqueue(
            QueueItem::new("mid-high", "Report", "report.md", 30, 1).priority(QueuePriority::High),
        );
        let picked = queue.suggested(3);
        let ids: Vec<&str> = picked.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["short-high", "mid-high", "long-low"]);
        // Queue order itself is untouched.
        assert_eq!(queue.next(1)[0].id, "long-low");
        assert!(queue.promote("short-high"));
        assert_eq!(queue.next(1)[0].id, "short-high");
    }

    #[test]
    fn deadlines_sort_before_later_adds() {
        let mut queue = ReadingQueue::new();
        queue.enqueue(QueueItem::new("later", "No rush", "n.md", 10, 1).deadline(30));
        queue.enqueue(QueueItem::new("soon", "Due Friday", "s.md", 10, 9).deadline(5));
        let picked = queue.suggested(2);
        assert_eq!(picked[0].id, "soon");
    }
}
