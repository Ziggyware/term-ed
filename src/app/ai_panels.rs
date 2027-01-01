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
                let mut pack = ContextPack::with_default_budget("Self-healing build", kind);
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
        self.run_economics.record_attempt(0, 0.0);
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
        // UE-400: build the live enrichment request for current context.
        let mut lines = Vec::new();
        match self.ai_menu_context(crate::core::ai_menu::MenuOrigin::Editor) {
            Some(ctx) => {
                let base = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
                lines.push(format!(
                    "context fingerprint: {:016x}; {} heuristic entr(ies)",
                    crate::core::ai_menu::context_fingerprint(&ctx),
                    base.len()
                ));
                match crate::core::ai_menu::enrichment_request(
                    &ctx,
                    &base,
                    12,
                    crate::core::ai_menu::Risk::Edit,
                ) {
                    Some(req) => {
                        lines.push(format!(
                            "enrichment ready: cap {}, model may add at most {}, risk capped at edit",
                            req.cap, req.max_model_entries
                        ));
                        lines.push("stale-context model replies are discarded wholesale".into());
                    }
                    None => lines.push("enrichment disabled by cap".into()),
                }
            }
            None => {
                lines.push("invented menus disabled or secret file — enrichment unavailable".into())
            }
        }
        self.open_ai_lines(
            "✧ Invented-menu enrichment — live async path",
            "menu renders instantly; model entries merge under cap/risk/dedupe",
            lines,
        );
    }

    pub(in crate::app) fn ai_environment_list(&mut self) {
        let recipe = crate::core::ai_frontier::infer_toolchain(&self.root_file_names());
        let mut lines = recipe.lines();
        lines.push("failure classes: product vs dependency vs environment vs unknown".into());
        self.open_ai_lines(
            "🧪 Environment competence (RP-09)",
            "hermetic recipe by revision; clean reproduction before blame",
            lines,
        );
    }

    pub(in crate::app) fn ai_trace_recorder_list(&mut self) {
        let mut rec = crate::core::ai_orchestration::TraceRecorder::default();
        for line in self.agent_trace.lines(None).into_iter().take(20) {
            rec.record("agent", &line, 0, 0);
        }
        self.open_ai_lines(
            "🎞 Trace recorder (RP-05)",
            "typed events, secrets redacted at capture, replay-ready",
            rec.lines(),
        );
    }

    // ---- UE round 23: AI improvements only (UE-441..UE-460) ----
    pub(in crate::app) fn ai_changed_lines(&self, cap_files: usize, cap_lines: usize) -> Vec<(String, usize, String)> {
        let (changed, _) = self.ai_live_signals();
        let mut out = Vec::new();
        for path in changed.iter().take(cap_files) {
            if let Ok(text) = std::fs::read_to_string(self.explorer.root.join(path)) {
                for (i, line) in text.lines().enumerate().take(cap_lines) {
                    out.push((path.clone(), i + 1, line.to_string()));
                }
            }
        }
        out
    }

    pub(in crate::app) fn ai_semantic_diff_risk_list(&mut self) {
        let hunks: Vec<(String, String)> = self
            .ai_changed_lines(12, 200)
            .into_iter()
            .map(|(f, _, t)| (f, t))
            .collect();
        self.open_ai_lines(
            "🔍 Semantic-diff risk reviewer",
            "intent-classified hunks, review attention where breakage lives",
            crate::core::ai_synthesis::semantic_diff_lines(&hunks),
        );
    }

    pub(in crate::app) fn ai_toolchain_fingerprint_list(&mut self) {
        let files = self.root_file_names();
        let recipe = crate::core::ai_frontier::infer_toolchain(&files);
        let lockfile = files
            .iter()
            .any(|f| f.ends_with(".lock") || f == "package-lock.json" || f == "pnpm-lock.yaml");
        let mut entries = vec![crate::core::ai_assurance::ToolchainEntry {
            component: recipe.language.clone(),
            version: recipe.build.clone(),
            pinned: None,
            lockfile,
        }];
        for pin in &recipe.pinned {
            entries.push(crate::core::ai_assurance::ToolchainEntry {
                component: pin.clone(),
                version: "pinned".into(),
                pinned: Some("pinned".into()),
                lockfile,
            });
        }
        self.open_ai_lines(
            "🧬 Toolchain fingerprint (RP-09)",
            "hermeticity scored; environment failure is not product failure",
            crate::core::ai_assurance::toolchain_fingerprint_lines(&entries, None),
        );
    }

    // ---- UE round 25: AI improvements only (UE-481..UE-500) ----
    pub(in crate::app) fn ai_acceptance_record_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let records: Vec<crate::core::ai_governance::AcceptanceRecord> = changed
            .iter()
            .map(|f| crate::core::ai_governance::AcceptanceRecord {
                patch: f.clone(),
                author: "working-tree".into(),
                reviewer: String::new(),
                isolated: false,
                evidence_independent: usize::from(diagnostics == 0),
                evidence_self: 0,
                tests_passed: diagnostics == 0,
                merged_at_day: 0,
            })
            .collect();
        self.open_ai_lines(
            "🧷 Acceptance record capture (RP-03)",
            "merge-time records: author, reviewer, isolation, evidence",
            crate::core::ai_governance::acceptance_record_lines(&records, 0),
        );
    }

    pub(in crate::app) fn ai_clean_reproduction_list(&mut self) {
        let files = self.root_file_names();
        let recipe = crate::core::ai_frontier::infer_toolchain(&files);
        let steps = vec![crate::core::ai_governance::ReproStep {
            command: recipe.build.clone(),
            expected: "clean build from pinned toolchain".into(),
            hermetic: !recipe.pinned.is_empty(),
        }];
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        self.open_ai_lines(
            "🧪 Clean reproduction script (RP-09)",
            "environment failure separated from product failure",
            crate::core::ai_governance::clean_reproduction_lines(&workspace, &steps),
        );
    }

    pub(in crate::app) fn ai_environment_scorecard_list(&mut self) {
        let files = self.root_file_names();
        let recipe = crate::core::ai_frontier::infer_toolchain(&files);
        let checks = vec![
            crate::core::ai_stewardship::EnvCheck {
                component: format!("{} toolchain ({})", recipe.language, recipe.build),
                category: "toolchain".into(),
                ok: !recipe.build.is_empty(),
                detail: "inferred from workspace root files".into(),
            },
            crate::core::ai_stewardship::EnvCheck {
                component: "pinned dependencies".into(),
                category: "deps".into(),
                ok: !recipe.pinned.is_empty(),
                detail: "no pinned toolchain files inferred".into(),
            },
        ];
        self.open_ai_lines(
            "🧭 Environment competence scorecard (RP-09)",
            "environment failure is never counted as agent failure",
            crate::core::ai_stewardship::environment_scorecard_lines(&checks),
        );
    }

    pub(in crate::app) fn ai_profile_ingestion_list(&mut self) {
        self.open_ai_lines(
            "🔮 Profile ingestion and regression attribution",
            "build/config identity, freshness, honest attribution",
            crate::core::ai_closure::profile_ingestion_lines(&[]),
        );
    }

    pub(in crate::app) fn ai_stale_plan_list(&mut self) {
        self.open_ai_lines(
            "🔀 Dual-Control Stale-Plan Rebase (RP-08)",
            "human edits rebase the plan; approvals bind to one diff",
            crate::core::ai_sentinel::stale_plan_lines(&[]),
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
