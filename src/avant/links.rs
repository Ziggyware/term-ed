//! AV-49 — Personal Knowledge Links (`[[wiki-links]]` graph).
//!
//! Notes earn their keep when they connect. This module parses
//! `[[Target]]` and `[[Target|label]]` links out of a notebook of
//! titled notes and builds the graph: outbound links per note,
//! backlinks ("what points at this?"), broken links (targets that
//! don't exist yet — a to-write list in disguise), and orphans
//! (notes nothing acknowledges). Pure text scanning: the editor's
//! notes, scratchpads and docs become a navigable personal graph
//! with no database.
//!
//! This is **not** cross-project pollination (AV-15, moving patterns
//! between repos): links stay inside the user's own notebook.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: String,
}

impl Note {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
        }
    }
}

/// Extract link targets from a body, in first-seen order, deduplicated.
/// `[[Target|label]]` yields `Target`; unclosed `[[` is ignored.
pub fn extract_links(body: &str) -> Vec<String> {
    let mut targets: Vec<String> = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        match after.find("]]") {
            None => break,
            Some(end) => {
                let raw = &after[..end];
                let target = raw.split('|').next().unwrap_or("").trim().to_string();
                if !target.is_empty() && !targets.contains(&target) {
                    targets.push(target);
                }
                rest = &after[end + 2..];
            }
        }
    }
    targets
}

#[derive(Clone, Debug, Default)]
pub struct LinkGraph {
    /// source title -> sorted unique targets (existing or not).
    outbound: BTreeMap<String, Vec<String>>,
    /// (source, missing target) pairs, sorted.
    broken: Vec<(String, String)>,
    titles: BTreeSet<String>,
}

impl LinkGraph {
    pub fn build(notes: &[Note]) -> Self {
        let titles: BTreeSet<String> = notes.iter().map(|n| n.title.clone()).collect();
        let mut outbound: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut broken: Vec<(String, String)> = Vec::new();
        for note in notes {
            // Duplicate titles merge their outbound sets.
            outbound
                .entry(note.title.clone())
                .or_default()
                .extend(extract_links(&note.body));
        }
        for targets in outbound.values_mut() {
            targets.sort();
            targets.dedup();
        }
        for (source, targets) in &outbound {
            for target in targets {
                if !titles.contains(target) {
                    broken.push((source.clone(), target.clone()));
                }
            }
        }
        broken.sort();
        Self {
            outbound,
            broken,
            titles,
        }
    }

    /// Outbound targets of a note (sorted; empty if unknown).
    pub fn links_from(&self, title: &str) -> Vec<String> {
        self.outbound.get(title).cloned().unwrap_or_default()
    }

    /// Notes linking to `title`, sorted.
    pub fn backlinks(&self, title: &str) -> Vec<String> {
        self.outbound
            .iter()
            .filter(|(_, targets)| targets.iter().any(|t| t == title))
            .map(|(source, _)| source.clone())
            .collect()
    }

    /// (source, missing-target) pairs.
    pub fn broken_links(&self) -> &[(String, String)] {
        &self.broken
    }

    /// Existing notes that nothing links to, sorted.
    pub fn orphans(&self) -> Vec<String> {
        self.titles
            .iter()
            .filter(|title| {
                !self
                    .outbound
                    .values()
                    .any(|targets| targets.iter().any(|t| t == *title))
            })
            .cloned()
            .collect()
    }

    pub fn note_count(&self) -> usize {
        self.titles.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notebook() -> Vec<Note> {
        vec![
            Note::new("Parser", "see [[Lexer]] and [[AST|the tree]]"),
            Note::new("Lexer", "feeds [[Parser]] and [[Typer]]"),
            Note::new("Scratch", "no links here"),
        ]
    }

    #[test]
    fn extraction_handles_labels_dupes_and_unclosed() {
        assert_eq!(
            extract_links("a [[One]] b [[Two|label]] [[One]] [[unclosed"),
            vec!["One".to_string(), "Two".to_string()]
        );
        assert!(extract_links("no links").is_empty());
    }

    #[test]
    fn backlinks_and_broken_links_are_computed() {
        let graph = LinkGraph::build(&notebook());
        assert_eq!(
            graph.links_from("Parser"),
            vec!["AST".to_string(), "Lexer".to_string()]
        );
        assert_eq!(graph.backlinks("Parser"), vec!["Lexer".to_string()]);
        assert_eq!(
            graph.broken_links(),
            &[
                ("Lexer".to_string(), "Typer".to_string()),
                ("Parser".to_string(), "AST".to_string()),
            ]
        );
    }

    #[test]
    fn orphans_are_notes_nothing_acknowledges() {
        let graph = LinkGraph::build(&notebook());
        assert_eq!(graph.orphans(), vec!["Scratch".to_string()]);
        assert_eq!(graph.note_count(), 3);
    }
}
