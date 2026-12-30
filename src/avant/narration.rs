//! AV-64 — Diff Narration Director.
//!
//! Turns a structured change set into a timed narration script the host
//! can speak (TTS), show as captions, or paste into a walkthrough. Three
//! lengths serve three moments: Headline (one breath per file), Chapter
//! (one beat per directory), and Detail (symbols and line counts). Each
//! segment carries a speaking-time estimate at ~150 wpm so a presenter
//! or screen-reader user knows the whole script's duration up front.
//! This core emits text only; audio is the host's job.
//!
//! This is **not** sonification (AV-17): that maps structure to pitch
//! for eyes-free navigation during editing; this narrates finished
//! changes for review, handoff, and presentation.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Created,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Clone, Debug, Default)]
pub struct ChangeEvent {
    pub path: String,
    pub kind: Option<ChangeKind>,
    pub symbols_added: Vec<String>,
    pub symbols_removed: Vec<String>,
    pub lines_changed: u32,
}

impl ChangeEvent {
    pub fn new(kind: ChangeKind, path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            kind: Some(kind),
            symbols_added: Vec::new(),
            symbols_removed: Vec::new(),
            lines_changed: 0,
        }
    }

    pub fn with_symbols(mut self, added: Vec<String>, removed: Vec<String>) -> Self {
        self.symbols_added = added;
        self.symbols_removed = removed;
        self
    }

    pub fn with_lines(mut self, lines: u32) -> Self {
        self.lines_changed = lines;
        self
    }

    fn verb(&self) -> &'static str {
        match self.kind {
            Some(ChangeKind::Created) => "Created",
            Some(ChangeKind::Modified) => "Modified",
            Some(ChangeKind::Deleted) => "Deleted",
            Some(ChangeKind::Renamed) => "Renamed",
            None => "Changed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NarrationLevel {
    Headline,
    Chapter,
    Detail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NarrationSegment {
    pub text: String,
    /// Estimated speaking time in seconds at ~150 wpm (minimum 1).
    pub seconds: u64,
}

fn segment(text: String) -> NarrationSegment {
    let words = text.split_whitespace().count() as u64;
    let seconds = ((words * 60) + 149) / 150;
    NarrationSegment {
        text,
        seconds: seconds.max(1),
    }
}

fn directory_of(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) if !dir.is_empty() => dir.to_string(),
        _ => ".".to_string(),
    }
}

fn headline(event: &ChangeEvent) -> String {
    format!("{} {}.", event.verb(), event.path)
}

fn detail(event: &ChangeEvent) -> String {
    let mut text = format!("{} {}", event.verb(), event.path);
    if !event.symbols_added.is_empty() {
        text.push_str(&format!("; added {}", event.symbols_added.join(", ")));
    }
    if !event.symbols_removed.is_empty() {
        text.push_str(&format!("; removed {}", event.symbols_removed.join(", ")));
    }
    if event.lines_changed > 0 {
        text.push_str(&format!("; {} lines changed", event.lines_changed));
    }
    text.push('.');
    text
}

/// Narrate `events` at `level`. Directory groups appear in first-touch
/// order for Chapter level; other levels preserve input order.
pub fn narrate(events: &[ChangeEvent], level: NarrationLevel) -> Vec<NarrationSegment> {
    if events.is_empty() {
        return vec![segment("No changes.".to_string())];
    }
    match level {
        NarrationLevel::Headline => events.iter().map(|e| segment(headline(e))).collect(),
        NarrationLevel::Detail => events.iter().map(|e| segment(detail(e))).collect(),
        NarrationLevel::Chapter => {
            let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            let mut order: Vec<String> = Vec::new();
            for (index, event) in events.iter().enumerate() {
                let dir = directory_of(&event.path);
                if !groups.contains_key(&dir) {
                    order.push(dir.clone());
                }
                groups.entry(dir).or_default().push(index);
            }
            order
                .iter()
                .map(|dir| {
                    let members = &groups[dir];
                    let count = |kind: ChangeKind| {
                        members
                            .iter()
                            .filter(|i| events[**i].kind == Some(kind))
                            .count()
                    };
                    let mut parts: Vec<String> = Vec::new();
                    for (kind, label) in [
                        (ChangeKind::Created, "created"),
                        (ChangeKind::Modified, "modified"),
                        (ChangeKind::Deleted, "deleted"),
                        (ChangeKind::Renamed, "renamed"),
                    ] {
                        let n = count(kind);
                        if n > 0 {
                            parts.push(format!("{n} {label}"));
                        }
                    }
                    segment(format!(
                        "In {}: {} file{} changed ({}).",
                        dir,
                        members.len(),
                        if members.len() == 1 { "" } else { "s" },
                        parts.join(", ")
                    ))
                })
                .collect()
        }
    }
}

/// Total estimated speaking time for a script, in seconds.
pub fn total_seconds(segments: &[NarrationSegment]) -> u64 {
    segments.iter().map(|s| s.seconds).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<ChangeEvent> {
        vec![
            ChangeEvent::new(ChangeKind::Created, "src/new.rs")
                .with_symbols(vec!["Widget".into()], vec![])
                .with_lines(42),
            ChangeEvent::new(ChangeKind::Modified, "src/main.rs")
                .with_symbols(vec![], vec!["old_hook".into()]),
            ChangeEvent::new(ChangeKind::Deleted, "docs/old.md"),
        ]
    }

    #[test]
    fn headline_is_one_breath_per_file() {
        let script = narrate(&fixture(), NarrationLevel::Headline);
        assert_eq!(script.len(), 3);
        assert_eq!(script[0].text, "Created src/new.rs.");
        assert_eq!(script[2].text, "Deleted docs/old.md.");
    }

    #[test]
    fn detail_names_symbols_and_lines() {
        let script = narrate(&fixture(), NarrationLevel::Detail);
        assert!(script[0].text.contains("added Widget"));
        assert!(script[0].text.contains("42 lines changed"));
        assert!(script[1].text.contains("removed old_hook"));
    }

    #[test]
    fn chapter_groups_by_directory() {
        let script = narrate(&fixture(), NarrationLevel::Chapter);
        assert_eq!(script.len(), 2);
        assert!(script[0].text.starts_with("In src: 2 files"));
        assert!(script[0].text.contains("1 created"));
        assert!(script[1].text.starts_with("In docs:"));
    }

    #[test]
    fn empty_changes_still_narrate_and_time_scales_with_words() {
        let empty = narrate(&[], NarrationLevel::Detail);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].text, "No changes.");
        let long = segment("word ".repeat(300));
        assert_eq!(long.seconds, 120);
        assert!(total_seconds(&empty) >= 1);
    }
}
