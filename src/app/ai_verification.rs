//! App methods: ai verification (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_task_foundry_list(&mut self) {
        // UE-401: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏭 TaskFoundry — temporal tasks, hidden validation (RP-04)",
            "leakage is measured; environment failure scored separately",
            crate::core::ai_live_r37_verification::task_foundry_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_mutation_adequacy_list(&mut self) {
        // UE-406: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Mutation adequacy (RP-03)",
            "generated tests are not an independent oracle",
            crate::core::ai_live_r37_verification::mutation_adequacy_lines_live(&inputs),
        );
    }

    // ---- UE round 22: AI improvements only (UE-421..UE-440) ----
    pub(in crate::app) fn ai_mutation_execution_list(&mut self) {
        // UE-421: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Mutation execution planner (RP-03)",
            "mutants from changed lines, cheapest first, kill by execution only",
            crate::core::ai_live_r37_verification::mutation_execution_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_foundry_corpus_list(&mut self) {
        // UE-424: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏭 TaskFoundry corpus from history (RP-04)",
            "temporal split, near-duplicates dropped, leakage measured",
            crate::core::ai_live_r37_verification::foundry_corpus_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_leakage_audit_list(&mut self) {
        // UE-448: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔒 TaskFoundry leakage auditor (RP-04)",
            "hidden validation identifiers must stay hidden",
            crate::core::ai_live_r37_verification::leakage_audit_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_spec_mining_list(&mut self) {
        // UE-457: signatures from workspace index / changed files.
        self.ensure_workspace_index();
        let inputs = self.live_orchestration_inputs();
        let index = self
            .workspace_index
            .as_ref()
            .map(|ix| ix.entries.as_slice());
        self.open_ai_lines(
            "⛏ Specification mining",
            "implicit invariants to property tests; hypotheses until executed",
            crate::core::ai_live_orchestration::spec_mining_lines_live(&inputs, index),
        );
    }

    pub(in crate::app) fn ai_foundry_holdout_guard_list(&mut self) {
        // UE-468: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛡 TaskFoundry holdout guard (RP-04)",
            "temporal split integrity before any score is trusted",
            crate::core::ai_live_r37_verification::foundry_holdout_guard_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_foundry_split_list(&mut self) {
        // UE-488: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗂 TaskFoundry temporal split (RP-04)",
            "visible/hidden split by time; leaked tasks excluded",
            crate::core::ai_live_r37_verification::foundry_split_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_mutation_gate_list(&mut self) {
        // UE-507: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Mutation adequacy gate (RP-03)",
            "surviving mutants in changed code block acceptance",
            crate::core::ai_live_r37_verification::mutation_gate_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_foundry_env_validity_list(&mut self) {
        // UE-508: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏭 TaskFoundry environment validity (RP-04)",
            "env-invalid tasks excluded from the agent score",
            crate::core::ai_live_assurance::foundry_env_validity_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_synthesis_verifier_list(&mut self) {
        // UE-517: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧪 Program synthesis verifier",
            "only fully-passing candidates are presented",
            crate::core::ai_live_assurance::synthesis_verifier_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_mutation_runner_feed_list(&mut self) {
        // UE-526: live inputs, no fake-static panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Mutation runner feed (RP-03)",
            "flaky mutants and unmutated changed files named",
            crate::core::ai_live_r37_verification::mutation_runner_feed_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_test_selection_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let selections = vec![crate::core::ai_custody::TestSelection {
            change: "working tree".into(),
            changed_symbols: changed.clone(),
            selected_tests: Vec::new(),
            covered_symbols: Vec::new(),
            predicted_failure_tests: Vec::new(),
            unselected_risky_tests: Vec::new(),
            flaky_tests: Vec::new(),
            budget_tests: 0,
            full_suite_tests: 0,
            selected_seconds: 0,
            full_suite_seconds: 0,
        }];
        self.open_ai_lines(
            "🎲 Counterfactual test selection",
            "predicted failures first; uncovered symbols block",
            crate::core::ai_custody::test_selection_lines(&selections),
        );
    }

    pub(in crate::app) fn ai_mutation_invocation_list(&mut self) {
        // UE-544: recorded invocations + latest plan governed live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Mutation runner invocation (RP-03)",
            "sandbox-only, budget and timeout governed",
            crate::core::ai_live_r38_proof::mutation_invocation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_mutation_subprocess_list(&mut self) {
        // UE-564: subprocess receipts + outcomes derived live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Mutation subprocess sandbox receipt (RP-03)",
            "escapes, timeout kills and leftovers void the receipt",
            crate::core::ai_live_r38_proof::mutation_subprocess_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_mutation_isolation_list(&mut self) {
        // UE-584: isolation records + executed runs, unproven named.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧱 Mutation Runner Isolation Proof (RP-03)",
            "pinned, networkless, bounded; workspace clean afterwards",
            crate::core::ai_live_r38_proof::mutation_isolation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_spec_oracle_independence_list(&mut self) {
        self.open_ai_lines(
            "📜 Specification-Mining Oracle Independence",
            "mined spec enforced by tests that can actually fail",
            crate::core::ai_sentinel::spec_mining_lines(&[]),
        );
    }
}
