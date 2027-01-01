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
        use crate::core::ai_frontier::TrajectoryArm;
        let arms = vec![
            TrajectoryArm {
                strategy: "deterministic".into(),
                prior_success: 0.5,
                cost_per_attempt: 0.1,
                attempts: 0,
                successes: 0,
            },
            TrajectoryArm {
                strategy: "agentless".into(),
                prior_success: 0.6,
                cost_per_attempt: 1.0,
                attempts: 0,
                successes: 0,
            },
            TrajectoryArm {
                strategy: "single-agent".into(),
                prior_success: 0.7,
                cost_per_attempt: 3.0,
                attempts: 0,
                successes: 0,
            },
            TrajectoryArm {
                strategy: "multi-trajectory".into(),
                prior_success: 0.8,
                cost_per_attempt: 8.0,
                attempts: 0,
                successes: 0,
            },
        ];
        self.open_ai_lines(
            "🎲 Multi-trajectory portfolio (RP-01)",
            "least autonomy necessary; budget follows value density",
            crate::core::ai_frontier::portfolio_lines(&arms, 100.0),
        );
    }

    pub(in crate::app) fn ai_trajectory_oscillation_list(&mut self) {
        let events: Vec<crate::core::ai_synthesis::TrajectorySignal> = self
            .agent_trace
            .lines(None)
            .into_iter()
            .take(60)
            .map(crate::core::ai_synthesis::TrajectorySignal::Observe)
            .collect();
        self.open_ai_lines(
            "🌀 Trajectory oscillation (RP-05)",
            "repeated observations and A->B->A patches, intervention chosen online",
            crate::core::ai_synthesis::oscillation_lines(&events),
        );
    }

    pub(in crate::app) fn ai_milestone_clock_list(&mut self) {
        let trace = self.agent_trace.lines(None);
        let milestones: Vec<String> = trace
            .iter()
            .filter(|l| {
                let lower = l.to_lowercase();
                lower.contains("verified") || lower.contains("build green")
            })
            .cloned()
            .collect();
        self.open_ai_lines(
            "⏱ Verified-milestone clock (RP-05)",
            "tokens since verification, intervention ladder armed",
            crate::core::ai_assurance::milestone_clock_lines(
                0,
                trace.len() * 250,
                100_000,
                &milestones,
            ),
        );
    }

    pub(in crate::app) fn ai_trajectory_recovery_list(&mut self) {
        let trace = self.agent_trace.lines(None);
        let signals = vec![crate::core::ai_governance::TrajectorySignal {
            kind: "trace-events".into(),
            count: trace.len(),
            tokens_since_milestone: (trace.len() * 250) as u64,
        }];
        self.open_ai_lines(
            "🧭 Trajectory recovery planner (RP-05)",
            "compress, re-localize, switch, ask or stop — decided online",
            crate::core::ai_governance::trajectory_recovery_lines(&signals, 100_000),
        );
    }

    pub(in crate::app) fn ai_trajectory_budget_governor_list(&mut self) {
        let trace = self.agent_trace.lines(None);
        let budgets = vec![crate::core::ai_stewardship::TrajectoryBudget {
            task: "current agent trajectory".into(),
            budget_tokens: 100_000,
            used_tokens: (trace.len() * 250) as u64,
            tokens_per_minute: 0,
            verified_milestones: 0,
        }];
        self.open_ai_lines(
            "⛽ Trajectory budget governor (RP-05)",
            "intervention chosen before budget death, not at it",
            crate::core::ai_stewardship::trajectory_budget_lines(&budgets),
        );
    }

    pub(in crate::app) fn ai_stall_clock_list(&mut self) {
        self.open_ai_lines(
            "⏱ Trajectory Stall-Clock Integrity (RP-05)",
            "progress resets the clock; heartbeat never does",
            crate::core::ai_sentinel::stall_clock_lines(&[]),
        );
    }
}
