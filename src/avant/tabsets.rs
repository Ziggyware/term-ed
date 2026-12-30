//! AV-58 — Named Tabsets (many remembered contexts, not just one).
//!
//! Session restore remembers a single "last time". Real work runs
//! in parallel contexts — a review, a bug hunt, a writing session —
//! and switching between them by reopening files from memory is
//! friction the user pays daily. A tabset snapshots the open tabs
//! (with cursor positions and pins) under a name; restoring plans
//! against what still exists on disk: missing files are reported,
//! the saved active tab is honoured when present, and `Replace`
//! mode lists what would close. The library can also diff two
//! tabsets so "what changed since the review set?" is answerable.
//!
//! This complements the built-in single-session restore: that is
//! crash recovery for one context; tabsets are deliberate,
//! named, multiple contexts.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct TabSnapshot {
    pub path: String,
    pub cursor_line: u32,
    pub cursor_col: u32,
    pub pinned: bool,
}

impl TabSnapshot {
    pub fn new(path: impl Into<String>, cursor_line: u32, cursor_col: u32) -> Self {
        Self {
            path: path.into(),
            cursor_line: cursor_line.max(1),
            cursor_col,
            pinned: false,
        }
    }

    pub fn pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tabset {
    pub name: String,
    pub tabs: Vec<TabSnapshot>,
    pub active_path: Option<String>,
    pub saved_day: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreMode {
    /// Open the set's files alongside whatever is already open.
    Merge,
    /// The set becomes the workspace; everything else closes.
    Replace,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RestorePlan {
    /// Snapshots whose files still exist, in tabset order.
    pub open: Vec<TabSnapshot>,
    /// Tabset paths that no longer exist on disk.
    pub missing: Vec<String>,
    pub active_path: Option<String>,
    /// Currently-open paths a Replace restore would close.
    pub close_others: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TabsetLibrary {
    sets: BTreeMap<String, Tabset>,
}

impl TabsetLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.sets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }

    /// Save a tabset (duplicate paths collapse to their first
    /// occurrence). Returns `true` when an existing set was replaced.
    pub fn save(
        &mut self,
        name: impl Into<String>,
        tabs: Vec<TabSnapshot>,
        active_path: Option<String>,
        saved_day: u64,
    ) -> Tabset {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let tabs: Vec<TabSnapshot> = tabs
            .into_iter()
            .filter(|tab| seen.insert(tab.path.clone()))
            .collect();
        // Keep the active marker only if it names an open tab.
        let active_path = active_path.filter(|path| tabs.iter().any(|t| &t.path == path));
        let set = Tabset {
            name: name.into(),
            tabs,
            active_path,
            saved_day,
        };
        self.sets.insert(set.name.clone(), set.clone());
        set
    }

    pub fn get(&self, name: &str) -> Option<&Tabset> {
        self.sets.get(name)
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.sets.remove(name).is_some()
    }

    pub fn names(&self) -> Vec<String> {
        self.sets.keys().cloned().collect()
    }

    /// Paths added/removed going from tabset `from` to tabset `to`
    /// (tab order preserved). `None` if either name is unknown.
    pub fn diff(&self, from: &str, to: &str) -> Option<(Vec<String>, Vec<String>)> {
        let from_set = self.sets.get(from)?;
        let to_set = self.sets.get(to)?;
        let from_paths: BTreeSet<&str> = from_set.tabs.iter().map(|t| t.path.as_str()).collect();
        let to_paths: BTreeSet<&str> = to_set.tabs.iter().map(|t| t.path.as_str()).collect();
        let added = to_set
            .tabs
            .iter()
            .map(|t| t.path.clone())
            .filter(|p| !from_paths.contains(p.as_str()))
            .collect();
        let removed = from_set
            .tabs
            .iter()
            .map(|t| t.path.clone())
            .filter(|p| !to_paths.contains(p.as_str()))
            .collect();
        Some((added, removed))
    }
}

/// Plan restoring `set`, given which files still exist and which
/// tabs are currently open.
pub fn plan_restore(
    set: &Tabset,
    existing: &[&str],
    currently_open: &[&str],
    mode: RestoreMode,
) -> RestorePlan {
    let existing: BTreeSet<&str> = existing.iter().copied().collect();
    let mut open: Vec<TabSnapshot> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for tab in &set.tabs {
        if existing.contains(tab.path.as_str()) {
            open.push(tab.clone());
        } else {
            missing.push(tab.path.clone());
        }
    }
    let active_path = match &set.active_path {
        Some(path) if open.iter().any(|t| &t.path == path) => Some(path.clone()),
        _ => open.first().map(|t| t.path.clone()),
    };
    let close_others = match mode {
        RestoreMode::Merge => Vec::new(),
        RestoreMode::Replace => {
            let in_set: BTreeSet<&str> = set.tabs.iter().map(|t| t.path.as_str()).collect();
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            currently_open
                .iter()
                .copied()
                .filter(|path| !in_set.contains(path) && seen.insert(path))
                .map(str::to_string)
                .collect()
        }
    };
    RestorePlan {
        open,
        missing,
        active_path,
        close_others,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review_set() -> Tabset {
        Tabset {
            name: "review".to_string(),
            tabs: vec![
                TabSnapshot::new("src/a.rs", 10, 4),
                TabSnapshot::new("src/b.rs", 1, 0),
                TabSnapshot::new("gone.rs", 3, 0),
            ],
            active_path: Some("src/b.rs".to_string()),
            saved_day: 7,
        }
    }

    #[test]
    fn save_dedupes_paths_and_validates_active() {
        let mut library = TabsetLibrary::new();
        let set = library.save(
            "ctx",
            vec![
                TabSnapshot::new("a.rs", 1, 0),
                TabSnapshot::new("a.rs", 9, 9),
                TabSnapshot::new("b.rs", 2, 0),
            ],
            Some("nope.rs".to_string()),
            3,
        );
        assert_eq!(set.tabs.len(), 2);
        assert_eq!(set.tabs[0].cursor_line, 1); // first occurrence wins
        assert_eq!(set.active_path, None);
        assert_eq!(library.names(), vec!["ctx".to_string()]);
        assert!(library.remove("ctx"));
        assert!(library.is_empty());
    }

    #[test]
    fn merge_restore_reports_missing_and_keeps_active() {
        let set = review_set();
        let plan = plan_restore(
            &set,
            &["src/a.rs", "src/b.rs"],
            &["src/a.rs", "scratch.txt"],
            RestoreMode::Merge,
        );
        let opened: Vec<&str> = plan.open.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(opened, vec!["src/a.rs", "src/b.rs"]);
        assert_eq!(plan.missing, vec!["gone.rs".to_string()]);
        assert_eq!(plan.active_path.as_deref(), Some("src/b.rs"));
        assert!(plan.close_others.is_empty());
    }

    #[test]
    fn replace_restore_lists_what_would_close() {
        let set = review_set();
        let plan = plan_restore(
            &set,
            &["src/a.rs", "src/b.rs", "gone.rs"],
            &["src/a.rs", "scratch.txt", "notes.md"],
            RestoreMode::Replace,
        );
        assert_eq!(
            plan.close_others,
            vec!["scratch.txt".to_string(), "notes.md".to_string()]
        );
    }

    #[test]
    fn active_falls_back_to_the_first_surviving_tab() {
        let mut set = review_set();
        set.active_path = Some("gone.rs".to_string());
        let plan = plan_restore(&set, &["src/b.rs"], &[], RestoreMode::Merge);
        assert_eq!(plan.active_path.as_deref(), Some("src/b.rs"));
    }

    #[test]
    fn diff_reports_added_and_removed_paths() {
        let mut library = TabsetLibrary::new();
        library.save(
            "before",
            vec![
                TabSnapshot::new("a.rs", 1, 0),
                TabSnapshot::new("b.rs", 1, 0),
            ],
            None,
            1,
        );
        library.save(
            "after",
            vec![
                TabSnapshot::new("b.rs", 1, 0),
                TabSnapshot::new("c.rs", 1, 0),
            ],
            None,
            2,
        );
        let (added, removed) = library.diff("before", "after").unwrap();
        assert_eq!(added, vec!["c.rs".to_string()]);
        assert_eq!(removed, vec!["a.rs".to_string()]);
        assert!(library.diff("before", "missing").is_none());
    }
}
