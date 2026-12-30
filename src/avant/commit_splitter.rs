//! AV-69 — Atomic Commit Splitter.
//!
//! A working tree with six concerns tangled together wants six commits,
//! not one. Given hunks tagged by concern (the host derives tags from
//! paths, symbols, or the user's own staging), this core partitions them
//! into atomic commits: implementation and its tests ride together under
//! one concern, config lands before code, docs after. The output is a
//! staging plan the host can present for confirmation — it moves nothing.
//!
//! This is **not** the release composer (AV-57): that narrates commits
//! already made; this decides how uncommitted hunks should be cut.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkKind {
    Config,
    Implementation,
    Test,
    Docs,
    Other,
}

impl HunkKind {
    /// Foundation-first ordering rank for commit sequencing.
    fn rank(self) -> u8 {
        match self {
            HunkKind::Config => 0,
            HunkKind::Implementation => 1,
            HunkKind::Test => 2,
            HunkKind::Docs => 3,
            HunkKind::Other => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub id: String,
    pub path: String,
    pub kind: HunkKind,
    /// Concern tag (e.g. a module or ticket). Empty derives from the
    /// path's first component.
    pub group: String,
}

impl Hunk {
    pub fn new(
        id: impl Into<String>,
        path: impl Into<String>,
        kind: HunkKind,
        group: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            path: path.into(),
            kind,
            group: group.into(),
        }
    }

    fn group_key(&self) -> String {
        let group = self.group.trim().to_ascii_lowercase();
        if !group.is_empty() {
            return group;
        }
        match self.path.split('/').next() {
            Some(first) if !first.is_empty() && first != "." => first.to_ascii_lowercase(),
            _ => "misc".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtomicCommit {
    pub title: String,
    pub hunks: Vec<String>,
    pub groups: Vec<String>,
}

/// Partition hunks into atomic commits, foundation-first. Within a
/// commit, hunks sort implementation → test → docs, then by id.
pub fn split(hunks: &[Hunk]) -> Vec<AtomicCommit> {
    let mut by_group: BTreeMap<String, Vec<&Hunk>> = BTreeMap::new();
    for hunk in hunks {
        by_group.entry(hunk.group_key()).or_default().push(hunk);
    }
    let mut commits: Vec<(u8, String, AtomicCommit)> = Vec::new();
    for (group, members) in by_group {
        let mut sorted: Vec<&Hunk> = members.clone();
        sorted.sort_by(|a, b| {
            a.kind
                .rank()
                .cmp(&b.kind.rank())
                .then_with(|| a.id.cmp(&b.id))
        });
        let rank = sorted.iter().map(|h| h.kind.rank()).min().unwrap_or(4);
        let title = if group == "misc" {
            format!("miscellaneous changes ({} hunks)", sorted.len())
        } else {
            format!("{group} changes ({} hunks)", sorted.len())
        };
        commits.push((
            rank,
            group.clone(),
            AtomicCommit {
                title,
                hunks: sorted.iter().map(|h| h.id.clone()).collect(),
                groups: vec![group],
            },
        ));
    }
    commits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    commits.into_iter().map(|(_, _, commit)| commit).collect()
}

/// Problems a host should surface before staging: duplicate ids and
/// hunks with no path.
pub fn validate(hunks: &[Hunk]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for hunk in hunks {
        *seen.entry(hunk.id.as_str()).or_insert(0) += 1;
        if hunk.path.trim().is_empty() {
            errors.push(format!("hunk {} has no path", hunk.id));
        }
    }
    for (id, count) in seen {
        if count > 1 {
            errors.push(format!("duplicate hunk id: {id}"));
        }
    }
    errors.sort();
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<Hunk> {
        vec![
            Hunk::new("h1", "src/auth.rs", HunkKind::Implementation, "auth"),
            Hunk::new("h2", "tests/auth_test.rs", HunkKind::Test, "auth"),
            Hunk::new("h3", "Cargo.toml", HunkKind::Config, "deps"),
            Hunk::new("h4", "docs/auth.md", HunkKind::Docs, "auth"),
            Hunk::new("h5", "src/ui.rs", HunkKind::Implementation, "ui"),
        ]
    }

    #[test]
    fn concerns_become_commits_with_tests_riding_along() {
        let commits = split(&fixture());
        assert_eq!(commits.len(), 3);
        // Config (deps) first, then implementation-led groups.
        assert_eq!(commits[0].groups, vec!["deps"]);
        let auth = commits.iter().find(|c| c.groups == vec!["auth"]).unwrap();
        assert_eq!(auth.hunks, vec!["h1", "h2", "h4"]);
    }

    #[test]
    fn empty_group_derives_from_the_path() {
        let hunks = vec![Hunk::new(
            "x",
            "src/widget.rs",
            HunkKind::Implementation,
            "",
        )];
        let commits = split(&hunks);
        assert_eq!(commits[0].groups, vec!["src"]);
    }

    #[test]
    fn duplicates_and_pathless_hunks_are_called_out() {
        let hunks = vec![
            Hunk::new("dup", "src/a.rs", HunkKind::Implementation, "a"),
            Hunk::new("dup", "", HunkKind::Test, "a"),
        ];
        let errors = validate(&hunks);
        assert!(errors.iter().any(|e| e.contains("duplicate hunk id: dup")));
        assert!(errors.iter().any(|e| e.contains("has no path")));
        assert!(validate(&fixture()).is_empty());
    }
}
