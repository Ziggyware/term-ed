//! App methods: ai panels (split from app.rs by cohesion).

use super::*;

impl App {
    /// UE-351..353/356: AI-empowered task through the shared spine —
    /// deterministic context pack, structured-output prompt, agent
    /// dispatch through the normal permission flow, verification plan
    /// recorded. Never auto-applies; the agent proposes, machinery
    /// verifies, Michael approves.
    pub(in crate::app) fn ai_spine_task(&mut self, kind: crate::core::ai_spine::AiTaskKind) {
        use crate::core::ai_spine::{AiTaskKind, ContextPack};
        let root = self.explorer.root.clone();
        let pack = match kind {
            AiTaskKind::SemanticDiffReview | AiTaskKind::AdversarialReview => {
                let diff = crate::core::scm::diff_text(&root).unwrap_or_default();
                if diff.trim().is_empty() {
                    self.toast("Working tree is clean — nothing to review", ToastKind::Info);
                    return;
                }
                let branch = self.git_branch.clone().unwrap_or_default();
                let commits = crate::core::scm::log(&root, 10).unwrap_or_default();
                ContextPack::from_diff_context(&diff, &branch, &commits)
            }
            AiTaskKind::SelfHealingBuild => {
                let mut pack = crate::core::ai_spine::SpinePolicy::new(&self.preferences.agent.ai)
                    .context_pack("Self-healing build", kind);
                let mut diagnostics = Vec::new();
                if let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) {
                    for d in self.lsp.diagnostics_for(&path) {
                        diagnostics.push(format!(
                            "{}:{} severity {} {}",
                            path.display(),
                            d.line + 1,
                            d.severity,
                            d.message
                        ));
                    }
                }
                pack.add_list_section("Diagnostics", &diagnostics, "LSP diagnostics");
                let diff = crate::core::scm::diff_text(&root).unwrap_or_default();
                pack.add_section("Recent Diff", diff, "git diff HEAD");
                if let Some(term) = self.terminals.last() {
                    let tail: Vec<String> = term.lines.iter().rev().take(80).cloned().collect();
                    let tail: Vec<String> = tail.into_iter().rev().collect();
                    pack.add_list_section("Terminal Tail", &tail, "integrated terminal");
                }
                pack
            }
            _ => {
                // Symbol-centered kinds: intent archaeology,
                // counterfactual simulation, and friends.
                let Some(word) = self.symbol_under_caret() else {
                    self.toast("Put the cursor on a symbol first", ToastKind::Info);
                    return;
                };
                let (line, _col) = self.editor().map(|e| e.cursor()).unwrap_or((0, 0));
                let file = self.rel_current_file().unwrap_or_default();
                let snippet = self
                    .editor()
                    .map(|e| {
                        let start = line.saturating_sub(5);
                        (start..=(line + 15).min(e.doc.len_lines().saturating_sub(1)))
                            .map(|l| e.doc.line_str(l))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let references: Vec<String> = self
                    .workspace_index
                    .as_ref()
                    .map(|ix| {
                        ix.references(&root, &word.text, 50)
                            .iter()
                            .map(|e| format!("{}:{} {}", e.path, e.line + 1, e.text))
                            .collect()
                    })
                    .unwrap_or_default();
                let tests: Vec<String> = self
                    .test_cases
                    .iter()
                    .filter(|t| t.name.contains(&word.text) || t.path.contains(&file))
                    .take(30)
                    .map(|t| format!("{} {}:{}", t.name, t.path, t.line + 1))
                    .collect();
                let history = crate::core::scm::log(&root, 15).unwrap_or_default();
                let diagnostics: Vec<String> = self
                    .editor()
                    .and_then(|e| e.doc.path.clone())
                    .map(|path| {
                        self.lsp
                            .diagnostics_for(&path)
                            .iter()
                            .map(|d| format!("line {} {}", d.line + 1, d.message))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut pack = ContextPack::from_symbol_context(
                    &word.text,
                    &file,
                    (line + 1) as u32,
                    &snippet,
                    &references,
                    &tests,
                    &history,
                    &diagnostics,
                );
                pack.task_kind = kind;
                pack
            }
        };
        let mut pack = pack;
        crate::core::ai_spine::SpinePolicy::new(&self.preferences.agent.ai)
            .apply_context_budget(&mut pack);
        let toolchain = if root.join("Cargo.toml").exists() {
            "cargo"
        } else if root.join("package.json").exists() {
            "npm"
        } else if root.join("pyproject.toml").exists() || root.join("pytest.ini").exists() {
            "pytest"
        } else if root.join("go.mod").exists() {
            "go"
        } else {
            "generic"
        };
        self.ai_verify_plan = Some(crate::core::ai_spine::VerificationPlan::new_for(
            kind, toolchain,
        ));
        let prompt = crate::core::ai_spine::compose_prompt(kind, &pack);
        self.agent_trace.record(
            now_ms(),
            "root",
            crate::core::agent_trace::TraceEventKind::Delegation,
            &format!("AI spine task: {}", kind.title()),
            None,
            0,
            0,
            0,
        );
        // UE-364/366/370: trajectory, economics, and a proposed edit
        // transaction with provenance for every spine task.
        self.trajectory.observe(kind.slug());
        // UE-366: persist the attempt; tokens/cost are unknown at
        // dispatch and join from trace/provider usage, never 0-as-data.
        let _ = crate::core::ai_live_r39_agent::record_run_attempt(&root, kind.slug(), "root");
        let (changed, _) = self.ai_live_signals();
        if !changed.is_empty() {
            let tx = crate::core::edit_transactions::Transaction::new(
                format!("tx-{}-{}", kind.slug(), now_ms()),
                "root",
                format!("AI spine task: {}", kind.title()),
                changed,
                now_ms(),
            )
            .with_provenance("ai_spine_task; verification gate armed, preview/approval");
            let _ = self.edit_ledger_store().propose(tx);
            let path = self.explorer.root.join(".term-ed/edit-transactions.json");
            let _ = self.edit_ledger_store().save(&path);
        }
        self.agent.input = prompt;
        self.agent.cursor = self.agent.input.chars().count();
        self.toast(
            format!(
                "{} — context pack {} chars, verification gate armed; sending to agent",
                kind.title(),
                pack.total_chars()
            ),
            ToastKind::Info,
        );
        self.agent_send();
    }

    pub(in crate::app) fn ai_menu_enrichment_list(&mut self) {
        // UE-220/UE-400: live enrichment round — cap from the
        // ai_menu_cap setting, model risk ceiling read-only, any
        // recorded reply for this fingerprint applied under
        // dedupe/cap; risk labels audited per entry.
        // UE-228: live round state first (streaming/done/unavailable),
        // then the enrichment audit lines.
        let mut lines = vec![self.menu_enrichment_status()];
        lines.extend(
            match self.ai_menu_context(crate::core::ai_menu::MenuOrigin::Editor) {
                Some(ctx) => {
                    let base = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
                    let cap = usize::from(self.preferences.editor.ai_menu_cap);
                    let inputs = self.live_orchestration_inputs();
                    crate::core::ai_live_r39_agent::menu_enrichment_lines_live(
                        &inputs, &ctx, &base, cap,
                    )
                }
                None => {
                    vec!["invented menus disabled or secret file — enrichment unavailable".into()]
                }
            },
        );
        self.open_ai_lines(
            "✧ Invented-menu enrichment — live async path",
            "menu renders instantly; model entries merge under cap/risk/dedupe",
            lines,
        );
    }

    pub(in crate::app) fn ai_environment_list(&mut self) {
        // UE-402: live pins/probes/revision/failure classes, snapshot ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧪 Environment competence (RP-09)",
            "hermetic recipe by revision; clean reproduction before blame",
            crate::core::ai_live_r37_panels::environment_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_trace_recorder_list(&mut self) {
        // UE-422: real typed trace events, persisted replay ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🎞 Trace recorder (RP-05)",
            "typed events, secrets redacted at capture, replay-ready",
            crate::core::ai_live_r37_panels::trace_recorder_lines_live(&inputs),
        );
    }

    // ---- UE round 23: AI improvements only (UE-441..UE-460) ----
    pub(in crate::app) fn ai_semantic_diff_risk_list(&mut self) {
        // UE-456: risk over the real git diff's added lines.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔍 Semantic-diff risk reviewer",
            "intent-classified hunks, review attention where breakage lives",
            crate::core::ai_live_orchestration::semantic_diff_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_toolchain_fingerprint_list(&mut self) {
        // UE-466: probed/parsed/hashed facts vs pinned baseline.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧬 Toolchain fingerprint (RP-09)",
            "hermeticity scored; environment failure is not product failure",
            crate::core::ai_live_r37_panels::toolchain_fingerprint_lines_live(&inputs),
        );
    }

    // ---- UE round 25: AI improvements only (UE-481..UE-500) ----
    pub(in crate::app) fn ai_acceptance_record_list(&mut self) {
        // UE-481: capture ledger + applied transactions + merge commits.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧷 Acceptance record capture (RP-03)",
            "merge-time records: author, reviewer, isolation, evidence",
            crate::core::ai_live_r37_panels::acceptance_record_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_clean_reproduction_list(&mut self) {
        // UE-486: steps from real HEAD/toolchain/lockfiles, script persisted.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧪 Clean reproduction script (RP-09)",
            "environment failure separated from product failure",
            crate::core::ai_live_r37_panels::clean_reproduction_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_environment_scorecard_list(&mut self) {
        // UE-506: live inputs, no zero-state panel.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🧭 Environment competence scorecard (RP-09)",
            "environment failure is never counted as agent failure",
            crate::core::ai_live_assurance::environment_scorecard_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_profile_ingestion_list(&mut self) {
        // UE-578 live: on-disk profile artifacts + ingestion ledger.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔮 Profile ingestion and regression attribution",
            "build/config identity, freshness, honest attribution",
            crate::core::ai_live_r38_mcp::ai_profile_ingestion_lines_live(&inputs),
        );
    }

    pub(in crate::app) fn ai_stale_plan_list(&mut self) {
        // UE-609: live plans vs recorded bases + HEAD + dirty buffers.
        let inputs = self.live_orchestration_inputs();
        self.open_ai_lines(
            "🔀 Dual-Control Stale-Plan Rebase (RP-08)",
            "human edits rebase the plan; approvals bind to one diff",
            crate::core::ai_live_r40_governance::stale_plan_lines_live(&inputs),
        );
    }

    /// UE-215/216: invented entries for a file picked in the desktop
    /// explorer or tab bar (file-level, not caret-level).
    pub fn ai_entries_for_file(
        &self,
        path: &Path,
        origin: crate::core::ai_menu::MenuOrigin,
    ) -> Vec<crate::core::ai_menu::InventedEntry> {
        use crate::core::ai_menu::{DiagSummary, MenuContext};
        if !self.preferences.editor.ai_menus || Self::ai_menu_path_is_secret(path) {
            return Vec::new();
        }
        let ctx = MenuContext {
            origin,
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            rel_path: crate::search::relative(&self.explorer.root, path),
            diagnostics: self
                .lsp
                .diagnostics_for(path)
                .iter()
                .map(|d| DiagSummary {
                    line: d.line,
                    severity: d.severity,
                    message: d.message.clone(),
                    source: d.source.clone(),
                })
                .collect(),
            git_branch: self.git_branch.clone(),
            dirty: self
                .editors
                .iter()
                .any(|e| e.doc.path.as_deref() == Some(path) && e.doc.is_dirty()),
            ..Default::default()
        };
        crate::core::ai_menu::generate_ranked(
            &ctx,
            crate::core::ai_menu::origin_cap(
                origin,
                usize::from(self.preferences.editor.ai_menu_cap),
            ),
            &self.ai_pick_history,
        )
    }

    /// UE-217: invented entries for a desktop search-result row.
    pub fn ai_entries_for_search(
        &self,
        path: &Path,
        query: &str,
        line: usize,
        text: &str,
    ) -> Vec<crate::core::ai_menu::InventedEntry> {
        use crate::core::ai_menu::{MenuContext, MenuOrigin};
        if !self.preferences.editor.ai_menus || Self::ai_menu_path_is_secret(path) {
            return Vec::new();
        }
        let ctx = MenuContext {
            origin: MenuOrigin::Search,
            file_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            rel_path: crate::search::relative(&self.explorer.root, path),
            caret_line: line,
            caret_line_text: text.to_string(),
            query: Some(query.to_string()),
            git_branch: self.git_branch.clone(),
            ..Default::default()
        };
        crate::core::ai_menu::generate_ranked(
            &ctx,
            crate::core::ai_menu::origin_cap(
                MenuOrigin::Search,
                usize::from(self.preferences.editor.ai_menu_cap),
            ),
            &self.ai_pick_history,
        )
    }
}
