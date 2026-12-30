//! AV-57 — Release Composer (conventional commits → changelog).
//!
//! Writing release notes from a commit list is an hour of squinting
//! at subjects. This composer parses Conventional Commits
//! (`feat(parser)!: drop the v1 grammar`), files each under its
//! group in release order, lifts breaking changes into their own
//! section, and renders clean Markdown. Unparseable subjects are
//! never dropped — they land in *Other* verbatim. It also suggests
//! the semantic-version bump the commits imply, so the version in
//! the changelog heading is argued, not guessed.
//!
//! This is **not** provenance machinery: nothing here attests where
//! a commit came from. It reads subjects the user already has and
//! formats them for humans.

#[derive(Clone, Debug, PartialEq)]
pub struct CommitRef {
    pub hash: String,
    pub subject: String,
}

impl CommitRef {
    pub fn new(hash: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            hash: hash.into(),
            subject: subject.into(),
        }
    }

    pub fn subject_only(subject: impl Into<String>) -> Self {
        Self {
            hash: String::new(),
            subject: subject.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedCommit {
    pub kind: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub description: String,
}

/// Parse a Conventional Commit subject. Returns `None` for subjects
/// without the `type[(scope)][!]: description` shape.
pub fn parse_subject(subject: &str) -> Option<ParsedCommit> {
    let colon = subject.find(':')?;
    let head = subject[..colon].trim();
    let description = subject[colon + 1..].trim();
    if head.is_empty() || description.is_empty() || head.contains(char::is_whitespace) {
        return None;
    }
    let (head, breaking) = match head.strip_suffix('!') {
        Some(stripped) => (stripped, true),
        None => (head, false),
    };
    let (kind_raw, scope) = match head.find('(') {
        Some(open) => {
            let scope_part = head[open..].strip_prefix('(')?.strip_suffix(')')?;
            (
                &head[..open],
                if scope_part.is_empty() {
                    None
                } else {
                    Some(scope_part.to_string())
                },
            )
        }
        None => (head, None),
    };
    let kind = kind_raw.to_ascii_lowercase();
    if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(ParsedCommit {
        kind,
        scope,
        breaking,
        description: description.to_string(),
    })
}

fn group_title(kind: &str) -> &'static str {
    match kind {
        "feat" => "Features",
        "fix" => "Bug Fixes",
        "perf" => "Performance Improvements",
        "refactor" => "Code Refactoring",
        "docs" => "Documentation",
        "test" => "Tests",
        "build" => "Build System",
        "ci" => "Continuous Integration",
        "chore" => "Maintenance",
        "style" => "Style",
        "revert" => "Reverts",
        _ => "Other",
    }
}

const GROUP_ORDER: &[&str] = &[
    "Features",
    "Bug Fixes",
    "Performance Improvements",
    "Code Refactoring",
    "Documentation",
    "Tests",
    "Build System",
    "Continuous Integration",
    "Maintenance",
    "Style",
    "Reverts",
    "Other",
];

fn bullet(description: &str, scope: &Option<String>, hash: &str) -> String {
    let mut line = "- ".to_string();
    if let Some(scope) = scope {
        line.push_str(&format!("**{scope}:** "));
    }
    line.push_str(description);
    if !hash.is_empty() {
        let short: String = hash.chars().take(7).collect();
        line.push_str(&format!(" ({short})"));
    }
    line
}

/// Render `commits` as a Markdown changelog headed by `version`
/// (e.g. `"v1.2.0"`; empty means a bare `# Changelog`).
pub fn compose(version: &str, commits: &[CommitRef]) -> String {
    let header = if version.trim().is_empty() {
        "# Changelog".to_string()
    } else {
        format!("# {}", version.trim())
    };
    let mut breaking: Vec<String> = Vec::new();
    let mut groups: Vec<(&str, Vec<String>)> = GROUP_ORDER
        .iter()
        .map(|title| (*title, Vec::new()))
        .collect();
    for commit in commits {
        match parse_subject(&commit.subject) {
            Some(parsed) if parsed.breaking => {
                breaking.push(bullet(&parsed.description, &parsed.scope, &commit.hash));
            }
            Some(parsed) => {
                let title = group_title(&parsed.kind);
                let entry = bullet(&parsed.description, &parsed.scope, &commit.hash);
                if let Some((_, items)) = groups.iter_mut().find(|(t, _)| *t == title) {
                    items.push(entry);
                }
            }
            None => {
                let entry = bullet(commit.subject.trim(), &None, &commit.hash);
                if let Some((_, items)) = groups.iter_mut().find(|(t, _)| *t == "Other") {
                    items.push(entry);
                }
            }
        }
    }

    let mut sections: Vec<String> = Vec::new();
    if !breaking.is_empty() {
        sections.push(format!("## Breaking Changes\n\n{}", breaking.join("\n")));
    }
    for (title, items) in groups {
        if !items.is_empty() {
            sections.push(format!("## {title}\n\n{}", items.join("\n")));
        }
    }
    if sections.is_empty() {
        return format!("{header}\n\nNo notable changes.\n");
    }
    format!("{}\n\n{}\n", header, sections.join("\n\n"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bump {
    None,
    Patch,
    Minor,
    Major,
}

/// The semantic-version bump implied by these commit subjects:
/// any breaking change → Major, any feature → Minor, any other
/// recognised commit → Patch, otherwise None.
pub fn suggest_bump(subjects: &[&str]) -> Bump {
    let mut bump = Bump::None;
    for subject in subjects {
        if let Some(parsed) = parse_subject(subject) {
            if parsed.breaking {
                return Bump::Major;
            }
            if parsed.kind == "feat" {
                bump = bump.max(Bump::Minor);
            } else if group_title(&parsed.kind) != "Other" {
                bump = bump.max(Bump::Patch);
            }
        }
    }
    bump
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_parse_scope_and_breaking() {
        let parsed = parse_subject("feat(parser)!: drop the v1 grammar").unwrap();
        assert_eq!(parsed.kind, "feat");
        assert_eq!(parsed.scope.as_deref(), Some("parser"));
        assert!(parsed.breaking);
        assert_eq!(parsed.description, "drop the v1 grammar");

        let plain = parse_subject("fix: null check").unwrap();
        assert_eq!(plain.scope, None);
        assert!(!plain.breaking);

        assert!(parse_subject("no colon here").is_none());
        assert!(parse_subject("feat: ").is_none());
    }

    #[test]
    fn compose_groups_breaking_first_and_keeps_unknowns() {
        let commits = vec![
            CommitRef::new("abc1234567", "fix(net): retry once on timeout"),
            CommitRef::new("def4567890", "feat(ui): add zoom"),
            CommitRef::new("999000111", "feat(api)!: remove v1 endpoints"),
            CommitRef::subject_only("tweaked stuff"),
        ];
        let out = compose("v2.0.0", &commits);
        assert!(out.starts_with("# v2.0.0\n"));
        let breaking_at = out.find("## Breaking Changes").unwrap();
        let features_at = out.find("## Features").unwrap();
        let fixes_at = out.find("## Bug Fixes").unwrap();
        assert!(breaking_at < features_at && features_at < fixes_at);
        assert!(out.contains("- **api:** remove v1 endpoints (9990001)"));
        assert!(out.contains("- **ui:** add zoom (def4567)"));
        assert!(out.contains("- tweaked stuff"));
        // Breaking items are not repeated in their kind group.
        assert_eq!(out.matches("remove v1 endpoints").count(), 1);
    }

    #[test]
    fn empty_history_says_so_plainly() {
        assert_eq!(compose("v0.1.0", &[]), "# v0.1.0\n\nNo notable changes.\n");
    }

    #[test]
    fn bump_follows_semver_convention() {
        assert_eq!(suggest_bump(&["fix: a"]), Bump::Patch);
        assert_eq!(suggest_bump(&["feat: a", "fix: b"]), Bump::Minor);
        assert_eq!(suggest_bump(&["feat!: a"]), Bump::Major);
        assert_eq!(suggest_bump(&["random subject"]), Bump::None);
        assert_eq!(suggest_bump(&[]), Bump::None);
    }
}
