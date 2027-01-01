//! App methods: a2a (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn a2a_task_stream_list(&mut self) {
        // UE-391: reducer surface over an empty stream (honest zero state).
        let task = crate::core::a2a::A2aTask::new("local-probe", "probe", 0);
        let (_task, report) = crate::core::a2a::reduce_task_stream(task, &[], 0);
        let mut lines = report.lines();
        lines.push(
            "live peer streams fold through this reducer; duplicates/out-of-order tolerated".into(),
        );
        self.open_ai_lines(
            "⇄ A2A task stream reducer",
            "monotonic progress; terminal states never regress",
            lines,
        );
    }

    pub(in crate::app) fn a2a_failure_injection_list(&mut self) {
        // UE-392: hardened reference contract proves the guarantees.
        let mut contract = crate::core::a2a::DelegationContract::new(
            "probe-contract",
            "term-ed",
            "peer",
            "probe-idempotency-key",
        );
        contract.max_tokens = 10_000;
        contract.max_cost_cents = 100;
        contract
            .acceptance_criteria
            .push(crate::core::a2a::AcceptanceCriterion {
                id: "evidence".into(),
                description: "verified evidence attached".into(),
                evidence_kind: "test".into(),
                required: true,
            });
        let report = crate::core::a2a::run_delegation_failure_injection(&contract, 0);
        self.open_ai_lines(
            "🧪 A2A delegation failure injection (RP-07)",
            "duplicates, crash, cancellation, budget, evidence gate",
            report.lines(),
        );
    }

    pub(in crate::app) fn a2a_negotiation_list(&mut self) {
        self.agent_roster_seed();
        let bids: Vec<crate::core::ai_frontier::PeerBid> = self
            .agent_roster
            .nodes
            .iter()
            .map(|n| crate::core::ai_frontier::PeerBid {
                peer: n.id.clone(),
                skill_fit: 0.7,
                cost_cents: 50,
                latency_ms: 5000,
                trust: 0.6,
                widens_authority: false,
            })
            .collect();
        self.open_ai_lines(
            "🤝 A2A delegation negotiation",
            "authority-widening bids are rejected outright",
            crate::core::ai_frontier::negotiate(&bids),
        );
    }

    pub(in crate::app) fn a2a_trust_ledger_list(&mut self) {
        self.agent_roster_seed();
        let mut lines = Vec::new();
        for n in &self.agent_roster.nodes {
            lines.extend(
                crate::core::ai_frontier::TrustRecord {
                    peer: n.id.clone(),
                    accepted: 0,
                    rejected: 0,
                    false_accepts: 0,
                    days_since_seen: 0.0,
                }
                .lines(),
            );
        }
        if lines.is_empty() {
            lines.push("no peers recorded yet".into());
        }
        self.open_ai_lines(
            "⚖ A2A trust ledger",
            "verified outcomes move trust; silence decays to neutral",
            lines,
        );
    }

    pub(in crate::app) fn a2a_checkpoint_list(&mut self) {
        let cp = crate::core::ai_frontier::DelegationCheckpoint {
            task_id: "(none active)".into(),
            state: crate::core::ai_frontier::CheckpointState::Checkpointed,
            steps_done: 0,
            tokens_spent: 0,
            last_idempotency_key: String::new(),
        };
        self.open_ai_lines(
            "⏸ A2A checkpoint and resume",
            "idempotent replay guard; budget snapshot travels",
            cp.lines(),
        );
    }

    pub(in crate::app) fn a2a_dag_scheduler_list(&mut self) {
        self.agent_roster_seed();
        let tasks: Vec<crate::core::ai_orchestration::DagTask> = self
            .agent_roster
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| crate::core::ai_orchestration::DagTask {
                id: n.id.clone(),
                depends_on: if i == 0 {
                    vec![]
                } else {
                    vec![self.agent_roster.nodes[0].id.clone()]
                },
                est_ms: 5_000,
            })
            .collect();
        self.open_ai_lines(
            "🕸 A2A delegation DAG scheduler",
            "parallel waves, critical path, cycles refused",
            crate::core::ai_orchestration::dag_schedule(&tasks),
        );
    }

    pub(in crate::app) fn a2a_contract_amendment_list(&mut self) {
        use crate::core::ai_orchestration::{ContractTerms, amendment_verdict};
        let old = ContractTerms {
            scope_files: 10,
            budget_cents: 500,
            authority_rank: 1,
            max_depth: 2,
        };
        let lines = vec![
            format!(
                "narrow scope: {}",
                amendment_verdict(
                    &old,
                    &ContractTerms {
                        scope_files: 5,
                        ..old.clone()
                    }
                )
            ),
            format!(
                "widen budget: {}",
                amendment_verdict(
                    &old,
                    &ContractTerms {
                        budget_cents: 1_000,
                        ..old.clone()
                    }
                )
            ),
        ];
        self.open_ai_lines(
            "📜 A2A contract amendment",
            "narrowing applies; widening re-approves",
            lines,
        );
    }

    pub(in crate::app) fn a2a_capability_attestation_list(&mut self) {
        self.agent_roster_seed();
        let probes: Vec<crate::core::ai_orchestration::SkillProbe> = self
            .agent_roster
            .nodes
            .iter()
            .map(|n| crate::core::ai_orchestration::SkillProbe {
                peer: n.id.clone(),
                skill: "advertised".into(),
                probes: 0,
                passed: 0,
            })
            .collect();
        self.open_ai_lines(
            "🎯 A2A capability attestation",
            "canary probes turn advertised skills into evidence",
            crate::core::ai_orchestration::attestation_skill_lines(&probes),
        );
    }

    pub(in crate::app) fn a2a_contract_injection_list(&mut self) {
        let contract = crate::core::ai_synthesis::DelegationContract {
            task: "delegated edit".into(),
            budget_cents: 500,
            idempotency_key: String::new(),
            rollback: String::new(),
            subdelegation_depth: 1,
        };
        self.open_ai_lines(
            "💥 Delegation failure injection (RP-07)",
            "duplicate, crash, cancel, budget exhaustion — before trust",
            crate::core::ai_synthesis::failure_injection_lines(&contract),
        );
    }

    pub(in crate::app) fn a2a_canary_probes_list(&mut self) {
        self.open_ai_lines(
            "🐤 A2A canary probes",
            "advertised skills routable only when proven",
            crate::core::ai_synthesis::canary_probe_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_delegation_escrow_list(&mut self) {
        self.open_ai_lines(
            "🏦 Delegation escrow (RP-07)",
            "budget released only against verified milestones",
            crate::core::ai_assurance::delegation_escrow_lines(0, &[]),
        );
    }

    pub(in crate::app) fn a2a_canary_verdict_ledger_list(&mut self) {
        self.open_ai_lines(
            "🐥 A2A canary verdict ledger",
            "quarantine and release decided by verdict history",
            crate::core::ai_assurance::canary_verdict_ledger_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_escrow_binding_list(&mut self) {
        self.open_ai_lines(
            "🔐 Escrow-contract binding (RP-07)",
            "no release without verified milestone and named evidence",
            crate::core::ai_governance::escrow_binding_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_peer_trust_decay_list(&mut self) {
        self.open_ai_lines(
            "📉 A2A peer trust decay",
            "trust earned by outcomes, decayed by silence",
            crate::core::ai_governance::peer_trust_decay_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_evidence_gate_list(&mut self) {
        self.open_ai_lines(
            "🚪 A2A evidence-before-accept gate",
            "no contract accepted on assertion alone",
            crate::core::ai_governance::evidence_gate_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_delegation_rollback_plan_list(&mut self) {
        self.open_ai_lines(
            "⏪ Delegation rollback plan (RP-07)",
            "inverse steps in reverse, idempotency keys, gates per step",
            crate::core::ai_stewardship::delegation_rollback_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_contract_amendment_audit_list(&mut self) {
        self.open_ai_lines(
            "📝 A2A contract amendment audit",
            "silent widening after approval is a violation",
            crate::core::ai_stewardship::contract_amendment_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_subdelegation_governor_list(&mut self) {
        self.open_ai_lines(
            "🌳 A2A subdelegation depth governor",
            "depth, fanout and budget conservation; cycles refused",
            crate::core::ai_stewardship::subdelegation_governor_lines(&[], 3, 4),
        );
    }

    pub(in crate::app) fn a2a_task_heartbeats_list(&mut self) {
        self.open_ai_lines(
            "💓 A2A task streaming heartbeats",
            "silent and stalled tasks escalated by name",
            crate::core::ai_custody::task_heartbeat_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_escrow_release_list(&mut self) {
        self.open_ai_lines(
            "🔐 A2A evidence escrow release gate",
            "release only when every evidence gate passes",
            crate::core::ai_custody::escrow_release_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_failure_drills_list(&mut self) {
        self.open_ai_lines(
            "💥 Delegation failure drills (RP-07)",
            "duplicate, crash, cancel, budget, expiry survived",
            crate::core::ai_verdict::failure_drill_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_heartbeat_schedule_list(&mut self) {
        self.open_ai_lines(
            "💓 A2A heartbeat emission scheduler",
            "intervals inside deadline and stall thresholds",
            crate::core::ai_verdict::heartbeat_schedule_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_agent_cards_list(&mut self) {
        self.open_ai_lines(
            "🪪 A2A agent-card freshness and trust",
            "fresh, signed, honest cards or untrusted",
            crate::core::ai_verdict::agent_card_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_drill_execution_list(&mut self) {
        self.open_ai_lines(
            "💥 Delegation drill execution verdict (RP-07)",
            "injected, detected, recovered, nothing leaked",
            crate::core::ai_closure::drill_execution_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_heartbeat_drift_list(&mut self) {
        self.open_ai_lines(
            "💓 A2A heartbeat timer drift and escalation",
            "drift measured, missed beats must escalate",
            crate::core::ai_closure::heartbeat_drift_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_card_fetch_list(&mut self) {
        self.open_ai_lines(
            "🪪 A2A agent-card fetch verification",
            "endpoint, signature, key and origin verified",
            crate::core::ai_closure::card_fetch_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_drill_harness_list(&mut self) {
        self.open_ai_lines(
            "🎯 Drill Harness Isolation and Scheduling (RP-07)",
            "drills on schedule, isolated, reported",
            crate::core::ai_continuity::drill_harness_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_heartbeat_lifecycle_list(&mut self) {
        self.open_ai_lines(
            "💓 Heartbeat Timer Lifecycle",
            "timers start with the task, stop on close, never leak",
            crate::core::ai_continuity::heartbeat_lifecycle_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_card_key_rotation_list(&mut self) {
        self.open_ai_lines(
            "🔑 Agent-Card Signature Key Rotation",
            "rotation distrusts the old key; revocation checked",
            crate::core::ai_continuity::card_key_rotation_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_lifecycle_list(&mut self) {
        self.open_ai_lines(
            "🔁 Task Lifecycle State-Machine Legality",
            "submitted, working, input-required, completed: no illegal jumps",
            crate::core::ai_sentinel::a2a_lifecycle_lines(&[]),
        );
    }

    pub(in crate::app) fn a2a_artifact_provenance_list(&mut self) {
        self.open_ai_lines(
            "🏷 Artifact Provenance Chain",
            "every artifact names its agent, task, contract and verification",
            crate::core::ai_sentinel::a2a_artifact_lines(&[]),
        );
    }
}
