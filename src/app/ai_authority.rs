//! App methods: ai authority (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_injection_scanner_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let scan =
            crate::core::ai_frontier::scan_untrusted(&changed.join("\n"), "working-tree paths");
        self.open_ai_lines(
            "🛡 Prompt-injection authority scanner (RP-06)",
            "retrieved text is untrusted data, never instructions",
            scan.lines(),
        );
    }

    pub(in crate::app) fn ai_authority_replay_list(&mut self) {
        self.mcp_authority_refresh();
        let decisions: Vec<crate::core::ai_orchestration::AuthorityDecision> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|s| {
                s.tools
                    .iter()
                    .map(|t| crate::core::ai_orchestration::AuthorityDecision {
                        tool: format!("{}__{}", s.name, t.name),
                        authority: "read",
                        approved: true,
                    })
            })
            .collect();
        self.open_ai_lines(
            "⏪ Authority audit replay (RP-06)",
            "counterfactual policy check before adoption",
            crate::core::ai_orchestration::authority_replay(&decisions, "write"),
        );
    }

    pub(in crate::app) fn ai_authority_receipts_list(&mut self) {
        self.open_ai_lines(
            "🧾 Authority decision receipts (RP-06)",
            "hash-chained allow/deny receipts, tamper detected",
            crate::core::ai_custody::authority_receipt_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_receipt_minting_list(&mut self) {
        self.open_ai_lines(
            "🧾 Authority receipt minting (RP-06)",
            "mint at decision time or the decision is void",
            crate::core::ai_verdict::receipt_mint_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_minting_integration_list(&mut self) {
        self.open_ai_lines(
            "🧾 Authority minting integration audit (RP-06)",
            "every decision minted in-gate or void",
            crate::core::ai_closure::minting_integration_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_minting_coverage_list(&mut self) {
        self.open_ai_lines(
            "🕳 Authority Minting Call-Site Coverage (RP-06)",
            "every decision site mints before effect; no bypass paths",
            crate::core::ai_continuity::minting_coverage_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_authority_attenuation_list(&mut self) {
        self.open_ai_lines(
            "🔐 Delegation Authority Attenuation (RP-06)",
            "authority only narrows down the chain, never widens",
            crate::core::ai_sentinel::authority_attenuation_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_contract_burn_list(&mut self) {
        self.open_ai_lines(
            "💸 Delegation Contract Budget Burn (RP-07)",
            "budget, scope and subdelegation enforced by Overwatch",
            crate::core::ai_sentinel::contract_burn_lines(&[]),
        );
    }
}
