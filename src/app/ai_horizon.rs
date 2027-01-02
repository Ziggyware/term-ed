//! App methods: ai horizon (UE round 32, UE-621..UE-640).
//! Live inputs only: active buffer, git-changed set + LSP diagnostics
//! via `ai_live_signals`, autodiscovered MCP server names. Both
//! surfaces reach these through the shared command palette; results
//! render via `open_ai_lines` (TUI list / desktop panel alike).

use super::*;

impl App {
    /// Autodiscovered MCP server names (live, from machine configs).
    fn ai_horizon_mcp_servers(&self) -> Vec<String> {
        crate::autodiscover::cached(&self.explorer.root)
            .mcp_servers
            .iter()
            .map(|e| {
                e.get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("mcp")
                    .to_string()
            })
            .collect()
    }

    // UE-621: sparse tensor contraction profile, live buffer.
    pub(in crate::app) fn ai_decipher_tensor_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        let source = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|path| crate::search::relative(&self.explorer.root, &path))
            .unwrap_or_else(|| "untitled buffer".to_string());
        self.open_ai_lines(
            "🧮 Decipher Sparse Tensor Profile",
            "position x symbol x scale; contraction scales with nonzeros, never densified",
            crate::core::ai_decipher_r41::tensor_profile_lines(&text, &source),
        );
    }

    // UE-622: embedding-cluster silhouette quality, live buffer.
    pub(in crate::app) fn ai_decipher_silhouette_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👤 Decipher Cluster Silhouette Quality",
            "are the clusters real structure or noise — silhouette decides",
            crate::core::ai_horizon::decipher_silhouette_lines(&text),
        );
    }

    // UE-623: TaskFoundry leakage scan, live git-changed set.
    pub(in crate::app) fn ai_taskfoundry_leakage_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🧪 TaskFoundry Leakage Scan (RP-04)",
            "tests changed with source leak the answer; hidden validation stays hidden",
            crate::core::ai_horizon::taskfoundry_leakage_lines(&changed),
        );
    }

    // UE-624: environment competence recipe, live git-changed set.
    pub(in crate::app) fn ai_env_competence_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🧰 Environment Competence Recipe (RP-09)",
            "toolchain the changed set implies; dependency failure is not product failure",
            crate::core::ai_horizon::env_competence_lines(&changed),
        );
    }

    // UE-625: context value-density packing, live buffer.
    pub(in crate::app) fn ai_context_value_pack_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🎒 Context Value-Density Packing (RP-02)",
            "compile context by information value per token; exclusions named",
            crate::core::ai_horizon::context_value_pack_lines(&text),
        );
    }

    // UE-626: mutation adequacy estimate, live git-changed set.
    pub(in crate::app) fn ai_mutation_adequacy_horizon_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🧬 Mutation Adequacy Estimate (RP-03)",
            "could the changed tests kill mutants in the changed source at all",
            crate::core::ai_horizon::mutation_adequacy_lines(&changed),
        );
    }

    // UE-627: MCP authority inventory, autodiscovered servers.
    pub(in crate::app) fn mcp_authority_inventory_list(&mut self) {
        let servers = self.ai_horizon_mcp_servers();
        self.open_ai_lines(
            "🛡 MCP Authority Inventory",
            "authority ceiling per discovered server; unknown tools guarded at Execute",
            crate::core::ai_horizon::mcp_authority_inventory_lines(&servers),
        );
    }

    // UE-628: MCP capability routing plan, autodiscovered servers.
    pub(in crate::app) fn mcp_routing_plan_list(&mut self) {
        let servers = self.ai_horizon_mcp_servers();
        self.open_ai_lines(
            "🧭 MCP Capability Routing Plan",
            "subtask classes routed to servers; unrouted classes named, not assumed",
            crate::core::ai_horizon::mcp_routing_plan_lines(&servers),
        );
    }

    // UE-629: A2A delegation graph territories, live git-changed set.
    pub(in crate::app) fn a2a_delegation_graph_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🕸 A2A Delegation Graph Territories",
            "disjoint sub-agent territories by directory; merge through verified diff review",
            crate::core::ai_horizon::delegation_graph_lines(&changed),
        );
    }

    // UE-630: adversarial review assignment, live git-changed set.
    pub(in crate::app) fn agent_adversarial_review_horizon_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "⚔ Adversarial Review Assignment",
            "a second agent attacks the diff; reviewer never equals author",
            crate::core::ai_horizon::adversarial_review_lines(&changed),
        );
    }

    // UE-631: observability cost forecast, changed set + diagnostics.
    pub(in crate::app) fn agent_observability_forecast_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        self.open_ai_lines(
            "📡 Observability Cost Forecast",
            "budget burn visible before the run; cost per accepted artifact counts",
            crate::core::ai_horizon::observability_forecast_lines(&changed, diagnostics),
        );
    }

    // UE-632: intent archaeology, live git-changed set.
    pub(in crate::app) fn ai_intent_archaeology_horizon_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🏺 Intent Archaeology (Changed Set)",
            "why each changed region exists; what breaks if it is deleted",
            crate::core::ai_horizon::intent_archaeology_lines(&changed),
        );
    }

    // UE-633: semantic diff risk scoring, live git-changed set.
    pub(in crate::app) fn ai_semantic_diff_risk_horizon_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🎲 Semantic Diff Risk Scoring",
            "risk by intent and blast radius, not lines",
            crate::core::ai_horizon::semantic_diff_risk_lines(&changed),
        );
    }

    // UE-634: self-healing build triage, changed set + diagnostics.
    pub(in crate::app) fn ai_self_healing_triage_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        self.open_ai_lines(
            "🩹 Self-Healing Build Triage",
            "dependency vs product vs stale-diagnostic failure, before any fix attempt",
            crate::core::ai_horizon::self_healing_triage_lines(&changed, diagnostics),
        );
    }

    // UE-635: architecture oracle drift, live git-changed set.
    pub(in crate::app) fn ai_architecture_drift_horizon_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🏛 Architecture Oracle Drift",
            "boundaries the tree implies vs boundaries this change crosses",
            crate::core::ai_horizon::architecture_drift_lines(&changed),
        );
    }

    // UE-636: performance prophecy, live buffer.
    pub(in crate::app) fn ai_perf_prophecy_horizon_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔮 Performance Prophecy",
            "hot paths predicted from code shape; benchmarks are the proof",
            crate::core::ai_horizon::perf_prophecy_lines(&text),
        );
    }

    // UE-637: security adversary surface scan, live buffer.
    pub(in crate::app) fn ai_security_adversary_horizon_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🥷 Security Adversary Surface Scan",
            "red-team shapes in the buffer; each finding demands an exploit test",
            crate::core::ai_horizon::security_surface_lines(&text),
        );
    }

    // UE-638: dependency omniscience, live git-changed set.
    pub(in crate::app) fn ai_dependency_omniscience_horizon_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "📦 Dependency Omniscience",
            "changed manifests and the migration duty each one creates",
            crate::core::ai_horizon::dependency_omniscience_lines(&changed),
        );
    }

    // UE-639: dead-code / suppression audit, live buffer.
    pub(in crate::app) fn ai_dead_code_audit_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧹 Dead-Code and Suppression Audit",
            "wire-or-delete; warnings toward zero",
            crate::core::ai_horizon::dead_code_audit_lines(&text),
        );
    }

    // UE-640: settings surface audit, live git-changed set.
    pub(in crate::app) fn ai_settings_surface_audit_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        self.open_ai_lines(
            "🎛 Settings Surface Audit",
            "every knob changes real behavior; no-ops and duplicates named for deletion",
            crate::core::ai_horizon::settings_surface_audit_lines(&changed),
        );
    }
}
