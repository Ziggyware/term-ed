//! AI policy presets: autonomy, verification, budgets, trajectory, context.
#[allow(unused_imports)]
use super::*;

// ---------- AI policy: autonomy / verification / budgets / MCP / A2A ----------
//
// Task-oriented presets over raw knobs (same pattern as OnnxConfig):
// selecting a preset rewrites the knobs it governs; editing a knob by
// hand flips the preset label to `custom`. The knobs are the source of
// truth consumers read. Every type here is plain config + pure policy
// functions over the shared cores (`core::research`, `core::mcp_hub`,
// `core::agent_roster`) so both surfaces and the agent consume one
// definition. Consumption sites that live outside this file are named
// on each method.

/// How much autonomy a task may use. `LeastNecessary` is the research
/// default: `core::research::route_autonomy` picks the cheapest
/// sufficient level per task. The fixed modes cap or floor that
/// decision. Consumption: agent turn start (builtin_agent) calls
/// [`AutonomyConfig::route`]; until wired there, the mode is shown in
/// both panels and enforced for delegated configs via `narrowed_by`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    #[default]
    LeastNecessary,
    /// Never above the agentless pipeline, whatever the router says.
    AgentlessFirst,
    /// Always a single tool-using agent (no multi-trajectory fan-out).
    SingleAgent,
    /// Always independent trajectories + verifier (most expensive).
    MultiTrajectory,
}

impl AutonomyMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::LeastNecessary => "least necessary (router)",
            Self::AgentlessFirst => "agentless first (cap)",
            Self::SingleAgent => "single agent",
            Self::MultiTrajectory => "multi-trajectory + verifier",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::LeastNecessary => Self::AgentlessFirst,
            Self::AgentlessFirst => Self::SingleAgent,
            Self::SingleAgent => Self::MultiTrajectory,
            Self::MultiTrajectory => Self::LeastNecessary,
        }
    }
    /// Widest autonomy this mode permits, for delegation narrowing.
    pub(super) fn cap(self) -> crate::core::research::AutonomyLevel {
        use crate::core::research::AutonomyLevel as L;
        match self {
            Self::AgentlessFirst => L::Agentless,
            Self::SingleAgent => L::SingleAgent,
            Self::LeastNecessary | Self::MultiTrajectory => L::MultiTrajectory,
        }
    }
}

/// Task-oriented autonomy preset: one choice sets routing mode plus
/// trajectory strictness. `Custom` = knobs edited by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyPreset {
    /// Agentless cap, tight trajectory monitor: cheap, supervised.
    Cautious,
    #[default]
    Balanced,
    /// Router floor of a single agent, loose monitor: exploration.
    Autonomous,
    Custom,
}

impl AutonomyPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cautious => "cautious",
            Self::Balanced => "balanced",
            Self::Autonomous => "autonomous",
            Self::Custom => "custom",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Cautious => Self::Balanced,
            Self::Balanced => Self::Autonomous,
            Self::Autonomous => Self::Cautious,
            Self::Custom => Self::Balanced,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutonomyConfig {
    pub preset: AutonomyPreset,
    pub mode: AutonomyMode,
}

impl Default for AutonomyConfig {
    fn default() -> Self {
        Self {
            preset: AutonomyPreset::Balanced,
            mode: AutonomyMode::LeastNecessary,
        }
    }
}

impl AutonomyConfig {
    /// Route one task: the research router decides, the mode caps or
    /// floors it. Pure; the agent host calls this at turn start.
    pub fn route(
        &self,
        features: &crate::core::research::TaskFeatures,
    ) -> crate::core::research::AutonomyDecision {
        use crate::core::research::AutonomyLevel as L;
        let mut decision = crate::core::research::route_autonomy(features);
        match self.mode {
            AutonomyMode::LeastNecessary => {}
            AutonomyMode::AgentlessFirst if decision.level > L::Agentless => {
                decision.level = L::Agentless;
                decision.rationale =
                    format!("{} (capped: agentless-first policy)", decision.rationale);
                decision.escalate_if = "validation fails -> ask human before escalating".into();
            }
            AutonomyMode::SingleAgent if decision.level != L::SingleAgent => {
                decision.level = L::SingleAgent;
                decision.rationale =
                    format!("{} (pinned: single-agent policy)", decision.rationale);
            }
            AutonomyMode::MultiTrajectory if decision.level < L::MultiTrajectory => {
                decision.level = L::MultiTrajectory;
                decision.rationale =
                    format!("{} (floored: multi-trajectory policy)", decision.rationale);
            }
            _ => {}
        }
        decision
    }
}

/// Verification portfolio preset (PatchProof kinds). Presets rewrite
/// the toggles + confidence floor below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationPreset {
    Light,
    #[default]
    Standard,
    Strict,
    Custom,
}

impl VerificationPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Standard => "standard",
            Self::Strict => "strict",
            Self::Custom => "custom",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Light => Self::Standard,
            Self::Standard => Self::Strict,
            Self::Strict => Self::Light,
            Self::Custom => Self::Standard,
        }
    }
}

/// Which independent checks a patch must carry before it is ready for
/// human review. Self-review is never sufficient alone (research
/// rule, enforced in [`VerificationConfig::assess`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerificationConfig {
    pub preset: VerificationPreset,
    pub regression_tests: bool,
    pub hidden_tests: bool,
    pub property_tests: bool,
    pub mutation_testing: bool,
    pub static_analysis: bool,
    pub security_scan: bool,
    pub independent_review: bool,
    pub self_review: bool,
    /// PatchProof confidence floor (0–1) for ready-for-review.
    pub min_confidence: f32,
}

impl Default for VerificationConfig {
    fn default() -> Self {
        let mut cfg = Self {
            preset: VerificationPreset::Standard,
            regression_tests: true,
            hidden_tests: false,
            property_tests: false,
            mutation_testing: false,
            static_analysis: true,
            security_scan: false,
            independent_review: false,
            self_review: true,
            min_confidence: 0.7,
        };
        cfg.apply_preset(VerificationPreset::Standard);
        cfg
    }
}

impl VerificationConfig {
    pub fn apply_preset(&mut self, preset: VerificationPreset) {
        self.preset = preset;
        match preset {
            VerificationPreset::Light => {
                *self = Self {
                    preset,
                    regression_tests: true,
                    hidden_tests: false,
                    property_tests: false,
                    mutation_testing: false,
                    static_analysis: false,
                    security_scan: false,
                    independent_review: false,
                    self_review: true,
                    min_confidence: 0.5,
                };
            }
            VerificationPreset::Standard => {
                *self = Self {
                    preset,
                    regression_tests: true,
                    hidden_tests: false,
                    property_tests: true,
                    mutation_testing: false,
                    static_analysis: true,
                    security_scan: true,
                    independent_review: false,
                    self_review: true,
                    min_confidence: 0.7,
                };
            }
            VerificationPreset::Strict => {
                *self = Self {
                    preset,
                    regression_tests: true,
                    hidden_tests: true,
                    property_tests: true,
                    mutation_testing: true,
                    static_analysis: true,
                    security_scan: true,
                    independent_review: true,
                    self_review: false,
                    min_confidence: 0.85,
                };
            }
            VerificationPreset::Custom => {}
        }
    }

    /// Enabled portfolio kinds, in independence order.
    pub fn required_kinds(&self) -> Vec<crate::core::research::VerificationKind> {
        use crate::core::research::VerificationKind as K;
        let mut kinds = Vec::new();
        for (on, kind) in [
            (self.hidden_tests, K::HiddenTests),
            (self.regression_tests, K::RegressionTests),
            (self.mutation_testing, K::MutationTesting),
            (self.property_tests, K::PropertyTests),
            (self.independent_review, K::IndependentReview),
            (self.static_analysis, K::StaticAnalysis),
            (self.security_scan, K::SecurityScan),
            (self.self_review, K::SelfReview),
        ] {
            if on {
                kinds.push(kind);
            }
        }
        kinds
    }

    /// Gate a PatchProof against this portfolio: every required kind
    /// present and passing, execution evidence present, confidence at
    /// or above the floor. Consumption: patch-apply / review gate in
    /// the agent host; panels show the portfolio + floor.
    pub fn assess(&self, proof: &crate::core::research::PatchProof) -> Result<(), String> {
        use crate::core::research::VerificationKind as K;
        for kind in self.required_kinds() {
            match proof.results.iter().find(|r| r.kind == kind) {
                None => return Err(format!("missing required verification: {kind:?}")),
                Some(r) if !r.passed => {
                    return Err(format!("verification failed: {kind:?} ({})", r.detail));
                }
                _ => {}
            }
        }
        let execution = proof.results.iter().any(|r| {
            r.passed
                && matches!(
                    r.kind,
                    K::RegressionTests | K::HiddenTests | K::PropertyTests | K::MutationTesting
                )
        });
        if !execution {
            return Err("no passing execution-grounded verification".into());
        }
        if proof.confidence() < f64::from(self.min_confidence) {
            return Err(format!(
                "confidence {:.0}% below floor {:.0}%",
                proof.confidence() * 100.0,
                self.min_confidence * 100.0
            ));
        }
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.min_confidence) {
            bail!("Verification min_confidence must be 0–1");
        }
        if self.required_kinds().is_empty() {
            bail!("Verification portfolio must enable at least one check");
        }
        Ok(())
    }
}

/// Agent budget preset: tokens + cost + wall time per task tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPreset {
    Frugal,
    #[default]
    Balanced,
    Deep,
    /// No caps (0 in every dimension).
    Uncapped,
    Custom,
}

impl BudgetPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Frugal => "frugal",
            Self::Balanced => "balanced",
            Self::Deep => "deep",
            Self::Uncapped => "uncapped",
            Self::Custom => "custom",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Frugal => Self::Balanced,
            Self::Balanced => Self::Deep,
            Self::Deep => Self::Uncapped,
            Self::Uncapped => Self::Frugal,
            Self::Custom => Self::Balanced,
        }
    }
}

/// Per-task-tree budget. `0` = uncapped in that dimension (same
/// convention as `core::agent_roster::AgentBudget`). Complements the
/// older step/timeout knobs on AgentConfig: those bound one worker,
/// this bounds the whole tree's spend. Consumption: delegation host
/// seeds roster budgets from [`BudgetConfig::agent_budget`] and stops
/// the tree when [`BudgetConfig::exceeded`] fires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BudgetConfig {
    pub preset: BudgetPreset,
    pub max_tokens: u64,
    pub max_cost_cents: u64,
    pub max_wall_secs: u64,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        let mut cfg = Self {
            preset: BudgetPreset::Balanced,
            max_tokens: 0,
            max_cost_cents: 0,
            max_wall_secs: 0,
        };
        cfg.apply_preset(BudgetPreset::Balanced);
        cfg
    }
}

impl BudgetConfig {
    pub fn apply_preset(&mut self, preset: BudgetPreset) {
        self.preset = preset;
        match preset {
            BudgetPreset::Frugal => {
                self.max_tokens = 200_000;
                self.max_cost_cents = 100;
                self.max_wall_secs = 600;
            }
            BudgetPreset::Balanced => {
                self.max_tokens = 2_000_000;
                self.max_cost_cents = 1_000;
                self.max_wall_secs = 3_600;
            }
            BudgetPreset::Deep => {
                self.max_tokens = 20_000_000;
                self.max_cost_cents = 10_000;
                self.max_wall_secs = 14_400;
            }
            BudgetPreset::Uncapped => {
                self.max_tokens = 0;
                self.max_cost_cents = 0;
                self.max_wall_secs = 0;
            }
            BudgetPreset::Custom => {}
        }
    }

    pub fn agent_budget(&self) -> crate::core::agent_roster::AgentBudget {
        crate::core::agent_roster::AgentBudget::new(self.max_tokens, self.max_cost_cents)
    }

    /// First exceeded dimension, if any.
    pub fn exceeded(&self, tokens: u64, cost_cents: u64, wall_secs: u64) -> Option<&'static str> {
        if self.max_tokens > 0 && tokens > self.max_tokens {
            Some("token budget")
        } else if self.max_cost_cents > 0 && cost_cents > self.max_cost_cents {
            Some("cost budget")
        } else if self.max_wall_secs > 0 && wall_secs > self.max_wall_secs {
            Some("wall-time budget")
        } else {
            None
        }
    }

    /// Fraction of the tightest capped dimension consumed (0–1).
    pub fn fraction(&self, tokens: u64, cost_cents: u64, wall_secs: u64) -> f64 {
        let frac = |used: u64, cap: u64| {
            if cap > 0 {
                used as f64 / cap as f64
            } else {
                0.0
            }
        };
        frac(tokens, self.max_tokens)
            .max(frac(cost_cents, self.max_cost_cents))
            .max(frac(wall_secs, self.max_wall_secs))
            .clamp(0.0, 1.0)
    }
}

/// Trajectory-monitor thresholds (RP-05). Defaults match the research
/// core's hardcoded values; these knobs make them policy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrajectoryConfig {
    pub enabled: bool,
    /// Patch oscillations at/above this stop the run.
    pub max_patch_oscillations: u32,
    /// Steps without a milestone before relocalizing.
    pub max_steps_since_milestone: u32,
    /// Repeated-observation clusters before context compression.
    pub max_repeated_observations: u32,
    /// Budget fraction (with stale milestone) that asks the human.
    pub budget_ask_fraction: f32,
}

impl Default for TrajectoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_patch_oscillations: 3,
            max_steps_since_milestone: 25,
            max_repeated_observations: 3,
            budget_ask_fraction: 0.9,
        }
    }
}

impl TrajectoryConfig {
    /// Configured counterpart of `TrajectoryMonitor::action`.
    /// Consumption: agent loop feeds observations/patch hashes to a
    /// monitor and acts on this verdict each step.
    pub fn action(
        &self,
        monitor: &crate::core::research::TrajectoryMonitor,
        budget_fraction_used: f64,
    ) -> crate::core::research::TrajectoryAction {
        use crate::core::research::TrajectoryAction as A;
        if !self.enabled {
            return A::Continue;
        }
        if monitor.patch_oscillations >= self.max_patch_oscillations.max(1) {
            return A::Stop;
        }
        if budget_fraction_used >= f64::from(self.budget_ask_fraction)
            && monitor.steps_since_milestone > 10
        {
            return A::AskHuman;
        }
        if monitor.repeated_observations() >= self.max_repeated_observations.max(1) {
            return A::CompressContext;
        }
        if monitor.steps_since_milestone > self.max_steps_since_milestone {
            return A::Relocalize;
        }
        if monitor.patch_oscillations >= 1 {
            return A::AddVerifier;
        }
        A::Continue
    }

    pub(super) fn validate(&self) -> Result<()> {
        if !(0.0..=1.0).contains(&self.budget_ask_fraction) {
            bail!("Trajectory budget_ask_fraction must be 0–1");
        }
        Ok(())
    }
}

/// Whole-context-pack budget. Distinct from
/// `retrieval.agent_context_bytes` (the retrieved slice) and
/// `onnx.context_length` (model window): this caps compiled evidence
/// handed to a task. Consumption: `ai_spine::ContextPack::new`
/// callers pass `budget_chars` instead of the spine default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextConfig {
    pub budget_chars: usize,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            budget_chars: crate::core::ai_spine::DEFAULT_BUDGET_CHARS,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn autonomy_presets_and_routing_caps() {
        use crate::core::research::{AutonomyLevel, TaskFeatures};
        let wide = TaskFeatures {
            irreversible: true,
            ..Default::default()
        };
        let mut ai = AiConfig::default();
        assert_eq!(
            ai.autonomy.route(&wide).level,
            AutonomyLevel::MultiTrajectory
        );
        ai.apply_autonomy_preset(AutonomyPreset::Cautious);
        assert_eq!(ai.autonomy.mode, AutonomyMode::AgentlessFirst);
        assert_eq!(ai.autonomy.route(&wide).level, AutonomyLevel::Agentless);
        assert_eq!(ai.trajectory.max_patch_oscillations, 2);
        ai.apply_autonomy_preset(AutonomyPreset::Autonomous);
        let trivial = TaskFeatures {
            implicated_files: 1,
            localization_confidence: 1.0,
            requirements_complete: true,
            ..Default::default()
        };
        assert_eq!(
            ai.autonomy.route(&trivial).level,
            AutonomyLevel::SingleAgent
        );
    }

    #[test]
    fn verification_portfolio_gates_patch_proof() {
        use crate::core::research::{PatchProof, VerificationKind, VerificationResult};
        let mut cfg = VerificationConfig::default();
        cfg.apply_preset(VerificationPreset::Light);
        let proof = PatchProof {
            requirement: "fix".into(),
            results: vec![
                VerificationResult {
                    kind: VerificationKind::RegressionTests,
                    passed: true,
                    detail: "ok".into(),
                },
                VerificationResult {
                    kind: VerificationKind::SelfReview,
                    passed: true,
                    detail: "looks fine".into(),
                },
            ],
            ..Default::default()
        };
        cfg.assess(&proof).unwrap();
        cfg.apply_preset(VerificationPreset::Strict);
        assert!(cfg.assess(&proof).unwrap_err().contains("missing"));
        // Self-review alone never passes, even at light.
        cfg.apply_preset(VerificationPreset::Light);
        let self_only = PatchProof {
            results: vec![VerificationResult {
                kind: VerificationKind::SelfReview,
                passed: true,
                detail: "trust me".into(),
            }],
            ..Default::default()
        };
        assert!(cfg.assess(&self_only).is_err());
    }

    #[test]
    fn budget_presets_exceeded_and_narrowing() {
        let mut ai = AiConfig::default();
        ai.budget.apply_preset(BudgetPreset::Frugal);
        assert_eq!(ai.budget.exceeded(200_001, 0, 0), Some("token budget"));
        assert_eq!(ai.budget.exceeded(0, 0, 601), Some("wall-time budget"));
        assert_eq!(ai.budget.agent_budget().max_cost_cents, 100);
        // Child cannot widen parent caps or drop verification.
        let mut parent = AiConfig::default();
        parent.budget.apply_preset(BudgetPreset::Frugal);
        parent.verification.apply_preset(VerificationPreset::Strict);
        let mut child = AiConfig::default();
        child.budget.apply_preset(BudgetPreset::Uncapped);
        child.verification.apply_preset(VerificationPreset::Light);
        let narrowed = child.narrowed_by(&parent);
        assert_eq!(narrowed.budget.max_tokens, 200_000);
        assert!(narrowed.verification.hidden_tests);
        assert!(narrowed.verification.min_confidence >= 0.85);
        assert!(!narrowed.a2a.contract.allow_subdelegation);
    }

    #[test]
    fn trajectory_thresholds_are_policy() {
        use crate::core::research::{TrajectoryAction, TrajectoryMonitor};
        let mut monitor = TrajectoryMonitor::default();
        monitor.record_patch(1);
        monitor.record_patch(2);
        monitor.record_patch(1);
        assert_eq!(monitor.patch_oscillations, 1);
        let strict = TrajectoryConfig {
            max_patch_oscillations: 1,
            ..Default::default()
        };
        assert_eq!(strict.action(&monitor, 0.0), TrajectoryAction::Stop);
        let off = TrajectoryConfig {
            enabled: false,
            ..strict
        };
        assert_eq!(off.action(&monitor, 0.0), TrajectoryAction::Continue);
    }
}
