//! App methods: a2a (split from app.rs by cohesion).

use super::*;

impl App {
    /// UE round 34: live inputs shared by the A2A delegation panels —
    /// roster, contracts, configured peers and policy from settings.
    fn live_a2a_inputs(
        &mut self,
    ) -> (
        std::path::PathBuf,
        Vec<crate::core::agent_roster::AgentNode>,
        Vec<crate::core::agent_roster::AgentContract>,
        Vec<crate::core::ai_live_a2a::LivePeer>,
        crate::core::ai_live_a2a::LivePolicy,
    ) {
        self.agent_roster_seed();
        // Standing contract seed (same as agent_contracts_list) so
        // escrow/evidence/amendment panels govern a real contract.
        if self.agent_contracts.is_empty() {
            let defaults = &self.preferences.agent.ai.a2a.contract;
            self.agent_contracts.push(
                crate::core::agent_roster::AgentContract::new(
                    "contract-coder-1",
                    "coder",
                    "Implement approved changes inside workspace scope",
                )
                .with_budget(crate::core::agent_roster::AgentBudget::new(
                    defaults.budget_tokens,
                    defaults.budget_cost_cents,
                ))
                .with_scope_paths(vec![self.explorer.root.display().to_string()])
                .with_verification_criteria(vec![
                    "release build passes".into(),
                    "no functionality removed".into(),
                ]),
            );
        }
        let a2a = &self.preferences.agent.ai.a2a;
        let peers = a2a
            .peers
            .iter()
            .map(|peer| crate::core::ai_live_a2a::LivePeer {
                id: peer.id.clone(),
                skills: peer.skills.clone(),
                ceiling_rank: match peer.authority_ceiling.to_authority().label() {
                    "read" => 0,
                    "draft" => 1,
                    "write" => 2,
                    "execute" => 3,
                    "delegate" => 4,
                    _ => 5,
                },
                enabled: peer.enabled,
            })
            .collect();
        let policy = crate::core::ai_live_a2a::LivePolicy {
            deadline_secs: a2a.contract.deadline_secs,
            max_depth: a2a.contract.max_depth,
            allow_subdelegation: a2a.contract.allow_subdelegation,
            default_budget_cents: a2a.contract.budget_cost_cents,
            stall_secs: self.preferences.agent.stall_timeout_secs,
        };
        (
            self.explorer.root.clone(),
            self.agent_roster.nodes.clone(),
            self.agent_contracts.clone(),
            peers,
            policy,
        )
    }
    pub(in crate::app) fn a2a_task_stream_list(&mut self) {
        // UE-391: fold persisted peer task events through the reducer.
        let (root, ..) = self.live_a2a_inputs();
        let now = crate::core::ai_live_mcp::now_unix() as i64;
        self.open_ai_lines(
            "⇄ A2A task stream reducer",
            "monotonic progress; terminal states never regress",
            crate::core::ai_live_a2a::task_stream_lines(&root, now),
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
        // UE-412: bids from roster budgets, outcome trust, canary fit.
        let (root, nodes, _c, peers, _p) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🤝 A2A delegation negotiation",
            "authority-widening bids are rejected outright",
            crate::core::ai_live_a2a::negotiation_lines(
                &root,
                &nodes,
                &peers,
                crate::core::ai_live_a2a::now_day(),
            ),
        );
    }

    pub(in crate::app) fn a2a_trust_ledger_list(&mut self) {
        // UE-413: trust from the persisted outcomes ledger.
        let (root, nodes, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "⚖ A2A trust ledger",
            "verified outcomes move trust; silence decays to neutral",
            crate::core::ai_live_a2a::trust_ledger_lines(
                &root,
                &nodes,
                crate::core::ai_live_a2a::now_day(),
            ),
        );
    }

    pub(in crate::app) fn a2a_checkpoint_list(&mut self) {
        // UE-414: persisted checkpoints + live contract budgets.
        let (root, _n, contracts, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "⏸ A2A checkpoint and resume",
            "idempotent replay guard; budget snapshot travels",
            crate::core::ai_live_a2a::checkpoint_lines(&root, &contracts),
        );
    }

    pub(in crate::app) fn a2a_dag_scheduler_list(&mut self) {
        // UE-432: roster parent graph + contract plan-step chains.
        let (_r, nodes, contracts, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🕸 A2A delegation DAG scheduler",
            "parallel waves, critical path, cycles refused",
            crate::core::ai_live_a2a::dag_lines(&nodes, &contracts),
        );
    }

    pub(in crate::app) fn a2a_contract_amendment_list(&mut self) {
        // UE-433: live terms vs approved baseline ledger.
        let (root, _n, contracts, _peers, policy) = self.live_a2a_inputs();
        self.open_ai_lines(
            "📜 A2A contract amendment",
            "narrowing applies; widening re-approves",
            crate::core::ai_live_a2a::amendment_lines(&root, &contracts, &policy),
        );
    }

    pub(in crate::app) fn a2a_capability_attestation_list(&mut self) {
        // UE-434: advertised skills vs canary verdict ledger.
        let (root, nodes, _c, peers, _p) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🎯 A2A capability attestation",
            "canary probes turn advertised skills into evidence",
            crate::core::ai_live_a2a::attestation_lines(&root, &nodes, &peers),
        );
    }

    pub(in crate::app) fn a2a_contract_injection_list(&mut self) {
        // UE-445: injection against each live contract, settings-governed.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💥 Delegation failure injection (RP-07)",
            "duplicate, crash, cancel, budget exhaustion — before trust",
            crate::core::ai_live_r37_agent::contract_failure_injection_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_canary_probes_list(&mut self) {
        // UE-452: schedule unproven advertised skills, proven named.
        let (root, nodes, _c, peers, _p) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🐤 A2A canary probes",
            "advertised skills routable only when proven",
            crate::core::ai_live_a2a::canary_plan_lines(&root, &nodes, &peers),
        );
    }

    pub(in crate::app) fn a2a_delegation_escrow_list(&mut self) {
        // UE-465: ledger milestones, else contract criteria split.
        let (root, _n, contracts, _peers, policy) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🏦 Delegation escrow (RP-07)",
            "budget released only against verified milestones",
            crate::core::ai_live_a2a::escrow_lines(&root, &contracts, &policy),
        );
    }

    pub(in crate::app) fn a2a_canary_verdict_ledger_list(&mut self) {
        // UE-472: verdict history from the canary ledger.
        let (root, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🐥 A2A canary verdict ledger",
            "quarantine and release decided by verdict history",
            crate::core::ai_live_a2a::canary_verdict_lines(&root),
        );
    }

    pub(in crate::app) fn a2a_escrow_binding_list(&mut self) {
        // UE-485: bindings from ledger, else live contracts+evidence.
        let (root, _n, contracts, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🔐 Escrow-contract binding (RP-07)",
            "no release without verified milestone and named evidence",
            crate::core::ai_live_a2a::escrow_binding_lines(&root, &contracts),
        );
    }

    pub(in crate::app) fn a2a_peer_trust_decay_list(&mut self) {
        // UE-492: outcome trust decayed by silence, canary quarantine.
        let (root, nodes, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "📉 A2A peer trust decay",
            "trust earned by outcomes, decayed by silence",
            crate::core::ai_live_a2a::peer_trust_decay_lines(
                &root,
                &nodes,
                crate::core::ai_live_a2a::now_day(),
            ),
        );
    }

    pub(in crate::app) fn a2a_evidence_gate_list(&mut self) {
        // UE-493: contract criteria gated on evidence records.
        let (root, _n, contracts, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🚪 A2A evidence-before-accept gate",
            "no contract accepted on assertion alone",
            crate::core::ai_live_a2a::evidence_gate_lines(&root, &contracts),
        );
    }

    pub(in crate::app) fn a2a_delegation_rollback_plan_list(&mut self) {
        // UE-505: recorded inverses + transaction-derived inverses +
        // contract plan steps with no inverse named as blockers.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⏪ Delegation rollback plan (RP-07)",
            "inverse steps in reverse, idempotency keys, gates per step",
            crate::core::ai_live_r37_agent::delegation_rollback_plan_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_contract_amendment_audit_list(&mut self) {
        // UE-512: recorded amendments audited per live contract.
        let (root, _n, contracts, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "📝 A2A contract amendment audit",
            "silent widening after approval is a violation",
            crate::core::ai_live_a2a::amendment_audit_lines(&root, &contracts),
        );
    }

    pub(in crate::app) fn a2a_subdelegation_governor_list(&mut self) {
        // UE-513: roster tree governed by settings depth/subdelegation.
        let (_r, nodes, contracts, _peers, policy) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🌳 A2A subdelegation depth governor",
            "depth, fanout and budget conservation; cycles refused",
            crate::core::ai_live_a2a::subdelegation_lines(&nodes, &contracts, &policy),
        );
    }

    pub(in crate::app) fn a2a_task_heartbeats_list(&mut self) {
        // UE-532: heartbeat reports, else live roster status seed.
        let (root, nodes, _c, _peers, policy) = self.live_a2a_inputs();
        self.open_ai_lines(
            "💓 A2A task streaming heartbeats",
            "silent and stalled tasks escalated by name",
            crate::core::ai_live_a2a::heartbeat_lines(&root, &nodes, &policy),
        );
    }

    pub(in crate::app) fn a2a_escrow_release_list(&mut self) {
        // UE-533: release requests, else per-contract requirements.
        let (root, _n, contracts, ..) = self.live_a2a_inputs();
        self.open_ai_lines(
            "🔐 A2A evidence escrow release gate",
            "release only when every evidence gate passes",
            crate::core::ai_live_a2a::escrow_release_lines(
                &root,
                &contracts,
                crate::core::ai_live_a2a::now_day(),
            ),
        );
    }

    pub(in crate::app) fn a2a_failure_drills_list(&mut self) {
        // UE-548: drill ledger + owed-fault matrix + orphan/settings
        // cross-checks over live contracts.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💥 Delegation failure drills (RP-07)",
            "duplicate, crash, cancel, budget, expiry survived",
            crate::core::ai_live_r38_governance::failure_drills_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_heartbeat_schedule_list(&mut self) {
        // UE-552: schedule from settings deadline/stall thresholds.
        let (_r, nodes, contracts, _peers, policy) = self.live_a2a_inputs();
        self.open_ai_lines(
            "💓 A2A heartbeat emission scheduler",
            "intervals inside deadline and stall thresholds",
            crate::core::ai_live_a2a::heartbeat_schedule_lines(&contracts, &nodes, &policy),
        );
    }

    pub(in crate::app) fn a2a_agent_cards_list(&mut self) {
        // UE-553: configured peers + fetch ledger + cards on disk.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🪪 A2A agent-card freshness and trust",
            "fresh, signed, honest cards or untrusted",
            crate::core::ai_live_r38_governance::agent_cards_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_drill_execution_list(&mut self) {
        // UE-568: execution-verdict ledger, UE-548 records cross-checked.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💥 Delegation drill execution verdict (RP-07)",
            "injected, detected, recovered, nothing leaked",
            crate::core::ai_live_r38_governance::drill_execution_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_heartbeat_drift_list(&mut self) {
        // UE-572: measured drift ledger; unmeasured peers named unknown.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💓 A2A heartbeat timer drift and escalation",
            "drift measured, missed beats must escalate",
            crate::core::ai_live_r38_governance::heartbeat_drift_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_card_fetch_list(&mut self) {
        // UE-573: fetch ledger verdicts; unfetched peers named.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🪪 A2A agent-card fetch verification",
            "endpoint, signature, key and origin verified",
            crate::core::ai_live_r38_governance::card_fetch_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_drill_harness_list(&mut self) {
        // UE-588: harness reports, else derived from drill ledgers.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎯 Drill Harness Isolation and Scheduling (RP-07)",
            "drills on schedule, isolated, reported",
            crate::core::ai_live_r38_governance::drill_harness_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_heartbeat_lifecycle_list(&mut self) {
        // UE-592: heartbeat/drift ledgers; open timers named unknown.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💓 Heartbeat Timer Lifecycle",
            "timers start with the task, stop on close, never leak",
            crate::core::ai_live_r38_governance::heartbeat_lifecycle_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_card_key_rotation_list(&mut self) {
        // UE-593: full card-fetch history per peer, key rotation proof.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔑 Agent-Card Signature Key Rotation",
            "rotation distrusts the old key; revocation checked",
            crate::core::ai_live_r38_governance::card_key_rotation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_lifecycle_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔁 Task Lifecycle State-Machine Legality",
            "submitted, working, input-required, completed: no illegal jumps",
            crate::core::ai_live_r39_sentinel::a2a_lifecycle_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn a2a_artifact_provenance_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏷 Artifact Provenance Chain",
            "every artifact names its agent, task, contract and verification",
            crate::core::ai_live_r39_sentinel::a2a_artifact_lines_live(&inputs),
        );
    }
    /// Round 41: mount/stop the loopback A2A listener from settings
    /// (`agent.ai.a2a.listener_enabled/port/push_notifications`).
    /// The listener lives in a process slot (App has no field for
    /// it); status renders endpoint, task count, push state.
    pub(in crate::app) fn a2a_listener_toggle(&mut self) {
        let cfg = self.preferences.agent.ai.a2a.clone();
        let mut slot = a2a_listener_slot().lock().unwrap();
        if let Some(listener) = slot.take() {
            listener.shutdown();
            drop(slot);
            self.open_ai_lines(
                "⇄ A2A listener",
                "loopback only",
                vec!["listener stopped".into()],
            );
            return;
        }
        let version = env!("CARGO_PKG_VERSION");
        let card = crate::core::a2a::term_ed_agent_card(
            &format!("http://127.0.0.1:{}/a2a", cfg.listener_port),
            version,
        );
        // Round 42: delegated tasks route to the built-in agent
        // executor (registered by builtin_agent), never echo.
        let mut server = crate::core::a2a::A2aServer::new(
            card,
            Box::new(crate::core::a2a::AgentRoutedHandler),
        );
        server.push_enabled = cfg.push_notifications;
        match crate::core::a2a::A2aListener::bind(server, cfg.listener_port) {
            Ok(listener) => {
                listener.refresh_card_endpoint(version);
                let endpoint = listener.endpoint();
                *slot = Some(listener);
                drop(slot);
                self.open_ai_lines(
                    "⇄ A2A listener",
                    "loopback only; card at /.well-known/agent-card.json",
                    vec![
                        format!("listening at {endpoint}"),
                        format!(
                            "handler: agent-routed (executor {})",
                            if crate::core::a2a::agent_executor_registered() {
                                "registered"
                            } else {
                                "NOT registered — tasks answer auth-required until the built-in agent starts"
                            }
                        ),
                        format!(
                            "push notifications: {}",
                            if cfg.push_notifications { "on" } else { "off" }
                        ),
                    ],
                );
            }
            Err(e) => {
                drop(slot);
                self.open_ai_lines(
                    "⇄ A2A listener",
                    "bind failed",
                    vec![format!("{e}")],
                );
            }
        }
    }

    /// Auto-start at app launch when settings enable it (coordinator
    /// calls this from startup; no-op when disabled or running).
    pub(in crate::app) fn a2a_listener_autostart(&mut self) {
        if self.preferences.agent.ai.a2a.listener_enabled
            && a2a_listener_slot().lock().unwrap().is_none()
        {
            self.a2a_listener_toggle();
        }
    }

    pub(in crate::app) fn a2a_listener_status_list(&mut self) {
        let cfg = &self.preferences.agent.ai.a2a;
        let mut lines = vec![
            format!(
                "settings: enabled={} port={} push={}",
                cfg.listener_enabled, cfg.listener_port, cfg.push_notifications
            ),
            format!("configured peers: {}", cfg.enabled_peers().len()),
        ];
        let slot = a2a_listener_slot().lock().unwrap();
        match slot.as_ref() {
            Some(listener) => {
                lines.push(format!("listening at {}", listener.endpoint()));
                if let Ok(srv) = listener.server.lock() {
                    lines.push(format!("tasks served: {}", srv.task_count()));
                    lines.push(format!("push configs: {}", srv.push_config_count()));
                    lines.extend(srv.push_log_lines().into_iter().rev().take(8));
                }
            }
            None => lines.push(
                "listener not running — toggle it or enable listener_enabled".into(),
            ),
        }
        drop(slot);
        lines.push(format!(
            "agent executor: {}",
            if crate::core::a2a::agent_executor_registered() {
                "registered (built-in agent provider)"
            } else {
                "not registered"
            }
        ));
        self.open_ai_lines("⇄ A2A listener status", "beyond the settings panel", lines);
    }

    /// Live delegated-task rows from the running listener (UI
    /// beyond the settings panel): state, artifacts, usage, push.
    pub(in crate::app) fn a2a_tasks_list(&mut self) {
        let slot = a2a_listener_slot().lock().unwrap();
        let lines = match slot.as_ref() {
            Some(listener) => match listener.server.lock() {
                Ok(srv) => srv.task_lines(),
                Err(_) => vec!["listener state unavailable (lock poisoned)".into()],
            },
            None => vec![
                "listener not running — enable listener_enabled or toggle it".into(),
            ],
        };
        drop(slot);
        self.open_ai_lines(
            "⇄ A2A delegated tasks",
            "live listener task state",
            lines,
        );
    }
}

/// Process-wide A2A listener slot (one per app process).
fn a2a_listener_slot(
) -> &'static std::sync::Mutex<Option<crate::core::a2a::A2aListener>> {
    static SLOT: std::sync::OnceLock<
        std::sync::Mutex<Option<crate::core::a2a::A2aListener>>,
    > = std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}
