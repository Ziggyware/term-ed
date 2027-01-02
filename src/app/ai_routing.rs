//! App methods: ai routing (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_autonomy_route_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let features = crate::core::research::TaskFeatures::from_signals(
            changed.len(),
            diagnostics,
            0,
            changed.len(),
            false,
        );
        let decision = crate::core::research::route_autonomy(&features);
        self.trajectory.observe("autonomy-route");
        let mut rows = vec![(
            "🧭 AutonomyRouter — least autonomy necessary (RP-01)".into(),
            format!(
                "{} changed file(s), {} diagnostic(s) on active file",
                changed.len(),
                diagnostics
            ),
            String::new(),
        )];
        for line in decision.lines() {
            rows.push((line.clone(), String::new(), line));
        }
        rows.push((
            "Was an agent necessary? Only above Deterministic/Agentless.".into(),
            "escalation is a decision with a trigger, never a default".into(),
            String::new(),
        ));
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_run_economics_list(&mut self) {
        // UE-366: recorded attempts/outcomes + trace spend +
        // transactions; unknown cost named, never $0.
        let inputs = self.live_orchestration_inputs();
        let mut rows = vec![(
            "💸 Run economics — cost per accepted result".into(),
            "equal budgets, Agentless baseline, false accept/reject counted".into(),
            String::new(),
        )];
        for line in crate::core::ai_live_r39_agent::run_economics_lines_live(&inputs) {
            rows.push((line.clone(), String::new(), line));
        }
        for line in self.agent_trace.lines(None).into_iter().take(30) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_usage_ledger_list(&mut self) {
        // UE-383: recorded provider usage/outcomes, forecast against
        // the configured AI budget setting.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💸 Provider usage ledger — cost per accepted, by model",
            "unreported cost is labelled, never invented",
            crate::core::ai_live_r39_agent::usage_ledger_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_routing_calibration_list(&mut self) {
        // UE-384
        let log = crate::core::research::RoutingLog::default();
        let mut lines = log.calibration_lines();
        lines.push("closed route outcomes feed regret learning as agent turns finish".into());
        self.open_ai_lines(
            "🧭 Routing calibration — was an agent necessary? (RP-01)",
            "regret per strategy drives escalate/de-escalate advice",
            lines,
        );
    }

    pub(in crate::app) fn ai_provider_pareto_list(&mut self) {
        // UE-417: configured providers, measured outcomes only.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📈 Provider Pareto routing",
            "dominated options named; privacy excludes, never downgrades",
            crate::core::ai_live_orchestration::provider_pareto_lines(&inputs),
        );
    }

    pub(in crate::app) fn ai_provider_quality_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📊 Measured provider quality (RP-01)",
            "EWMA + Wilson bound feed Pareto routing",
            crate::core::ai_live_r37_trajectory::provider_quality_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_autonomy_regret_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧭 Autonomy regret ledger (RP-01)",
            "was an agent necessary? cost per accepted artifact",
            crate::core::ai_live_r37_trajectory::autonomy_regret_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_regret_outcome_recorder_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 Regret outcome recorder (RP-01)",
            "turn outcomes close the autonomy regret loop",
            crate::core::ai_live_r37_trajectory::regret_outcome_recorder_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_autonomy_escalation_audit_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🪜 Autonomy escalation audit (RP-01)",
            "every rung up must cite failure evidence, or it is regret",
            crate::core::ai_live_r37_trajectory::autonomy_escalation_audit_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_provider_failover_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔀 Provider failover audit",
            "try-all rule enforced, failover cost priced",
            crate::core::ai_live_r39_custody::provider_failover_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_autonomy_regret_pricing_list(&mut self) {
        // UE-546: live inputs (regret ledgers/policy).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎚 Autonomy regret ledger (RP-01)",
            "was an agent necessary, priced per task class",
            crate::core::ai_live_r38_context::autonomy_regret_pricing_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_regret_calibration_list(&mut self) {
        // UE-566: live inputs (regret ledgers/policy prediction baseline).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎚 Autonomy regret calibration (RP-01)",
            "predicted vs actual mode, cost and confidence",
            crate::core::ai_live_r38_context::regret_calibration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_regret_linkage_list(&mut self) {
        // UE-586: live inputs (regret ledgers/policy).
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔗 Regret Feed Outcome Linkage (RP-01)",
            "outcomes linked to mode, counterfactual and measured cost",
            crate::core::ai_live_r38_context::regret_linkage_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_escalation_regret_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎚 Autonomy Escalation Regret Calibration (RP-01)",
            "was an agent necessary? always answerable",
            crate::core::ai_live_r39_continuity::escalation_regret_lines_live(&inputs),
        );
    }
}
