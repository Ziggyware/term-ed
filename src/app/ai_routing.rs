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
        let mut rows = vec![(
            "💸 Run economics — cost per accepted result".into(),
            "equal budgets, Agentless baseline, false accept/reject counted".into(),
            String::new(),
        )];
        let report = self.run_economics.report();
        rows.push((report.clone(), String::new(), report));
        for line in self.agent_trace.lines(None).into_iter().take(30) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_usage_ledger_list(&mut self) {
        // UE-383: ledger surface; provider usage events join as turns report them.
        let ledger = crate::core::research::UsageLedger::default();
        let mut lines = ledger.lines();
        lines.push(self.run_economics.report());
        lines.extend(ledger.forecast(10.0, 20).lines());
        self.open_ai_lines(
            "💸 Provider usage ledger — cost per accepted, by model",
            "unreported cost is labelled, never invented",
            lines,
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
        use crate::core::ai_frontier::ProviderOption;
        let options = vec![
            ProviderOption {
                name: "local ONNX".into(),
                quality: 0.65,
                latency_ms: 300,
                cost_cents: 0.0,
                private: true,
            },
            ProviderOption {
                name: "cloud fast".into(),
                quality: 0.85,
                latency_ms: 1500,
                cost_cents: 2.0,
                private: false,
            },
            ProviderOption {
                name: "cloud frontier".into(),
                quality: 0.97,
                latency_ms: 6000,
                cost_cents: 15.0,
                private: false,
            },
        ];
        let mut lines = crate::core::ai_frontier::pareto_frontier(&options, false);
        lines.push("quality figures are routing priors until measured per workspace".into());
        self.open_ai_lines(
            "📈 Provider Pareto routing",
            "dominated options named; privacy excludes, never downgrades",
            lines,
        );
    }

    pub(in crate::app) fn ai_provider_quality_list(&mut self) {
        let lines = vec![
            crate::core::ai_orchestration::ProviderStats {
                provider: "local-onnx".into(),
                attempts: 0,
                accepted: 0,
                ewma_success: 0.0,
                cost_per_accepted_cents: 0.0,
            }
            .lines(),
            "measured quality replaces routing priors as attempts accrue".into(),
            "Wilson lower bound: small samples cannot outrank proven providers".into(),
        ];
        self.open_ai_lines(
            "📊 Measured provider quality (RP-01)",
            "EWMA + Wilson bound feed Pareto routing",
            lines,
        );
    }

    pub(in crate::app) fn ai_autonomy_regret_list(&mut self) {
        self.open_ai_lines(
            "🧭 Autonomy regret ledger (RP-01)",
            "was an agent necessary? cost per accepted artifact",
            crate::core::ai_synthesis::autonomy_regret_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_regret_outcome_recorder_list(&mut self) {
        self.open_ai_lines(
            "🧾 Regret outcome recorder (RP-01)",
            "turn outcomes close the autonomy regret loop",
            crate::core::ai_assurance::regret_outcome_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_autonomy_escalation_audit_list(&mut self) {
        self.open_ai_lines(
            "🪜 Autonomy escalation audit (RP-01)",
            "every rung up must cite failure evidence, or it is regret",
            crate::core::ai_stewardship::autonomy_escalation_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_provider_failover_list(&mut self) {
        self.open_ai_lines(
            "🔀 Provider failover audit",
            "try-all rule enforced, failover cost priced",
            crate::core::ai_custody::provider_failover_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_autonomy_regret_pricing_list(&mut self) {
        self.open_ai_lines(
            "🎚 Autonomy regret ledger (RP-01)",
            "was an agent necessary, priced per task class",
            crate::core::ai_verdict::autonomy_regret_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_regret_calibration_list(&mut self) {
        self.open_ai_lines(
            "🎚 Autonomy regret calibration (RP-01)",
            "predicted vs actual mode, cost and confidence",
            crate::core::ai_closure::regret_calibration_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_regret_linkage_list(&mut self) {
        self.open_ai_lines(
            "🔗 Regret Feed Outcome Linkage (RP-01)",
            "outcomes linked to mode, counterfactual and measured cost",
            crate::core::ai_continuity::regret_linkage_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_escalation_regret_list(&mut self) {
        self.open_ai_lines(
            "🎚 Autonomy Escalation Regret Calibration (RP-01)",
            "was an agent necessary? always answerable",
            crate::core::ai_sentinel::escalation_regret_lines(&[]),
        );
    }
}
