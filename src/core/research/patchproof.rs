//! RP-03 PatchProof, verification gates (UE-381), and evidence portfolios (UE-382).
#[allow(unused_imports)]
use super::*;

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
    pub(super) steps: Vec<GateStep>,
    pub(super) started: bool,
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

pub(super) fn remediation_action(kind: VerificationKind) -> &'static str {
    match kind {
        VerificationKind::HiddenTests => "run held-out/hidden tests the patch author never saw",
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


#[cfg(test)]
mod tests {
    use super::super::*;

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
}
