//! RP-02 RepoContext claims and branchable context (UE-385).
#[allow(unused_imports)]
use super::*;

// ---------- RP-02: RepoContext claims ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimKind {
    Fact,
    Hypothesis,
    Decision,
    Evidence,
}

#[derive(Clone, Debug)]
pub struct Claim {
    pub id: u64,
    pub kind: ClaimKind,
    pub text: String,
    /// File + revision the claim rests on, when applicable.
    pub source: Option<(String, String)>,
    pub stale: bool,
}

/// Context as a compiled, provenance-bearing artifact: facts,
/// hypotheses, decisions, and evidence never blur together, and
/// claims invalidate when their source revision moves.
#[derive(Default)]
pub struct RepoContext {
    pub(super) claims: Vec<Claim>,
    pub(super) next_id: u64,
}

impl RepoContext {
    pub fn add(
        &mut self,
        kind: ClaimKind,
        text: impl Into<String>,
        source: Option<(String, String)>,
    ) -> u64 {
        let text = text.into();
        // Exploration re-derives the same claim constantly; a duplicate
        // adds prompt weight, not information. Same kind+text+source
        // returns the existing id (and revives it if it went stale and
        // was just re-observed at the same revision).
        if let Some(existing) = self
            .claims
            .iter_mut()
            .find(|c| c.kind == kind && c.text == text && c.source == source)
        {
            existing.stale = false;
            return existing.id;
        }
        // Bounded memory: drop the oldest stale claims first, then the
        // oldest hypotheses; facts/decisions/evidence are never evicted
        // silently while stale entries exist.
        const MAX_CLAIMS: usize = 256;
        while self.claims.len() >= MAX_CLAIMS {
            let evict = self
                .claims
                .iter()
                .position(|c| c.stale)
                .or_else(|| {
                    self.claims
                        .iter()
                        .position(|c| c.kind == ClaimKind::Hypothesis)
                })
                .unwrap_or(0);
            self.claims.remove(evict);
        }
        self.next_id += 1;
        self.claims.push(Claim {
            id: self.next_id,
            kind,
            text,
            source,
            stale: false,
        });
        self.next_id
    }

    /// Mark every claim resting on `path` at an older revision stale.
    pub fn invalidate(&mut self, path: &str, current_revision: &str) -> usize {
        let mut marked = 0;
        for claim in &mut self.claims {
            if let Some((p, rev)) = &claim.source
                && p == path
                && rev != current_revision
                && !claim.stale
            {
                claim.stale = true;
                marked += 1;
            }
        }
        marked
    }

    pub fn live(&self, kind: ClaimKind) -> Vec<&Claim> {
        self.claims
            .iter()
            .filter(|c| c.kind == kind && !c.stale)
            .collect()
    }

    pub fn summary(&self) -> String {
        let count = |k: ClaimKind| self.live(k).len();
        format!(
            "context: {} facts · {} hypotheses · {} decisions · {} evidence · {} stale",
            count(ClaimKind::Fact),
            count(ClaimKind::Hypothesis),
            count(ClaimKind::Decision),
            count(ClaimKind::Evidence),
            self.claims.iter().filter(|c| c.stale).count()
        )
    }
}


impl RepoContext {
    /// Mark every claim resting on `path` stale regardless of revision
    /// (dual-control: the file changed under the agent mid-turn).
    pub fn invalidate_path(&mut self, path: &str) -> usize {
        let mut marked = 0;
        for claim in &mut self.claims {
            if claim.source.as_ref().is_some_and(|(p, _)| p == path) && !claim.stale {
                claim.stale = true;
                marked += 1;
            }
        }
        marked
    }

    pub fn stale_count(&self) -> usize {
        self.claims.iter().filter(|c| c.stale).count()
    }

    /// Compact prompt rendering: live claims only, grouped by kind,
    /// newest first within the character budget. Facts carry their
    /// file+revision provenance; stale claims are excluded and counted
    /// so the model knows its picture has holes.
    pub fn render_compact(&self, budget_chars: usize) -> String {
        let mut lines = vec![format!(
            "[compiled context: {} — stale claims excluded; re-read before relying on them]",
            self.summary()
        )];
        let mut used = lines[0].len();
        for (kind, label) in [
            (ClaimKind::Decision, "decision"),
            (ClaimKind::Fact, "fact"),
            (ClaimKind::Evidence, "evidence"),
            (ClaimKind::Hypothesis, "hypothesis"),
        ] {
            for claim in self.live(kind).into_iter().rev() {
                let provenance = match &claim.source {
                    Some((path, rev)) => format!(" ({path}@{rev})"),
                    None => String::new(),
                };
                let line = format!("- {label}: {}{provenance}", claim.text);
                if used + line.len() + 1 > budget_chars {
                    lines.push("- …[context budget reached]".into());
                    return lines.join("\n");
                }
                used += line.len() + 1;
                lines.push(line);
            }
        }
        if lines.len() == 1 {
            String::new()
        } else {
            lines.join("\n")
        }
    }
}


impl ClaimKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Hypothesis => "hypothesis",
            Self::Decision => "decision",
            Self::Evidence => "evidence",
        }
    }
}


impl RepoContext {
    /// Total claims held, live and stale.
    pub fn claim_count(&self) -> usize {
        self.claims.len()
    }

    /// Grouped rendering for both surfaces: summary header, then one
    /// group per non-empty kind (facts, hypotheses, decisions,
    /// evidence), claims in insertion order, stale claims marked and
    /// provenance (`path@revision`) shown when present.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![self.summary()];
        if self.claims.is_empty() {
            lines.push("  (no claims)".to_string());
            return lines;
        }
        for kind in [
            ClaimKind::Fact,
            ClaimKind::Hypothesis,
            ClaimKind::Decision,
            ClaimKind::Evidence,
        ] {
            let group: Vec<&Claim> = self.claims.iter().filter(|c| c.kind == kind).collect();
            if group.is_empty() {
                continue;
            }
            let stale = group.iter().filter(|c| c.stale).count();
            let plural = match kind {
                ClaimKind::Fact => "facts",
                ClaimKind::Hypothesis => "hypotheses",
                ClaimKind::Decision => "decisions",
                ClaimKind::Evidence => "evidence",
            };
            lines.push(format!(
                "{plural} ({} live, {} stale):",
                group.len() - stale,
                stale
            ));
            for claim in group {
                let provenance = match &claim.source {
                    Some((path, revision)) => format!(" ({path}@{revision})"),
                    None => String::new(),
                };
                lines.push(format!(
                    "  #{} {}{}{}",
                    claim.id,
                    claim.text,
                    if claim.stale { " [stale]" } else { "" },
                    provenance
                ));
            }
        }
        lines
    }
}


// ---------- UE-385: branchable RepoContext ----------

/// Subject of a claim for conflict detection: the `subject:` prefix
/// before the first colon (`auth: uses JWT` -> subject `auth`), when
/// present and short. Claims without a subject prefix key on their
/// full normalized text, so they can duplicate but never conflict.
pub(super) fn claim_subject(text: &str) -> String {
    if let Some((head, _)) = text.split_once(':') {
        let head = head.trim().to_ascii_lowercase();
        if !head.is_empty() && head.len() <= 80 && !head.contains(char::is_whitespace) {
            return head;
        }
    }
    text.trim().to_ascii_lowercase()
}

#[derive(Clone, Debug)]
pub struct ClaimConflict {
    pub subject: String,
    pub kind: ClaimKind,
    pub base_text: String,
    pub branch_text: String,
}

#[derive(Clone, Debug, Default)]
pub struct BranchMerge {
    pub added: usize,
    pub duplicates: usize,
    pub skipped_stale: usize,
    pub conflicts: Vec<ClaimConflict>,
}

impl BranchMerge {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "context merge: {} added · {} duplicates · {} stale skipped · {} conflicts",
            self.added,
            self.duplicates,
            self.skipped_stale,
            self.conflicts.len()
        )];
        for conflict in &self.conflicts {
            lines.push(format!(
                "  conflict [{}:{}] base {:?} vs branch {:?} — base kept, resolve explicitly",
                conflict.kind.label(),
                conflict.subject,
                conflict.base_text,
                conflict.branch_text
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

#[derive(Clone, Debug, Default)]
pub struct StalenessSweep {
    pub checked: usize,
    pub marked_stale: usize,
    pub already_stale: usize,
    /// Source paths with no revision supplied (sorted, unique).
    pub unknown_paths: Vec<String>,
}

impl StalenessSweep {
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!(
                "staleness sweep: {} sourced claims checked · {} newly stale · {} already stale · {} unknown paths",
                self.checked,
                self.marked_stale,
                self.already_stale,
                self.unknown_paths.len()
            ),
            format!("  unknown: {}", self.unknown_paths.join(", ")),
        ]
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

pub(super) fn sweep_claims(claims: &mut [Claim], revisions: &HashMap<String, String>) -> StalenessSweep {
    let mut sweep = StalenessSweep::default();
    for claim in claims.iter_mut() {
        let Some((path, revision)) = &claim.source else {
            continue;
        };
        sweep.checked += 1;
        match revisions.get(path) {
            Some(current) if current != revision => {
                if claim.stale {
                    sweep.already_stale += 1;
                } else {
                    claim.stale = true;
                    sweep.marked_stale += 1;
                }
            }
            Some(_) => {}
            None => {
                if !sweep.unknown_paths.contains(path) {
                    sweep.unknown_paths.push(path.clone());
                }
            }
        }
    }
    sweep.unknown_paths.sort();
    sweep
}

/// A named fork of a RepoContext: an agent explores on a branch,
/// then merges back through conflict detection instead of silently
/// overwriting the shared compiled context.
#[derive(Clone, Debug)]
pub struct ContextBranch {
    pub name: String,
    pub(super) claims: Vec<Claim>,
}

impl ContextBranch {
    pub fn claims(&self) -> &[Claim] {
        &self.claims
    }

    pub fn live_count(&self) -> usize {
        self.claims.iter().filter(|c| !c.stale).count()
    }

    /// Add a claim to the branch (exact duplicates return the
    /// existing id, mirroring `RepoContext::add`).
    pub fn add(
        &mut self,
        kind: ClaimKind,
        text: impl Into<String>,
        source: Option<(String, String)>,
    ) -> u64 {
        let text = text.into();
        if let Some(existing) = self
            .claims
            .iter_mut()
            .find(|c| c.kind == kind && c.text == text && c.source == source)
        {
            existing.stale = false;
            return existing.id;
        }
        let id = self.claims.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        self.claims.push(Claim {
            id,
            kind,
            text,
            source,
            stale: false,
        });
        id
    }

    pub fn staleness_sweep(&mut self, revisions: &HashMap<String, String>) -> StalenessSweep {
        sweep_claims(&mut self.claims, revisions)
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "context branch {:?}: {} claims · {} live",
            self.name,
            self.claims.len(),
            self.live_count()
        )];
        for claim in &self.claims {
            lines.push(format!(
                "  #{} [{}] {}{}",
                claim.id,
                claim.kind.label(),
                claim.text,
                if claim.stale { " [stale]" } else { "" }
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

impl RepoContext {
    /// Fork the current claims into a named branch. The base context
    /// is untouched until `merge_branch`.
    pub fn fork_branch(&self, name: impl Into<String>) -> ContextBranch {
        ContextBranch {
            name: name.into(),
            claims: self.claims.clone(),
        }
    }

    /// Conflicts a merge would hit, without mutating anything: same
    /// kind + same subject, different claim text, both live.
    pub fn branch_conflicts(&self, branch: &ContextBranch) -> Vec<ClaimConflict> {
        let mut conflicts = Vec::new();
        for incoming in branch.claims.iter().filter(|c| !c.stale) {
            let subject = claim_subject(&incoming.text);
            if let Some(existing) = self.claims.iter().find(|c| {
                !c.stale
                    && c.kind == incoming.kind
                    && c.text != incoming.text
                    && claim_subject(&c.text) == subject
                    && subject != incoming.text.trim().to_ascii_lowercase()
            }) {
                conflicts.push(ClaimConflict {
                    subject,
                    kind: incoming.kind,
                    base_text: existing.text.clone(),
                    branch_text: incoming.text.clone(),
                });
            }
        }
        conflicts
    }

    /// Merge a branch back: new claims are added, exact duplicates
    /// counted, stale branch claims skipped, and subject conflicts
    /// reported with the base claim kept (never silently overwritten).
    pub fn merge_branch(&mut self, branch: &ContextBranch) -> BranchMerge {
        let conflicts = self.branch_conflicts(branch);
        let conflicted: Vec<String> = conflicts.iter().map(|c| c.branch_text.clone()).collect();
        let mut merge = BranchMerge {
            conflicts,
            ..Default::default()
        };
        for incoming in &branch.claims {
            if incoming.stale {
                merge.skipped_stale += 1;
                continue;
            }
            if conflicted.contains(&incoming.text) {
                continue;
            }
            let duplicate = self.claims.iter().any(|c| {
                c.kind == incoming.kind && c.text == incoming.text && c.source == incoming.source
            });
            if duplicate {
                merge.duplicates += 1;
            } else {
                self.add(
                    incoming.kind,
                    incoming.text.clone(),
                    incoming.source.clone(),
                );
                merge.added += 1;
            }
        }
        merge
    }

    /// Sweep every sourced claim against a path->current-revision
    /// map: moved revisions go stale, unknown paths are reported
    /// (their claims are left as-is, not guessed stale).
    pub fn staleness_sweep(&mut self, revisions: &HashMap<String, String>) -> StalenessSweep {
        sweep_claims(&mut self.claims, revisions)
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn ue385_branch_merge_detects_subject_conflicts() {
        let mut context = RepoContext::default();
        context.add(ClaimKind::Fact, "auth: uses JWT", None);
        context.add(ClaimKind::Fact, "db is sqlite", None);
        let mut branch = context.fork_branch("explore-oauth");
        branch.add(ClaimKind::Fact, "auth: uses sessions", None);
        branch.add(ClaimKind::Decision, "cache: redis", None);
        let conflicts = context.branch_conflicts(&branch);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].subject, "auth");
        let merge = context.merge_branch(&branch);
        assert_eq!(merge.added, 1); // cache decision
        assert_eq!(merge.duplicates, 2); // forked originals
        assert_eq!(merge.conflicts.len(), 1);
        // Base claim kept; branch claim not silently merged.
        assert!(
            context
                .live(ClaimKind::Fact)
                .iter()
                .any(|c| c.text == "auth: uses JWT")
        );
        assert!(
            !context
                .live(ClaimKind::Fact)
                .iter()
                .any(|c| c.text == "auth: uses sessions")
        );
        assert!(merge.lines()[0].contains("1 conflicts"));
    }

    #[test]
    fn ue385_staleness_sweep_by_revision_map() {
        let mut context = RepoContext::default();
        context.add(
            ClaimKind::Fact,
            "parser: recursive descent",
            Some(("src/parse.rs".into(), "aaa".into())),
        );
        context.add(
            ClaimKind::Fact,
            "lexer: logos",
            Some(("src/lex.rs".into(), "bbb".into())),
        );
        context.add(ClaimKind::Decision, "no source", None);
        let mut revisions = HashMap::new();
        revisions.insert("src/parse.rs".to_string(), "ccc".to_string());
        let sweep = context.staleness_sweep(&revisions);
        assert_eq!(sweep.checked, 2);
        assert_eq!(sweep.marked_stale, 1);
        assert_eq!(sweep.unknown_paths, vec!["src/lex.rs".to_string()]);
        assert_eq!(context.stale_count(), 1);
        let again = context.staleness_sweep(&revisions);
        assert_eq!(again.marked_stale, 0);
        assert_eq!(again.already_stale, 1);
    }

    #[test]
    fn context_claims_invalidate_on_revision_move() {
        let mut ctx = RepoContext::default();
        ctx.add(
            ClaimKind::Fact,
            "parser rejects empty input",
            Some(("src/parse.rs".into(), "abc".into())),
        );
        ctx.add(ClaimKind::Hypothesis, "bug is in lexer", None);
        assert_eq!(ctx.invalidate("src/parse.rs", "def"), 1);
        assert_eq!(ctx.live(ClaimKind::Fact).len(), 0);
        assert_eq!(ctx.live(ClaimKind::Hypothesis).len(), 1);
    }

    #[test]
    fn repo_context_renders_live_claims_only() {
        let mut ctx = RepoContext::default();
        ctx.add(
            ClaimKind::Fact,
            "parser rejects empty",
            Some(("src/p.rs".into(), "abc".into())),
        );
        ctx.add(
            ClaimKind::Fact,
            "parser rejects empty",
            Some(("src/p.rs".into(), "abc".into())),
        );
        ctx.add(ClaimKind::Decision, "keep the API", None);
        let rendered = ctx.render_compact(4000);
        assert_eq!(rendered.matches("parser rejects empty").count(), 1);
        assert!(rendered.contains("src/p.rs@abc"));
        ctx.invalidate_path("src/p.rs");
        assert!(!ctx.render_compact(4000).contains("parser rejects"));
        assert_eq!(ctx.stale_count(), 1);
    }

    #[test]
    fn repo_context_lines_group_stale_and_source() {
        let mut ctx = RepoContext::default();
        assert_eq!(ctx.claim_count(), 0);
        assert!(ctx.lines().iter().any(|l| l.contains("no claims")));
        ctx.add(
            ClaimKind::Fact,
            "parser rejects empty input",
            Some(("src/parse.rs".into(), "abc123".into())),
        );
        ctx.add(ClaimKind::Decision, "keep the API stable", None);
        ctx.invalidate("src/parse.rs", "def456");
        assert_eq!(ctx.claim_count(), 2);
        let lines = ctx.lines();
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("facts (0 live, 1 stale):"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("parser rejects empty input [stale] (src/parse.rs@abc123)"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("decisions (1 live, 0 stale):"))
        );
        assert!(lines.iter().any(|l| l.contains("keep the API stable")));
    }
}
