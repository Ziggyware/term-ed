//! App methods: ai context (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn ai_repo_context_list(&mut self) {
        // Compile claims from live signals; facts/evidence stay
        // separated and sourced, never blurred (RP-02).
        let (changed, diagnostics) = self.ai_live_signals();
        let branch = self.git_branch.clone().unwrap_or_else(|| "detached".into());
        self.repo_context.add(
            crate::core::research::ClaimKind::Fact,
            format!("branch {branch}, {} changed file(s)", changed.len()),
            None,
        );
        for path in changed.iter().take(20) {
            self.repo_context.add(
                crate::core::research::ClaimKind::Evidence,
                format!("working tree change in {path}"),
                Some((path.clone(), "working-tree".into())),
            );
        }
        if diagnostics > 0 {
            self.repo_context.add(
                crate::core::research::ClaimKind::Evidence,
                format!("{diagnostics} LSP diagnostic(s) on active file"),
                None,
            );
        }
        let mut rows = vec![(
            "🧠 RepoContext — claims with provenance (RP-02)".into(),
            "facts / hypotheses / decisions / evidence, stale-marked".into(),
            String::new(),
        )];
        for line in self.repo_context.lines() {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn ai_evidence_portfolio_list(&mut self) {
        // UE-382
        let proof = self.working_tree_proof();
        let mut lines = proof.portfolio_lines();
        lines.push(format!(
            "false-acceptance risk: {:.0}%",
            proof.false_acceptance_risk() * 100.0
        ));
        lines.extend(proof.remediation_plan());
        self.open_ai_lines(
            "🧾 Evidence portfolio — weighted proof, not vibes (RP-03)",
            "remediation ordered by evidence weight",
            lines,
        );
    }

    pub(in crate::app) fn ai_context_branches_list(&mut self) {
        // UE-385
        let branch = self.repo_context.fork_branch("working-tree");
        let conflicts = self.repo_context.branch_conflicts(&branch);
        let mut lines = branch.lines();
        lines.push(format!("merge conflicts vs base: {}", conflicts.len()));
        for c in &conflicts {
            lines.push(format!(
                "  conflict {}: base {:?} vs branch {:?}",
                c.subject, c.base_text, c.branch_text
            ));
        }
        self.open_ai_lines(
            "🌿 RepoContext branches — fork, merge, staleness (RP-02)",
            "base wins conflicts; stale claims never merge",
            lines,
        );
    }

    pub(in crate::app) fn ai_context_compiler_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut items: Vec<crate::core::ai_frontier::ContextItem> = changed
            .iter()
            .enumerate()
            .map(|(i, p)| crate::core::ai_frontier::ContextItem {
                id: p.clone(),
                tokens: 400 + i * 50,
                value: 1.0,
                provenance: format!("git:{p}"),
                stale: false,
            })
            .collect();
        items.push(crate::core::ai_frontier::ContextItem {
            id: format!("diagnostics ({diagnostics})"),
            tokens: 200,
            value: 0.9,
            provenance: "lsp:active-file".into(),
            stale: false,
        });
        let compiled = crate::core::ai_frontier::compile_context(&items, 8000);
        let mut lines = compiled.lines(8000);
        lines.extend(compiled.kept.iter().take(12).cloned());
        self.open_ai_lines(
            "🗜 Context compiler (RP-02)",
            "budget by information value; provenance on every kept claim",
            lines,
        );
    }

    pub(in crate::app) fn ai_context_provenance_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut claims = vec![crate::core::ai_orchestration::ProvenanceClaim {
            id: "working-tree".into(),
            text: format!("{} changed file(s)", changed.len()),
            evidence_rev: "working-tree".into(),
            depends_on: vec![],
        }];
        claims.push(crate::core::ai_orchestration::ProvenanceClaim {
            id: "diagnostics".into(),
            text: format!("{diagnostics} diagnostic(s) on active file"),
            evidence_rev: "lsp".into(),
            depends_on: vec!["working-tree".into()],
        });
        self.open_ai_lines(
            "🧬 Context provenance graph (RP-02)",
            "claims linked to evidence revisions; invalidation cascades",
            crate::core::ai_orchestration::provenance_lines(&claims, "working-tree"),
        );
    }

    pub(in crate::app) fn ai_evidence_bundle_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let evidence = vec![crate::core::ai_synthesis::EvidenceItem {
            requirement: "working-tree change".into(),
            file: changed.first().cloned().unwrap_or_default(),
            kind: "static",
            passed: diagnostics == 0,
            independent: true,
        }];
        self.open_ai_lines(
            "🧾 PatchProof evidence bundle (RP-03)",
            "requirement traceability; generated tests are not an oracle",
            crate::core::ai_synthesis::evidence_bundle_lines(
                &["working-tree change".into()],
                &changed,
                &evidence,
                &[],
            ),
        );
    }

    pub(in crate::app) fn ai_context_compression_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let claims: Vec<crate::core::ai_synthesis::ContextClaim> = changed
            .iter()
            .map(|f| crate::core::ai_synthesis::ContextClaim {
                text: format!("changed file {f}"),
                source: format!("{f}@working-tree"),
                tokens: 120,
                value: 0.8,
                stale: false,
            })
            .collect();
        self.open_ai_lines(
            "🗜 Context compression (RP-02)",
            "value-density knapsack, provenance on every kept claim",
            crate::core::ai_synthesis::compress_context(&claims, 8000),
        );
    }

    pub(in crate::app) fn ai_context_value_audit_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let claims: Vec<crate::core::ai_assurance::ContextUse> = changed
            .iter()
            .map(|f| crate::core::ai_assurance::ContextUse {
                claim: format!("changed file {f}"),
                source: format!("{f}@working-tree"),
                tokens: 120,
                used: false,
                citations: 0,
            })
            .collect();
        self.open_ai_lines(
            "💎 Context value audit (RP-02)",
            "value per token; citation feed pending, unused claims named",
            crate::core::ai_assurance::context_value_audit_lines(&claims),
        );
    }

    pub(in crate::app) fn ai_context_citations_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let cites: Vec<crate::core::ai_governance::ContextCitation> = changed
            .iter()
            .map(|f| crate::core::ai_governance::ContextCitation {
                claim: format!("changed file {f}"),
                source: format!("{f}@working-tree"),
                tokens: 120,
                cited: false,
                stale: false,
            })
            .collect();
        self.open_ai_lines(
            "🔖 Context citation tracker (RP-02)",
            "uncited and stale claims named with reclaimable tokens",
            crate::core::ai_governance::context_citation_lines(&cites),
        );
    }

    pub(in crate::app) fn ai_turn_outcome_recorder_list(&mut self) {
        self.open_ai_lines(
            "🏁 Turn outcome recorder (RP-01)",
            "cost per accepted artifact by autonomy strategy",
            crate::core::ai_governance::turn_outcome_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_context_staleness_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let claims: Vec<crate::core::ai_stewardship::ContextClaim> = changed
            .iter()
            .map(|f| crate::core::ai_stewardship::ContextClaim {
                id: format!("changed file {f}"),
                file: f.clone(),
                pinned_rev: String::new(),
                current_rev: "working-tree".into(),
                tokens: 120,
                depends_on: vec![],
            })
            .collect();
        self.open_ai_lines(
            "🕰 Context staleness invalidation (RP-02)",
            "moved revisions invalidate claims and their dependents",
            crate::core::ai_stewardship::context_staleness_lines(&claims),
        );
    }

    // ---- UE round 27: AI improvements only (UE-521..UE-540) ----
    pub(in crate::app) fn ai_turn_outcome_feed_list(&mut self) {
        self.open_ai_lines(
            "📡 Turn-outcome feed audit (RP-05)",
            "agent-loop outcomes ingested, gaps and stalls named",
            crate::core::ai_custody::turn_outcome_feed_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_architecture_edges_list(&mut self) {
        self.open_ai_lines(
            "🕸 Architecture edge extraction (RP-02)",
            "coupling, cycles and forbidden directions from the index",
            crate::core::ai_custody::architecture_edge_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_doc_claims_list(&mut self) {
        self.open_ai_lines(
            "📑 Doc-claim extraction audit (RP-03)",
            "claims linked to evidence or named unverified",
            crate::core::ai_custody::doc_claim_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_caller_extraction_list(&mut self) {
        self.open_ai_lines(
            "🎯 Blast-radius caller extraction (RP-02)",
            "callers, tests and types ranked by risk",
            crate::core::ai_custody::caller_extraction_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_context_refresh_list(&mut self) {
        self.open_ai_lines(
            "♻ Stale-context refresh planner (RP-02)",
            "refresh order by value per token, budget-bound",
            crate::core::ai_custody::context_refresh_lines(&[]),
        );
    }

    // ---- UE round 28: AI improvements only (UE-541..UE-560) ----
    pub(in crate::app) fn ai_emission_contract_list(&mut self) {
        self.open_ai_lines(
            "📡 Turn-outcome emission contract (RP-05)",
            "sequenced emission, backpressure and drops gated",
            crate::core::ai_verdict::emission_contract_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_extraction_jobs_list(&mut self) {
        self.open_ai_lines(
            "🗂 Index extraction job planner (RP-02)",
            "incremental by revision, dependency-ordered, budget-bound",
            crate::core::ai_verdict::extraction_job_lines(&[], 0),
        );
    }

    pub(in crate::app) fn ai_context_seal_list(&mut self) {
        self.open_ai_lines(
            "🔏 Context pack provenance seal (RP-02)",
            "facts linked to revisions, hypotheses labeled",
            crate::core::ai_verdict::context_seal_lines(&[]),
        );
    }

    // ---- UE round 29: AI improvements only (UE-561..UE-580) ----
    pub(in crate::app) fn ai_emitter_registration_list(&mut self) {
        self.open_ai_lines(
            "📡 Turn-outcome emitter registration (RP-05)",
            "register before emitting; unregistered outcomes rejected",
            crate::core::ai_closure::emitter_registration_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_extraction_execution_list(&mut self) {
        self.open_ai_lines(
            "🗂 Index extraction execution ledger (RP-02)",
            "executed vs planned: pin, order, completeness, budget",
            crate::core::ai_closure::extraction_execution_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_seal_consumption_list(&mut self) {
        self.open_ai_lines(
            "🔏 Context seal consumption verification (RP-02)",
            "broken seals refused, hypotheses stay labeled",
            crate::core::ai_closure::seal_consumption_lines(&[]),
        );
    }

    // ---- UE round 30: AI improvements only (UE-581..UE-600) ----
    pub(in crate::app) fn ai_emitter_persistence_list(&mut self) {
        self.open_ai_lines(
            "💾 Emitter Registry Persistence and Recovery (RP-05)",
            "registry survives restart; sequences continue, never duplicate",
            crate::core::ai_continuity::emitter_persistence_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_extraction_feed_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let records: Vec<crate::core::ai_continuity::ExtractionFeed> = changed
            .iter()
            .map(|file| crate::core::ai_continuity::ExtractionFeed {
                job: file.clone(),
                source_rev: String::new(),
                feed_rev: String::new(),
                stale_files: changed.len() as u64,
                incremental: true,
                full_rescan_fallback: false,
                dropped_events: 0,
                queue_lag_ms: 0,
                max_lag_ms: 0,
            })
            .collect();
        self.open_ai_lines(
            "🌊 Extraction Feed Freshness and Event Loss (RP-02)",
            "dropped events force a rescan, never silent staleness",
            crate::core::ai_continuity::extraction_feed_lines(&records),
        );
    }

    pub(in crate::app) fn ai_seal_site_list(&mut self) {
        self.open_ai_lines(
            "🚪 Seal Verification at Consumption Sites (RP-02)",
            "every consumption site verifies before first use",
            crate::core::ai_continuity::seal_site_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_bench_provenance_list(&mut self) {
        self.open_ai_lines(
            "📐 Bench Harness Profile Provenance",
            "harness, machine, warmup and variance decide if a profile testifies",
            crate::core::ai_continuity::bench_provenance_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_stale_context_guard_list(&mut self) {
        self.open_ai_lines(
            "🧊 Context-Pack Staleness Invalidation (RP-02)",
            "edits invalidate claims; stale context never prompts",
            crate::core::ai_sentinel::context_staleness_lines(&[]),
        );
    }

    /// UE-202: snapshot the live editor context for the generator.
    /// `None` when invented menus are disabled or the file is secret.
    pub(in crate::app) fn ai_menu_context(
        &self,
        origin: crate::core::ai_menu::MenuOrigin,
    ) -> Option<crate::core::ai_menu::MenuContext> {
        use crate::core::ai_menu::{DiagSummary, MenuContext};
        if !self.preferences.editor.ai_menus {
            return None;
        }
        let mut ctx = MenuContext {
            origin,
            git_branch: self.git_branch.clone(),
            ..Default::default()
        };
        if let Some(e) = self.editor() {
            if let Some(path) = &e.doc.path {
                if Self::ai_menu_path_is_secret(path) {
                    return None;
                }
                ctx.rel_path = crate::search::relative(&self.explorer.root, path);
                ctx.diagnostics = self
                    .lsp
                    .diagnostics_for(path)
                    .iter()
                    .map(|d| DiagSummary {
                        line: d.line,
                        severity: d.severity,
                        message: d.message.clone(),
                        source: d.source.clone(),
                    })
                    .collect();
            }
            ctx.file_name = e.doc.name();
            if ctx.rel_path.is_empty() {
                ctx.rel_path = ctx.file_name.clone();
            }
            ctx.language = e.language().to_string();
            let (line, _) = e.cursor();
            ctx.caret_line = line;
            ctx.caret_line_text = e.doc.line_str(line);
            ctx.dirty = e.doc.is_dirty();
            if !e.sel.is_empty() {
                // Cap what leaves the buffer; the generator caps again
                // before anything reaches a prompt.
                ctx.selection = e.selected_text().chars().take(4_000).collect();
            }
            if let Some(word) = self.symbol_under_caret() {
                ctx.symbol = Some((word.text, word.kind.label().to_string()));
            }
            // UE-227: box selection + find matches shape invented entries.
            if let Some(block) = e.block {
                let (lo, hi) = block.lines();
                ctx.box_lines = hi + 1 - lo;
            }
        }
        if self.find.visible && !self.find.query.is_empty() {
            ctx.find_query = self.find.query.clone();
            ctx.find_matches = self.find.matches.len();
        }
        // UE-221: terminal tail (capped; generator redacts secret lines).
        if let Some(term) = self
            .terminals
            .iter()
            .find(|t| t.focused)
            .or_else(|| self.terminals.last())
        {
            ctx.terminal_title = term.title.clone();
            let tail: Vec<&str> = term
                .lines
                .iter()
                .rev()
                .take(40)
                .map(String::as_str)
                .collect();
            ctx.terminal_tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        }
        // UE-223: git working-tree shape (only probed for the Git menu,
        // so other menus never pay for a subprocess).
        ctx.dirty_buffers = self.editors.iter().filter(|e| e.doc.is_dirty()).count();
        if origin == crate::core::ai_menu::MenuOrigin::Git {
            // UE-343: never shell out on menu open; the async SCM
            // refresh keeps this count current.
            ctx.changed_files = self.git_changed_cache;
        }
        // UE-224: agent conversation shape.
        ctx.agent_state = match &self.agent.state {
            AgentState::Idle => "idle".into(),
            AgentState::NoAgent => "no agent configured".into(),
            AgentState::Starting => "starting".into(),
            AgentState::Ready => "ready".into(),
            AgentState::Working => "working".into(),
            AgentState::Failed(e) => format!("failed: {e}"),
        };
        ctx.agent_entries = self.agent.entries.len();
        Some(ctx)
    }
}
