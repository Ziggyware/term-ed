//! RP-05 TrajectoryMonitor and intervention planning (UE-386).
#[allow(unused_imports)]
use super::*;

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
    pub(super) observations: HashMap<String, u32>,
    pub patch_oscillations: u32,
    pub steps_since_milestone: u32,
    pub(super) last_patch_hash: Option<u64>,
    pub(super) patch_history: Vec<u64>,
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
                    "run the verification gate (regression + property + independent review)".into(),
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
    use super::super::*;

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
}
