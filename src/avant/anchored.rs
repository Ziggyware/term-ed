//! AV-48 — Anchored Notes (annotations that follow the code).
//!
//! Bookmarks point at lines; notes *live* on lines. Users attach
//! margin notes to code ("why is this retry here?", "ask Ana about
//! the timeout") and then the code moves: lines inserted above push
//! the note down, deletions above pull it up, deleting the annotated
//! line orphans the note instead of silently re-pointing it at
//! unrelated code. This module is the anchor arithmetic plus the
//! notebook: edit operations adjust, orphans are explicit and
//! prunable, per-file listings stay line-ordered.
//!
//! This is **not** presence ghosts (AV-19, ephemeral people) or the
//! time-travel graph (AV-02, edit history): notes are durable user
//! annotations whose anchors are maintained under edits.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct AnchoredNote {
    pub id: String,
    pub file: String,
    /// 1-based line the note is anchored to.
    pub line: u32,
    pub text: String,
    pub orphaned: bool,
}

impl AnchoredNote {
    pub fn new(
        id: impl Into<String>,
        file: impl Into<String>,
        line: u32,
        text: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            file: file.into(),
            line: line.max(1),
            text: text.into(),
            orphaned: false,
        }
    }
}

/// An edit to a file's line numbering. `at` is 1-based: insertions
/// happen *before* line `at`; deletions remove `[at, at + count)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditOp {
    InsertLines { at: u32, count: u32 },
    DeleteLines { at: u32, count: u32 },
}

/// Adjust one note's anchor for an edit in its file.
pub fn apply_edit(note: &mut AnchoredNote, op: &EditOp) {
    if note.orphaned {
        return;
    }
    match *op {
        EditOp::InsertLines { at, count } => {
            if note.line >= at {
                note.line = note.line.saturating_add(count);
            }
        }
        EditOp::DeleteLines { at, count } => {
            let end = at.saturating_add(count); // exclusive
            if note.line >= at && note.line < end {
                note.line = at.max(1);
                note.orphaned = true;
            } else if note.line >= end {
                note.line -= count;
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct NoteBook {
    notes: BTreeMap<String, AnchoredNote>,
}

impl NoteBook {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace a note by id.
    pub fn add(&mut self, note: AnchoredNote) {
        self.notes.insert(note.id.clone(), note);
    }

    pub fn get(&self, id: &str) -> Option<&AnchoredNote> {
        self.notes.get(id)
    }

    pub fn len(&self) -> usize {
        self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Apply an edit to every note anchored in `file`.
    pub fn apply_to_file(&mut self, file: &str, op: &EditOp) {
        for note in self.notes.values_mut() {
            if note.file == file {
                apply_edit(note, op);
            }
        }
    }

    /// Notes for a file in line order (orphans last, by id).
    pub fn notes_for(&self, file: &str) -> Vec<&AnchoredNote> {
        let mut mine: Vec<&AnchoredNote> = self
            .notes
            .values()
            .filter(|note| note.file == file)
            .collect();
        mine.sort_by(|a, b| {
            a.orphaned
                .cmp(&b.orphaned)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.id.cmp(&b.id))
        });
        mine
    }

    /// Remove orphaned notes; returns how many were pruned.
    pub fn prune_orphans(&mut self) -> usize {
        let before = self.notes.len();
        self.notes.retain(|_, note| !note.orphaned);
        before - self.notes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insertions_above_push_notes_down() {
        let mut note = AnchoredNote::new("n1", "src/a.rs", 10, "watch this");
        apply_edit(&mut note, &EditOp::InsertLines { at: 3, count: 5 });
        assert_eq!(note.line, 15);
        // Insertion below the note does not move it.
        apply_edit(&mut note, &EditOp::InsertLines { at: 20, count: 2 });
        assert_eq!(note.line, 15);
    }

    #[test]
    fn deletions_above_pull_up_and_covering_deletes_orphan() {
        let mut note = AnchoredNote::new("n1", "src/a.rs", 10, "watch this");
        apply_edit(&mut note, &EditOp::DeleteLines { at: 2, count: 3 });
        assert_eq!(note.line, 7);
        // Delete covering line 7 ([6,9)): orphan, clamped to 6.
        apply_edit(&mut note, &EditOp::DeleteLines { at: 6, count: 3 });
        assert!(note.orphaned);
        assert_eq!(note.line, 6);
        // Orphans no longer move.
        apply_edit(&mut note, &EditOp::InsertLines { at: 1, count: 100 });
        assert_eq!(note.line, 6);
    }

    #[test]
    fn notebook_scopes_edits_per_file_and_prunes() {
        let mut book = NoteBook::new();
        book.add(AnchoredNote::new("a", "x.rs", 5, "in x"));
        book.add(AnchoredNote::new("b", "y.rs", 5, "in y"));
        book.apply_to_file("x.rs", &EditOp::InsertLines { at: 1, count: 2 });
        assert_eq!(book.get("a").unwrap().line, 7);
        assert_eq!(book.get("b").unwrap().line, 5);
        book.apply_to_file("y.rs", &EditOp::DeleteLines { at: 5, count: 1 });
        assert_eq!(book.prune_orphans(), 1);
        assert_eq!(book.len(), 1);
        assert_eq!(book.notes_for("x.rs").len(), 1);
    }
}
