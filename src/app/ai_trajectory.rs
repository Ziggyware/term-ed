//! App methods: ai trajectory (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_trajectory_list(&mut self) {
        let mut rows = vec![(
            "📈 TrajectoryMonitor — online failure prediction (RP-05)".into(),
            "repeated observations, patch oscillation, stale milestones".into(),
            String::new(),
        )];
        for line in self.trajectory.lines(0.0) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_intervention_plan_list(&mut self) {
        // UE-386
        let plan = self.trajectory.intervention_plan(0.0);
        self.open_ai_lines(
            "🩺 Trajectory intervention plan (RP-05)",
            "continue / compress / re-localize / switch / verifier / ask / stop",
            plan.lines(),
        );
    }

    pub(in crate::app) fn ai_trajectory_portfolio_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎲 Multi-trajectory portfolio (RP-01)",
            "least autonomy necessary; budget follows value density",
            crate::core::ai_live_r37_trajectory::trajectory_portfolio_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_trajectory_oscillation_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🌀 Trajectory oscillation (RP-05)",
            "repeated observations and A->B->A patches, intervention chosen online",
            crate::core::ai_live_r37_trajectory::trajectory_oscillation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_milestone_clock_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⏱ Verified-milestone clock (RP-05)",
            "tokens since verification, intervention ladder armed",
            crate::core::ai_live_r37_trajectory::milestone_clock_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_trajectory_recovery_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧭 Trajectory recovery planner (RP-05)",
            "compress, re-localize, switch, ask or stop — decided online",
            crate::core::ai_live_r37_trajectory::trajectory_recovery_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_trajectory_budget_governor_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⛽ Trajectory budget governor (RP-05)",
            "intervention chosen before budget death, not at it",
            crate::core::ai_live_r37_trajectory::trajectory_budget_governor_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_stall_clock_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⏱ Trajectory Stall-Clock Integrity (RP-05)",
            "progress resets the clock; heartbeat never does",
            crate::core::ai_live_r39_custody::stall_clock_lines_live(&inputs),
        );
    }
}
