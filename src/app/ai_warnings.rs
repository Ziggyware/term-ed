//! App methods: ai warnings (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_failure_warning_list(&mut self) {
        // UE-407: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚠ Failure early-warning (RP-05)",
            "trajectory science: predict, then intervene",
            crate::core::ai_live_r37_verification::failure_warning_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_budget_list(&mut self) {
        // UE-459: real warnings vs persisted ratcheting budget.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚠ Warning-budget governor",
            "wire, delete, or fix — budget only ratchets down",
            crate::core::ai_live_orchestration::warning_budget_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_feed_ingest_list(&mut self) {
        // UE-479: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📥 Warning feed ingest",
            "compiler warnings classified into the ratcheting budget",
            crate::core::ai_live_assurance::warning_feed_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_ratchet_list(&mut self) {
        // UE-499: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🪤 Build warning ratchet",
            "warnings parsed from build output, budget only tightens",
            crate::core::ai_live_assurance::warning_ratchet_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_feed_audit_list(&mut self) {
        // UE-539: live task output + warnings ledger vs last snapshot.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚠ Build warning feed audit",
            "new vs known warnings, dead code routed to wiring audit",
            crate::core::ai_live_r39_custody::warning_feed_audit_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_burndown_list(&mut self) {
        // UE-559: real warning classes vs first-seen baselines + queue.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔥 Warning burn-down queue",
            "owner, disposition and deadline per class",
            crate::core::ai_live_r38_governance::warning_burndown_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_burndown_feed_list(&mut self) {
        // UE-579: feed counts vs baselines/ratchet per warning class.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔥 Warning burn-down feed enforcement",
            "audit feeds the queue; ratchet only turns one way",
            crate::core::ai_live_r38_governance::burndown_feed_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_reconciliation_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚖ Warning Audit-to-Queue Reconciliation",
            "audit and queue reconcile exactly, owner and deadline set",
            crate::core::ai_live_r39_continuity::warning_reconciliation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_warning_burndown_ratchet_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📉 AI-Path Warning Burn-Down Ratchet",
            "warnings in agent/MCP/A2A/settings paths only ever decrease",
            crate::core::ai_live_r39_sentinel::warning_burndown_lines_live(&inputs),
        );
    }
}
