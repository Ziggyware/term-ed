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
            rationale: "irreversible or wide blast radius: independent trajectories + verifier".into(),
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
    pub fn add(&mut self, kind: ClaimKind, text: impl Into<String>, source: Option<(String, String)>) -> u64 {
        self.next_id += 1;
        self.claims.push(Claim {
            id: self.next_id,
            kind,
            text: text.into(),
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(lattice.authorize("fs__read", Authority::Read, false).is_ok());
        assert!(lattice.authorize("pay__charge", Authority::Write, true).is_err());
        assert!(lattice.authorize("pay__charge", Authority::Payment, false).is_err());
        assert!(lattice.authorize("pay__charge", Authority::Payment, true).is_ok());
        // Unknown tool: default scrutiny.
        assert!(lattice.authorize("mystery__tool", Authority::Read, true).is_err());
        assert_eq!(lattice.decision_log.len(), 5);
    }
}
