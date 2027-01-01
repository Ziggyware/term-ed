//! RP-01 AutonomyRouter: routing, classification, routing log, and regret learning (UE-384).
#[allow(unused_imports)]
use super::*;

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

pub(super) fn record_regret(record: &RouteRecord) -> f64 {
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
            let count =
                |outcome: RouteOutcome| mine.iter().filter(|r| r.outcome == Some(outcome)).count();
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


#[cfg(test)]
mod tests {
    use super::super::*;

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
}
