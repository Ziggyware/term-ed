//! App methods: agent (split from app.rs by cohesion).

use super::*;

impl App {
    /// UE-354: build the roster from the live agent configuration —
    /// primary agent as root, enabled sub-agent profiles as children,
    /// budgets from AI settings (0 = uncapped/unknown, named as such
    /// in panels). No invented nodes or budgets: a profile that is
    /// not configured does not appear, and appearing here does not
    /// claim a live process (UE-393 reads heartbeats/trace for that).
    pub(in crate::app) fn agent_roster_seed(&mut self) {
        use crate::core::agent_roster::{AgentBudget, AgentNode, AgentRole};
        if !self.agent_roster.is_empty() {
            return;
        }
        let agent = &self.preferences.agent;
        let ai = &agent.ai;
        let root_model = if agent.model.is_empty() {
            agent.provider.clone()
        } else {
            format!("{}/{}", agent.provider, agent.model)
        };
        let _ = self.agent_roster.add(
            AgentNode::new("root", "Root agent", AgentRole::Root)
                .with_model_hint(root_model)
                .with_budget(AgentBudget::new(
                    ai.budget.max_tokens,
                    ai.budget.max_cost_cents,
                )),
        );
        let defaults = &ai.a2a.contract;
        for sub in &self.preferences.sub_agents {
            if !sub.enabled || sub.id == "root" {
                continue;
            }
            let role = match sub.id.as_str() {
                "planner" | "coordinator" => AgentRole::Planner,
                "reviewer" => AgentRole::Reviewer,
                "tester" => AgentRole::Tester,
                "researcher" => AgentRole::Researcher,
                "adversary" => AgentRole::Adversary,
                _ => AgentRole::Coder,
            };
            let model = if sub.agent.model.is_empty() {
                sub.agent.provider.clone()
            } else {
                format!("{}/{}", sub.agent.provider, sub.agent.model)
            };
            let mut node = AgentNode::new(sub.id.clone(), sub.name.clone(), role)
                .with_parent("root")
                .with_model_hint(model)
                .with_budget(AgentBudget::new(
                    defaults.budget_tokens,
                    defaults.budget_cost_cents,
                ));
            if sub.agent.read_only {
                node.permissions.push("read-only".into());
            }
            let _ = self.agent_roster.add(node);
        }
    }

    /// UE round 35: live inputs shared by the orchestration panels —
    /// buffers/selection/diagnostics, roster/contracts, trace, agent
    /// memory, edit transactions, configured providers, AI settings.
    pub(in crate::app) fn live_orchestration_inputs(
        &mut self,
    ) -> crate::core::ai_live_orchestration::LiveInputs {
        use crate::core::ai_live_orchestration::{
            LiveBuffer, LiveDiagnostic, LiveInputs, LiveProvider, LiveSetting, OrchestrationPolicy,
        };
        self.agent_roster_seed();
        let root = self.explorer.root.clone();
        let mut buffers = Vec::new();
        let mut diagnostics = Vec::new();
        for (i, editor) in self.editors.iter().enumerate() {
            let path = editor
                .doc
                .path
                .as_ref()
                .map(|p| crate::search::relative(&root, p))
                .unwrap_or_default();
            if let Some(full) = &editor.doc.path {
                for diag in self.lsp.diagnostics_for(full) {
                    diagnostics.push(LiveDiagnostic {
                        file: path.clone(),
                        line: diag.line + 1,
                        severity: diag.severity,
                        message: diag.message.clone(),
                    });
                }
            }
            let (anchor_line, _) = editor.doc.pos(editor.sel.anchor);
            let (head_line, _) = editor.doc.pos(editor.sel.head);
            buffers.push(LiveBuffer {
                path,
                dirty: editor.doc.is_dirty(),
                version: editor.doc.version,
                lines: editor.doc.len_lines(),
                sel_start: anchor_line.min(head_line) + 1,
                sel_end: anchor_line.max(head_line) + 1,
                active: i == self.active,
                text: if i == self.active {
                    editor.doc.rope.to_string().chars().take(200_000).collect()
                } else {
                    String::new()
                },
            });
        }
        let agent = &self.preferences.agent;
        let mut providers = vec![LiveProvider {
            name: "primary".into(),
            provider: agent.provider.clone(),
            model: agent.model.clone(),
            read_only: agent.read_only,
            private: agent.uses_local(),
        }];
        for sub in &self.preferences.sub_agents {
            if sub.enabled {
                providers.push(LiveProvider {
                    name: sub.id.clone(),
                    provider: sub.agent.provider.clone(),
                    model: sub.agent.model.clone(),
                    read_only: sub.agent.read_only,
                    private: sub.agent.uses_local(),
                });
            }
        }
        let ai = &agent.ai;
        let policy = OrchestrationPolicy {
            privacy_required: agent.uses_local(),
            autonomy_label: format!(
                "{} / {}",
                ai.autonomy.preset.label(),
                ai.autonomy.mode.label()
            ),
            verification_label: ai.verification.preset.label().to_string(),
            independent_review: ai.verification.independent_review,
            min_confidence: f64::from(ai.verification.min_confidence),
            budget_tokens: ai.budget.max_tokens,
            budget_cost_cents: ai.budget.max_cost_cents,
            budget_wall_secs: ai.budget.max_wall_secs,
            trajectory_enabled: ai.trajectory.enabled,
            max_patch_oscillations: ai.trajectory.max_patch_oscillations,
            max_steps_since_milestone: ai.trajectory.max_steps_since_milestone,
            max_repeated_observations: ai.trajectory.max_repeated_observations,
            budget_ask_fraction: f64::from(ai.trajectory.budget_ask_fraction),
            context_budget_chars: ai.context.budget_chars,
            contract_deadline_secs: ai.a2a.contract.deadline_secs,
            stall_secs: agent.stall_timeout_secs,
            verify_regression: ai.verification.regression_tests,
            verify_hidden: ai.verification.hidden_tests,
            verify_property: ai.verification.property_tests,
            verify_mutation: ai.verification.mutation_testing,
            verify_static: ai.verification.static_analysis,
            verify_security: ai.verification.security_scan,
        };
        let settings_rows = ai
            .rows()
            .into_iter()
            .map(|row| LiveSetting {
                id: row.id.to_string(),
                group: row.group.to_string(),
                label: row.label,
                value: row.value,
            })
            .collect();
        let default_settings_rows = crate::config::AiConfig::default()
            .rows()
            .into_iter()
            .map(|row| LiveSetting {
                id: row.id.to_string(),
                group: row.group.to_string(),
                label: row.label,
                value: row.value,
            })
            .collect();
        let memory = self.agent_memory_store().entries().to_vec();
        let transactions = self.edit_ledger_store().transactions().to_vec();
        LiveInputs {
            root: root.clone(),
            buffers,
            diagnostics,
            nodes: self.agent_roster.nodes.clone(),
            contracts: self.agent_contracts.clone(),
            trace: self.agent_trace.iter().cloned().collect(),
            trace_dropped: self.agent_trace.dropped(),
            memory,
            transactions,
            providers,
            settings_rows,
            default_settings_rows,
            settings_files: vec![
                crate::config::settings_path(&root),
                crate::config::user_settings_path(),
            ],
            root_files: self.root_file_names(),
            task_output: self.task_output_lines.clone(),
            tests_passed: self
                .test_results
                .iter()
                .filter(|r| r.status == crate::core::test_explorer::TestStatus::Passed)
                .count(),
            tests_failed: self
                .test_results
                .iter()
                .filter(|r| r.status == crate::core::test_explorer::TestStatus::Failed)
                .count(),
            policy,
        }
    }

    pub(in crate::app) fn agent_roster_list(&mut self) {
        // UE-354: configured roster + trace activity + heartbeats.
        let inputs = self.live_orchestration_inputs();
        let mut rows = vec![(
            format!("🤖 {} configured agent(s)", inputs.nodes.len()),
            "delegation graph — Enter copies a line".into(),
            String::new(),
        )];
        for line in crate::core::ai_live_r39_agent::roster_lines_live(&inputs) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AgentRoster, rows);
    }

    pub(in crate::app) fn agent_contracts_list(&mut self) {
        self.agent_roster_seed();
        // No standing contract is seeded: opening this panel never
        // manufactures a contract or an approval. Breach checks run
        // on measured trace tokens per agent and the real changed
        // paths, not on (0, &[]).
        let (changed, _) = self.ai_live_signals();
        let mut rows = vec![(
            format!(
                "📜 {} contract(s) — Enter approves a proposed one",
                self.agent_contracts.len()
            ),
            "Overwatch enforces scope + budget; breaches surface here".into(),
            String::new(),
        )];
        if self.agent_contracts.is_empty() {
            rows.push((
                "No contracts yet — contracts are created when work is                  delegated under a contract, not seeded by this panel"
                    .into(),
                String::new(),
                String::new(),
            ));
        }
        for contract in &self.agent_contracts {
            for line in contract.summary_lines() {
                rows.push((line, String::new(), contract.id.clone()));
            }
            let used_tokens: u64 = self
                .agent_trace
                .iter()
                .filter(|e| e.agent_id == contract.agent_id)
                .map(|e| e.tokens)
                .sum();
            if let Some(breach) = contract.check_breach(used_tokens, &changed) {
                rows.push((
                    format!("⚠ breach: {breach}"),
                    String::new(),
                    contract.id.clone(),
                ));
            }
        }
        self.open_list(ListKind::AgentContracts, rows);
    }

    pub(in crate::app) fn agent_trace_list(&mut self) {
        let mut rows = vec![(
            "🔭 agent observability — turns, tools, cost, routing".into(),
            "Enter copies a line".into(),
            String::new(),
        )];
        for line in self.agent_trace.lines(None) {
            rows.push((line.clone(), String::new(), line));
        }
        if rows.len() == 1 {
            rows.push((
                "No trace events yet — run an AI spine task or agent turn".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::AgentTrace, rows);
    }

    pub(in crate::app) fn agent_live_roster_list(&mut self) {
        // UE-393: liveness from heartbeat records + trace activity
        // only; opening the panel registers nobody.
        let inputs = self.live_orchestration_inputs();
        let now = (now_ms() / 1000) as i64;
        self.open_ai_lines(
            "🤖 Live agent roster — heartbeats and eligibility",
            "stale agents expire; delegation blockers named",
            crate::core::ai_live_r39_agent::live_roster_lines_live(&inputs, now),
        );
    }

    pub(in crate::app) fn agent_execution_plans_list(&mut self) {
        // UE-394
        let plans = self.edit_ledger_store().approved_execution_plans();
        let mut lines = Vec::new();
        if plans.is_empty() {
            lines.push(
                "No approved edit transactions — approve one in Agents: Edit Transactions".into(),
            );
        }
        for plan in &plans {
            lines.extend(plan.lines());
        }
        self.open_ai_lines(
            "🔀 Edit execution plans — apply and rollback (RP-08)",
            "snapshot before apply; rollback is the inverse, verified",
            lines,
        );
    }

    pub(in crate::app) fn agent_memory_consolidation_list(&mut self) {
        // UE-395: proposals only, never deletes.
        let report = self.agent_memory_store().consolidation_report();
        self.open_ai_lines(
            "🧠 Agent memory consolidation — proposals only",
            "merge near-duplicates, supersede conflicts, delete nothing",
            report.lines(),
        );
    }

    pub(in crate::app) fn agent_co_edit_leases_list(&mut self) {
        // UE-415: leases from open buffers/transactions/contracts/ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "✍ Human-agent co-edit leases (RP-08)",
            "optimistic concurrency with named conflicts",
            crate::core::ai_live_orchestration::co_edit_lease_lines(&inputs),
        );
    }

    pub(in crate::app) fn agent_trace_replay_diff_list(&mut self) {
        // UE-416: last two live/persisted traces, trajectory thresholds.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⏪ Trace replay diff",
            "first divergence named; cost and latency compared",
            crate::core::ai_live_orchestration::trace_replay_lines(&inputs),
        );
    }

    pub(in crate::app) fn agent_lease_acquisition_list(&mut self) {
        // UE-423: pending delegations vs human leases actually held.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔐 Co-edit lease acquisition (RP-08)",
            "human edits outrank agent delegation, per region",
            crate::core::ai_live_orchestration::lease_acquisition_lines(&inputs),
        );
    }

    pub(in crate::app) fn agent_review_tournament_list(&mut self) {
        // UE-435: recorded votes, quorum/confidence floor from settings.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏟 Adversarial review tournament",
            "diverse reviewers, quorum, blockers outrank approvals",
            crate::core::ai_live_orchestration::tournament_lines(&inputs),
        );
    }

    pub(in crate::app) fn agent_merge_queue_list(&mut self) {
        // UE-436: real branches + footprints, verification from votes.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🚦 Verified merge queue",
            "re-verify on new head; conflict forecast from overlap",
            crate::core::ai_live_orchestration::merge_queue_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_intent_checkpoint_list(&mut self) {
        // UE-447: recorded checkpoint vector vs live git/buffer ground.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🤝 Dual-control intent checkpoints (RP-08)",
            "stale plans pause and replan; approval scopes to its diff",
            crate::core::ai_live_r37_agent::intent_checkpoint_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_tournament_spawn_list(&mut self) {
        // UE-453: spawn plan from live roster roles + configured models.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🏟 Tournament reviewer spawning",
            "role + model diversity; a quorum of clones is not verification",
            crate::core::ai_live_orchestration::tournament_spawn_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_landing_sequence_list(&mut self) {
        // UE-454: landing order over real branches, verified-on-head
        // from recorded approvals + git merge-base.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛬 Merge-queue landing sequencer",
            "overlap forces re-verify on the new head before landing",
            crate::core::ai_live_orchestration::landing_sequence_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_memory_conflict_audit_list(&mut self) {
        // UE-455: live agent-memory store + recorded decisions ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧠 Agent memory consolidation",
            "conflicts surface for a human ruling, never silently overwritten",
            crate::core::ai_live_orchestration::memory_consolidation_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_plan_revision_capture_list(&mut self) {
        // UE-467: captured plan vector vs current revisions, rebase plan.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📌 Plan revision capture (RP-08)",
            "captured now; apply-time compares and rebases stale plans",
            crate::core::ai_live_r37_agent::plan_revision_capture_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_reviewer_calibration_list(&mut self) {
        // UE-473: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎯 Reviewer calibration",
            "reviewers earn tournament weight by being right",
            crate::core::ai_live_assurance::reviewer_calibration_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_landing_rollback_list(&mut self) {
        self.open_ai_lines(
            "↩ Landing rollback planner",
            "inverse patches in reverse order, gated step by step",
            crate::core::ai_assurance::landing_rollback_lines(&[]),
        );
    }

    pub(in crate::app) fn agent_memory_decision_store_list(&mut self) {
        // UE-475: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📚 Memory decision store",
            "provenance and supersession; contradictions never overwritten",
            crate::core::ai_live_assurance::memory_decision_store_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_approval_scope_list(&mut self) {
        // UE-487: recorded captures vs live per-file SHA-256; drift voids.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "✍ Approval scope binding (RP-08)",
            "approval is bound to the exact diff; drift voids it",
            crate::core::ai_live_r37_agent::approval_scope_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_merge_arbiter_list(&mut self) {
        // UE-494: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚖ Dual-control merge arbiter",
            "auto-merge only where overlap is zero and tests cover",
            crate::core::ai_live_assurance::merge_arbiter_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_memory_persistence_list(&mut self) {
        // UE-495: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "💾 Memory decision persistence",
            "checksum codec; corrupt stores refused, never overwritten",
            crate::core::ai_live_assurance::memory_persistence_lines_live(&inputs),
        );
    }

    // ---- UE round 26: AI improvements only (UE-501..UE-520) ----
    pub(in crate::app) fn agent_approval_hash_capture_list(&mut self) {
        // UE-501: capture ledger audited at the real current day.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧾 Approval-hash capture audit (RP-08)",
            "missing, weak or expired captures void approval",
            crate::core::ai_live_r37_agent::approval_hash_capture_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_worktree_lease_list(&mut self) {
        // UE-514: leases from dirty buffers/transactions/contracts/ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔑 Agent worktree lease planner",
            "overlapping write leases conflict; read leases share",
            crate::core::ai_live_assurance::worktree_lease_lines_live(&inputs, now_ms() / 60_000),
        );
    }

    pub(in crate::app) fn agent_memory_file_integrity_list(&mut self) {
        // UE-515: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🛟 Memory store file integrity",
            "checksum before load; corrupt stores quarantined, never overwritten",
            crate::core::ai_live_assurance::memory_file_integrity_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_memory_conflict_resolution_list(&mut self) {
        let inputs = self.live_orchestration_inputs();

        self.open_ai_lines(
            "⚖ Agent-memory conflict resolution",
            "authority, evidence and recency decide; ties block reliance",
            crate::core::ai_live_r39_assurance::memory_conflict_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_checkpoint_replay_list(&mut self) {
        let inputs = self.live_orchestration_inputs();

        self.open_ai_lines(
            "⏮ Intent checkpoint replay (RP-08)",
            "human/agent divergence replayed, rebase or replan",
            crate::core::ai_live_r39_assurance::checkpoint_replay_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_approval_capture_write_list(&mut self) {
        // UE-524: atomic writer plan over real captures + real target.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "✍ Approval capture writer (RP-08)",
            "atomic capture plan; incomplete captures refused",
            crate::core::ai_live_r37_agent::approval_capture_write_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_capture_execution_list(&mut self) {
        // UE-543: executes the atomic capture write for the latest
        // recorded capture and verifies the written hash.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "✍ Approval capture execution (RP-08)",
            "step-gated atomic capture, hash-verified",
            crate::core::ai_live_r38_agent::capture_execution_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_review_verdict_list(&mut self) {
        // UE-554: transactions + recorded review votes, live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚔ Adversarial review verdict gate",
            "independent reviewer or the diff is held",
            crate::core::ai_live_r38_agent::review_verdict_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_accepted_ledger_list(&mut self) {
        // UE-555: trace spend over transaction acceptances, live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧮 Cost per accepted artifact",
            "true spend divided by human-accepted artifacts",
            crate::core::ai_live_r38_agent::accepted_ledger_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_stale_plan_list(&mut self) {
        // UE-563: plan baseline hashes vs live tree hashes.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🗓 Stale-plan detection (RP-08)",
            "tree drift since planning forces a replan verdict",
            crate::core::ai_live_r38_agent::stale_plan_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_reviewer_dispatch_list(&mut self) {
        // UE-574: roster reviewer candidate + dispatch/review ledgers.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚔ Adversarial reviewer dispatch",
            "different model, limited context, findings block merge",
            crate::core::ai_live_r38_agent::reviewer_dispatch_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_spend_feed_list(&mut self) {
        // UE-575: trace cost attribution vs provider outcomes.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧮 Provider spend feed attribution",
            "every cent attributed to an agent and task",
            crate::core::ai_live_r38_agent::spend_feed_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_plan_pinning_list(&mut self) {
        // UE-583: recorded plan pins recomputed against the live tree.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "📌 Plan Store Diff-Hash Pinning (RP-08)",
            "pin at approval, recompute live, never carry approvals over drift",
            crate::core::ai_live_r38_agent::plan_pinning_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_review_gate_dispatch_list(&mut self) {
        // UE-594: dispatch ledger + review votes + policy, live.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "⚖ Reviewer Dispatch from the Review Gate",
            "gate dispatches independent review; findings block merge",
            crate::core::ai_live_r38_agent::review_gate_dispatch_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_spend_completeness_list(&mut self) {
        // UE-595: outcomes/cost-ledger/trace record gaps, measured.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧮 Provider Spend Record Completeness",
            "usage, task and currency on every record, on time",
            crate::core::ai_live_r38_agent::spend_completeness_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_edit_leases_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔒 Multi-Agent Edit Lease Conflicts",
            "concurrent agents, leased regions, merge through review",
            crate::core::ai_live_r39_sentinel::edit_lease_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_memory_governance_list(&mut self) {
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧠 Agent Memory Write Governance",
            "decisions and conventions remembered; secrets and guesses never",
            crate::core::ai_live_r39_sentinel::memory_governance_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn agent_contract_enforce_list(&mut self) {
        self.agent_roster_seed();
        let (changed, _) = self.ai_live_signals();
        let used_tokens = self.agent_trace.totals().tokens;
        let mut rows = vec![(
            "📜 Contract enforcement vs working tree (RP-07)".into(),
            format!(
                "{} changed path(s) checked against scope + budget",
                changed.len()
            ),
            String::new(),
        )];
        if self.agent_contracts.is_empty() {
            rows.push((
                "No contracts yet — open Agents: Contracts to seed one".into(),
                String::new(),
                String::new(),
            ));
        }
        for contract in &self.agent_contracts {
            match contract.check_breach(used_tokens, &changed) {
                Some(breach) => rows.push((
                    format!("⚠ {} breach: {breach}", contract.id),
                    String::new(),
                    contract.id.clone(),
                )),
                None => rows.push((
                    format!("✓ {} within scope and budget", contract.id),
                    String::new(),
                    contract.id.clone(),
                )),
            }
        }
        self.open_list(ListKind::AgentContracts, rows);
    }

    pub(in crate::app) fn agent_memory_store(
        &mut self,
    ) -> &mut crate::core::agent_memory::MemoryStore {
        if self.agent_memory.is_none() {
            let path = self.explorer.root.join(".term-ed/agent-memory.json");
            let mut store = crate::core::agent_memory::MemoryStore::load(&path);
            if let Some(quarantine) = store.take_last_quarantine() {
                self.toast(
                    format!(
                        "Corrupt agent memory quarantined to {}",
                        quarantine.display()
                    ),
                    ToastKind::Error,
                );
            }
            self.agent_memory = Some(store);
        }
        self.agent_memory.as_mut().expect("memory just loaded")
    }

    pub(in crate::app) fn agent_memory_list(&mut self) {
        let lines = self.agent_memory_store().lines();
        let mut rows = vec![(
            "🧠 Agent shared memory — decisions, conventions, rejected approaches".into(),
            "persistent per workspace, shared across agents and sessions".into(),
            String::new(),
        )];
        if lines.is_empty() {
            rows.push((
                "Empty — select text and run Agents: Remember Selection as Decision".into(),
                String::new(),
                String::new(),
            ));
        }
        for line in lines {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AgentMemory, rows);
    }

    pub(in crate::app) fn agent_memory_remember(&mut self) {
        let selected = self.editor().map(|e| e.selected_text()).unwrap_or_default();
        let text = if selected.trim().is_empty() {
            self.agent.input.trim().to_string()
        } else {
            selected.trim().to_string()
        };
        if text.is_empty() {
            self.toast(
                "Select text (or type in agent input) to remember as a decision",
                ToastKind::Info,
            );
            return;
        }
        let entry = crate::core::agent_memory::MemoryEntry::new(
            crate::core::agent_memory::MemoryKind::Decision,
            text.chars().take(2000).collect::<String>(),
            "michael",
            now_ms(),
        );
        let added = self.agent_memory_store().add(entry);
        if !added {
            self.toast("Already remembered (duplicate decision)", ToastKind::Info);
            return;
        }
        let path = self.explorer.root.join(".term-ed/agent-memory.json");
        match self.agent_memory_store().save(&path) {
            Ok(()) => self.toast("Decision remembered for every agent", ToastKind::Success),
            Err(e) => self.toast(format!("Memory save failed: {e}"), ToastKind::Error),
        }
    }

    pub(in crate::app) fn agent_transactions_list(&mut self) {
        let (lines, conflicts, tx_rows) = {
            let ledger = self.edit_ledger_store();
            let tx_rows: Vec<(String, String, String)> = ledger
                .transactions()
                .iter()
                .map(|tx| {
                    (
                        format!(
                            "[{}] {} — {} ({} file(s))",
                            tx.state.title(),
                            tx.agent,
                            tx.summary,
                            tx.files.len()
                        ),
                        if tx.verification.is_empty() {
                            "no verification recorded".into()
                        } else {
                            format!("verified: {}", tx.verification.join(", "))
                        },
                        tx.id.clone(),
                    )
                })
                .collect();
            (ledger.lines(), ledger.conflicts(), tx_rows)
        };
        let mut rows = vec![(
            "🔀 Agent edit transactions — Enter approves a proposed one".into(),
            "every agent edit: provenance, verification, undoable state".into(),
            String::new(),
        )];
        rows.extend(tx_rows);
        for conflict in &conflicts {
            rows.push((
                format!(
                    "⚠ conflict on {}: {}",
                    conflict.file,
                    conflict.transaction_ids.join(", ")
                ),
                String::new(),
                String::new(),
            ));
        }
        if rows.len() == 1 {
            for line in lines {
                rows.push((line.clone(), String::new(), line));
            }
        }
        self.open_list(ListKind::AgentTransactions, rows);
    }

    /// (absolute transcript row, column) from a position inside the transcript body.
    pub(in crate::app) fn agent_body_point(&self, pos: Position) -> (usize, u16) {
        let l = &self.layout;
        let row = pos.y.saturating_sub(l.agent_body.y) as usize + l.agent_rows_start;
        let row = if l.agent_rows_total == 0 {
            0
        } else {
            row.min(l.agent_rows_total.saturating_sub(1))
        };
        let max_col = l.agent_body.width.saturating_sub(2);
        let col = pos.x.saturating_sub(l.agent_body.x + 1).min(max_col);
        (row, col)
    }

    /// Copy the transcript selection to the clipboard.
    pub(in crate::app) fn agent_copy_selection(&mut self) {
        let Some(sel) = self.agent_selection else {
            return;
        };
        if sel.start == sel.end {
            return;
        }
        let text = self.agent_selection_text.clone();
        if text.trim().is_empty() {
            return;
        }
        self.clipboard.set(text, false);
    }

    /// Keep animating while the agent works (spinners, elapsed time).
    pub fn agent_animating(&self) -> bool {
        self.agent.is_working() || self.automation.busy() || self.diagnostics_loading
    }

    /// An agent changed `path` on disk: show it in the editor as an undoable
    /// change with change bars, so you can review it (and Ctrl+Z it).
    pub(crate) fn agent_file_changed(&mut self, path: &Path, diffs: &[(Option<String>, String)]) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let Ok(new) = std::fs::read_to_string(&path) else {
            return; // deleted or moved: the explorer refresh at the end of the turn shows it
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(e) = self
            .editors
            .iter_mut()
            .find(|e| e.doc.path.as_deref() == Some(path.as_path()))
        {
            if e.doc.is_dirty() {
                self.toast(
                    format!("{name} changed on disk; your unsaved edits were kept"),
                    ToastKind::Error,
                );
                return;
            }
            e.apply_external(&new);
        } else {
            // Rebuild what the file looked like before the agent's edit, so
            // the change bars and undo show exactly what the agent did.
            let mut before = new.clone();
            for (old, newer) in diffs.iter().rev() {
                match old {
                    None => before = String::new(),
                    Some(o) if !newer.is_empty() && before.contains(newer.as_str()) => {
                        before = before.replacen(newer.as_str(), o, 1);
                    }
                    _ => {}
                }
            }
            let mut doc = Document::from_text(&before, Some(path.clone()));
            doc.saved_text = before.replace("\r\n", "\n");
            let mut ed = Editor::new(doc);
            ed.apply_external(&new);
            self.editors.push(ed);
            if self.editors.len() == 1 {
                self.active = 0;
            }
        }
        self.toast(format!("✦ Agent edited {name}"), ToastKind::Success);
    }

    /// Send what is in the agent input box.
    pub fn agent_send(&mut self) {
        if self.agent.is_working() || self.automation.busy() {
            self.toast(
                "Wait for the current turn or stop it first",
                ToastKind::Info,
            );
            return;
        }
        let text = std::mem::take(&mut self.agent.input);
        self.agent.cursor = 0;
        if text.trim().is_empty() {
            return;
        }
        // Cursor positions in the agent input are character offsets, not
        // UTF-8 byte offsets. Keep that invariant on every error path so a
        // restored non-ASCII prompt remains editable.
        let input_chars = text.chars().count();
        if text.len() > 32 * 1024 {
            self.agent.cursor = input_chars;
            self.agent.input = text;
            self.toast("Task text exceeds 32 KiB; split the goal or reference files so descendants receive the full goal",ToastKind::Error);
            return;
        }
        self.reload_skills();
        self.agent.skill_context =
            match crate::skills::required_context(&self.skills, &self.agent.options.skills) {
                Ok(context) => context,
                Err(e) => {
                    self.agent.cursor = input_chars;
                    self.agent.input = text;
                    self.toast(format!("Cannot start agent: {e:#}"), ToastKind::Error);
                    return;
                }
            };
        // The agent reads files from disk: save your work first. If any write
        // fails, or a dirty buffer has no path, restore the prompt and stop
        // instead of starting with stale or incomplete on-disk contents.
        let (saved, errors, untitled) = self.save_dirty_documents();
        if !errors.is_empty() || untitled > 0 {
            self.agent.cursor = input_chars;
            self.agent.input = text.clone();
            let mut reasons = errors;
            if untitled > 0 {
                reasons.push(format!("{untitled} untitled buffer(s) require Save As"));
            }
            self.toast(
                format!(
                    "Cannot start agent until files are saved: {}",
                    reasons.join("; ")
                ),
                ToastKind::Error,
            );
            return;
        }
        self.setup_bridge();
        if saved > 0 {
            self.toast(
                format!("Saved {saved} file(s) so the agent sees them"),
                ToastKind::Info,
            );
        }
        let mut context = if self.agent.options.auto_context {
            self.agent_context()
        } else {
            Vec::new()
        };
        if self.agent.options.auto_context {
            // UE-362: inject compiled RepoContext claims into every
            // prompt (budgeted by the context setting), unless the
            // active file is private — same boundary as agent_context.
            let private = self
                .editor()
                .and_then(|e| e.doc.path.as_ref())
                .is_some_and(|path| crate::credentials::is_private_path(path));
            if !private {
                let inputs = self.live_orchestration_inputs();
                if let Some(block) =
                    crate::core::ai_live_r39_agent::repo_context_prompt_block(&inputs)
                {
                    context.push(serde_json::json!({"type": "text", "text": block}));
                }
            }
        }
        // UE-366/UE-393 writers: a real turn dispatch records its
        // attempt and the root agent's heartbeat. Cost/tokens join
        // later from trace/provider usage; nothing is recorded as
        // measured-zero here.
        let root = self.explorer.root.clone();
        let _ = crate::core::ai_live_r39_agent::record_run_attempt(&root, "agent-turn", "root");
        let _ = crate::core::ai_live_r39_agent::record_agent_heartbeat(
            &root,
            "root",
            "Root agent",
            "root",
            "in-process",
            "unknown",
            "working",
        );
        self.local_diagnostics = None;
        self.diagnostics_loading = false;
        self.diagnostics_rx = None;
        self.begin_automation_turn(&text, serde_json::json!({"editor_context":context}));
        self.agent.prompt(&text, context);
    }

    /// The open file (and selection) as ACP context blocks.
    pub(in crate::app) fn agent_context(&self) -> Vec<serde_json::Value> {
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let Some(path) = e.doc.path.as_ref() else {
            return Vec::new();
        };
        if crate::credentials::is_private_path(path) {
            return Vec::new();
        }
        let uri = agent::file_uri(path);
        let mut blocks = vec![serde_json::json!({
            "type": "resource_link", "uri": uri, "name": e.doc.name()
        })];
        if !e.sel.is_empty() {
            let (sl, _) = e.doc.pos(e.sel.start());
            let (el, _) = e.doc.pos(e.sel.end());
            let text = e.selected_text();
            if self.agent.embedded_context {
                blocks.push(serde_json::json!({
                    "type": "resource",
                    "resource": { "uri": format!("{uri}#L{}-{}", sl + 1, el + 1), "mimeType": "text/plain", "text": text }
                }));
            } else {
                blocks.push(serde_json::json!({
                    "type": "text",
                    "text": format!("Selected lines {}-{} of {}:\n```\n{text}\n```", sl + 1, el + 1, e.doc.name())
                }));
            }
        }
        blocks
    }

    /// Short description of the context that will be attached (for the chip).
    pub fn agent_context_label(&self) -> Option<String> {
        if !self.agent.options.auto_context {
            return None;
        }
        let e = self.editor()?;
        let path = e.doc.path.as_ref()?;
        if crate::credentials::is_private_path(path) {
            return None;
        }
        let name = e.doc.name();
        if e.sel.is_empty() {
            Some(name)
        } else {
            let (sl, _) = e.doc.pos(e.sel.start());
            let (el, _) = e.doc.pos(e.sel.end());
            Some(format!("{name}:{}-{}", sl + 1, el + 1))
        }
    }

    /// Answer a permission card. `Never ask` is a standing decision for the
    /// built-in agent, so it is kept for the rest of the session (the agent
    /// enforces that itself) and saved to the user's agent settings so later
    /// sessions do not ask either.
    /// Answer a permission card (desktop buttons + TUI keys share this).
    pub fn agent_answer_permission(&mut self, entry: usize, option: Option<&str>) {
        self.answer_permission(entry, option);
    }

    pub(in crate::app) fn agent_target(&mut self, t: AgentTarget) {
        match t {
            AgentTarget::OpenFile(p, line) => {
                self.open_file(&p);
                if let (Some(l), Some(e)) = (line, self.editor_mut()) {
                    e.goto_line(l.saturating_sub(1) as usize);
                }
                if self.compact {
                    self.show_agent = false;
                }
            }
            AgentTarget::Permission(i, opt) => self.answer_permission(i, Some(&opt)),
            AgentTarget::Retry => {
                self.local_diagnostics = None;
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
                self.agent.available = agent::detect_agents();
                if self.agent.spec.is_none() {
                    self.agent.spec = self.agent.available.first().cloned();
                }
                self.cancel_automation();
                self.agent.stop();
                self.setup_bridge();
                self.agent.start();
            }
            AgentTarget::NewChat => self.run(Command::AgentNewChat),
            AgentTarget::Close => {
                self.show_agent = false;
                self.focus = if self.editors.is_empty() {
                    Focus::Explorer
                } else {
                    Focus::Editor
                };
            }
            AgentTarget::Model => self.run(Command::AgentModel),
            AgentTarget::Diagnostics => self.run(Command::AgentDiagnostics),
            AgentTarget::DiagnosticsModel => {
                if self.agent.models.is_empty() {
                    self.run(Command::AgentSettings);
                } else {
                    self.run(Command::AgentModel);
                }
            }
            AgentTarget::OpenOnnxLog => {
                if let Some(path) = self.local_diagnostics.as_ref().map(|d| d.log_path.clone()) {
                    self.open_file(&path);
                } else {
                    self.toast(
                        "No ONNX server log file is available; check the documented paths",
                        ToastKind::Info,
                    );
                }
            }
            AgentTarget::CopyDiagnostics => {
                if let Some(report) = self
                    .local_diagnostics
                    .as_ref()
                    .map(crate::local_server::LocalOnnxDiagnostics::report_text)
                {
                    self.clipboard.set(report, false);
                    self.toast("Diagnostic report copied", ToastKind::Success);
                }
            }
            AgentTarget::DismissDiagnostics => {
                self.local_diagnostics = None;
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
            }
            AgentTarget::PickAgent => self.run(Command::AgentPick),
            AgentTarget::Settings => self.run(Command::AgentSettings),
            AgentTarget::Stop => self.run(Command::AgentStop),
            AgentTarget::CopyAll => {
                let text = self.agent_transcript_text.trim().to_string();
                if text.is_empty() {
                    self.toast("Nothing to copy", ToastKind::Info);
                } else {
                    self.clipboard.set(text, false);
                    self.toast("Transcript copied to clipboard", ToastKind::Success);
                }
            }
            AgentTarget::CopyFence(code) => {
                if code.is_empty() {
                    self.toast("Nothing to copy", ToastKind::Info);
                } else {
                    self.clipboard.set(code, false);
                    self.toast("Code block copied", ToastKind::Success);
                }
            }
            AgentTarget::CopyText(text) => {
                self.clipboard.set(text, false);
                self.toast("Copied to clipboard", ToastKind::Success);
            }
            AgentTarget::Expand => self.toggle_agent_expanded(),
            AgentTarget::Send => {
                self.focus = Focus::Agent;
                self.agent_send();
            }
            AgentTarget::Suggest(text) => {
                self.focus = Focus::Agent;
                self.agent.input = text;
                self.agent_send();
            }
        }
    }

    pub(in crate::app) fn agent_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        // Esc clears a transcript selection before it stops the task.
        if code == KeyCode::Esc && self.agent_selection.is_some() {
            self.agent_selection = None;
            self.agent_selection_text = String::new();
            return;
        }
        if code == KeyCode::Esc && (self.agent.is_working() || self.automation.busy()) {
            self.run(Command::AgentStop);
            return;
        }
        // Ctrl+C copies the transcript selection (nothing to cut).
        if ctrl && !alt && code == KeyCode::Char('c') {
            self.agent_copy_selection();
            return;
        }
        // Number keys answer a pending permission request.
        if self.agent.input.is_empty()
            && let KeyCode::Char(c @ '1'..='9') = code
            && let Some(i) = self.agent.pending_permission()
        {
            let n = c as usize - '1' as usize;
            let opt = match &self.agent.entries[i] {
                agent::Entry::Permission(p) => p.options.get(n).map(|o| o.0.clone()),
                _ => None,
            };
            if let Some(o) = opt {
                self.answer_permission(i, Some(&o));
            }
            return;
        }
        let a = &mut self.agent;
        match code {
            KeyCode::Esc => {
                if a.is_working() {
                    a.cancel();
                } else if self.agent_expanded {
                    // Leave full-window mode; the panel docks again.
                    self.agent_expanded = false;
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                } else {
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                    if self.compact {
                        self.show_agent = false;
                    }
                }
            }
            KeyCode::Enter if shift || alt => {
                a.input.insert(byte_at(&a.input, a.cursor), '\n');
                a.cursor += 1;
            }
            KeyCode::Enter => self.agent_send(),
            KeyCode::Tab | KeyCode::BackTab => {
                if self.agent_expanded {
                    // Leave full-window mode and focus the editor.
                    self.agent_expanded = false;
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                } else if !self.editors.is_empty() {
                    self.focus = Focus::Editor;
                }
            }
            KeyCode::Backspace if ctrl || alt => {
                let before: String = a.input.chars().take(a.cursor).collect();
                let trimmed = before.trim_end();
                let cut = trimmed
                    .rfind(char::is_whitespace)
                    .map(|b| trimmed[..b + 1].chars().count())
                    .unwrap_or(0);
                let rest: String = a.input.chars().skip(a.cursor).collect();
                a.input = format!("{}{rest}", before.chars().take(cut).collect::<String>());
                a.cursor = cut;
            }
            KeyCode::Backspace => {
                if a.cursor > 0 {
                    let b = byte_at(&a.input, a.cursor - 1);
                    a.input.remove(b);
                    a.cursor -= 1;
                }
            }
            KeyCode::Delete => {
                if a.cursor < a.input.chars().count() {
                    let b = byte_at(&a.input, a.cursor);
                    a.input.remove(b);
                }
            }
            KeyCode::Left => a.cursor = a.cursor.saturating_sub(1),
            KeyCode::Right => a.cursor = (a.cursor + 1).min(a.input.chars().count()),
            KeyCode::Home => a.cursor = 0,
            KeyCode::End => a.cursor = a.input.chars().count(),
            KeyCode::Up => {
                a.scroll += 1;
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::Down => {
                a.scroll = a.scroll.saturating_sub(1);
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::PageUp => {
                a.scroll += 10;
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::PageDown => {
                a.scroll = a.scroll.saturating_sub(10);
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                a.input.insert(byte_at(&a.input, a.cursor), c);
                a.cursor += 1;
            }
            _ => {}
        }
    }
}
