//! App methods: ai proof (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_patch_proof_list(&mut self) {
        // UE-363: bundle from real execution evidence (git, all-buffer
        // diagnostics, test run, trace steps, transactions, ledger).
        let inputs = self.live_orchestration_inputs();
        let mut rows = vec![(
            "🧾 PatchProof — verifier-carrying patch (RP-03)".into(),
            "self-review alone never suffices".into(),
            String::new(),
        )];
        for line in crate::core::ai_live_r39_agent::patch_proof_lines_live(&inputs) {
            rows.push((line.clone(), String::new(), line));
        }
        if let Some(plan) = &self.ai_verify_plan {
            rows.push((
                format!(
                    "armed verification plan: {} step(s); execution evidence joins when steps run",
                    plan.steps.len()
                ),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_verification_gate_list(&mut self) {
        // UE-381: gate executed against real evidence (recorded
        // steps, live diagnostics, last test run, policy skips);
        // steps without evidence stay pending, never faked.
        let inputs = self.live_orchestration_inputs();
        let plan_steps = self.ai_verify_plan.as_ref().map(|plan| plan.steps.len());
        self.open_ai_lines(
            "🚦 Verification gate — hard failures abort the run (RP-03)",
            "pending steps are not results; execution evidence only",
            crate::core::ai_live_r39_assurance::verification_gate_lines_live(&inputs, plan_steps),
        );
    }

    pub(in crate::app) fn ai_proof_obligations_list(&mut self) {
        // UE-403: surfaces from real changed contents + active buffer,
        // evidence gates from live verification policy, ledger-backed.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "∑ Proof obligations (RP-10)",
            "parsers, state machines, auth, concurrency get formal treatment",
            crate::core::ai_live_r37_proof::proof_obligations_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_sandbox_recipe_list(&mut self) {
        // UE-419: live toolchain/worktrees, settings verification gate.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📦 Verification sandbox",
            "candidate patches prove themselves off the main tree",
            crate::core::ai_live_orchestration::sandbox_recipe_lines(&inputs),
        );
    }

    pub(in crate::app) fn ai_patchproof_attestation_list(&mut self) {
        // UE-427: chain over real evidence (HEAD, diff hash, diagnostics,
        // tests, reviews, transactions); prior recorded chain verified.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⛓ PatchProof attestation chain (RP-03)",
            "hash-chained evidence; tamper breaks the exact link",
            crate::core::ai_live_r37_proof::patchproof_attestation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_blast_radius_list(&mut self) {
        // UE-437: real changed set, lexical callers, covering tests.
        self.ensure_workspace_index();
        let inputs = self.live_orchestration_inputs();
        let index = self
            .workspace_index
            .as_ref()
            .map(|ix| ix.entries.as_slice());
        self.open_ai_lines(
            "💥 Counterfactual blast radius",
            "predicted risk before apply; execution makes evidence",
            crate::core::ai_live_orchestration::blast_radius_lines_live(&inputs, index),
        );
    }

    // ---- UE round 24: AI improvements only (UE-461..UE-480) ----
    pub(in crate::app) fn ai_false_acceptance_audit_list(&mut self) {
        // UE-461: accepted-patch ledger + applied transactions + review
        // votes; no patches synthesized from changed files.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🕵 False-acceptance audit (RP-03)",
            "real acceptances priced by independence of review and evidence",
            crate::core::ai_live_r37_proof::false_acceptance_audit_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_security_adversary_plan_list(&mut self) {
        // UE-478: attack surface from real changed lines (diff +
        // untracked), recorded findings, verify-security policy.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🥷 Security adversary planner",
            "prove the exploit, then prove the fix",
            crate::core::ai_live_r39_assurance::security_adversary_plan_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_blast_radius_simulator_list(&mut self) {
        // UE-516: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💥 Counterfactual blast-radius simulator",
            "predicted failures listed before applying anything",
            crate::core::ai_live_assurance::blast_radius_simulator_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_dependency_migration_verification_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📦 Dependency migration verification",
            "unverified usages block; rollback pin required",
            crate::core::ai_live_r39_custody::dependency_migration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_security_adversary_list(&mut self) {
        // UE-557: recorded findings, live suite overrides claims.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛡 Security adversary proof gate",
            "exploit test before the fix, blocked after",
            crate::core::ai_live_r38_proof::security_adversary_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_exploit_sandbox_list(&mut self) {
        // UE-577: recorded executions aggregated; never-run named.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛡 Exploit test sandbox execution",
            "sandbox only, no egress, reproducible proof",
            crate::core::ai_live_r38_proof::exploit_sandbox_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_exploit_attestation_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛡 Exploit Runner Containment Attestation",
            "containment attested before any proof executes",
            crate::core::ai_live_r39_continuity::exploit_attestation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_proof_bundle_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 PatchProof Bundle Completeness Gate (RP-03)",
            "no bundle, no merge; generated tests are not an oracle",
            crate::core::ai_live_r39_continuity::proof_bundle_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_counterfactual_gate_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔮 Counterfactual Blast-Radius Simulation",
            "predicted failures shown before the change exists",
            crate::core::ai_live_r39_sentinel::counterfactual_lines_live(&inputs),
        );
    }
}
