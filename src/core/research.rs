//! Research-grade agentic systems (Michael's research map, 2026-12-31):
//! least autonomy necessary, compiled context, execution-grounded
//! verification, limited authority, cost per accepted result.
//!
//! RP-01 AutonomyRouter, RP-02 RepoContext claims, RP-03 PatchProof,
//! RP-05 TrajectoryMonitor, RP-06 MCP Authority Lattice, evaluation
//! metrics. Pure shared-core logic; surfaces render, agents consume.

use std::collections::HashMap;

// ---------- RP-01: Adaptive autonomy ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AutonomyLevel {
    /// Deterministic retrieval/patching, no model.
    Deterministic,
    /// Agentless: localize -> repair -> validate pipeline.
    Agentless,
    /// Single tool-using agent with feedback.
    SingleAgent,
    /// Multiple independent trajectories + verifier.
    MultiTrajectory,
}

#[derive(Clone, Debug, Default)]
pub struct TaskFeatures {
    /// Files implicated by localization (0 = unknown).
    pub implicated_files: usize,
    /// Localization confidence 0.0..=1.0.
    pub localization_confidence: f64,
    pub has_failing_test: bool,
    pub requirements_complete: bool,
    pub cross_cutting: bool,
    /// Estimated blast radius: dependent modules touched.
    pub blast_radius: usize,
    pub irreversible: bool,
}

#[derive(Clone, Debug)]
pub struct AutonomyDecision {
    pub level: AutonomyLevel,
    pub rationale: String,
    pub escalate_if: String,
}

/// Cheapest sufficient autonomy. Escalation is a decision with a
/// trigger, never a default.
pub fn route_autonomy(f: &TaskFeatures) -> AutonomyDecision {
    if f.irreversible || f.blast_radius >= 12 {
        return AutonomyDecision {
            level: AutonomyLevel::MultiTrajectory,
            rationale: "irreversible or wide blast radius: independent trajectories + verifier"
                .into(),
            escalate_if: "verifier disagreement -> human".into(),
        };
    }
    if f.implicated_files == 1 && f.localization_confidence >= 0.9 && f.requirements_complete {
        return AutonomyDecision {
            level: AutonomyLevel::Deterministic,
            rationale: "single file, confident localization, complete requirements".into(),
            escalate_if: "patch fails validation -> Agentless".into(),
        };
    }
    if f.localization_confidence >= 0.6 && f.has_failing_test && !f.cross_cutting {
        return AutonomyDecision {
            level: AutonomyLevel::Agentless,
            rationale: "well-localized repair with executable oracle".into(),
            escalate_if: "validation fails twice -> single agent".into(),
        };
    }
    AutonomyDecision {
        level: AutonomyLevel::SingleAgent,
        rationale: "exploration and feedback required".into(),
        escalate_if: "trajectory monitor flags unproductive -> verifier or human".into(),
    }
}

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
    claims: Vec<Claim>,
    next_id: u64,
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

// ---------- RP-03: PatchProof ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationKind {
    RegressionTests,
    HiddenTests,
    PropertyTests,
    MutationTesting,
    StaticAnalysis,
    SecurityScan,
    IndependentReview,
    /// Same-model self-review: weakest, never sufficient alone.
    SelfReview,
}

impl VerificationKind {
    /// Independence weight: execution-grounded and independent checks
    /// outweigh reflection. Generated tests share the spec risk.
    pub fn weight(self) -> f64 {
        match self {
            Self::HiddenTests => 1.0,
            Self::RegressionTests => 0.8,
            Self::MutationTesting => 0.8,
            Self::PropertyTests => 0.7,
            Self::IndependentReview => 0.7,
            Self::StaticAnalysis => 0.5,
            Self::SecurityScan => 0.5,
            Self::SelfReview => 0.15,
        }
    }
}

#[derive(Clone, Debug)]
pub struct VerificationResult {
    pub kind: VerificationKind,
    pub passed: bool,
    pub detail: String,
}

/// Verifier-carrying patch bundle. Confidence is a portfolio score,
/// explicitly not a mathematical guarantee.
#[derive(Default)]
pub struct PatchProof {
    pub requirement: String,
    pub files_changed: Vec<String>,
    pub results: Vec<VerificationResult>,
    pub assumptions: Vec<String>,
}

impl PatchProof {
    pub fn confidence(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }
        let total: f64 = self.results.iter().map(|r| r.kind.weight()).sum();
        let passed: f64 = self
            .results
            .iter()
            .filter(|r| r.passed)
            .map(|r| r.kind.weight())
            .sum();
        // Any hard failure caps confidence: a failing regression suite
        // is not averaged away by passing reflection.
        let hard_fail = self.results.iter().any(|r| {
            !r.passed
                && matches!(
                    r.kind,
                    VerificationKind::RegressionTests
                        | VerificationKind::HiddenTests
                        | VerificationKind::SecurityScan
                )
        });
        let score = passed / total.max(f64::EPSILON);
        if hard_fail { score.min(0.25) } else { score }
    }

    /// Acceptable for human review: execution evidence present, no
    /// hard failure, confidence above threshold. Self-review alone
    /// can never reach it.
    pub fn ready_for_review(&self) -> bool {
        let has_execution = self.results.iter().any(|r| {
            r.passed
                && matches!(
                    r.kind,
                    VerificationKind::RegressionTests
                        | VerificationKind::HiddenTests
                        | VerificationKind::PropertyTests
                        | VerificationKind::MutationTesting
                )
        });
        has_execution && self.confidence() >= 0.7
    }

    pub fn report(&self) -> String {
        let mut lines = vec![format!(
            "PatchProof: {} · {} files · confidence {:.0}% · {}",
            self.requirement,
            self.files_changed.len(),
            self.confidence() * 100.0,
            if self.ready_for_review() {
                "ready for review"
            } else {
                "NOT ready"
            }
        )];
        for r in &self.results {
            lines.push(format!(
                "  [{}] {:?}: {}",
                if r.passed { "pass" } else { "FAIL" },
                r.kind,
                r.detail
            ));
        }
        for a in &self.assumptions {
            lines.push(format!("  assumption: {a}"));
        }
        lines.join("\n")
    }
}

// ---------- RP-05: Trajectory monitor ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrajectoryAction {
    Continue,
    CompressContext,
    Relocalize,
    AddVerifier,
    AskHuman,
    Stop,
}

/// Online failure prediction from trajectory shape, not hindsight.
#[derive(Default)]
pub struct TrajectoryMonitor {
    observations: HashMap<String, u32>,
    pub patch_oscillations: u32,
    pub steps_since_milestone: u32,
    last_patch_hash: Option<u64>,
    patch_history: Vec<u64>,
}

impl TrajectoryMonitor {
    pub fn observe(&mut self, key: &str) -> u32 {
        self.steps_since_milestone += 1;
        let count = self.observations.entry(key.to_string()).or_insert(0);
        *count += 1;
        *count
    }

    pub fn milestone(&mut self) {
        self.steps_since_milestone = 0;
    }

    pub fn record_patch(&mut self, hash: u64) {
        if self.patch_history.contains(&hash) && self.last_patch_hash != Some(hash) {
            self.patch_oscillations += 1;
        }
        self.patch_history.push(hash);
        self.last_patch_hash = Some(hash);
    }

    pub fn repeated_observations(&self) -> u32 {
        self.observations.values().filter(|&&c| c >= 3).count() as u32
    }

    pub fn action(&self, budget_fraction_used: f64) -> TrajectoryAction {
        if self.patch_oscillations >= 3 {
            return TrajectoryAction::Stop;
        }
        if budget_fraction_used >= 0.9 && self.steps_since_milestone > 10 {
            return TrajectoryAction::AskHuman;
        }
        if self.repeated_observations() >= 3 {
            return TrajectoryAction::CompressContext;
        }
        if self.steps_since_milestone > 25 {
            return TrajectoryAction::Relocalize;
        }
        if self.patch_oscillations >= 1 {
            return TrajectoryAction::AddVerifier;
        }
        TrajectoryAction::Continue
    }
}

// ---------- RP-06: MCP Authority Lattice ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Authority {
    Read,
    Draft,
    Write,
    Execute,
    Delegate,
    Payment,
}

#[derive(Clone, Debug)]
pub struct ToolAuthority {
    pub server: String,
    pub tool: String,
    pub authority: Authority,
    /// Deterministic policy approval required regardless of model ask.
    pub requires_policy_approval: bool,
}

/// Least-authority gate enforced outside the model. Retrieved text is
/// data, never instruction; approval is scoped to one action.
#[derive(Default)]
pub struct AuthorityLattice {
    tools: HashMap<String, ToolAuthority>,
    pub decision_log: Vec<String>,
}

impl AuthorityLattice {
    pub fn register(&mut self, entry: ToolAuthority) {
        self.tools
            .insert(format!("{}__{}", entry.server, entry.tool), entry);
    }

    /// May this tool run under a grant ceiling? Unknown tools default
    /// to Execute-level scrutiny: deny unless ceiling covers it and
    /// policy approval is present.
    pub fn authorize(
        &mut self,
        namespaced_tool: &str,
        ceiling: Authority,
        policy_approved: bool,
    ) -> Result<(), String> {
        let (authority, needs_policy) = match self.tools.get(namespaced_tool) {
            Some(entry) => (entry.authority, entry.requires_policy_approval),
            None => (Authority::Execute, true),
        };
        let verdict = if authority > ceiling {
            Err(format!(
                "{namespaced_tool}: needs {authority:?}, grant ceiling is {ceiling:?}"
            ))
        } else if needs_policy && !policy_approved {
            Err(format!(
                "{namespaced_tool}: deterministic policy approval required"
            ))
        } else {
            Ok(())
        };
        self.decision_log.push(format!(
            "{namespaced_tool} authority={authority:?} ceiling={ceiling:?} policy={policy_approved} -> {}",
            if verdict.is_ok() { "allow" } else { "deny" }
        ));
        verdict
    }
}

// ---------- Evaluation: cost per accepted result ----------

#[derive(Clone, Debug, Default)]
pub struct RunEconomics {
    pub attempts: u32,
    pub accepted: u32,
    pub tokens: u64,
    pub cost_usd: f64,
    pub human_review_minutes: f64,
    pub false_accepts: u32,
    pub false_rejects: u32,
}

impl RunEconomics {
    pub fn cost_per_accepted(&self) -> Option<f64> {
        (self.accepted > 0).then(|| self.cost_usd / self.accepted as f64)
    }

    pub fn report(&self) -> String {
        format!(
            "attempts {} · accepted {} · tokens {} · cost ${:.2} · cost/accepted {} · review {:.1}min · false-accept {} · false-reject {}",
            self.attempts,
            self.accepted,
            self.tokens,
            self.cost_usd,
            self.cost_per_accepted()
                .map(|c| format!("${c:.2}"))
                .unwrap_or_else(|| "n/a".into()),
            self.human_review_minutes,
            self.false_accepts,
            self.false_rejects
        )
    }
}

// ---------- Wiring layer: classification, regret, rendering ----------

impl AutonomyLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Deterministic => "deterministic",
            Self::Agentless => "agentless",
            Self::SingleAgent => "single-agent",
            Self::MultiTrajectory => "multi-trajectory",
        }
    }

    /// Prompt strategy this level imposes on the turn. The level is a
    /// real behavioral constraint, not a label: deterministic/agentless
    /// turns are localize->repair->validate pipelines with no open-ended
    /// exploration; multi-trajectory turns must delegate independent
    /// attempts and verify before accepting.
    pub fn strategy_prompt(self) -> &'static str {
        match self {
            Self::Deterministic => {
                "Autonomy route: DETERMINISTIC. The task is narrow and well localized. \
                 Do not explore broadly: read only the implicated file(s), make the \
                 smallest edit that satisfies the request, then run the narrowest \
                 verification (targeted test/build) and stop. If the edit does not \
                 validate, say so and escalate rather than wandering."
            }
            Self::Agentless => {
                "Autonomy route: AGENTLESS PIPELINE. Follow localize -> repair -> \
                 validate exactly: (1) confirm the implicated location with one \
                 targeted read/search, (2) apply the minimal repair, (3) run the \
                 failing test or build that proves it. No speculative refactors, \
                 no unrelated files. Two failed validations means stop and report \
                 what the evidence shows instead of guessing further."
            }
            Self::SingleAgent => {
                "Autonomy route: SINGLE AGENT. Explore as needed, but keep a running \
                 distinction between facts you verified in files, hypotheses, and \
                 decisions. Prefer the smallest change that satisfies the request \
                 and verify it with build/test evidence before finishing."
            }
            Self::MultiTrajectory => {
                "Autonomy route: MULTI-TRAJECTORY. This task is irreversible or has a \
                 wide blast radius. Do not commit to the first approach: delegate \
                 at least one independent attempt or adversarial review (delegate_task \
                 with a reviewer/worker profile) and compare outcomes before \
                 accepting. Surface disagreement to the user instead of silently \
                 picking a winner, and get explicit approval before any \
                 irreversible step."
            }
        }
    }
}

/// Extract routing features from the raw user prompt plus deterministic
/// workspace signals. Heuristics are deliberately conservative and
/// explainable: every feature traces to a keyword, a mentioned file, or
/// a counted diagnostic — never to a model guess.
pub fn classify_task(
    prompt: &str,
    implicated_files: &[String],
    open_diagnostics: usize,
    workspace_files: usize,
) -> TaskFeatures {
    let lower = prompt.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
    let irreversible = has(&[
        "delete the",
        "drop table",
        "drop the database",
        "migrate the schema",
        "schema migration",
        "deploy to production",
        "push to production",
        "force push",
        "force-push",
        "reset --hard",
        "wipe",
        "purge",
        "payment",
        "charge ",
        "publish the release",
        "release to",
        "irreversible",
        "cannot be undone",
        "can't be undone",
    ]);
    let cross_cutting = has(&[
        "across the codebase",
        "everywhere",
        "all files",
        "whole codebase",
        "entire codebase",
        "rename ",
        "refactor",
        "migrate ",
        "migration",
        "upgrade ",
        "replace all",
        "every call site",
        "all callers",
    ]);
    let has_failing_test = has(&[
        "failing test",
        "test fails",
        "tests fail",
        "test failure",
        "build fails",
        "build failure",
        "does not compile",
        "doesn't compile",
        "compile error",
        "panic",
        "stack trace",
        "exception",
        "crash",
    ]) || open_diagnostics > 0;
    // Requirements read complete when the prompt carries acceptance
    // criteria or is long/specific enough to pin behavior down.
    let requirements_complete = has(&[
        "acceptance",
        "must ",
        "should ",
        "expected",
        "so that",
        "in order to",
    ]) && prompt.chars().count() >= 80;
    let implicated = implicated_files.len();
    let localization_confidence = if implicated == 1 {
        0.92
    } else if implicated >= 2 && implicated <= 4 {
        0.7
    } else if open_diagnostics > 0 && implicated > 0 {
        0.65
    } else if implicated > 4 {
        0.45
    } else {
        0.25
    };
    let blast_radius = if cross_cutting {
        (workspace_files / 8).clamp(6, 40)
    } else {
        implicated.saturating_mul(2)
    };
    TaskFeatures {
        implicated_files: implicated,
        localization_confidence,
        has_failing_test,
        requirements_complete,
        cross_cutting,
        blast_radius,
        irreversible,
    }
}

/// File paths mentioned in a prompt (backticked or bare path-like
/// tokens with a known source extension). Deterministic localization
/// input for the router; existence is the caller's check.
pub fn mentioned_paths(prompt: &str) -> Vec<String> {
    const EXTS: &[&str] = &[
        ".rs", ".ts", ".tsx", ".js", ".jsx", ".py", ".go", ".java", ".c", ".h", ".cpp", ".hpp",
        ".cs", ".rb", ".php", ".toml", ".json", ".yaml", ".yml", ".md", ".sql", ".sh",
    ];
    let mut out: Vec<String> = Vec::new();
    for token in prompt
        .split(|c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | '(' | ')' | ',' | ';'))
    {
        let token = token.trim_end_matches(['.', ':', ')']);
        if token.len() < 4 || token.len() > 200 {
            continue;
        }
        // Strip a trailing :line suffix.
        let token = match token.rsplit_once(':') {
            Some((head, tail)) if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) => {
                head
            }
            _ => token,
        };
        if EXTS
            .iter()
            .any(|ext| token.to_ascii_lowercase().ends_with(ext))
            && !token.contains("://")
            && !out.iter().any(|p| p == token)
        {
            out.push(token.to_string());
        }
    }
    out
}

/// Outcome of a routed turn, for regret analysis: was the cheapest
/// sufficient level actually sufficient?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteOutcome {
    /// Completed at the routed level with verification evidence.
    Accepted,
    /// Completed but needed escalation past the routed level.
    Escalated,
    /// Failed / stopped without an accepted result.
    Failed,
}

#[derive(Clone, Debug)]
pub struct RouteRecord {
    pub level: AutonomyLevel,
    pub rationale: String,
    pub outcome: Option<RouteOutcome>,
    pub tokens: u64,
}

/// Append-only routing log. Regret = turns routed too low (escalated
/// or failed at a cheap level) plus turns routed needlessly high
/// (multi-trajectory that a single agent would have closed) — the
/// second is only countable when the outcome was accepted with no
/// disagreement, so it is reported as an upper bound, honestly.
#[derive(Default)]
pub struct RoutingLog {
    pub records: Vec<RouteRecord>,
}

impl RoutingLog {
    pub fn record(&mut self, decision: &AutonomyDecision) -> usize {
        self.records.push(RouteRecord {
            level: decision.level,
            rationale: decision.rationale.clone(),
            outcome: None,
            tokens: 0,
        });
        if self.records.len() > 512 {
            self.records.remove(0);
        }
        self.records.len() - 1
    }

    pub fn close(&mut self, index: usize, outcome: RouteOutcome, tokens: u64) {
        if let Some(record) = self.records.get_mut(index) {
            record.outcome = Some(outcome);
            record.tokens = tokens;
        }
    }

    pub fn regret_summary(&self) -> String {
        let closed: Vec<&RouteRecord> = self
            .records
            .iter()
            .filter(|r| r.outcome.is_some())
            .collect();
        if closed.is_empty() {
            return format!("routing: {} decisions, none closed yet", self.records.len());
        }
        let too_low = closed
            .iter()
            .filter(|r| {
                matches!(r.outcome, Some(RouteOutcome::Escalated))
                    || (r.outcome == Some(RouteOutcome::Failed)
                        && r.level <= AutonomyLevel::Agentless)
            })
            .count();
        let accepted = closed
            .iter()
            .filter(|r| r.outcome == Some(RouteOutcome::Accepted))
            .count();
        let tokens: u64 = closed.iter().map(|r| r.tokens).sum();
        format!(
            "routing: {} closed · {} accepted · {} routed-too-low (regret) · {} tokens",
            closed.len(),
            accepted,
            too_low,
            tokens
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

impl PatchProof {
    pub fn add_file(&mut self, path: &str) {
        if !self.files_changed.iter().any(|p| p == path) {
            self.files_changed.push(path.to_string());
        }
    }

    pub fn add_result(&mut self, kind: VerificationKind, passed: bool, detail: impl Into<String>) {
        self.results.push(VerificationResult {
            kind,
            passed,
            detail: detail.into(),
        });
    }

    /// What is missing before this bundle is `ready_for_review` — the
    /// honest gap list shown at turn end instead of a bare confidence
    /// number. Empty exactly when `ready_for_review()` holds: passing
    /// execution evidence present and weighted confidence >= 70%.
    /// Every entry names the concrete step that would close the gap.
    pub fn missing_evidence(&self) -> Vec<String> {
        if self.ready_for_review() {
            return Vec::new();
        }
        let mut missing = Vec::new();
        // Hard failures cap confidence at 25% in `confidence()`; no
        // amount of additional passing evidence averages them away, so
        // they are named first, with the failing detail.
        for result in &self.results {
            if !result.passed
                && matches!(
                    result.kind,
                    VerificationKind::RegressionTests
                        | VerificationKind::HiddenTests
                        | VerificationKind::SecurityScan
                )
            {
                missing.push(format!(
                    "fix the failing {:?} ({}): hard failures cap confidence at 25%",
                    result.kind, result.detail
                ));
            }
        }
        let has_execution = self.results.iter().any(|r| {
            r.passed
                && matches!(
                    r.kind,
                    VerificationKind::RegressionTests
                        | VerificationKind::HiddenTests
                        | VerificationKind::PropertyTests
                        | VerificationKind::MutationTesting
                )
        });
        if !has_execution {
            missing.push(
                "add passing execution evidence (regression, hidden, property, or \
                 mutation tests): self-review never suffices"
                    .to_string(),
            );
        }
        let confidence = self.confidence();
        if confidence < 0.7 {
            let other_failures: Vec<String> = self
                .results
                .iter()
                .filter(|r| {
                    !r.passed
                        && !matches!(
                            r.kind,
                            VerificationKind::RegressionTests
                                | VerificationKind::HiddenTests
                                | VerificationKind::SecurityScan
                        )
                })
                .map(|r| format!("{:?}", r.kind))
                .collect();
            let mut line = format!(
                "raise weighted confidence from {:.0}% to at least 70% with passing \
                 independent evidence (independent review, static analysis, security scan)",
                confidence * 100.0
            );
            if !other_failures.is_empty() {
                line.push_str(&format!(
                    "; failing {} currently drags it down",
                    other_failures.join(", ")
                ));
            }
            missing.push(line);
        }
        missing
    }
}

impl TrajectoryMonitor {
    /// Human-readable intervention, surfaced verbatim in the transcript
    /// so the user sees why the agent changed course.
    pub fn intervention(action: TrajectoryAction) -> &'static str {
        match action {
            TrajectoryAction::Continue => "trajectory healthy",
            TrajectoryAction::CompressContext => {
                "repeated observations detected: compacting context and re-grounding on compiled claims"
            }
            TrajectoryAction::Relocalize => {
                "no milestone in 25+ steps: re-localizing before further edits"
            }
            TrajectoryAction::AddVerifier => {
                "patch oscillation detected: independent verification required before accepting"
            }
            TrajectoryAction::AskHuman => {
                "budget nearly spent without a milestone: asking the human instead of guessing"
            }
            TrajectoryAction::Stop => {
                "patch oscillation limit reached: stopping rather than cycling edits"
            }
        }
    }
}

impl RunEconomics {
    pub fn record_turn(&mut self, tokens: u64, cost_usd: f64, accepted: bool) {
        self.attempts += 1;
        self.tokens += tokens;
        self.cost_usd += cost_usd;
        if accepted {
            self.accepted += 1;
        }
    }
}

/// FNV-1a content hash: patch identity for oscillation detection and
/// claim revisions. Not cryptographic; identity only.
pub fn content_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

pub fn revision_of(text: &str) -> String {
    format!("{:08x}", content_hash(text) & 0xffff_ffff)
}

// ---------- Deterministic parsers for the AI methods ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    pub path: String,
    pub line: usize,
    pub function: String,
}

/// Parse stack frames from Rust panics/backtraces, Python tracebacks,
/// JS/TS stacks, and generic `path:line` mentions. Frames keep source
/// order (innermost first as printed); duplicates collapse.
pub fn parse_stack_frames(text: &str) -> Vec<StackFrame> {
    let mut frames: Vec<StackFrame> = Vec::new();
    let mut push = |path: &str, line: usize, function: &str, frames: &mut Vec<StackFrame>| {
        let path = path
            .trim()
            .trim_matches(['"', '\'', '(', ')'])
            .replace('\\', "/");
        if path.is_empty() || line == 0 || !path.contains('.') {
            return;
        }
        let frame = StackFrame {
            path,
            line,
            function: function.trim().chars().take(120).collect(),
        };
        if !frames.contains(&frame) {
            frames.push(frame);
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        // Python: File "x.py", line 42, in func
        if let Some(rest) = line.strip_prefix("File \"")
            && let Some((path, tail)) = rest.split_once('"')
            && let Some(num) = tail
                .split("line ")
                .nth(1)
                .and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next())
                .and_then(|n| n.parse::<usize>().ok())
        {
            let func = tail.split(", in ").nth(1).unwrap_or("");
            push(path, num, func, &mut frames);
            continue;
        }
        // Generic path:line[:col] — also covers Rust `at src/x.rs:42:9`
        // and JS `at func (src/x.ts:42:9)`.
        for token in line.split_whitespace() {
            let token = token.trim_matches(['(', ')', ',', '"', '\'']);
            let parts: Vec<&str> = token.rsplitn(3, ':').collect();
            // parts: [col?, line, path...] reversed
            let (path, line_no) = if parts.len() == 3
                && parts[0].chars().all(|c| c.is_ascii_digit())
                && parts[1].chars().all(|c| c.is_ascii_digit())
            {
                (parts[2], parts[1].parse::<usize>().unwrap_or(0))
            } else if parts.len() >= 2 && parts[0].chars().all(|c| c.is_ascii_digit()) {
                (
                    token.rsplit_once(':').map(|(p, _)| p).unwrap_or(token),
                    parts[0].parse::<usize>().unwrap_or(0),
                )
            } else {
                continue;
            };
            // Windows drive letters and URLs are not frames.
            if path.len() <= 2 || path.contains("://") {
                continue;
            }
            let func = if line.starts_with("at ") {
                line[3..].split(['(', ' ']).next().unwrap_or("")
            } else {
                ""
            };
            push(path, line_no, func, &mut frames);
        }
    }
    frames.truncate(64);
    frames
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictHunk {
    pub ours_label: String,
    pub theirs_label: String,
    pub ours: String,
    pub base: Option<String>,
    pub theirs: String,
}

/// Parse git conflict markers (including diff3 base sections).
pub fn parse_conflicts(text: &str) -> Vec<ConflictHunk> {
    #[derive(PartialEq)]
    enum Side {
        None,
        Ours,
        Base,
        Theirs,
    }
    let mut hunks = Vec::new();
    let mut side = Side::None;
    let (mut ours, mut base, mut theirs) = (String::new(), String::new(), String::new());
    let (mut ours_label, mut theirs_label) = (String::new(), String::new());
    let mut has_base = false;
    for line in text.lines() {
        if let Some(label) = line.strip_prefix("<<<<<<<") {
            side = Side::Ours;
            ours_label = label.trim().to_string();
            ours.clear();
            base.clear();
            theirs.clear();
            has_base = false;
        } else if line.starts_with("|||||||") && side == Side::Ours {
            side = Side::Base;
            has_base = true;
        } else if line.starts_with("=======") && matches!(side, Side::Ours | Side::Base) {
            side = Side::Theirs;
        } else if let Some(label) = line.strip_prefix(">>>>>>>") {
            if side == Side::Theirs {
                theirs_label = label.trim().to_string();
                hunks.push(ConflictHunk {
                    ours_label: std::mem::take(&mut ours_label),
                    theirs_label: std::mem::take(&mut theirs_label),
                    ours: std::mem::take(&mut ours),
                    base: has_base.then(|| std::mem::take(&mut base)),
                    theirs: std::mem::take(&mut theirs),
                });
            }
            side = Side::None;
        } else {
            let buf = match side {
                Side::Ours => &mut ours,
                Side::Base => &mut base,
                Side::Theirs => &mut theirs,
                Side::None => continue,
            };
            buf.push_str(line);
            buf.push('\n');
        }
    }
    hunks
}

/// Deterministic conflict resolution when it is provably safe:
/// identical sides, one side empty, one side equal to base (the other
/// side is the only change), or one side a superset line-prefix of the
/// other. Returns the resolved text; `None` means a model/human must
/// decide — never guess-merge semantics.
pub fn resolve_conflict_deterministic(hunk: &ConflictHunk) -> Option<String> {
    if hunk.ours == hunk.theirs {
        return Some(hunk.ours.clone());
    }
    if hunk.ours.trim().is_empty() {
        return Some(hunk.theirs.clone());
    }
    if hunk.theirs.trim().is_empty() {
        return Some(hunk.ours.clone());
    }
    if let Some(base) = &hunk.base {
        if &hunk.ours == base {
            return Some(hunk.theirs.clone());
        }
        if &hunk.theirs == base {
            return Some(hunk.ours.clone());
        }
    }
    if hunk.ours.starts_with(&hunk.theirs) || hunk.theirs.starts_with(&hunk.ours) {
        return Some(if hunk.ours.len() >= hunk.theirs.len() {
            hunk.ours.clone()
        } else {
            hunk.theirs.clone()
        });
    }
    None
}

/// Tokenize for lexical ranking: lowercase alphanumeric + underscore,
/// split camelCase and snake_case so "retryBackoff" matches "retry".
pub fn search_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut prev_lower = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if ch.is_uppercase() && prev_lower && !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            prev_lower = ch.is_lowercase() || ch.is_ascii_digit();
            current.extend(ch.to_lowercase());
        } else {
            if current.len() >= 2 {
                tokens.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            prev_lower = false;
        }
    }
    if current.len() >= 2 {
        tokens.push(current);
    }
    tokens
}

#[derive(Clone, Debug)]
pub struct RankedLocation {
    pub path: String,
    pub line: usize,
    pub text: String,
    pub score: f64,
    pub matched_terms: Vec<String>,
}

/// BM25-lite ranking of candidate lines against a natural-language
/// query. Deterministic fallback/complement to embedding retrieval:
/// rare query terms weigh more (idf over the candidate set), symbol
/// definitions and path matches get a boost, stopwords are dropped.
pub fn rank_locations(
    query: &str,
    candidates: &[(String, usize, String)],
    limit: usize,
) -> Vec<RankedLocation> {
    const STOP: &[&str] = &[
        "the", "a", "an", "where", "is", "are", "how", "does", "do", "what", "when", "which",
        "that", "this", "with", "for", "and", "code", "file", "function", "handled", "handling",
    ];
    let query_terms: Vec<String> = search_tokens(query)
        .into_iter()
        .filter(|t| !STOP.contains(&t.as_str()))
        .collect();
    if query_terms.is_empty() || candidates.is_empty() {
        return Vec::new();
    }
    let n = candidates.len() as f64;
    let mut df: HashMap<&str, usize> = HashMap::new();
    let candidate_tokens: Vec<Vec<String>> = candidates
        .iter()
        .map(|(path, _, text)| {
            let mut tokens = search_tokens(text);
            tokens.extend(search_tokens(path));
            tokens
        })
        .collect();
    for tokens in &candidate_tokens {
        for term in &query_terms {
            if tokens.iter().any(|t| t == term) {
                *df.entry(term.as_str()).or_insert(0) += 1;
            }
        }
    }
    let mut ranked: Vec<RankedLocation> = candidates
        .iter()
        .zip(&candidate_tokens)
        .filter_map(|((path, line, text), tokens)| {
            let mut score = 0.0f64;
            let mut matched = Vec::new();
            for term in &query_terms {
                let tf = tokens.iter().filter(|t| *t == term).count() as f64;
                if tf > 0.0 {
                    let idf = ((n + 1.0) / (*df.get(term.as_str()).unwrap_or(&1) as f64 + 0.5))
                        .ln()
                        + 1.0;
                    score += idf * (tf / (tf + 1.2));
                    matched.push(term.clone());
                }
            }
            if matched.is_empty() {
                return None;
            }
            // Coverage: matching more distinct query terms beats
            // repeating one term.
            score *= 0.5 + matched.len() as f64 / query_terms.len() as f64;
            let trimmed = text.trim_start();
            if [
                "fn ",
                "pub fn",
                "def ",
                "class ",
                "function ",
                "struct ",
                "impl ",
                "func ",
            ]
            .iter()
            .any(|kw| trimmed.starts_with(kw))
            {
                score *= 1.6;
            }
            if search_tokens(path).iter().any(|t| query_terms.contains(t)) {
                score *= 1.3;
            }
            Some(RankedLocation {
                path: path.clone(),
                line: *line,
                text: text.trim().chars().take(200).collect(),
                score,
                matched_terms: matched,
            })
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    ranked.truncate(limit.max(1));
    ranked
}

/// Mutation/property check plan for generated tests, by language:
/// the operators a mutation run should apply and the property shapes
/// worth asserting. Deterministic plan; execution is the caller's.
pub fn test_strengthening_plan(language: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let mutations = vec![
        "negate conditionals (== <-> !=, < <-> >=)",
        "off-by-one on bounds and lengths",
        "replace arithmetic (+ <-> -, * -> /)",
        "return default/empty instead of computed value",
        "drop a side effect / early-return",
        "swap argument order at call sites",
    ];
    let properties = match language.to_ascii_lowercase().as_str() {
        "rust" => vec![
            "round-trip: parse(serialize(x)) == x for generated x",
            "idempotence where the API claims it",
            "no panic on arbitrary byte/UTF-8 input (fuzz-shaped)",
            "ordering invariants hold after every operation",
        ],
        "python" => vec![
            "round-trip: loads(dumps(x)) == x (hypothesis strategies)",
            "invariant preserved across random operation sequences",
            "no exception type outside the documented set",
        ],
        _ => vec![
            "round-trip encode/decode identity",
            "idempotence and monotonicity where claimed",
            "boundary inputs: empty, single, maximal",
        ],
    };
    (mutations, properties)
}

// ---------- App-layer helpers: classification + rendering ----------

impl Authority {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Draft => "draft",
            Self::Write => "write",
            Self::Execute => "execute",
            Self::Delegate => "delegate",
            Self::Payment => "payment",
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

impl TrajectoryAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::CompressContext => "compress-context",
            Self::Relocalize => "relocalize",
            Self::AddVerifier => "add-verifier",
            Self::AskHuman => "ask-human",
            Self::Stop => "stop",
        }
    }
}

/// Token-boundary verb match: `token` equals `needle` or `needle` plus
/// a plain inflection suffix (`charges`, `deleting`, `creating`,
/// `payments`, `execution`). Substring containment never counts, so
/// `credit` does not match `edit`, `payload` does not match `pay`,
/// and `settings` does not match `set`.
fn authority_token_matches(token: &str, needle: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "s", "es", "d", "ed", "ing", "er", "ers", "ment", "ments", "ion", "ions", "able",
    ];
    if token == needle {
        return true;
    }
    if let Some(rest) = token.strip_prefix(needle)
        && SUFFIXES.contains(&rest)
    {
        return true;
    }
    // Drop-final-e stems: creating, charging, executing,
    // delegation, executable.
    if let Some(stem) = needle.strip_suffix('e')
        && let Some(rest) = token.strip_prefix(stem)
        && matches!(rest, "ing" | "ion" | "able" | "ed")
    {
        return true;
    }
    false
}

fn authority_hit(tokens: &[String], needles: &[&str]) -> bool {
    tokens
        .iter()
        .any(|token| needles.iter().any(|n| authority_token_matches(token, n)))
}

/// Non-escalating classes (execute/write/draft/read) from one token
/// set. A draft/compose verb wins over generic create/update — making
/// a draft commits nothing — unless a committing verb (send, delete,
/// publish, ...) is also present, which is a real write.
fn classify_routine(tokens: &[String]) -> Option<Authority> {
    let draft = authority_hit(tokens, &["draft", "compose", "preview", "propose"]);
    let committing = authority_hit(
        tokens,
        &[
            "send", "delete", "publish", "post", "upload", "commit", "push", "merge",
        ],
    );
    if draft && !committing {
        return Some(Authority::Draft);
    }
    if authority_hit(
        tokens,
        &[
            "execute", "exec", "run", "shell", "command", "eval", "script", "deploy", "install",
            "restart", "kill",
        ],
    ) {
        return Some(Authority::Execute);
    }
    if authority_hit(
        tokens,
        &[
            "delete", "write", "edit", "create", "update", "send", "remove", "post", "publish",
            "upload", "move", "rename", "insert", "patch", "commit", "push", "merge", "set", "add",
            "close", "approve", "modify", "save", "apply",
        ],
    ) {
        return Some(Authority::Write);
    }
    if draft {
        return Some(Authority::Draft);
    }
    if authority_hit(
        tokens,
        &[
            "get", "list", "read", "search", "fetch", "view", "show", "find", "query", "describe",
            "inspect", "lookup", "check", "status", "count",
        ],
    ) {
        return Some(Authority::Read);
    }
    None
}

/// Deterministic least-authority classification of one MCP tool from
/// its name + description (the server name only fills the returned
/// entry; it never classifies, so every tool on a payments server is
/// not automatically a payment tool).
///
/// Precedence, highest scrutiny first:
/// 1. Payment / Delegate keywords anywhere in name or description —
///    a server cannot talk its way out of scrutiny, so
///    `get_payment_status` and `read_agent_logs` still escalate.
/// 2. The tool name's routine verb (execute/write/draft/read) — the
///    name is the verb the server chose, so `read_file` described as
///    "read a file for editing" stays Read.
/// 3. The description's routine verb, when the name carries none
///    (`filesystem`: "write files to disk" is Write).
/// 4. Unknown: Execute with policy approval, matching the lattice's
///    unknown-tool scrutiny.
///
/// `requires_policy_approval` is set for Execute, Delegate, and
/// Payment (the classes that always need a deterministic gate outside
/// the model); Read/Draft/Write run under the normal per-call
/// permission flow.
pub fn classify_tool_authority(server: &str, tool: &str, description: &str) -> ToolAuthority {
    let name_tokens = search_tokens(tool);
    let description_tokens = search_tokens(description);
    let everywhere: Vec<String> = name_tokens
        .iter()
        .chain(description_tokens.iter())
        .cloned()
        .collect();
    let authority = if authority_hit(
        &everywhere,
        &[
            "payment", "pay", "charge", "purchase", "refund", "checkout", "payout", "billing",
            "withdraw",
        ],
    ) {
        Authority::Payment
    } else if authority_hit(&everywhere, &["delegate", "spawn", "agent", "subagent"]) {
        Authority::Delegate
    } else if let Some(level) = classify_routine(&name_tokens) {
        level
    } else if let Some(level) = classify_routine(&description_tokens) {
        level
    } else {
        Authority::Execute
    };
    ToolAuthority {
        server: server.to_string(),
        tool: tool.to_string(),
        authority,
        requires_policy_approval: matches!(
            authority,
            Authority::Execute | Authority::Delegate | Authority::Payment
        ),
    }
}

impl AuthorityLattice {
    /// Classify one tool from its name + description and register the
    /// result, returning the registered entry for display/logging.
    pub fn register_classified(
        &mut self,
        server: &str,
        tool: &str,
        description: &str,
    ) -> ToolAuthority {
        let entry = classify_tool_authority(server, tool, description);
        self.register(entry.clone());
        entry
    }

    pub fn registered_count(&self) -> usize {
        self.tools.len()
    }

    /// Deterministic rendering for both surfaces: header, then one
    /// sorted line per registered tool (HashMap order never leaks).
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "authority lattice: {} tools registered · {} decisions logged",
            self.tools.len(),
            self.decision_log.len()
        )];
        if self.tools.is_empty() {
            lines.push("  (no tools registered)".to_string());
            return lines;
        }
        let mut entries: Vec<&ToolAuthority> = self.tools.values().collect();
        entries.sort_by(|a, b| a.server.cmp(&b.server).then_with(|| a.tool.cmp(&b.tool)));
        for entry in entries {
            lines.push(format!(
                "  {}__{}: {}{}",
                entry.server,
                entry.tool,
                entry.authority.label(),
                if entry.requires_policy_approval {
                    " (policy approval required)"
                } else {
                    ""
                }
            ));
        }
        lines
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

impl TrajectoryMonitor {
    /// Clear every observation, patch record, and counter (new turn /
    /// new task starts from a healthy trajectory).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Rendering for both surfaces: the action the monitor would take
    /// at this budget fraction, why, and the counters behind it.
    pub fn lines(&self, budget_fraction_used: f64) -> Vec<String> {
        let action = self.action(budget_fraction_used);
        let budget_percent = if budget_fraction_used.is_finite() {
            budget_fraction_used.max(0.0) * 100.0
        } else {
            0.0
        };
        vec![
            format!(
                "trajectory: {} — {}",
                action.label(),
                Self::intervention(action)
            ),
            format!(
                "  steps since milestone: {} · patch oscillations: {} · repeated observations (>=3): {}",
                self.steps_since_milestone,
                self.patch_oscillations,
                self.repeated_observations()
            ),
            format!(
                "  distinct observations: {} · patches recorded: {} · budget used: {:.0}%",
                self.observations.len(),
                self.patch_history.len(),
                budget_percent
            ),
        ]
    }
}

impl TaskFeatures {
    /// Deterministic routing features from counted workspace signals —
    /// no model guess anywhere in the derivation:
    /// - `implicated_files` is `changed_files` verbatim.
    /// - Localization confidence follows the implicated-file count
    ///   (1 file: 0.92, 2-4: 0.70, 5-8: 0.50, more: 0.35, none: 0.25);
    ///   open diagnostics are corroborating evidence (+0.03 when files
    ///   are implicated, 0.45 with diagnostics but no file).
    /// - A failing test is an executable oracle, so it both sets
    ///   `has_failing_test` and counts as complete requirements.
    /// - `cross_cutting` at 9+ changed files or blast radius 12+.
    /// - Blast radius never drops below the changed-file count (a
    ///   caller passing 0 means "unknown", not "nothing depends on
    ///   this").
    pub fn from_signals(
        changed_files: usize,
        diagnostics: usize,
        failing_tests: usize,
        blast_radius: usize,
        irreversible: bool,
    ) -> TaskFeatures {
        let blast_radius = blast_radius.max(changed_files);
        let localization_confidence: f64 = match changed_files {
            1 => 0.92,
            2..=4 => 0.70,
            5..=8 => 0.50,
            9.. => 0.35,
            0 if diagnostics > 0 => 0.45,
            0 => 0.25,
        };
        let localization_confidence = if diagnostics > 0 && changed_files > 0 {
            (localization_confidence + 0.03).min(0.95)
        } else {
            localization_confidence
        };
        TaskFeatures {
            implicated_files: changed_files,
            localization_confidence,
            has_failing_test: failing_tests > 0,
            requirements_complete: failing_tests > 0,
            cross_cutting: changed_files >= 9 || blast_radius >= 12,
            blast_radius,
            irreversible,
        }
    }
}

impl AutonomyDecision {
    /// Rendering for both surfaces: level, rationale, escalation
    /// trigger — the decision is always explainable in one glance.
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!("autonomy: {}", self.level.label()),
            format!("  rationale: {}", self.rationale),
            format!("  escalate if: {}", self.escalate_if),
        ]
    }
}

impl RunEconomics {
    /// Record one attempt's spend. Pair with exactly one of
    /// `record_accepted` / `record_rejected` when the outcome lands.
    /// Negative or non-finite costs are ignored rather than allowed
    /// to poison the cost-per-accepted ledger.
    pub fn record_attempt(&mut self, tokens: u64, cost_usd: f64) {
        self.attempts += 1;
        self.tokens += tokens;
        if cost_usd.is_finite() && cost_usd > 0.0 {
            self.cost_usd += cost_usd;
        }
    }

    /// Record a human-accepted result and the review time it cost.
    pub fn record_accepted(&mut self, review_minutes: f64) {
        self.accepted += 1;
        if review_minutes.is_finite() && review_minutes > 0.0 {
            self.human_review_minutes += review_minutes;
        }
    }

    /// Record a rejected result. `false_reject` marks a rejection
    /// later judged wrong (the work was actually acceptable) — the
    /// false-rejection side of the evaluation ledger.
    pub fn record_rejected(&mut self, false_reject: bool) {
        if false_reject {
            self.false_rejects += 1;
        }
    }
}

// ---------- UE-381: verification-gate execution state machine ----------

impl VerificationKind {
    /// Hard-fail kinds: a failure aborts the gate and caps PatchProof
    /// confidence (same set `PatchProof::confidence` already uses).
    pub fn is_hard_fail(self) -> bool {
        matches!(
            self,
            Self::RegressionTests | Self::HiddenTests | Self::SecurityScan
        )
    }

    /// Every kind, heaviest independence weight first.
    pub fn all_by_weight() -> [VerificationKind; 8] {
        [
            Self::HiddenTests,
            Self::RegressionTests,
            Self::MutationTesting,
            Self::PropertyTests,
            Self::IndependentReview,
            Self::StaticAnalysis,
            Self::SecurityScan,
            Self::SelfReview,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateStepState {
    Pending,
    Running,
    Passed,
    Failed,
    Skipped,
}

impl GateStepState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug)]
pub struct GateStep {
    pub kind: VerificationKind,
    pub state: GateStepState,
    pub duration_ms: Option<u64>,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateVerdict {
    NotStarted,
    Running,
    Passed,
    Failed,
    /// Finished, but evidence is incomplete (a step was skipped).
    Incomplete,
}

impl GateVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotStarted => "not-started",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Incomplete => "incomplete",
        }
    }
}

/// Ordered execution of verification steps for one patch. The caller
/// (agent runner / CI probe) performs each check; this machine owns
/// sequencing, hard-fail abort, timing, and PatchProof ingestion, so
/// TUI and desktop render identical gate state. A hard-fail failure
/// skips every remaining pending step: later evidence cannot average
/// away a failing regression/hidden/security check.
#[derive(Clone, Debug, Default)]
pub struct GateRun {
    steps: Vec<GateStep>,
    started: bool,
}

impl GateRun {
    /// Gate over `kinds` in the given order; duplicates collapse to
    /// their first occurrence.
    pub fn new(kinds: impl IntoIterator<Item = VerificationKind>) -> Self {
        let mut steps: Vec<GateStep> = Vec::new();
        for kind in kinds {
            if !steps.iter().any(|s| s.kind == kind) {
                steps.push(GateStep {
                    kind,
                    state: GateStepState::Pending,
                    duration_ms: None,
                    detail: String::new(),
                });
            }
        }
        Self {
            steps,
            started: false,
        }
    }

    /// Full flagship gate: cheap static/security first, execution
    /// evidence next, independent review, self-review last (weakest).
    pub fn standard() -> Self {
        Self::new([
            VerificationKind::StaticAnalysis,
            VerificationKind::SecurityScan,
            VerificationKind::RegressionTests,
            VerificationKind::PropertyTests,
            VerificationKind::MutationTesting,
            VerificationKind::HiddenTests,
            VerificationKind::IndependentReview,
            VerificationKind::SelfReview,
        ])
    }

    pub fn steps(&self) -> &[GateStep] {
        &self.steps
    }

    pub fn current(&self) -> Option<VerificationKind> {
        self.steps
            .iter()
            .find(|s| s.state == GateStepState::Running)
            .map(|s| s.kind)
    }

    /// Start the gate: mark the first pending step running. Idempotent
    /// while a step is running (returns that step); `None` when no
    /// pending step remains.
    pub fn start(&mut self) -> Option<VerificationKind> {
        self.started = true;
        if let Some(kind) = self.current() {
            return Some(kind);
        }
        let step = self
            .steps
            .iter_mut()
            .find(|s| s.state == GateStepState::Pending)?;
        step.state = GateStepState::Running;
        Some(step.kind)
    }

    /// Advance to the next step to execute (starts the gate if needed).
    pub fn next(&mut self) -> Option<VerificationKind> {
        self.start()
    }

    /// Record the running step's outcome. Hard-fail failures abort the
    /// remaining pending steps (marked skipped with the reason).
    pub fn record(
        &mut self,
        passed: bool,
        duration_ms: u64,
        detail: impl Into<String>,
    ) -> Result<GateVerdict, String> {
        let detail = detail.into();
        let index = self
            .steps
            .iter()
            .position(|s| s.state == GateStepState::Running)
            .ok_or_else(|| "gate: no running step to record".to_string())?;
        let kind = self.steps[index].kind;
        self.steps[index].state = if passed {
            GateStepState::Passed
        } else {
            GateStepState::Failed
        };
        self.steps[index].duration_ms = Some(duration_ms);
        self.steps[index].detail = detail;
        if !passed && kind.is_hard_fail() {
            for step in &mut self.steps {
                if step.state == GateStepState::Pending {
                    step.state = GateStepState::Skipped;
                    step.detail = format!("aborted: hard failure in {kind:?}");
                }
            }
        }
        Ok(self.verdict())
    }

    /// Skip the running step with a stated reason (e.g. no hidden-test
    /// harness in this repo). Skipping never fabricates a pass.
    pub fn skip_current(&mut self, detail: impl Into<String>) -> Result<GateVerdict, String> {
        let index = self
            .steps
            .iter()
            .position(|s| s.state == GateStepState::Running)
            .ok_or_else(|| "gate: no running step to skip".to_string())?;
        self.steps[index].state = GateStepState::Skipped;
        self.steps[index].detail = detail.into();
        Ok(self.verdict())
    }

    /// Abort the whole gate: running and pending steps become skipped.
    pub fn abort(&mut self, detail: impl Into<String>) {
        let detail = detail.into();
        self.started = true;
        for step in &mut self.steps {
            if matches!(step.state, GateStepState::Pending | GateStepState::Running) {
                step.state = GateStepState::Skipped;
                step.detail = format!("aborted: {detail}");
            }
        }
    }

    pub fn verdict(&self) -> GateVerdict {
        if self.steps.is_empty() {
            return GateVerdict::Incomplete;
        }
        if !self.started {
            return GateVerdict::NotStarted;
        }
        if self
            .steps
            .iter()
            .any(|s| matches!(s.state, GateStepState::Pending | GateStepState::Running))
        {
            return GateVerdict::Running;
        }
        if self.steps.iter().any(|s| s.state == GateStepState::Failed) {
            return GateVerdict::Failed;
        }
        if self.steps.iter().any(|s| s.state == GateStepState::Skipped) {
            return GateVerdict::Incomplete;
        }
        GateVerdict::Passed
    }

    pub fn is_complete(&self) -> bool {
        matches!(
            self.verdict(),
            GateVerdict::Passed | GateVerdict::Failed | GateVerdict::Incomplete
        )
    }

    pub fn count(&self, state: GateStepState) -> usize {
        self.steps.iter().filter(|s| s.state == state).count()
    }

    pub fn total_duration_ms(&self) -> u64 {
        self.steps.iter().filter_map(|s| s.duration_ms).sum()
    }

    /// Fold finished steps into a PatchProof bundle. Passed/failed
    /// steps become verification results (duration appended to the
    /// detail); skipped steps become stated assumptions, never
    /// results. Returns the number of results ingested.
    pub fn ingest_into(&self, proof: &mut PatchProof) -> usize {
        let mut ingested = 0;
        for step in &self.steps {
            match step.state {
                GateStepState::Passed | GateStepState::Failed => {
                    let duration = step
                        .duration_ms
                        .map(|ms| format!(" ({ms}ms)"))
                        .unwrap_or_default();
                    proof.add_result(
                        step.kind,
                        step.state == GateStepState::Passed,
                        format!("{}{duration}", step.detail),
                    );
                    ingested += 1;
                }
                GateStepState::Skipped => {
                    proof
                        .assumptions
                        .push(format!("gate skipped {:?}: {}", step.kind, step.detail));
                }
                GateStepState::Pending | GateStepState::Running => {}
            }
        }
        ingested
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "verification gate: {} · {}/{} passed · {} failed · {} skipped · {}ms",
            self.verdict().label(),
            self.count(GateStepState::Passed),
            self.steps.len(),
            self.count(GateStepState::Failed),
            self.count(GateStepState::Skipped),
            self.total_duration_ms()
        )];
        if self.steps.is_empty() {
            lines.push("  (no steps)".to_string());
            return lines;
        }
        for step in &self.steps {
            let duration = step
                .duration_ms
                .map(|ms| format!(" {ms}ms"))
                .unwrap_or_default();
            let detail = if step.detail.is_empty() {
                String::new()
            } else {
                format!(": {}", step.detail)
            };
            lines.push(format!(
                "  [{}] {:?} (weight {:.2}){duration}{detail}",
                step.state.label(),
                step.kind,
                step.kind.weight()
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

// ---------- UE-382: PatchProof evidence portfolio scoring ----------

#[derive(Clone, Debug)]
pub struct EvidenceScore {
    pub kind: VerificationKind,
    pub weight: f64,
    /// `None` = no result of this kind; `Some(false)` = at least one
    /// failure (a failure dominates passes of the same kind).
    pub passed: Option<bool>,
    /// Weighted contribution toward full coverage (weight when passed).
    pub contribution: f64,
    /// Contribution as a share of the maximum possible portfolio.
    pub share: f64,
    pub status: String,
}

#[derive(Clone, Debug)]
pub struct EvidencePortfolio {
    pub scores: Vec<EvidenceScore>,
    /// Existing PatchProof weighted confidence (0.0..=1.0).
    pub confidence: f64,
    /// Present-evidence weight / maximum possible weight.
    pub coverage: f64,
    /// Estimated probability this patch is wrong if accepted now.
    pub false_acceptance_risk: f64,
    /// Ordered remediation steps, heaviest missing evidence first.
    pub remediation: Vec<String>,
}

impl EvidencePortfolio {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "evidence portfolio: confidence {:.0}% · coverage {:.0}% · false-acceptance risk {:.0}%",
            self.confidence * 100.0,
            self.coverage * 100.0,
            self.false_acceptance_risk * 100.0
        )];
        for score in &self.scores {
            lines.push(format!(
                "  {:?}: {} · weight {:.2} · contribution {:.2} ({:.0}% of max)",
                score.kind,
                score.status,
                score.weight,
                score.contribution,
                score.share * 100.0
            ));
        }
        if self.remediation.is_empty() {
            lines.push("  remediation: none — portfolio complete".to_string());
        } else {
            lines.push("  remediation (heaviest first):".to_string());
            for (i, step) in self.remediation.iter().enumerate() {
                lines.push(format!("    {}. {step}", i + 1));
            }
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

fn remediation_action(kind: VerificationKind) -> &'static str {
    match kind {
        VerificationKind::HiddenTests => {
            "run held-out/hidden tests the patch author never saw"
        }
        VerificationKind::RegressionTests => "run the existing regression suite",
        VerificationKind::MutationTesting => {
            "run mutation testing to prove the tests can actually fail"
        }
        VerificationKind::PropertyTests => "add/run property tests over the changed invariants",
        VerificationKind::IndependentReview => {
            "get an independent review (different model or human, limited context)"
        }
        VerificationKind::StaticAnalysis => "run static analysis / typecheck / lint",
        VerificationKind::SecurityScan => "run a security scan over the diff",
        VerificationKind::SelfReview => "record a self-review (weakest evidence; never alone)",
    }
}

impl PatchProof {
    /// Per-kind weighted breakdown over the full evidence portfolio,
    /// false-acceptance risk if accepted now, and a remediation plan
    /// ordered by evidence weight. Risk is a deterministic estimate,
    /// not a guarantee: missing coverage, low confidence, absent
    /// execution evidence, and self-review-only bundles all raise it.
    pub fn evidence_portfolio(&self) -> EvidencePortfolio {
        let max_weight: f64 = VerificationKind::all_by_weight()
            .iter()
            .map(|k| k.weight())
            .sum();
        let mut scores = Vec::new();
        let mut present_weight = 0.0;
        for kind in VerificationKind::all_by_weight() {
            let results: Vec<&VerificationResult> =
                self.results.iter().filter(|r| r.kind == kind).collect();
            let passed = if results.is_empty() {
                None
            } else if results.iter().any(|r| !r.passed) {
                Some(false)
            } else {
                Some(true)
            };
            if passed.is_some() {
                present_weight += kind.weight();
            }
            let contribution = if passed == Some(true) {
                kind.weight()
            } else {
                0.0
            };
            scores.push(EvidenceScore {
                kind,
                weight: kind.weight(),
                passed,
                contribution,
                share: contribution / max_weight,
                status: match passed {
                    Some(true) => "passed".to_string(),
                    Some(false) => "FAILED".to_string(),
                    None => "missing".to_string(),
                },
            });
        }
        let coverage = present_weight / max_weight;
        let confidence = self.confidence();
        let has_execution = self.results.iter().any(|r| {
            r.passed
                && matches!(
                    r.kind,
                    VerificationKind::RegressionTests
                        | VerificationKind::HiddenTests
                        | VerificationKind::PropertyTests
                        | VerificationKind::MutationTesting
                )
        });
        let only_self_review = !self.results.is_empty()
            && self
                .results
                .iter()
                .all(|r| r.kind == VerificationKind::SelfReview);
        let mut risk = (1.0 - coverage) * 0.45 + (1.0 - confidence) * 0.35;
        if !has_execution {
            risk += 0.20;
        }
        if only_self_review {
            risk += 0.15;
        }
        let false_acceptance_risk = risk.clamp(0.0, 0.98);
        EvidencePortfolio {
            scores,
            confidence,
            coverage,
            false_acceptance_risk,
            remediation: self.remediation_plan(),
        }
    }

    pub fn false_acceptance_risk(&self) -> f64 {
        self.evidence_portfolio().false_acceptance_risk
    }

    /// What to do next, ordered by evidence weight: fix hard failures
    /// first (they cap confidence), then add the heaviest missing
    /// evidence, then fix remaining failures. Empty only when every
    /// kind is present and passing.
    pub fn remediation_plan(&self) -> Vec<String> {
        let mut plan = Vec::new();
        for kind in VerificationKind::all_by_weight() {
            let failed = self.results.iter().any(|r| r.kind == kind && !r.passed);
            if failed && kind.is_hard_fail() {
                plan.push(format!(
                    "fix the failing {kind:?} first: hard failures cap confidence at 25%"
                ));
            }
        }
        for kind in VerificationKind::all_by_weight() {
            if !self.results.iter().any(|r| r.kind == kind) {
                plan.push(format!(
                    "add {:?} (weight {:.2}): {}",
                    kind,
                    kind.weight(),
                    remediation_action(kind)
                ));
            }
        }
        for kind in VerificationKind::all_by_weight() {
            let failed = self.results.iter().any(|r| r.kind == kind && !r.passed);
            if failed && !kind.is_hard_fail() {
                plan.push(format!(
                    "fix the failing {kind:?} (weight {:.2}): {}",
                    kind.weight(),
                    remediation_action(kind)
                ));
            }
        }
        plan
    }

    pub fn portfolio_lines(&self) -> Vec<String> {
        self.evidence_portfolio().lines()
    }
}

// ---------- UE-383: provider-usage ingestion + budget forecast ----------

#[derive(Clone, Debug)]
pub struct ProviderUsageEvent {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub latency_ms: u64,
    /// Whether this call's output was accepted (human or verifier).
    pub accepted: bool,
}

impl ProviderUsageEvent {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }

    fn sanitized_cost(&self) -> f64 {
        if self.cost_usd.is_finite() && self.cost_usd > 0.0 {
            self.cost_usd
        } else {
            0.0
        }
    }
}

#[derive(Clone, Debug)]
pub struct ModelUsageRollup {
    pub model: String,
    pub events: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub accepted: u32,
    pub avg_latency_ms: f64,
    pub acceptance_rate: f64,
    pub cost_per_accepted: Option<f64>,
}

impl ModelUsageRollup {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }
}

#[derive(Clone, Debug)]
pub struct BudgetForecast {
    pub budget_usd: f64,
    pub spent_usd: f64,
    pub remaining_usd: f64,
    pub burn_per_event_usd: f64,
    pub burn_per_accepted_usd: Option<f64>,
    /// Events the remaining budget buys at the observed burn rate.
    pub projected_events_remaining: Option<f64>,
    /// Accepted results the remaining budget buys at observed rates.
    pub projected_accepted_remaining: Option<f64>,
    /// Projected total spend if `planned_events` more calls run.
    pub projected_total_usd: f64,
    pub over_budget_by_usd: f64,
}

impl BudgetForecast {
    pub fn lines(&self) -> Vec<String> {
        vec![
            format!(
                "budget forecast: spent ${:.2} of ${:.2} · remaining ${:.2} · burn ${:.4}/event",
                self.spent_usd, self.budget_usd, self.remaining_usd, self.burn_per_event_usd
            ),
            format!(
                "  projected events remaining: {} · projected accepted remaining: {}",
                self.projected_events_remaining
                    .map(|n| format!("{n:.1}"))
                    .unwrap_or_else(|| "n/a".into()),
                self.projected_accepted_remaining
                    .map(|n| format!("{n:.1}"))
                    .unwrap_or_else(|| "n/a".into())
            ),
            format!(
                "  projected total at planned volume: ${:.2} · over budget by ${:.2}",
                self.projected_total_usd, self.over_budget_by_usd
            ),
        ]
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

/// Append-only provider usage ledger. Feeds `RunEconomics` exactly
/// once per event (ingestion is watermarked, never double-counted)
/// and answers per-model cost-per-accepted plus budget burn.
#[derive(Clone, Debug, Default)]
pub struct UsageLedger {
    events: Vec<ProviderUsageEvent>,
    ingested: usize,
}

impl UsageLedger {
    pub fn record(&mut self, event: ProviderUsageEvent) {
        // Bounded memory, oldest first; the ingestion watermark moves
        // with eviction so already-ingested events are never re-fed.
        const MAX_EVENTS: usize = 4096;
        if self.events.len() >= MAX_EVENTS {
            self.events.remove(0);
            self.ingested = self.ingested.saturating_sub(1);
        }
        self.events.push(event);
    }

    pub fn record_usage(
        &mut self,
        model: impl Into<String>,
        input_tokens: u64,
        output_tokens: u64,
        cost_usd: f64,
        latency_ms: u64,
        accepted: bool,
    ) {
        self.record(ProviderUsageEvent {
            model: model.into(),
            input_tokens,
            output_tokens,
            cost_usd,
            latency_ms,
            accepted,
        });
    }

    pub fn events(&self) -> &[ProviderUsageEvent] {
        &self.events
    }

    pub fn total_cost_usd(&self) -> f64 {
        self.events.iter().map(|e| e.sanitized_cost()).sum()
    }

    pub fn total_tokens(&self) -> u64 {
        self.events.iter().map(|e| e.total_tokens()).sum()
    }

    pub fn accepted_count(&self) -> u32 {
        self.events.iter().filter(|e| e.accepted).count() as u32
    }

    /// Per-model rollup, highest spend first (name breaks ties, so
    /// rendering is deterministic).
    pub fn rollups(&self) -> Vec<ModelUsageRollup> {
        let mut models: Vec<String> = Vec::new();
        for event in &self.events {
            if !models.contains(&event.model) {
                models.push(event.model.clone());
            }
        }
        let mut rollups: Vec<ModelUsageRollup> = models
            .into_iter()
            .map(|model| {
                let mine: Vec<&ProviderUsageEvent> =
                    self.events.iter().filter(|e| e.model == model).collect();
                let events = mine.len() as u32;
                let accepted = mine.iter().filter(|e| e.accepted).count() as u32;
                let cost_usd: f64 = mine.iter().map(|e| e.sanitized_cost()).sum();
                ModelUsageRollup {
                    model,
                    events,
                    input_tokens: mine.iter().map(|e| e.input_tokens).sum(),
                    output_tokens: mine.iter().map(|e| e.output_tokens).sum(),
                    cost_usd,
                    accepted,
                    avg_latency_ms: if events > 0 {
                        mine.iter().map(|e| e.latency_ms).sum::<u64>() as f64 / events as f64
                    } else {
                        0.0
                    },
                    acceptance_rate: if events > 0 {
                        accepted as f64 / events as f64
                    } else {
                        0.0
                    },
                    cost_per_accepted: (accepted > 0)
                        .then(|| cost_usd / accepted as f64),
                }
            })
            .collect();
        rollups.sort_by(|a, b| {
            b.cost_usd
                .partial_cmp(&a.cost_usd)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.model.cmp(&b.model))
        });
        rollups
    }

    pub fn cost_per_accepted_for(&self, model: &str) -> Option<f64> {
        self.rollups()
            .into_iter()
            .find(|r| r.model == model)
            .and_then(|r| r.cost_per_accepted)
    }

    /// Cheapest model per accepted result (the capability-routing
    /// answer), `None` until some model has an accepted result.
    pub fn cheapest_per_accepted(&self) -> Option<ModelUsageRollup> {
        self.rollups()
            .into_iter()
            .filter(|r| r.cost_per_accepted.is_some())
            .min_by(|a, b| {
                a.cost_per_accepted
                    .partial_cmp(&b.cost_per_accepted)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    /// Burn forecast against `budget_usd` if `planned_events` more
    /// calls run at the observed average cost/acceptance.
    pub fn forecast(&self, budget_usd: f64, planned_events: usize) -> BudgetForecast {
        let budget = if budget_usd.is_finite() && budget_usd > 0.0 {
            budget_usd
        } else {
            0.0
        };
        let spent = self.total_cost_usd();
        let remaining = (budget - spent).max(0.0);
        let burn_per_event = if self.events.is_empty() {
            0.0
        } else {
            spent / self.events.len() as f64
        };
        let accepted = self.accepted_count();
        let burn_per_accepted =
            (accepted > 0).then(|| spent / accepted as f64);
        let projected_total = spent + burn_per_event * planned_events as f64;
        BudgetForecast {
            budget_usd: budget,
            spent_usd: spent,
            remaining_usd: remaining,
            burn_per_event_usd: burn_per_event,
            burn_per_accepted_usd: burn_per_accepted,
            projected_events_remaining: (burn_per_event > 0.0)
                .then(|| remaining / burn_per_event),
            projected_accepted_remaining: burn_per_accepted
                .filter(|b| *b > 0.0)
                .map(|b| remaining / b),
            projected_total_usd: projected_total,
            over_budget_by_usd: (projected_total - budget).max(0.0),
        }
    }

    /// Feed not-yet-ingested events into `RunEconomics`. Watermarked:
    /// calling twice never double-counts. Returns events ingested.
    pub fn ingest_into(&mut self, economics: &mut RunEconomics) -> usize {
        let mut count = 0;
        while self.ingested < self.events.len() {
            let event = &self.events[self.ingested];
            economics.attempts += 1;
            economics.tokens += event.total_tokens();
            economics.cost_usd += event.sanitized_cost();
            if event.accepted {
                economics.accepted += 1;
            }
            self.ingested += 1;
            count += 1;
        }
        count
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "usage ledger: {} events · {} tokens · ${:.2} · {} accepted",
            self.events.len(),
            self.total_tokens(),
            self.total_cost_usd(),
            self.accepted_count()
        )];
        if self.events.is_empty() {
            lines.push("  (no usage recorded)".to_string());
            return lines;
        }
        for rollup in self.rollups() {
            lines.push(format!(
                "  {}: {} events · {} tokens ({} in / {} out) · ${:.2} · {:.0}% accepted · cost/accepted {} · avg {:.0}ms",
                rollup.model,
                rollup.events,
                rollup.total_tokens(),
                rollup.input_tokens,
                rollup.output_tokens,
                rollup.cost_usd,
                rollup.acceptance_rate * 100.0,
                rollup
                    .cost_per_accepted
                    .map(|c| format!("${c:.2}"))
                    .unwrap_or_else(|| "n/a".into()),
                rollup.avg_latency_ms
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

// ---------- UE-384: AutonomyRouter regret learning ----------

#[derive(Clone, Debug)]
pub struct StrategyRegret {
    pub level: AutonomyLevel,
    pub closed: usize,
    pub accepted: usize,
    pub escalated: usize,
    pub failed: usize,
    /// Summed regret: under-routing (escalated/failed at a cheap
    /// level) counts most; accepted multi-trajectory counts 0.25 as
    /// an over-routing upper bound (a cheaper level might have won).
    pub regret: f64,
    pub regret_rate: f64,
    pub acceptance_rate: f64,
    pub avg_tokens: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutingAdjustment {
    CollectMoreData,
    Hold,
    /// Route borderline tasks one level higher than today.
    EscalateEarlier,
    /// Try one level lower for borderline tasks.
    Deescalate,
    /// Cheap level is winning: widen what routes to it.
    ExpandCheapRouting,
}

impl RoutingAdjustment {
    pub fn label(self) -> &'static str {
        match self {
            Self::CollectMoreData => "collect-more-data",
            Self::Hold => "hold",
            Self::EscalateEarlier => "escalate-earlier",
            Self::Deescalate => "de-escalate",
            Self::ExpandCheapRouting => "expand-cheap-routing",
        }
    }
}

#[derive(Clone, Debug)]
pub struct RoutingRecommendation {
    pub level: AutonomyLevel,
    pub adjustment: RoutingAdjustment,
    pub rationale: String,
}

#[derive(Clone, Debug)]
pub struct RoutingCalibration {
    pub strategies: Vec<StrategyRegret>,
    pub recommendations: Vec<RoutingRecommendation>,
    pub closed: usize,
    pub overall_regret_rate: f64,
}

impl RoutingCalibration {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "routing calibration: {} closed · overall regret rate {:.2}",
            self.closed, self.overall_regret_rate
        )];
        for s in &self.strategies {
            lines.push(format!(
                "  {}: {} closed · {:.0}% accepted · {} escalated · {} failed · regret {:.2} ({:.2}/task) · avg {:.0} tokens",
                s.level.label(),
                s.closed,
                s.acceptance_rate * 100.0,
                s.escalated,
                s.failed,
                s.regret,
                s.regret_rate,
                s.avg_tokens
            ));
        }
        for r in &self.recommendations {
            lines.push(format!(
                "  -> {}: {} — {}",
                r.level.label(),
                r.adjustment.label(),
                r.rationale
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

fn record_regret(record: &RouteRecord) -> f64 {
    match record.outcome {
        Some(RouteOutcome::Escalated) => match record.level {
            AutonomyLevel::MultiTrajectory => 0.5,
            _ => 1.0,
        },
        Some(RouteOutcome::Failed) => match record.level {
            AutonomyLevel::Deterministic | AutonomyLevel::Agentless => 1.0,
            AutonomyLevel::SingleAgent => 0.75,
            AutonomyLevel::MultiTrajectory => 0.5,
        },
        Some(RouteOutcome::Accepted) => match record.level {
            AutonomyLevel::MultiTrajectory => 0.25,
            _ => 0.0,
        },
        None => 0.0,
    }
}

impl RoutingLog {
    /// Regret per autonomy strategy over closed records, cheapest
    /// level first. Levels with no closed records report zeroes.
    pub fn strategy_regret(&self) -> Vec<StrategyRegret> {
        [
            AutonomyLevel::Deterministic,
            AutonomyLevel::Agentless,
            AutonomyLevel::SingleAgent,
            AutonomyLevel::MultiTrajectory,
        ]
        .into_iter()
        .map(|level| {
            let mine: Vec<&RouteRecord> = self
                .records
                .iter()
                .filter(|r| r.level == level && r.outcome.is_some())
                .collect();
            let closed = mine.len();
            let count = |outcome: RouteOutcome| {
                mine.iter().filter(|r| r.outcome == Some(outcome)).count()
            };
            let accepted = count(RouteOutcome::Accepted);
            let regret: f64 = mine.iter().map(|r| record_regret(r)).sum();
            StrategyRegret {
                level,
                closed,
                accepted,
                escalated: count(RouteOutcome::Escalated),
                failed: count(RouteOutcome::Failed),
                regret,
                regret_rate: if closed > 0 {
                    regret / closed as f64
                } else {
                    0.0
                },
                acceptance_rate: if closed > 0 {
                    accepted as f64 / closed as f64
                } else {
                    0.0
                },
                avg_tokens: if closed > 0 {
                    mine.iter().map(|r| r.tokens).sum::<u64>() as f64 / closed as f64
                } else {
                    0.0
                },
            }
        })
        .collect()
    }

    /// Calibration report: per-strategy regret plus a concrete
    /// threshold adjustment per level. Deterministic rules:
    /// <3 closed = collect more data; regret rate >= 0.40 below the
    /// top level = escalate earlier; multi-trajectory accepting
    /// >=90% over >=5 with no escalation/failure = de-escalate
    /// borderline work; cheap levels accepting >=90% with regret
    /// rate <= 0.10 = expand cheap routing; otherwise hold.
    pub fn calibration(&self) -> RoutingCalibration {
        let strategies = self.strategy_regret();
        let closed: usize = strategies.iter().map(|s| s.closed).sum();
        let total_regret: f64 = strategies.iter().map(|s| s.regret).sum();
        let recommendations = strategies
            .iter()
            .map(|s| {
                let (adjustment, rationale) = if s.closed < 3 {
                    (
                        RoutingAdjustment::CollectMoreData,
                        format!("only {} closed tasks at this level", s.closed),
                    )
                } else if s.regret_rate >= 0.40
                    && s.level != AutonomyLevel::MultiTrajectory
                {
                    (
                        RoutingAdjustment::EscalateEarlier,
                        format!(
                            "regret {:.2}/task: borderline tasks should start one level higher",
                            s.regret_rate
                        ),
                    )
                } else if s.level == AutonomyLevel::MultiTrajectory
                    && s.closed >= 5
                    && s.acceptance_rate >= 0.90
                    && s.escalated == 0
                    && s.failed == 0
                {
                    (
                        RoutingAdjustment::Deescalate,
                        "multi-trajectory always wins cleanly: try single-agent first on borderline tasks"
                            .to_string(),
                    )
                } else if matches!(
                    s.level,
                    AutonomyLevel::Deterministic | AutonomyLevel::Agentless
                ) && s.acceptance_rate >= 0.90
                    && s.regret_rate <= 0.10
                {
                    (
                        RoutingAdjustment::ExpandCheapRouting,
                        format!(
                            "{:.0}% accepted at regret {:.2}/task: widen what routes here",
                            s.acceptance_rate * 100.0,
                            s.regret_rate
                        ),
                    )
                } else {
                    (
                        RoutingAdjustment::Hold,
                        format!(
                            "{:.0}% accepted, regret {:.2}/task: thresholds calibrated",
                            s.acceptance_rate * 100.0,
                            s.regret_rate
                        ),
                    )
                };
                RoutingRecommendation {
                    level: s.level,
                    adjustment,
                    rationale,
                }
            })
            .collect();
        RoutingCalibration {
            strategies,
            recommendations,
            closed,
            overall_regret_rate: if closed > 0 {
                total_regret / closed as f64
            } else {
                0.0
            },
        }
    }

    pub fn calibration_lines(&self) -> Vec<String> {
        self.calibration().lines()
    }
}

// ---------- UE-385: branchable RepoContext ----------

/// Subject of a claim for conflict detection: the `subject:` prefix
/// before the first colon (`auth: uses JWT` -> subject `auth`), when
/// present and short. Claims without a subject prefix key on their
/// full normalized text, so they can duplicate but never conflict.
fn claim_subject(text: &str) -> String {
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

fn sweep_claims(claims: &mut [Claim], revisions: &HashMap<String, String>) -> StalenessSweep {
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
    claims: Vec<Claim>,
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

    pub fn staleness_sweep(
        &mut self,
        revisions: &HashMap<String, String>,
    ) -> StalenessSweep {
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
        let conflicted: Vec<&str> = conflicts
            .iter()
            .map(|c| c.branch_text.as_str())
            .collect();
        let mut merge = BranchMerge {
            conflicts,
            ..Default::default()
        };
        for incoming in &branch.claims {
            if incoming.stale {
                merge.skipped_stale += 1;
                continue;
            }
            if conflicted.contains(&incoming.text.as_str()) {
                continue;
            }
            let duplicate = self.claims.iter().any(|c| {
                c.kind == incoming.kind
                    && c.text == incoming.text
                    && c.source == incoming.source
            });
            if duplicate {
                merge.duplicates += 1;
            } else {
                self.add(incoming.kind, incoming.text.clone(), incoming.source.clone());
                merge.added += 1;
            }
        }
        merge
    }

    /// Sweep every sourced claim against a path->current-revision
    /// map: moved revisions go stale, unknown paths are reported
    /// (their claims are left as-is, not guessed stale).
    pub fn staleness_sweep(
        &mut self,
        revisions: &HashMap<String, String>,
    ) -> StalenessSweep {
        sweep_claims(&mut self.claims, revisions)
    }
}

// ---------- UE-386: trajectory intervention planner ----------

#[derive(Clone, Debug)]
pub struct InterventionStep {
    pub order: usize,
    pub action: TrajectoryAction,
    pub title: String,
    pub rationale: String,
    pub budget_guard: String,
}

#[derive(Clone, Debug)]
pub struct InterventionPlan {
    pub action: TrajectoryAction,
    pub rationale: String,
    pub budget_fraction_used: f64,
    pub steps: Vec<InterventionStep>,
}

impl InterventionPlan {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "intervention plan: {} (budget {:.0}% used)",
                self.action.label(),
                self.budget_fraction_used * 100.0
            ),
            format!("  rationale: {}", self.rationale),
        ];
        for step in &self.steps {
            lines.push(format!(
                "  {}. [{}] {} — {} (guard: {})",
                step.order,
                step.action.label(),
                step.title,
                step.rationale,
                step.budget_guard
            ));
        }
        lines
    }

    pub fn report(&self) -> String {
        self.lines().join("\n")
    }
}

impl TrajectoryMonitor {
    /// Plan for the monitor's current action at this budget fraction.
    pub fn intervention_plan(&self, budget_fraction_used: f64) -> InterventionPlan {
        self.plan_intervention(self.action(budget_fraction_used), budget_fraction_used)
    }

    /// Concrete ordered intervention steps for `action`, grounded in
    /// the live counters. Budget guard: at >=90% spent every plan
    /// starts with a human checkpoint; at >=98% the plan is forced
    /// to Stop — no intervention may spend the last of the budget
    /// proving it should have stopped.
    pub fn plan_intervention(
        &self,
        action: TrajectoryAction,
        budget_fraction_used: f64,
    ) -> InterventionPlan {
        let budget = if budget_fraction_used.is_finite() {
            budget_fraction_used.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let counters = format!(
            "{} steps since milestone, {} patch oscillations, {} repeated observations",
            self.steps_since_milestone,
            self.patch_oscillations,
            self.repeated_observations()
        );
        let guard = |ceiling: f64| {
            format!(
                "abort step if budget exceeds {:.0}% before it completes",
                ceiling.min(1.0) * 100.0
            )
        };
        let effective = if budget >= 0.98 && action != TrajectoryAction::Stop {
            TrajectoryAction::Stop
        } else {
            action
        };
        let mut raw: Vec<(TrajectoryAction, String, String)> = Vec::new();
        if budget >= 0.90 && effective != TrajectoryAction::AskHuman {
            raw.push((
                TrajectoryAction::AskHuman,
                "human checkpoint before spending further".into(),
                format!("budget {:.0}% used with {counters}", budget * 100.0),
            ));
        }
        match effective {
            TrajectoryAction::Continue => {
                raw.push((
                    TrajectoryAction::Continue,
                    "continue current trajectory".into(),
                    format!("trajectory healthy: {counters}"),
                ));
                raw.push((
                    TrajectoryAction::AddVerifier,
                    "verify at the next milestone".into(),
                    "cheapest sufficient check before the patch grows".into(),
                ));
            }
            TrajectoryAction::CompressContext => {
                raw.push((
                    TrajectoryAction::CompressContext,
                    "snapshot live RepoContext claims".into(),
                    "provenance-bearing claims survive compression; raw transcript does not need to"
                        .into(),
                ));
                raw.push((
                    TrajectoryAction::CompressContext,
                    "compact repeated observations into compiled claims".into(),
                    format!("{counters}: re-reading the same evidence is burning context"),
                ));
                raw.push((
                    TrajectoryAction::Relocalize,
                    "re-ground on the compacted context before editing".into(),
                    "stale claims are excluded; re-read only what the plan touches".into(),
                ));
            }
            TrajectoryAction::Relocalize => {
                raw.push((
                    TrajectoryAction::Relocalize,
                    "stop editing and re-localize from diagnostics + symbol index".into(),
                    format!("{counters}: edits without a milestone are guesses"),
                ));
                raw.push((
                    TrajectoryAction::CompressContext,
                    "invalidate claims resting on moved revisions".into(),
                    "the mental model, not just the location, may be stale".into(),
                ));
                raw.push((
                    TrajectoryAction::Continue,
                    "resume only with a named failing test or diagnostic".into(),
                    "an executable oracle turns exploration back into repair".into(),
                ));
            }
            TrajectoryAction::AddVerifier => {
                raw.push((
                    TrajectoryAction::AddVerifier,
                    "freeze the current patch as a candidate".into(),
                    format!("{counters}: oscillation means variants are cycling unjudged"),
                ));
                raw.push((
                    TrajectoryAction::AddVerifier,
                    "run the verification gate (regression + property + independent review)"
                        .into(),
                    "execution evidence, not another opinion, breaks the cycle".into(),
                ));
                raw.push((
                    TrajectoryAction::AskHuman,
                    "present the PatchProof portfolio for approval".into(),
                    "accept only with the false-acceptance risk visible".into(),
                ));
            }
            TrajectoryAction::AskHuman => {
                raw.push((
                    TrajectoryAction::AskHuman,
                    "summarize state: goal, counters, best candidate, open question".into(),
                    format!("{counters} at {:.0}% budget", budget * 100.0),
                ));
                raw.push((
                    TrajectoryAction::Stop,
                    "park the trajectory until the human answers".into(),
                    "waiting is cheaper than guessing with a spent budget".into(),
                ));
            }
            TrajectoryAction::Stop => {
                raw.push((
                    TrajectoryAction::Stop,
                    "stop the trajectory and preserve the best candidate + proof".into(),
                    if budget >= 0.98 {
                        format!("budget {:.0}% used: {counters}", budget * 100.0)
                    } else {
                        format!("{counters}: cycling edits destroy information")
                    },
                ));
                raw.push((
                    TrajectoryAction::AskHuman,
                    "report what was tried and what would restart it".into(),
                    "a stopped trajectory with evidence beats a longer one without".into(),
                ));
            }
        }
        let steps = raw
            .into_iter()
            .enumerate()
            .map(|(i, (step_action, title, rationale))| InterventionStep {
                order: i + 1,
                action: step_action,
                title,
                rationale,
                budget_guard: guard((budget + 0.05).max(0.95)),
            })
            .collect();
        InterventionPlan {
            action: effective,
            rationale: format!(
                "{} — {counters}, budget {:.0}% used",
                Self::intervention(effective),
                budget * 100.0
            ),
            budget_fraction_used: budget,
            steps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ue381_gate_hard_fail_aborts_and_ingests() {
        let mut gate = GateRun::new([
            VerificationKind::StaticAnalysis,
            VerificationKind::RegressionTests,
            VerificationKind::IndependentReview,
            VerificationKind::RegressionTests, // duplicate collapses
        ]);
        assert_eq!(gate.steps().len(), 3);
        assert_eq!(gate.verdict(), GateVerdict::NotStarted);
        assert_eq!(gate.next(), Some(VerificationKind::StaticAnalysis));
        assert_eq!(gate.next(), Some(VerificationKind::StaticAnalysis)); // idempotent
        gate.record(true, 120, "clean").unwrap();
        assert_eq!(gate.next(), Some(VerificationKind::RegressionTests));
        let verdict = gate.record(false, 900, "3 failing").unwrap();
        assert_eq!(verdict, GateVerdict::Failed);
        assert_eq!(gate.count(GateStepState::Skipped), 1); // review aborted
        assert_eq!(gate.total_duration_ms(), 1020);
        assert!(gate.is_complete());
        let mut proof = PatchProof::default();
        assert_eq!(gate.ingest_into(&mut proof), 2);
        assert_eq!(proof.results.len(), 2);
        assert!(proof.results[1].detail.contains("900ms"));
        assert_eq!(proof.assumptions.len(), 1); // skipped step, not a result
        assert!(gate.lines()[0].contains("failed"));
    }

    #[test]
    fn ue381_gate_soft_fail_continues_and_skip_is_incomplete() {
        let mut gate = GateRun::standard();
        assert_eq!(gate.steps().len(), 8);
        gate.start();
        gate.record(false, 10, "lint warnings").unwrap(); // soft: continues
        assert_eq!(gate.verdict(), GateVerdict::Running);
        assert_eq!(gate.next(), Some(VerificationKind::SecurityScan));
        gate.skip_current("no scanner configured").unwrap();
        // Drain the rest as passes.
        while let Some(_kind) = gate.next() {
            gate.record(true, 5, "ok").unwrap();
        }
        assert_eq!(gate.verdict(), GateVerdict::Failed); // static failure stands
        let mut skipped_only = GateRun::new([VerificationKind::PropertyTests]);
        skipped_only.start();
        assert_eq!(
            skipped_only.skip_current("no harness").unwrap(),
            GateVerdict::Incomplete
        );
        assert!(GateRun::default().record(true, 1, "x").is_err());
    }

    #[test]
    fn ue382_portfolio_scores_risk_and_remediation_order() {
        let empty = PatchProof::default();
        let portfolio = empty.evidence_portfolio();
        assert_eq!(portfolio.coverage, 0.0);
        assert!(portfolio.false_acceptance_risk > 0.9);
        // Remediation is weight-ordered: hidden tests first.
        assert!(portfolio.remediation[0].contains("HiddenTests"));
        let mut proof = PatchProof::default();
        proof.add_result(VerificationKind::SelfReview, true, "looks fine");
        assert!(proof.false_acceptance_risk() > 0.75);
        proof.add_result(VerificationKind::RegressionTests, true, "42 passed");
        proof.add_result(VerificationKind::HiddenTests, true, "held-out green");
        let portfolio = proof.evidence_portfolio();
        assert!(portfolio.coverage > 0.3);
        assert!(portfolio.false_acceptance_risk < 0.4);
        let hidden = portfolio
            .scores
            .iter()
            .find(|s| s.kind == VerificationKind::HiddenTests)
            .unwrap();
        assert_eq!(hidden.passed, Some(true));
        assert_eq!(hidden.contribution, 1.0);
        assert!(proof.portfolio_lines()[0].contains("false-acceptance risk"));
    }

    #[test]
    fn ue382_remediation_puts_hard_failure_first() {
        let mut proof = PatchProof::default();
        proof.add_result(VerificationKind::SecurityScan, false, "secret in diff");
        proof.add_result(VerificationKind::StaticAnalysis, false, "warnings");
        let plan = proof.remediation_plan();
        assert!(plan[0].contains("SecurityScan"));
        assert!(plan[0].contains("hard failures cap"));
        // Missing evidence follows, heaviest first, before soft fixes.
        assert!(plan[1].contains("HiddenTests"));
        assert!(plan.last().unwrap().contains("StaticAnalysis"));
    }

    #[test]
    fn ue383_usage_ledger_rollups_and_forecast() {
        let mut ledger = UsageLedger::default();
        ledger.record_usage("cheap", 1000, 500, 0.10, 800, true);
        ledger.record_usage("cheap", 1000, 500, 0.10, 1200, false);
        ledger.record_usage("pricey", 2000, 1000, 1.00, 3000, true);
        ledger.record_usage("pricey", 0, 0, -5.0, 0, false); // bad cost sanitized
        assert_eq!(ledger.total_tokens(), 6000);
        assert!((ledger.total_cost_usd() - 1.20).abs() < 1e-9);
        let rollups = ledger.rollups();
        assert_eq!(rollups[0].model, "pricey"); // highest spend first
        assert_eq!(ledger.cost_per_accepted_for("cheap"), Some(0.20));
        assert_eq!(ledger.cheapest_per_accepted().unwrap().model, "cheap");
        let forecast = ledger.forecast(2.40, 4);
        assert!((forecast.remaining_usd - 1.20).abs() < 1e-9);
        assert!((forecast.burn_per_event_usd - 0.30).abs() < 1e-9);
        assert!((forecast.projected_events_remaining.unwrap() - 4.0).abs() < 1e-9);
        assert!((forecast.projected_total_usd - 2.40).abs() < 1e-9);
        assert_eq!(forecast.over_budget_by_usd, 0.0);
        assert!(ledger.lines()[0].contains("4 events"));
    }

    #[test]
    fn ue383_usage_ingestion_never_double_counts() {
        let mut ledger = UsageLedger::default();
        ledger.record_usage("m", 100, 50, 0.30, 100, true);
        let mut economics = RunEconomics::default();
        assert_eq!(ledger.ingest_into(&mut economics), 1);
        assert_eq!(ledger.ingest_into(&mut economics), 0);
        assert_eq!(economics.attempts, 1);
        assert_eq!(economics.tokens, 150);
        assert_eq!(economics.accepted, 1);
        ledger.record_usage("m", 10, 10, 0.10, 50, false);
        assert_eq!(ledger.ingest_into(&mut economics), 1);
        assert_eq!(economics.attempts, 2);
        assert!((economics.cost_usd - 0.40).abs() < 1e-9);
    }

    #[test]
    fn ue384_regret_learning_recommends_escalation() {
        let mut log = RoutingLog::default();
        let decision = |level| AutonomyDecision {
            level,
            rationale: "test".into(),
            escalate_if: "test".into(),
        };
        for _ in 0..3 {
            let i = log.record(&decision(AutonomyLevel::Agentless));
            log.close(i, RouteOutcome::Escalated, 1000);
        }
        let i = log.record(&decision(AutonomyLevel::Agentless));
        log.close(i, RouteOutcome::Accepted, 500);
        for _ in 0..6 {
            let i = log.record(&decision(AutonomyLevel::MultiTrajectory));
            log.close(i, RouteOutcome::Accepted, 9000);
        }
        let calibration = log.calibration();
        assert_eq!(calibration.closed, 10);
        let agentless = &calibration.strategies[1];
        assert_eq!(agentless.escalated, 3);
        assert!((agentless.regret_rate - 0.75).abs() < 1e-9);
        let recommendation = |level| {
            calibration
                .recommendations
                .iter()
                .find(|r| r.level == level)
                .unwrap()
                .adjustment
        };
        assert_eq!(
            recommendation(AutonomyLevel::Agentless),
            RoutingAdjustment::EscalateEarlier
        );
        assert_eq!(
            recommendation(AutonomyLevel::MultiTrajectory),
            RoutingAdjustment::Deescalate
        );
        assert_eq!(
            recommendation(AutonomyLevel::Deterministic),
            RoutingAdjustment::CollectMoreData
        );
        assert!(calibration.lines()[0].contains("routing calibration"));
    }

    #[test]
    fn ue384_cheap_routing_expands_when_winning() {
        let mut log = RoutingLog::default();
        for _ in 0..10 {
            let i = log.record(&AutonomyDecision {
                level: AutonomyLevel::Deterministic,
                rationale: "narrow".into(),
                escalate_if: "validation fails".into(),
            });
            log.close(i, RouteOutcome::Accepted, 10);
        }
        let calibration = log.calibration();
        assert_eq!(calibration.overall_regret_rate, 0.0);
        assert_eq!(
            calibration.recommendations[0].adjustment,
            RoutingAdjustment::ExpandCheapRouting
        );
    }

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
        assert!(context
            .live(ClaimKind::Fact)
            .iter()
            .any(|c| c.text == "auth: uses JWT"));
        assert!(!context
            .live(ClaimKind::Fact)
            .iter()
            .any(|c| c.text == "auth: uses sessions"));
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
    fn ue386_intervention_plan_steps_and_budget_guard() {
        let mut monitor = TrajectoryMonitor::default();
        for _ in 0..3 {
            monitor.observe("read src/main.rs");
            monitor.observe("read src/lib.rs");
            monitor.observe("grep TODO");
        }
        let plan = monitor.intervention_plan(0.5);
        assert_eq!(plan.action, TrajectoryAction::CompressContext);
        assert_eq!(plan.steps.len(), 3);
        assert_eq!(plan.steps[0].order, 1);
        assert!(plan.steps[0].budget_guard.contains("abort"));
        assert!(plan.lines()[0].contains("compress-context"));
        // Near-exhausted budget forces Stop regardless of action.
        let forced = monitor.plan_intervention(TrajectoryAction::Continue, 0.99);
        assert_eq!(forced.action, TrajectoryAction::Stop);
        // At 90%+ a human checkpoint leads the plan.
        let guarded = monitor.plan_intervention(TrajectoryAction::Relocalize, 0.92);
        assert_eq!(guarded.steps[0].action, TrajectoryAction::AskHuman);
    }

    #[test]
    fn ue386_healthy_and_oscillating_plans() {
        let healthy = TrajectoryMonitor::default();
        let plan = healthy.intervention_plan(0.1);
        assert_eq!(plan.action, TrajectoryAction::Continue);
        assert!(plan.rationale.contains("healthy"));
        let mut oscillating = TrajectoryMonitor::default();
        oscillating.record_patch(1);
        oscillating.record_patch(2);
        oscillating.record_patch(1);
        oscillating.record_patch(2);
        oscillating.record_patch(1);
        oscillating.record_patch(2);
        let plan = oscillating.intervention_plan(0.3);
        assert_eq!(plan.action, TrajectoryAction::Stop);
        assert!(plan.steps.iter().any(|s| s.title.contains("preserve")));
    }

    #[test]
    fn autonomy_routes_cheapest_sufficient() {
        let narrow = TaskFeatures {
            implicated_files: 1,
            localization_confidence: 0.95,
            requirements_complete: true,
            ..Default::default()
        };
        assert_eq!(route_autonomy(&narrow).level, AutonomyLevel::Deterministic);
        let localized = TaskFeatures {
            implicated_files: 3,
            localization_confidence: 0.8,
            has_failing_test: true,
            ..Default::default()
        };
        assert_eq!(route_autonomy(&localized).level, AutonomyLevel::Agentless);
        let vague = TaskFeatures::default();
        assert_eq!(route_autonomy(&vague).level, AutonomyLevel::SingleAgent);
        let dangerous = TaskFeatures {
            irreversible: true,
            ..Default::default()
        };
        assert_eq!(
            route_autonomy(&dangerous).level,
            AutonomyLevel::MultiTrajectory
        );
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
    fn self_review_alone_never_ready() {
        let mut proof = PatchProof {
            requirement: "fix parser".into(),
            ..Default::default()
        };
        proof.results.push(VerificationResult {
            kind: VerificationKind::SelfReview,
            passed: true,
            detail: "looks good".into(),
        });
        assert!(!proof.ready_for_review());
        proof.results.push(VerificationResult {
            kind: VerificationKind::RegressionTests,
            passed: true,
            detail: "42 passed".into(),
        });
        proof.results.push(VerificationResult {
            kind: VerificationKind::IndependentReview,
            passed: true,
            detail: "no findings".into(),
        });
        assert!(proof.ready_for_review());
        proof.results.push(VerificationResult {
            kind: VerificationKind::HiddenTests,
            passed: false,
            detail: "1 failed".into(),
        });
        assert!(!proof.ready_for_review());
        assert!(proof.confidence() <= 0.25);
    }

    #[test]
    fn trajectory_detects_oscillation_and_repeats() {
        let mut monitor = TrajectoryMonitor::default();
        for hash in [1u64, 2, 1, 2, 1, 2] {
            monitor.record_patch(hash);
        }
        assert_eq!(monitor.action(0.5), TrajectoryAction::Stop);
        let mut fresh = TrajectoryMonitor::default();
        for _ in 0..3 {
            fresh.observe("read src/lib.rs");
            fresh.observe("read src/main.rs");
            fresh.observe("search TODO");
        }
        assert_eq!(fresh.action(0.3), TrajectoryAction::CompressContext);
    }

    #[test]
    fn authority_lattice_enforces_ceiling_and_policy() {
        let mut lattice = AuthorityLattice::default();
        lattice.register(ToolAuthority {
            server: "fs".into(),
            tool: "read".into(),
            authority: Authority::Read,
            requires_policy_approval: false,
        });
        lattice.register(ToolAuthority {
            server: "pay".into(),
            tool: "charge".into(),
            authority: Authority::Payment,
            requires_policy_approval: true,
        });
        assert!(
            lattice
                .authorize("fs__read", Authority::Read, false)
                .is_ok()
        );
        assert!(
            lattice
                .authorize("pay__charge", Authority::Write, true)
                .is_err()
        );
        assert!(
            lattice
                .authorize("pay__charge", Authority::Payment, false)
                .is_err()
        );
        assert!(
            lattice
                .authorize("pay__charge", Authority::Payment, true)
                .is_ok()
        );
        // Unknown tool: default scrutiny.
        assert!(
            lattice
                .authorize("mystery__tool", Authority::Read, true)
                .is_err()
        );
        assert_eq!(lattice.decision_log.len(), 5);
    }

    #[test]
    fn classify_routes_narrow_and_dangerous_tasks() {
        let narrow = classify_task(
            "Fix the off-by-one in src/parse.rs; it must accept empty input as documented, expected behavior is in the acceptance notes.",
            &["src/parse.rs".to_string()],
            0,
            500,
        );
        assert_eq!(route_autonomy(&narrow).level, AutonomyLevel::Deterministic);
        let danger = classify_task("Drop table users and migrate the schema", &[], 0, 500);
        assert!(danger.irreversible);
        assert_eq!(
            route_autonomy(&danger).level,
            AutonomyLevel::MultiTrajectory
        );
        let vague = classify_task("make it better", &[], 0, 500);
        assert_eq!(route_autonomy(&vague).level, AutonomyLevel::SingleAgent);
    }

    #[test]
    fn mentioned_paths_extracts_files_with_lines() {
        let paths = mentioned_paths("fix `src/a.rs:42` and lib/b.py, see https://x.io/c.rs");
        assert_eq!(paths, vec!["src/a.rs".to_string(), "lib/b.py".to_string()]);
    }

    #[test]
    fn routing_log_counts_regret() {
        let mut log = RoutingLog::default();
        let decision = route_autonomy(&TaskFeatures::default());
        let idx = log.record(&decision);
        log.close(idx, RouteOutcome::Escalated, 1000);
        assert!(log.regret_summary().contains("1 routed-too-low"));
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
    fn patch_proof_names_missing_evidence() {
        let mut proof = PatchProof::default();
        proof.add_file("a.rs");
        proof.add_file("a.rs");
        proof.add_result(VerificationKind::SelfReview, true, "looks fine");
        assert_eq!(proof.files_changed.len(), 1);
        assert!(!proof.ready_for_review());
        assert!(
            proof
                .missing_evidence()
                .iter()
                .any(|m| m.contains("self-review never suffices"))
        );
    }

    #[test]
    fn stack_frames_parse_rust_python_js() {
        let frames = parse_stack_frames(
            "thread panicked at src/parse.rs:42:9:\n  File \"app/main.py\", line 7, in run\n    at retryBackoff (src/net.ts:10:3)",
        );
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].path, "src/parse.rs");
        assert_eq!(frames[0].line, 42);
        assert_eq!(frames[1].function, "run");
        assert_eq!(frames[2].function, "retryBackoff");
    }

    #[test]
    fn conflicts_parse_and_resolve_deterministically() {
        let text = "a\n<<<<<<< HEAD\nx\n||||||| base\ny\n=======\ny\n>>>>>>> branch\nb\n";
        let hunks = parse_conflicts(text);
        assert_eq!(hunks.len(), 1);
        // Theirs == base, so ours is the only change.
        assert_eq!(
            resolve_conflict_deterministic(&hunks[0]).as_deref(),
            Some("x\n")
        );
        let hard = ConflictHunk {
            ours_label: "HEAD".into(),
            theirs_label: "b".into(),
            ours: "x\n".into(),
            base: None,
            theirs: "z\n".into(),
        };
        assert_eq!(resolve_conflict_deterministic(&hard), None);
    }

    #[test]
    fn rank_locations_prefers_definitions_and_coverage() {
        let candidates = vec![
            (
                "src/net.rs".into(),
                10,
                "fn retry_backoff(attempt: u32) -> u64 {".into(),
            ),
            ("src/log.rs".into(), 3, "// retry retry retry".into()),
            ("src/ui.rs".into(), 1, "fn render() {}".into()),
        ];
        let ranked = rank_locations("where is retry backoff handled", &candidates, 5);
        assert_eq!(ranked[0].path, "src/net.rs");
        assert!(ranked.iter().all(|r| r.path != "src/ui.rs"));
    }

    #[test]
    fn classify_tool_authority_levels_and_policy() {
        let level = |tool: &str, desc: &str| classify_tool_authority("srv", tool, desc);
        // Payment: name or description, always policy-gated.
        let charge = level("charge_card", "Charge a credit card");
        assert_eq!(charge.authority, Authority::Payment);
        assert!(charge.requires_policy_approval);
        assert_eq!(charge.server, "srv");
        assert_eq!(charge.tool, "charge_card");
        assert_eq!(level("create_payment", "").authority, Authority::Payment);
        assert_eq!(
            level("buy", "Purchase the item").authority,
            Authority::Payment
        );
        // Payment keywords escalate even under a read verb.
        assert_eq!(
            level("get_payment_status", "").authority,
            Authority::Payment
        );
        // Delegate.
        let spawn = level("spawn_subagent", "Spawn a worker");
        assert_eq!(spawn.authority, Authority::Delegate);
        assert!(spawn.requires_policy_approval);
        assert_eq!(level("delegate_task", "").authority, Authority::Delegate);
        // Execute vs Write.
        let shell = level("run_shell", "Run a shell command");
        assert_eq!(shell.authority, Authority::Execute);
        assert!(shell.requires_policy_approval);
        assert_eq!(level("execute_command", "").authority, Authority::Execute);
        let delete = level("delete_file", "Delete a file");
        assert_eq!(delete.authority, Authority::Write);
        assert!(!delete.requires_policy_approval);
        assert_eq!(level("send_email", "").authority, Authority::Write);
        assert_eq!(level("update_record", "").authority, Authority::Write);
        // Draft/compose commit nothing; sending a draft does.
        assert_eq!(level("compose_message", "").authority, Authority::Draft);
        assert_eq!(
            level("create_draft", "Create a draft").authority,
            Authority::Draft
        );
        assert_eq!(level("send_draft", "").authority, Authority::Write);
        // Read.
        for tool in [
            "get_user",
            "list_files",
            "read_file",
            "search_code",
            "fetch_url",
        ] {
            let entry = level(tool, "");
            assert_eq!(entry.authority, Authority::Read, "{tool}");
            assert!(!entry.requires_policy_approval, "{tool}");
        }
        // Unknown: Execute + policy.
        let unknown = level("frobnicate", "Does a thing");
        assert_eq!(unknown.authority, Authority::Execute);
        assert!(unknown.requires_policy_approval);
    }

    #[test]
    fn classify_tool_authority_word_boundaries_and_case() {
        let level = |tool: &str, desc: &str| classify_tool_authority("srv", tool, desc).authority;
        // Substrings never fire: credit != edit, payload != pay,
        // settings != set.
        assert_eq!(
            level("get_credit_score", "Read credit history"),
            Authority::Read
        );
        assert_eq!(level("get_payload", "Returns the payload"), Authority::Read);
        assert_eq!(level("get_settings", ""), Authority::Read);
        assert_eq!(level("payload", "Returns a payload"), Authority::Execute);
        // Case-insensitive, camelCase split, inflections.
        assert_eq!(level("DELETE_FILE", ""), Authority::Write);
        assert_eq!(level("ChargeCard", ""), Authority::Payment);
        assert_eq!(level("readFile", ""), Authority::Read);
        assert_eq!(level("deleting_files", ""), Authority::Write);
        assert_eq!(level("list_payments", ""), Authority::Payment);
        // The name's verb beats incidental description verbs; the
        // description classifies only when the name carries no verb.
        assert_eq!(
            level("read_file", "Read a file for editing"),
            Authority::Read
        );
        assert_eq!(level("filesystem", "Write files to disk"), Authority::Write);
    }

    #[test]
    fn authority_lattice_register_classified_and_lines() {
        let mut lattice = AuthorityLattice::default();
        assert_eq!(lattice.registered_count(), 0);
        assert!(lattice.lines().iter().any(|l| l.contains("no tools")));
        let entry = lattice.register_classified("fs", "read_file", "Read a file");
        assert_eq!(entry.authority, Authority::Read);
        lattice.register_classified("pay", "charge_card", "Charge a card");
        assert_eq!(lattice.registered_count(), 2);
        let lines = lattice.lines();
        assert!(lines[0].contains("2 tools registered"));
        // Sorted by server, policy marked only where required.
        assert!(lines[1].contains("fs__read_file: read"));
        assert!(!lines[1].contains("policy"));
        assert!(lines[2].contains("pay__charge_card: payment (policy approval required)"));
        // Re-registering the same tool replaces, never duplicates.
        lattice.register_classified("fs", "read_file", "Read a file");
        assert_eq!(lattice.registered_count(), 2);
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

    #[test]
    fn trajectory_lines_and_reset() {
        let mut monitor = TrajectoryMonitor::default();
        monitor.observe("read src/lib.rs");
        monitor.record_patch(7);
        let lines = monitor.lines(0.42);
        assert!(lines[0].contains("trajectory: continue"));
        assert!(lines[1].contains("steps since milestone: 1"));
        assert!(lines[2].contains("budget used: 42%"));
        monitor.reset();
        assert_eq!(monitor.steps_since_milestone, 0);
        assert_eq!(monitor.patch_oscillations, 0);
        assert_eq!(monitor.repeated_observations(), 0);
        assert!(monitor.lines(0.0)[2].contains("patches recorded: 0"));
        assert_eq!(monitor.action(0.0), TrajectoryAction::Continue);
    }

    #[test]
    fn missing_evidence_names_what_ready_requires() {
        // Nothing at all: execution evidence is the named gap.
        let empty = PatchProof::default();
        assert!(!empty.ready_for_review());
        assert!(
            empty
                .missing_evidence()
                .iter()
                .any(|m| m.contains("execution evidence"))
        );
        // Self-review alone: same gap, never sufficient.
        let mut self_only = PatchProof::default();
        self_only.add_result(VerificationKind::SelfReview, true, "looks fine");
        assert!(
            self_only
                .missing_evidence()
                .iter()
                .any(|m| m.contains("self-review never suffices"))
        );
        // Hard failure is named with its detail even beside passes.
        let mut hard_fail = PatchProof::default();
        hard_fail.add_result(VerificationKind::RegressionTests, true, "42 passed");
        hard_fail.add_result(VerificationKind::HiddenTests, false, "1 failed");
        assert!(!hard_fail.ready_for_review());
        assert!(
            hard_fail
                .missing_evidence()
                .iter()
                .any(|m| m.contains("HiddenTests") && m.contains("1 failed"))
        );
        // Passing execution dragged under 70% by a soft failure names
        // the confidence gap and the dragging failure.
        let mut dragged = PatchProof::default();
        dragged.add_result(VerificationKind::RegressionTests, true, "42 passed");
        dragged.add_result(
            VerificationKind::StaticAnalysis,
            false,
            "2 warnings as errors",
        );
        assert!(!dragged.ready_for_review());
        assert!(
            dragged
                .missing_evidence()
                .iter()
                .any(|m| m.contains("70%") && m.contains("StaticAnalysis"))
        );
        // Ready means exactly no missing evidence.
        let mut ready = PatchProof::default();
        ready.add_result(VerificationKind::RegressionTests, true, "42 passed");
        ready.add_result(VerificationKind::IndependentReview, true, "no findings");
        assert!(ready.ready_for_review());
        assert!(ready.missing_evidence().is_empty());
    }

    #[test]
    fn task_features_from_signals_routes_deterministically() {
        // One file + failing-test oracle: deterministic.
        let narrow = TaskFeatures::from_signals(1, 0, 1, 0, false);
        assert_eq!(narrow.implicated_files, 1);
        assert!(narrow.has_failing_test);
        assert!(narrow.requirements_complete);
        assert!(!narrow.cross_cutting);
        assert_eq!(narrow.blast_radius, 1); // floored at changed files
        assert_eq!(route_autonomy(&narrow).level, AutonomyLevel::Deterministic);
        // A few files + oracle: agentless pipeline.
        let localized = TaskFeatures::from_signals(3, 2, 2, 4, false);
        assert_eq!(route_autonomy(&localized).level, AutonomyLevel::Agentless);
        // No signals at all: exploration required.
        let vague = TaskFeatures::from_signals(0, 0, 0, 0, false);
        assert_eq!(vague.localization_confidence, 0.25);
        assert!(!vague.has_failing_test);
        assert_eq!(route_autonomy(&vague).level, AutonomyLevel::SingleAgent);
        // Diagnostics without a file localize weakly, never fully.
        let diag_only = TaskFeatures::from_signals(0, 5, 0, 0, false);
        assert_eq!(diag_only.localization_confidence, 0.45);
        // Wide blast radius / irreversible: multi-trajectory.
        let wide = TaskFeatures::from_signals(2, 0, 1, 20, false);
        assert!(wide.cross_cutting);
        assert_eq!(route_autonomy(&wide).level, AutonomyLevel::MultiTrajectory);
        let irreversible = TaskFeatures::from_signals(1, 0, 1, 1, true);
        assert_eq!(
            route_autonomy(&irreversible).level,
            AutonomyLevel::MultiTrajectory
        );
        // Decision rendering carries level, rationale, trigger.
        let lines = route_autonomy(&narrow).lines();
        assert_eq!(lines[0], "autonomy: deterministic");
        assert!(lines[1].contains("rationale:"));
        assert!(lines[2].contains("escalate if:"));
    }

    #[test]
    fn run_economics_records_attempts_and_outcomes() {
        let mut economics = RunEconomics::default();
        economics.record_attempt(1_000, 0.50);
        economics.record_attempt(500, -1.0); // bad cost ignored, attempt counts
        economics.record_accepted(6.0);
        economics.record_rejected(true);
        economics.record_rejected(false);
        assert_eq!(economics.attempts, 2);
        assert_eq!(economics.tokens, 1_500);
        assert_eq!(economics.cost_usd, 0.50);
        assert_eq!(economics.accepted, 1);
        assert_eq!(economics.human_review_minutes, 6.0);
        assert_eq!(economics.false_rejects, 1);
        assert_eq!(economics.cost_per_accepted(), Some(0.50));
    }
}
