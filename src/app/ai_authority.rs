//! App methods: ai authority (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_injection_scanner_list(&mut self) {
        // UE-408: scan real untrusted text (changed contents, buffer,
        // memory, task output, diagnostics, trace), not file paths.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛡 Prompt-injection authority scanner (RP-06)",
            "retrieved text is untrusted data, never instructions",
            crate::core::ai_live_r37_proof::injection_scanner_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_authority_replay_list(&mut self) {
        // UE-428: replay the recorded MCP decision log under a ceiling
        // derived from the autonomy preset setting.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⏪ Authority audit replay (RP-06)",
            "counterfactual policy check before adoption",
            crate::core::ai_live_r37_proof::authority_replay_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_authority_receipts_list(&mut self) {
        // UE-528: full custody receipts from the assurance ledger,
        // chain-verified, cross-checked vs decision log + mints.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 Authority decision receipts (RP-06)",
            "hash-chained allow/deny receipts, tamper detected",
            crate::core::ai_live_r39_assurance::authority_receipts_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_receipt_minting_list(&mut self) {
        // UE-545: decision log matched against minted receipts.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 Authority receipt minting (RP-06)",
            "mint at decision time or the decision is void",
            crate::core::ai_live_r38_proof::receipt_minting_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_minting_integration_list(&mut self) {
        // UE-565: decision log vs in-gate mint records + latency.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 Authority minting integration audit (RP-06)",
            "every decision minted in-gate or void",
            crate::core::ai_live_r38_proof::minting_integration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_minting_coverage_list(&mut self) {
        // UE-585: gate totals + decision sites scanned from source.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🕳 Authority Minting Call-Site Coverage (RP-06)",
            "every decision site mints before effect; no bypass paths",
            crate::core::ai_live_r38_proof::minting_coverage_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_authority_attenuation_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔐 Delegation Authority Attenuation (RP-06)",
            "authority only narrows down the chain, never widens",
            crate::core::ai_live_r39_continuity::authority_attenuation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_contract_burn_list(&mut self) {
        // UE-608: roster contracts + transactions + trace + git, live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💸 Delegation Contract Budget Burn (RP-07)",
            "budget, scope and subdelegation enforced by Overwatch",
            crate::core::ai_live_r40_governance::contract_burn_lines_live(&inputs),
        );
    }
}
