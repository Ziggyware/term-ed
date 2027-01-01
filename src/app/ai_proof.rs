//! App methods: ai proof (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_patch_proof_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut proof = crate::core::research::PatchProof {
            requirement: "working-tree change".into(),
            files_changed: changed.clone(),
            ..Default::default()
        };
        proof
            .results
            .push(crate::core::research::VerificationResult {
                kind: crate::core::research::VerificationKind::StaticAnalysis,
                passed: diagnostics == 0,
                detail: format!("{diagnostics} diagnostic(s) on active file"),
            });
        if let Some(plan) = &self.ai_verify_plan {
            proof.assumptions.push(format!(
                "verification plan armed: {} step(s); execution evidence joins when steps run",
                plan.steps.len()
            ));
        }
        let mut rows = vec![(
            "🧾 PatchProof — verifier-carrying patch (RP-03)".into(),
            "self-review alone never suffices".into(),
            String::new(),
        )];
        for line in proof.report().lines() {
            rows.push((line.to_string(), String::new(), line.to_string()));
        }
        for gap in proof.missing_evidence() {
            rows.push((format!("  missing: {gap}"), String::new(), gap));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_verification_gate_list(&mut self) {
        // UE-381: standard gate; static step seeded from live diagnostics,
        // remaining steps pending execution evidence (never faked).
        let (_, diagnostics) = self.ai_live_signals();
        let mut gate = crate::core::research::GateRun::standard();
        let mut lines = gate.lines();
        lines.push(format!(
            "live seed: static analysis would {} ({} diagnostic(s)); run steps to record real results",
            if diagnostics == 0 { "pass" } else { "fail" },
            diagnostics
        ));
        if let Some(plan) = &self.ai_verify_plan {
            lines.push(format!(
                "armed verification plan: {} step(s)",
                plan.steps.len()
            ));
        }
        let _ = &mut gate;
        self.open_ai_lines(
            "🚦 Verification gate — hard failures abort the run (RP-03)",
            "pending steps are not results; execution evidence only",
            lines,
        );
    }

    pub(in crate::app) fn ai_proof_obligations_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let mut surfaces = Vec::new();
        for path in &changed {
            for s in crate::core::ai_frontier::proof_surfaces(path, "") {
                if !surfaces.contains(&s) {
                    surfaces.push(s);
                }
            }
        }
        let mut lines = crate::core::ai_frontier::proof_obligations(&surfaces);
        if lines.is_empty() {
            lines.push("no proof-worthy surface in changed files".into());
        }
        lines.push("proof-carrying patches: obligation + machine-checked evidence".into());
        self.open_ai_lines(
            "∑ Proof obligations (RP-10)",
            "parsers, state machines, auth, concurrency get formal treatment",
            lines,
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
        let (changed, diagnostics) = self.ai_live_signals();
        let chain = crate::core::ai_orchestration::attest_chain(&[
            ("files", &format!("{} changed", changed.len())),
            ("static-analysis", &format!("{diagnostics} diagnostics")),
            (
                "review",
                "independent reviewer required, self-review excluded",
            ),
        ]);
        self.open_ai_lines(
            "⛓ PatchProof attestation chain (RP-03)",
            "hash-chained evidence; tamper breaks the exact link",
            crate::core::ai_orchestration::attestation_lines(&chain),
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
        let (changed, diagnostics) = self.ai_live_signals();
        let patches: Vec<crate::core::ai_assurance::AcceptedPatch> = changed
            .iter()
            .map(|f| crate::core::ai_assurance::AcceptedPatch {
                id: f.clone(),
                author: "working-tree".into(),
                reviewer: String::new(),
                reviewer_isolated: false,
                evidence_independent: usize::from(diagnostics == 0),
                evidence_self: 0,
                tests_passed: diagnostics == 0,
            })
            .collect();
        self.open_ai_lines(
            "🕵 False-acceptance audit (RP-03)",
            "seeded from changed files; acceptance records feed this audit",
            crate::core::ai_assurance::false_acceptance_audit_lines(&patches),
        );
    }

    pub(in crate::app) fn ai_security_adversary_plan_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let lines_in = self.ai_changed_lines(12, 400);
        self.open_ai_lines(
            "🥷 Security adversary planner",
            "prove the exploit, then prove the fix",
            crate::core::ai_assurance::security_adversary_lines(&changed, &lines_in),
        );
    }

    pub(in crate::app) fn ai_blast_radius_simulator_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let changes: Vec<crate::core::ai_stewardship::BlastRadiusChange> = changed
            .iter()
            .map(|f| crate::core::ai_stewardship::BlastRadiusChange {
                symbol: String::new(),
                file: f.clone(),
                callers: 0,
                tests: 0,
                types_affected: 0,
                public_api: false,
                signature_changed: false,
            })
            .collect();
        self.open_ai_lines(
            "💥 Counterfactual blast-radius simulator",
            "predicted failures listed before applying anything",
            crate::core::ai_stewardship::blast_radius_lines(&changes),
        );
    }

    pub(in crate::app) fn ai_dependency_migration_verification_list(&mut self) {
        self.open_ai_lines(
            "📦 Dependency migration verification",
            "unverified usages block; rollback pin required",
            crate::core::ai_custody::dependency_migration_verification_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_security_adversary_list(&mut self) {
        self.open_ai_lines(
            "🛡 Security adversary proof gate",
            "exploit test before the fix, blocked after",
            crate::core::ai_verdict::security_adversary_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_exploit_sandbox_list(&mut self) {
        self.open_ai_lines(
            "🛡 Exploit test sandbox execution",
            "sandbox only, no egress, reproducible proof",
            crate::core::ai_closure::exploit_sandbox_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_exploit_attestation_list(&mut self) {
        self.open_ai_lines(
            "🛡 Exploit Runner Containment Attestation",
            "containment attested before any proof executes",
            crate::core::ai_continuity::exploit_attestation_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_proof_bundle_list(&mut self) {
        self.open_ai_lines(
            "🧾 PatchProof Bundle Completeness Gate (RP-03)",
            "no bundle, no merge; generated tests are not an oracle",
            crate::core::ai_sentinel::proof_bundle_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_counterfactual_gate_list(&mut self) {
        self.open_ai_lines(
            "🔮 Counterfactual Blast-Radius Simulation",
            "predicted failures shown before the change exists",
            crate::core::ai_sentinel::counterfactual_lines(&[]),
        );
    }
}
