//! App methods: ai intent (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_intent_graph_list(&mut self) {
        // UE-418: lexical call graph over active buffer + changed files.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🕸 Symbol intent graph",
            "load-bearing code and blast radius before AI edits",
            crate::core::ai_live_orchestration::intent_graph_lines(&inputs),
        );
    }

    pub(in crate::app) fn ai_heal_loop_planner_list(&mut self) {
        // UE-438: recorded heal iterations + live diagnostics.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🩹 Self-healing build loop planner",
            "diagnose, minimal fix, sandbox verify, hard stops",
            crate::core::ai_live_orchestration::heal_loop_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_dead_code_triage_list(&mut self) {
        // UE-439: scan AI-path pub fns for zero-caller candidates.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧹 Dead-code triage (AI paths)",
            "wire, delete, or keep-with-reason; warnings toward zero",
            crate::core::ai_live_orchestration::dead_code_triage_lines(&inputs),
        );
    }

    pub(in crate::app) fn ai_recipe_drift_list(&mut self) {
        // UE-446: live recipe (probed tool versions + pin fingerprints)
        // vs the established .termed baseline, not an empty map.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧪 Hermetic recipe drift (RP-09)",
            "environment failure is never scored as product failure",
            crate::core::ai_live_r37_proof::recipe_drift_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_hot_path_prophecy_list(&mut self) {
        // UE-458: prophecy over real diff hunks with line numbers.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔮 Performance prophecy",
            "hot paths predicted from code shape; benchmarks decide",
            crate::core::ai_live_orchestration::performance_prophecy_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_intent_archaeology_audit_list(&mut self) {
        // UE-476: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏺 Intent archaeology audit",
            "deletion risk from evidence; history signals feed this next",
            crate::core::ai_live_assurance::intent_archaeology_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_architecture_drift_list(&mut self) {
        // UE-496: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏛 Architecture drift oracle",
            "edges the codebase implies vs edges it actually has",
            crate::core::ai_live_assurance::architecture_drift_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_refactor_transaction_list(&mut self) {
        // UE-497: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Whole-program refactor transaction",
            "one verified transaction across files, configs and docs",
            crate::core::ai_live_assurance::refactor_transaction_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_docs_drift_list(&mut self) {
        // UE-498: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📖 Living documentation drift",
            "docs that fail when they drift from behavior",
            crate::core::ai_live_assurance::docs_drift_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_self_healing_governor_list(&mut self) {
        let inputs = self.live_orchestration_inputs();

        self.open_ai_lines(
            "🩹 Self-healing build loop governor",
            "sandbox-only, capped, oscillation stops the loop",
            crate::core::ai_live_r39_assurance::self_healing_governor_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_dead_code_wiring_audit_list(&mut self) {
        let inputs = self.live_orchestration_inputs();

        self.open_ai_lines(
            "🪦 Dead-code wiring audit",
            "wire, delete, or keep-with-reason; warnings priced",
            crate::core::ai_live_r39_assurance::dead_code_wiring_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_intent_archaeology_list(&mut self) {
        // UE-556: blame + pinning tests + callers + issues, live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏺 Intent archaeology evidence pack",
            "why a line exists, proven before deletion",
            crate::core::ai_live_r38_agent::intent_archaeology_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_perf_prophecy_list(&mut self) {
        // UE-558: diff predictions recorded, scored vs bench ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔮 Performance prophecy verification",
            "predictions scored against measured profiles",
            crate::core::ai_live_r38_agent::perf_prophecy_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_blame_archaeology_list(&mut self) {
        // UE-576: real git blame porcelain per changed/active file.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏺 Blame archaeology extraction",
            "intent evidence from blame/history, gaps named",
            crate::core::ai_live_r38_agent::blame_archaeology_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_blame_coverage_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗺 Blame Extraction Coverage and Cache Honesty",
            "partial blame labeled partial; stale cache never impersonates head",
            crate::core::ai_live_r39_continuity::blame_coverage_lines_live(&inputs),
        );
    }
}
