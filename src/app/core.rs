//! App methods: core (split from app.rs by cohesion).

use super::*;

impl App {
    pub fn editor(&self) -> Option<&Editor> {
        self.editors.get(self.active)
    }

    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.editors.get_mut(self.active)
    }

    pub(crate) fn invalidate_project_files(&mut self) {
        self.project_files = None;
    }

    /// The project file list for `limit`, served from the cache until
    /// files are created, deleted or renamed (see
    /// `invalidate_project_files`). The tree walk honors .gitignore and
    /// stats the whole tree, so repeat callers (Quick Open, semantic
    /// search, project review) share one walk per limit.
    pub(in crate::app) fn cached_project_files(&mut self, limit: usize) -> &[String] {
        if self.project_files.as_ref().is_none_or(|(l, _)| *l != limit) {
            let root = self.explorer.root.clone();
            self.project_files = Some((limit, explorer::project_files(&root, limit)));
        }
        &self.project_files.as_ref().unwrap().1
    }

    pub fn toolbar_visible(&self) -> bool {
        self.settings.toolbar.unwrap_or(self.compact)
    }

    /// Called by the renderer with the screen width; switches the layout mode.
    pub fn set_compact(&mut self, compact: bool) {
        let compact = compact || self.settings.force_compact;
        if compact && !self.drawer_init {
            // On a phone the explorer is a drawer: start closed when a file is open.
            self.show_sidebar = self.editors.is_empty();
            self.drawer_init = true;
        }
        self.compact = compact;
    }

    // ================================================================ commands

    pub fn run(&mut self, cmd: Command) {
        // UE-267: record every command while a macro recording is live
        // (macro.* control commands exclude themselves in the recorder;
        // playback never re-records). UE-277: time every command.
        if self.macro_recorder.is_recording() && !self.macro_playing {
            self.macro_recorder
                .record(crate::core::registry::command_id(cmd));
        }
        let t0 = std::time::Instant::now();
        self.run_inner(cmd);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.perf.record(crate::core::registry::command_id(cmd), ms);
    }

    // ---- UE round 20 (UE-381..UE-400): AI improvements only ----

    pub(in crate::app) fn open_ai_lines(&mut self, title: &str, subtitle: &str, lines: Vec<String>) {
        let mut rows = vec![(title.to_string(), subtitle.to_string(), String::new())];
        for line in lines {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    pub(in crate::app) fn working_tree_proof(&self) -> crate::core::research::PatchProof {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut proof = crate::core::research::PatchProof {
            requirement: "working-tree change".into(),
            files_changed: changed,
            ..Default::default()
        };
        proof
            .results
            .push(crate::core::research::VerificationResult {
                kind: crate::core::research::VerificationKind::StaticAnalysis,
                passed: diagnostics == 0,
                detail: format!("{diagnostics} diagnostic(s) on active file"),
            });
        proof
    }

    // ---- UE round 21: AI improvements only (UE-401..UE-420) ----
    pub(in crate::app) fn root_file_names(&self) -> Vec<String> {
        std::fs::read_dir(&self.explorer.root)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(in crate::app) fn edit_ledger_store(&mut self) -> &mut crate::core::edit_transactions::Ledger {
        if self.edit_ledger.is_none() {
            let path = self.explorer.root.join(".term-ed/edit-transactions.json");
            let mut ledger = crate::core::edit_transactions::Ledger::load(&path);
            if let Some(quarantine) = ledger.take_last_quarantine() {
                self.toast(
                    format!(
                        "Corrupt edit ledger quarantined to {}",
                        quarantine.display()
                    ),
                    ToastKind::Error,
                );
            }
            self.edit_ledger = Some(ledger);
        }
        self.edit_ledger.as_mut().expect("ledger just loaded")
    }

    pub(in crate::app) fn load_coverage(&mut self) -> bool {
        if self.coverage_report.is_some() {
            return true;
        }
        let root = self.explorer.root.clone();
        for rel in [
            "lcov.info",
            "coverage/lcov.info",
            "coverage.xml",
            "cobertura.xml",
            "coverage/cobertura.xml",
            "target/llvm-cov/lcov.info",
        ] {
            let path = root.join(rel);
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(report) = crate::core::coverage::parse_coverage(&text)
            {
                self.coverage_report = Some(report);
                return true;
            }
        }
        self.toast(
            "No coverage file found (lcov.info / cobertura.xml in workspace)",
            ToastKind::Info,
        );
        false
    }

    pub(in crate::app) fn coverage_list(&mut self) {
        self.coverage_report = None;
        if !self.load_coverage() {
            return;
        }
        let Some(report) = &self.coverage_report else {
            return;
        };
        let mut rows = vec![(
            format!("◉ Coverage {}", report.summary().summary_line()),
            "worst files first; Enter opens".to_string(),
            String::new(),
        )];
        for row in report.render_rows(crate::core::coverage::CoverageSort::WorstFirst) {
            rows.push((
                format!(
                    "{:5.1}%  {}  ({}/{})",
                    row.line_percent, row.path, row.lines_hit, row.lines_found
                ),
                if row.uncovered.is_empty() {
                    "fully covered".to_string()
                } else {
                    format!("uncovered: {}", row.uncovered)
                },
                row.path.clone(),
            ));
        }
        self.open_list(ListKind::Coverage, rows);
    }

    pub(in crate::app) fn coverage_uncovered(&mut self) {
        if !self.load_coverage() {
            return;
        }
        let rel = self.rel_current_file().unwrap_or_default();
        let Some(report) = &self.coverage_report else {
            return;
        };
        let Some(file) = report.file(&rel).or_else(|| report.file_by_suffix(&rel)) else {
            self.toast(format!("No coverage data for {rel}"), ToastKind::Info);
            return;
        };
        let mut rows = vec![(
            format!("◉ {} — {:.1}% lines", rel, file.line_percent()),
            "Enter jumps to the uncovered range".to_string(),
            String::new(),
        )];
        for range in file.uncovered_ranges() {
            rows.push((
                format!("uncovered {range}"),
                format!("{} line(s)", range.len()),
                range.start.to_string(),
            ));
        }
        for func in file.uncovered_functions() {
            rows.push((
                format!("uncovered function {}", func.name),
                format!("line {}", func.start_line.unwrap_or(0)),
                func.start_line.unwrap_or(0).to_string(),
            ));
        }
        self.open_list(ListKind::Coverage, rows);
    }

    // ---- UE round 14 helpers (UE-261..UE-280) ----

    pub(in crate::app) fn open_list(&mut self, kind: ListKind, rows: Vec<(String, String, String)>) {
        self.list_kind = kind;
        self.list_rows = rows;
        self.open_palette(PaletteMode::List);
    }

    pub(in crate::app) fn prompt_edit(
        &mut self,
        title: &str,
        hint: &str,
        value: &str,
        target: crate::management::EditTarget,
    ) {
        self.management.edit = Some(crate::management::Edit {
            title: title.to_string(),
            hint: hint.to_string(),
            value: value.to_string(),
            secret: false,
            target,
        });
        self.open_palette(PaletteMode::Input);
    }

    pub(in crate::app) fn rel_current_file(&self) -> Option<String> {
        let path = self.editor()?.doc.path.clone()?;
        Some(crate::search::relative(&self.explorer.root, &path))
    }

    pub(in crate::app) fn play_macro(&mut self, steps: &[String]) {
        if steps.is_empty() {
            self.toast("No macro recorded yet", ToastKind::Info);
            return;
        }
        if self.macro_playing {
            self.toast("A macro is already playing", ToastKind::Info);
            return;
        }
        self.macro_playing = true;
        let mut ran = 0usize;
        for id in steps {
            // UE-294: typed-text steps insert; arg steps dispatch the
            // command (argument recorded for display/audit).
            if let Some(text) = crate::core::macros::decode_text_step(id) {
                if let Some(e) = self.editors.get_mut(self.active) {
                    e.insert_text(&text);
                    ran += 1;
                }
            } else if let Some((cmd_id, _arg)) = crate::core::macros::decode_arg_step(id) {
                if let Some(entry) = crate::core::registry::by_id(&cmd_id) {
                    self.run(entry.cmd);
                    ran += 1;
                }
            } else if let Some(entry) = crate::core::registry::by_id(id) {
                self.run(entry.cmd);
                ran += 1;
            }
        }
        self.macro_playing = false;
        self.toast(
            format!("Macro played: {ran}/{} step(s)", steps.len()),
            ToastKind::Success,
        );
    }

    pub(in crate::app) fn macro_list(&mut self, delete: bool) {
        if self.macro_store.macros.is_empty() {
            self.toast(
                "No named macros — record one, then Macro: Save Last Recording As",
                ToastKind::Info,
            );
            return;
        }
        let rows = self
            .macro_store
            .macros
            .iter()
            .map(|m| {
                (
                    m.name.clone(),
                    format!(
                        "{} step(s) — Enter {}",
                        m.steps.len(),
                        if delete { "deletes" } else { "plays" }
                    ),
                    m.name.clone(),
                )
            })
            .collect();
        self.open_list(
            if delete {
                ListKind::MacroDelete
            } else {
                ListKind::Macros
            },
            rows,
        );
    }

    /// UE-342: install an index built on the job thread.
    pub(in crate::app) fn install_built_index(&mut self, text: &str) {
        self.index_building = false;
        // UE-270/342: v2 payload carries entries + stamps (legacy
        // payloads still parse with empty stamps).
        self.workspace_index =
            crate::core::workspace_index::WorkspaceIndex::deserialize_job_payload(text);
        self.toast("Workspace index ready", ToastKind::Success);
    }

    pub(in crate::app) fn test_results_summary(&mut self) {
        let Some(t) = self.terminals.last() else {
            self.toast("Run tests in the terminal first", ToastKind::Info);
            return;
        };
        let text = t.lines.join("\n");
        let cargo = crate::core::test_explorer::parse_cargo_output(&text);
        let pytest = crate::core::test_explorer::parse_pytest_output(&text);
        let best = if cargo.passed + cargo.failed >= pytest.passed + pytest.failed {
            cargo
        } else {
            pytest
        };
        if best.passed + best.failed + best.ignored == 0 {
            self.toast(
                "No test results found in the terminal scrollback",
                ToastKind::Info,
            );
        } else {
            self.toast(best.summary(), ToastKind::Info);
        }
    }

    pub(in crate::app) fn perf_report(&mut self) {
        let rows: Vec<(String, String, String)> = self
            .perf
            .slowest(50)
            .iter()
            .map(|s| (s.line(), String::new(), String::new()))
            .collect();
        if rows.is_empty() {
            self.toast("No performance samples yet", ToastKind::Info);
            return;
        }
        let mut all = vec![(
            format!(
                "⏱ {} sample(s), slowest commands first (ms)",
                self.perf.total_samples()
            ),
            String::new(),
            String::new(),
        )];
        all.extend(rows);
        self.open_list(ListKind::Perf, all);
    }

    pub(in crate::app) fn edit_command(&mut self, cmd: Command) {
        use Command::*;
        if self.editors.is_empty() {
            return;
        }
        // Keep the active index valid even after external tab/plugin updates.
        self.active = self.active.min(self.editors.len() - 1);
        if cmd == Paste {
            let text = self.clipboard.get();
            let text = crate::clipboard::paste_text(&text);
            self.paste_into_editor(&text, self.clipboard.whole_line);
            return;
        }
        // Clipboard on a box selection works per line.
        if self.editors[self.active].block.is_some() {
            match cmd {
                Copy | Cut => {
                    let e = &mut self.editors[self.active];
                    let text = e.box_text();
                    if cmd == Cut && !e.block.is_some_and(|b| b.is_carets()) {
                        e.box_delete();
                    }
                    self.clipboard.set(text, false);
                    return;
                }
                Undo | Redo => {}
                _ => self.editors[self.active].box_clear(),
            }
        }
        let e = &mut self.editors[self.active];
        let mut clip = None;
        match cmd {
            Undo => e.undo(),
            Redo => e.redo(),
            Cut => clip = Some(e.cut()),
            Copy => clip = Some(e.copy()),
            SelectAll => e.select_all(),
            SelectLine => e.select_line(),
            SelectNextOccurrence => {
                e.select_next_occurrence();
            }
            ToggleComment => e.toggle_comment(),
            Indent => e.indent_lines(true),
            Outdent => e.indent_lines(false),
            MoveLineUp => e.move_lines(false),
            MoveLineDown => e.move_lines(true),
            DuplicateLineDown => e.duplicate_lines(true),
            DuplicateLineUp => e.duplicate_lines(false),
            DeleteLine => e.delete_lines(),
            InsertLineBelow => e.insert_line(true),
            InsertLineAbove => e.insert_line(false),
            _ => {}
        }
        e.scroll_into_view();
        if let Some((text, whole)) = clip {
            if self.mods.select_mode() {
                self.mods.shift = Latch::Off;
            }
            self.clipboard.set(text, whole);
        }
        // Code intelligence runs after the editor borrow ends: each of these
        // opens a palette or replaces the document.
        match cmd {
            ContextMenu => self.open_context_menu(),
            GotoDefinition => self.goto_definition(),
            FindReferences => self.find_references(false),
            InspectSymbol => self.inspect_symbol(),
            RenameSymbol => self.rename_symbol(),
            ExtractBlock => self.extract_block(),
            SortLines => self.transform_lines(false),
            DedupeLines => self.transform_lines(true),
            CopySymbolPath => self.copy_symbol_path(),
            FindRelated => self.find_related(),
            ReviewCode => self.review_project(),
            ReopenClosedTab
            | SetupCheck
            | ModelManager
            | Completion
            | Hover
            | SignatureHelp
            | CodeActions
            | FormatDocument
            | DocumentSymbols
            | WorkspaceSymbols
            | Problems
            | NextDiagnostic
            | PrevDiagnostic
            | GotoTypeDefinition
            | GotoImplementation
            | IntentCompiler
            | CounterfactualBranching
            | ProofCarryingEdits
            | SemanticTimeMachine
            | LivingSpecification
            | AdversarialTwin
            | CostLatencyOracle
            | MemoryPalace
            | SkillForge
            | WholeRepoRefactor
            | BugOracle
            | TestSynthesizer
            | DependencySurgeon
            | PerformanceProphet
            | NaturalLanguageDebugger
            | ArchitectureCartographer
            | GhostTelepathy
            | MeetingToCode
            | SelfHealingBuild
            | SovereigntyDashboard => self.run(cmd),
            _ => {}
        }
    }

    /// Semantic search over the open buffers and the project.
    ///
    /// Embeddings need a model, so this degrades honestly: without one it says
    /// how to get it and offers the text search instead of returning nothing.
    /// Unsaved-buffer contents by path: exactly one rope materialization
    /// per open buffer, shared by the project-wide search/code commands.
    pub(in crate::app) fn buffer_overrides(&self) -> Vec<(PathBuf, String)> {
        self.editors
            .iter()
            .filter_map(|e| e.doc.path.clone().map(|p| (p, e.doc.rope.to_string())))
            .collect()
    }

    /// Analyse the project for obvious problems and show what it found. Every
    /// suggestion is a proposal: nothing is written.
    pub(in crate::app) fn review_project(&mut self) {
        let root = self.explorer.root.clone();
        let files: Vec<PathBuf> = self
            .cached_project_files(5000)
            .iter()
            .map(|rel| root.join(rel))
            .collect();
        let report = crate::autofix::limit(
            crate::autofix::analyze_files(&files, self.autofix.max_file_bytes),
            self.autofix.max_proposals,
        );
        let summary = report.summary();
        if report.is_empty() {
            self.toast(summary, ToastKind::Success);
            return;
        }
        let mut items = Vec::new();
        let mut hints = Vec::new();
        let mut locations = Vec::new();
        for proposal in report.at_least(crate::autofix::Confidence::Low) {
            let rel = crate::search::relative(&self.explorer.root, &proposal.path);
            items.push(format!(
                "{} · {}:{}  {}",
                proposal.confidence.label().to_uppercase(),
                rel,
                proposal.line + 1,
                proposal.summary
            ));
            let applies = if self.autofix.may_apply_unattended(proposal) {
                "auto-applied on accept"
            } else {
                "needs your approval"
            };
            hints.push(format!("{} · {applies}", proposal.kind.label()));
            locations.push(crate::code_intel::Location {
                path: proposal.path.clone(),
                line: proposal.line,
                col: 0,
                preview: proposal.summary.clone(),
                definition: false,
            });
        }
        self.management.locations = locations;
        self.management.review = report;
        self.palette = Some(Palette {
            mode: PaletteMode::Review,
            items,
            hints,
            filtered: (0..self.management.locations.len())
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            ..Palette::default()
        });
        self.focus = Focus::Palette;
        self.toast(summary, ToastKind::Info);
    }

    // ================================================= invented AI menus
    // UE-201..UE-220: menu entries invented on the fly from the current
    // context (core::ai_menu). Generation is local heuristics, so menus
    // open instantly; selecting an entry runs its composed prompt through
    // the existing agent and its permission flow — never auto-applies.

    /// UE-219: never invent entries (or prompt excerpts) for secret-bearing
    /// files: credentials, .env, keys, seed phrases.
    pub(in crate::app) fn ai_menu_path_is_secret(path: &Path) -> bool {
        if crate::credentials::is_private_path(path) {
            return true;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        name == ".env"
            || name.starts_with(".env.")
            || name.starts_with("id_rsa")
            || name.starts_with("id_ed25519")
            || name.contains("credential")
            || name.contains("secret")
            || name.contains("seed")
            || name.ends_with(".pem")
            || name.ends_with(".key")
            || name.ends_with(".p12")
            || name.ends_with(".pfx")
    }

    /// Invented entries for the active editor context (UE-203).
    pub fn invented_ai_entries(
        &self,
        origin: crate::core::ai_menu::MenuOrigin,
    ) -> Vec<crate::core::ai_menu::InventedEntry> {
        match self.ai_menu_context(origin) {
            // UE-225 per-origin cap, UE-226 pick-history ranking.
            Some(ctx) => crate::core::ai_menu::generate_ranked(
                &ctx,
                crate::core::ai_menu::origin_cap(
                    origin,
                    usize::from(self.preferences.editor.ai_menu_cap),
                ),
                &self.ai_pick_history,
            ),
            None => Vec::new(),
        }
    }

    /// Sort or dedupe the selected lines (or the whole buffer).

    // ============================================================ UE round
    // Ultra-modern round UE-01..UE-20: shared-core features, reachable
    // from both surfaces through the command registry / palette.

    pub fn is_pinned(&self, doc_id: u64) -> bool {
        self.pinned_tabs.contains(&doc_id)
    }

    pub(in crate::app) fn record_nav(&mut self) {
        let Some(e) = self.editor() else { return };
        let Some(path) = e.doc.path.clone() else {
            return;
        };
        let (line, col) = e.cursor();
        if self.nav_history.last() == Some(&(path.clone(), line, col)) {
            return;
        }
        // A fresh jump truncates any forward history (browser semantics).
        if let Some(i) = self.nav_index {
            self.nav_history.truncate(i + 1);
        }
        self.nav_history.push((path, line, col));
        if self.nav_history.len() > 100 {
            self.nav_history.remove(0);
        }
        self.nav_index = Some(self.nav_history.len() - 1);
    }

    pub(in crate::app) fn jump_nav(&mut self, forward: bool) {
        let Some(i) = self.nav_index else {
            self.toast("No navigation history yet", ToastKind::Info);
            return;
        };
        // First jump-back records where we are so forward can return.
        if !forward && i + 1 == self.nav_history.len() {
            let cur = self.editor().and_then(|e| {
                e.doc.path.clone().map(|p| {
                    let (l, c) = e.cursor();
                    (p, l, c)
                })
            });
            if let Some(cur) = cur
                && self.nav_history.last() != Some(&cur)
            {
                self.nav_history.push(cur);
            }
        }
        let target = if forward {
            if i + 1 >= self.nav_history.len() {
                self.toast("Nothing to jump forward to", ToastKind::Info);
                return;
            }
            i + 1
        } else {
            if i == 0 {
                self.toast("Nothing to jump back to", ToastKind::Info);
                return;
            }
            i - 1
        };
        let (path, line, col) = self.nav_history[target].clone();
        self.nav_index = Some(target);
        self.open_file(&path);
        if let Some(e) = self.editor_mut() {
            let at = e.doc.idx(line, col);
            e.sel = Selection::caret(at);
            e.center_on_cursor();
            e.scroll_into_view();
        }
        self.focus = Focus::Editor;
    }

    pub(in crate::app) fn toggle_zen(&mut self) {
        if let Some((sidebar, agent, toolbar)) = self.zen_restore.take() {
            self.show_sidebar = sidebar;
            self.show_agent = agent;
            self.settings.toolbar = toolbar;
            self.toast("Zen mode off", ToastKind::Info);
        } else {
            self.zen_restore = Some((self.show_sidebar, self.show_agent, self.settings.toolbar));
            self.show_sidebar = false;
            self.show_agent = false;
            self.agent_expanded = false;
            self.settings.toolbar = Some(false);
            if self.focus != Focus::Editor && !self.editors.is_empty() {
                self.focus = Focus::Editor;
            }
            self.toast("Zen mode on — run again to restore panels", ToastKind::Info);
        }
    }

    /// UE-166: cycle rust-analyzer check clippy -> check -> none.
    pub(in crate::app) fn cycle_rust_check(&mut self) {
        let next = match self.preferences.intellisense.rust_check.as_str() {
            "clippy" => "check",
            "check" => "none",
            _ => "clippy",
        };
        self.preferences.intellisense.rust_check = next.to_owned();
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(format!("rust-analyzer check: {next}"), ToastKind::Info),
            Err(e) => self.toast(
                format!("rust-analyzer check: {next} (not saved: {e:#})"),
                ToastKind::Error,
            ),
        }
    }

    pub(crate) fn refilter(&mut self) {
        let Some(p) = &mut self.palette else { return };
        let paths = p.mode == PaletteMode::Files;
        let already_ranked = p
            .ranked_query
            .as_ref()
            .is_some_and(|(q, rp, n)| *rp == paths && *n == p.items.len() && *q == p.input);
        if !already_ranked {
            // Appending to the query can only narrow the match set:
            // nucleo scores each item independently of the others, and a
            // match for an extended query is always a match for its
            // prefix. So when the input grew purely by appending, re-rank
            // just the previous full match set — fed in original index
            // order, which keeps the stable sort's tie order identical
            // to a full rank. Anything else re-ranks everything.
            let appends = p.ranked_query.as_ref().is_some_and(|(q, rp, n)| {
                *rp == paths
                    && *n == p.items.len()
                    && p.input.len() > q.len()
                    && p.input.starts_with(q.as_str())
            });
            let mut full = if appends {
                let mut all = std::mem::take(&mut p.filtered);
                all.append(&mut p.ranked_tail);
                let mut idx: Vec<usize> = all.iter().map(|s| s.index).collect();
                idx.sort_unstable();
                let subset: Vec<&String> = idx.iter().map(|&i| &p.items[i]).collect();
                fuzzy::rank(&p.input, &subset, paths)
                    .into_iter()
                    .map(|mut s| {
                        s.index = idx[s.index];
                        s
                    })
                    .collect()
            } else {
                fuzzy::rank(&p.input, &p.items, paths)
            };
            // UE-341: shared registry ranking (slug+title+category
            // subsequence score) re-orders command rows; invented AI
            // and plugin rows keep their fuzzy position relative to
            // each other via a large rank offset. One ranking source
            // for both palettes (desktop renders this same palette).
            if p.mode == PaletteMode::Commands && !p.input.trim().is_empty() {
                let ranked = crate::core::registry::search(&p.input);
                let rank_of: std::collections::HashMap<&str, usize> =
                    ranked.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
                let cmd_order = p.cmd_order.clone();
                let key = |scored: &fuzzy::Scored| -> usize {
                    cmd_order
                        .get(scored.index)
                        .and_then(|&ci| COMMANDS.get(ci))
                        .and_then(|info| {
                            rank_of
                                .get(crate::core::registry::command_id(info.cmd))
                                .copied()
                        })
                        .unwrap_or(usize::MAX / 2 + scored.index)
                };
                full.sort_by_key(|scored| key(scored));
                if full.len() > 500 {
                    p.ranked_tail = full.split_off(500);
                } else {
                    p.ranked_tail = Vec::new();
                }
            }
            if p.mode != PaletteMode::Commands || p.input.trim().is_empty() {
                if full.len() > 500 {
                    p.ranked_tail = full.split_off(500);
                } else {
                    p.ranked_tail = Vec::new();
                }
            }
            p.filtered = full;
            // Focus filters (domain/category/recent/bound/invented/
            // effect) AND with the fuzzy query. Applied over the
            // combined visible+tail set so filtered-out rows never
            // crowd passing rows out of the visible 500.
            if !p.filters.is_empty() && p.rows_meta.len() == p.items.len() {
                let mut all = std::mem::take(&mut p.filtered);
                all.append(&mut p.ranked_tail);
                let filters = p.filters.clone();
                let meta = &p.rows_meta;
                all.retain(|s| meta.get(s.index).is_some_and(|m| filters.matches(m)));
                if all.len() > 500 {
                    p.ranked_tail = all.split_off(500);
                } else {
                    p.ranked_tail = Vec::new();
                }
                p.filtered = all;
            }
            p.ranked_query = Some((p.input.clone(), paths, p.items.len()));
        }
        p.selected = 0;
        p.scroll = 0;
        if p.mode == PaletteMode::GotoLine
            && let (Ok(n), Some(e)) = (
                p.input
                    .trim()
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .parse::<usize>(),
                self.editors.get_mut(self.active),
            )
        {
            // Live preview, like VS's Go To Line.
            e.goto_line(n.saturating_sub(1));
        }
    }

    /// Line-by-line find scan for patterns that cannot match across a
    /// newline (see find_pattern_line_safe): walks the rope's chunks
    /// once, carrying a running char offset, so there is no whole-rope
    /// String and no per-match byte_to_char. The 100,000-item budget
    /// counts find_iter items exactly as the whole-text scan's
    /// `take(100_000)` does, including empty matches; a `$` match at the
    /// position right after a line's '\n' is a slice artifact (the
    /// whole-text scan has no match there — that is the next line's
    /// start) and is neither counted nor pushed.
    pub(in crate::app) fn scan_find_matches(matches: &mut Vec<(usize, usize)>, rope: &ropey::Rope, re: &Regex) {
        fn scan_line(
            matches: &mut Vec<(usize, usize)>,
            line: &str,
            char_base: usize,
            is_final: bool,
            re: &Regex,
            budget: &mut usize,
        ) -> bool {
            let mut counted_to = 0usize; // byte offset already char-counted
            let mut char_at = 0usize; // char offset of counted_to in the line
            for m in re.find_iter(line) {
                if m.start() == line.len() && !is_final {
                    continue; // slice-boundary artifact, see above
                }
                if *budget == 0 {
                    return false;
                }
                *budget -= 1;
                if m.start() == m.end() {
                    continue;
                }
                char_at += line[counted_to..m.start()].chars().count();
                let start = char_at;
                char_at += line[m.start()..m.end()].chars().count();
                counted_to = m.end();
                matches.push((char_base + start, char_base + char_at));
            }
            true
        }

        let total_bytes = rope.len_bytes();
        let mut budget = 100_000usize;
        let mut line = String::new();
        let mut char_base = 0usize;
        let mut byte_base = 0usize;
        'chunks: for chunk in rope.chunks() {
            let mut rest = chunk;
            while let Some(pos) = rest.find('\n') {
                line.push_str(&rest[..=pos]);
                let is_final = byte_base + line.len() == total_bytes;
                if !scan_line(matches, &line, char_base, is_final, re, &mut budget) {
                    break 'chunks;
                }
                char_base += line.chars().count();
                byte_base += line.len();
                line.clear();
                rest = &rest[pos + 1..];
            }
            line.push_str(rest);
        }
        if budget > 0 && !line.is_empty() {
            scan_line(matches, &line, char_base, true, re, &mut budget);
        }
    }

    // ================================================================ agent

    /// Drain agent messages and act on them. Returns true if anything changed.
    pub fn pump_agent(&mut self) -> bool {
        // UE-324: host-side busyness is not agent progress; Overwatch's
        // root deadline + waiting exemptions own this case. (Previously
        // host_progress() here masked real stalls every frame.)
        let (events, changed) = self.agent.poll();
        for event in events {
            self.process_agent_event(Source::Main, event);
        }
        self.pump_automation() || changed
    }

    pub(in crate::app) fn answer_permission(&mut self, entry: usize, option: Option<&str>) {
        self.agent.choose(entry, option);
        // UE-324: only an explicit "never" card persists forever;
        // "always" means always-allow for this session (the agent
        // enforces that itself) and must not silently become a
        // permanent saved policy.
        let never = matches!(option, Some("never"))
            && self.agent.spec.as_ref().is_some_and(|s| s.builtin)
            && self.agent.entries.get(entry).is_some_and(|e| {
                matches!(e, agent::Entry::Permission(p)
                    if p.options.iter().any(|(id, _, _)| matches!(id.as_str(), "never" | "always")))
            });
        if never && self.preferences.agent.commands != crate::config::CommandPolicy::Allow {
            self.persist_never_ask();
        }
    }

    /// Ludicrous AI feature entry (L-01..L-20): prompt when the
    /// feature needs input, otherwise run its bounded core now and
    /// show the report as an info list.
    pub(crate) fn ludicrous(&mut self, id: &str) {
        let Some(feature) = crate::ludicrous::by_id(id) else {
            return;
        };
        if !self.preferences.ludicrous.allows(id) {
            self.toast(
                format!(
                    "{} {} is disabled in Settings (ludicrous)",
                    feature.id, feature.name
                ),
                ToastKind::Info,
            );
            return;
        }
        // UE-106: ghost completions (L-17) honour their own preference,
        // which lives in LudicrousConfig, not the IntelliSense struct.
        if id == "L-17" && !self.preferences.ludicrous.ghost_completions {
            self.toast(
                "Ghost completions are off (AI: Toggle Ghost Completions)",
                ToastKind::Info,
            );
            return;
        }
        if feature.prompt.is_empty() {
            self.ludicrous_run(id, "");
            return;
        }
        self.management.edit = Some(crate::management::Edit {
            title: format!("{} {}", feature.id, feature.name),
            hint: feature.prompt.to_string(),
            value: String::new(),
            secret: false,
            target: crate::management::EditTarget::Ludicrous(id.to_string()),
        });
        self.open_palette(PaletteMode::Input);
    }

    pub(crate) fn ludicrous_run(&mut self, id: &str, input: &str) {
        let root = self.explorer.root.clone();
        let active = self.editor().and_then(|e| {
            e.doc.path.clone().map(|path| {
                let text: String = e.doc.rope.to_string().chars().take(256 * 1024).collect();
                (path, text)
            })
        });
        let rows = crate::ludicrous::run(
            id,
            &root,
            input,
            active.as_ref().map(|(p, t)| (p.as_path(), t.as_str())),
            self.preferences.ludicrous.sovereignty_log,
        );
        let title = crate::ludicrous::by_id(id)
            .map(|f| format!("{} {}", f.id, f.name))
            .unwrap_or_else(|| "Ludicrous AI".into());
        self.open_info_list(&title, rows);
        self.focus = Focus::Palette;
    }

    /// Installed local models with sizes; Enter opens the folder row's
    /// settings via the agent configuration.
    pub(crate) fn model_manager(&mut self) {
        let mut rows: Vec<(String, String)> = Vec::new();
        let cache = crate::config::config_dir().join("models");
        let mut entries: Vec<(String, u64)> = Vec::new();
        if let Ok(read) = std::fs::read_dir(&cache) {
            for entry in read.flatten() {
                let size = dir_size(&entry.path(), 3);
                entries.push((entry.file_name().to_string_lossy().into_owned(), size));
            }
        }
        entries.sort();
        if entries.is_empty() {
            rows.push((
                format!("No downloaded models in {}", cache.display()),
                "Models download on first use; chat/embedding/draft/rerank are chosen in AI agent configuration".into(),
            ));
        }
        for (name, size) in entries {
            rows.push((
                format!("{name} — {:.1} MiB", size as f64 / 1_048_576.0),
                "Delete the folder to remove; switch models in AI agent configuration".into(),
            ));
        }
        rows.push((
            format!("Chat model: {}", self.preferences.agent.model),
            "Empty = first model the local server loads".into(),
        ));
        rows.push((
            format!(
                "Embedding model: {}",
                self.preferences.agent.embedding_model
            ),
            "Empty = default BGE model".into(),
        ));
        self.open_info_list("Model Manager", rows);
    }

    pub(in crate::app) fn open_info_list(&mut self, _title: &str, rows: Vec<(String, String)>) {
        let (items, hints): (Vec<String>, Vec<String>) = rows.into_iter().unzip();
        self.palette = Some(Palette {
            mode: PaletteMode::LspList,
            input: String::new(),
            cursor: 0,
            input_selected: false,
            filtered: (0..items.len())
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            items,
            hints,
            ranked_query: None,
            ranked_tail: Vec::new(),
            selected: 0,
            scroll: 0,
            restore_theme: None,
            plugin_cmds: Vec::new(),
            cmd_order: Vec::new(),
            ai_entries: Vec::new(),
            ai_rows: Vec::new(),
            rows_meta: Vec::new(),
            filters: crate::core::palette_info::PaletteFilters::default(),
        });
        self.lsp.list_actions = vec![crate::intellisense::ListAction::None; 256];
    }

    pub(in crate::app) fn conflict_resolution_list(&mut self, rel: &str, index: usize) {
        self.conflict_target = Some((rel.to_string(), index));
        let rows = [
            ("Accept Ours", "ours"),
            ("Accept Theirs", "theirs"),
            ("Accept Both (ours then theirs)", "both"),
            ("Accept Base (diff3)", "base"),
        ]
        .iter()
        .map(|(label, key)| (label.to_string(), String::new(), key.to_string()))
        .collect();
        self.open_list(ListKind::ConflictResolve, rows);
    }

    // ---- UE-287/292: index, references, rename ----

    pub(in crate::app) fn index_refresh(&mut self) {
        let files = self.cached_project_files(20_000).to_vec();
        let root = self.explorer.root.clone();
        if self.workspace_index.is_none() {
            self.workspace_index = Some(crate::core::workspace_index::WorkspaceIndex::build(
                &root, &files,
            ));
            if let Some(ix) = &self.workspace_index {
                self.toast(ix.summary(), ToastKind::Success);
            }
            return;
        }
        let refreshed = self.workspace_index.as_mut().map(|ix| {
            let report = ix.refresh_incremental(&root, &files);
            format!("{} — {}", report.summary(), ix.summary())
        });
        if let Some(message) = refreshed {
            self.toast(message, ToastKind::Success);
        }
    }

    pub(in crate::app) fn indexed_references(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        self.ensure_workspace_index();
        let root = self.explorer.root.clone();
        let Some(ix) = &self.workspace_index else {
            return;
        };
        let refs = ix.references(&root, &word.text, 2000);
        if refs.is_empty() {
            self.toast(
                format!("No indexed references to {}", word.text),
                ToastKind::Info,
            );
            return;
        }
        let rows = refs
            .iter()
            .map(|r| {
                (
                    format!(
                        "{} {}:{}:{}  {}",
                        if r.is_definition { "◆ def" } else { "· ref" },
                        r.path,
                        r.line + 1,
                        r.col + 1,
                        r.text
                    ),
                    String::new(),
                    format!("{}\t{}", r.path, r.line),
                )
            })
            .collect();
        self.open_list(ListKind::References, rows);
    }

    pub(crate) fn workspace_rename_preview(&mut self, old: &str, new: &str) {
        self.ensure_workspace_index();
        let root = self.explorer.root.clone();
        let Some(ix) = &self.workspace_index else {
            return;
        };
        match crate::core::workspace_index::plan_rename(ix, &root, old, new.trim()) {
            Ok(plans) if plans.is_empty() => self.toast(
                format!("No occurrences of {old} in indexed files"),
                ToastKind::Info,
            ),
            Ok(plans) => {
                let total: usize = plans.iter().map(|p| p.occurrences).sum();
                let mut rows = vec![(
                    format!(
                        "✎ Rename {old} → {} : {total} occurrence(s) in {} file(s) — Enter here applies",
                        new.trim(),
                        plans.len()
                    ),
                    "Nothing written yet".into(),
                    "apply".into(),
                )];
                for plan in &plans {
                    rows.push((
                        format!("{} — {} occurrence(s)", plan.path, plan.occurrences),
                        String::new(),
                        String::new(),
                    ));
                    for (line, preview) in &plan.previews {
                        rows.push((
                            format!("    {}:{}  {preview}", plan.path, line + 1),
                            String::new(),
                            String::new(),
                        ));
                    }
                }
                self.rename_plan = Some((old.to_string(), new.trim().to_string(), plans));
                self.open_list(ListKind::RenamePlan, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    // ---- UE-288: structured tests ----

    pub(in crate::app) fn workspace_framework(&self) -> &'static str {
        let root = &self.explorer.root;
        if root.join("Cargo.toml").exists() {
            "cargo"
        } else if root.join("go.mod").exists() {
            "go"
        } else if root.join("package.json").exists() {
            "jest"
        } else {
            "pytest"
        }
    }

    pub(in crate::app) fn test_run_structured(&mut self) {
        let framework = self.workspace_framework();
        self.test_framework = framework.to_string();
        let argv = match framework {
            "cargo" => vec!["cargo".into(), "test".into()],
            "go" => vec!["go".into(), "test".into(), "./...".into(), "-v".into()],
            "jest" => vec!["npx".into(), "jest".into(), "--verbose".into()],
            _ => vec!["python3".into(), "-m".into(), "pytest".into(), "-v".into()],
        };
        self.run_argv_in_terminal(&argv);
        self.toast(
            "Tests running — Test: Results Status parses per-test results",
            ToastKind::Info,
        );
    }

    pub(in crate::app) fn refresh_test_results(&mut self) -> bool {
        let Some(t) = self.terminals.last() else {
            return false;
        };
        let text = t.lines.join("\n");
        let framework = if self.test_framework.is_empty() {
            self.workspace_framework().to_string()
        } else {
            self.test_framework.clone()
        };
        let results = crate::core::test_explorer::parse_results(&framework, &text);
        if results.is_empty() {
            return false;
        }
        self.test_results = results;
        true
    }

    pub(in crate::app) fn test_status_list(&mut self) {
        if !self.refresh_test_results() && self.test_results.is_empty() {
            self.toast(
                "No structured test results yet — run tests first",
                ToastKind::Info,
            );
            return;
        }
        let passed = self
            .test_results
            .iter()
            .filter(|r| r.status == crate::core::test_explorer::TestStatus::Passed)
            .count();
        let failed = self
            .test_results
            .iter()
            .filter(|r| r.status == crate::core::test_explorer::TestStatus::Failed)
            .count();
        let mut rows = vec![(
            format!(
                "🧪 {passed} passed, {failed} failed ({} total)",
                self.test_results.len()
            ),
            "Enter on a failure copies its detail".into(),
            String::new(),
        )];
        for r in &self.test_results {
            rows.push((
                format!("{} {}", r.status.glyph(), r.name),
                r.detail.clone(),
                r.name.clone(),
            ));
        }
        self.open_list(ListKind::TestStatus, rows);
    }

    pub(in crate::app) fn test_rerun_failed(&mut self) {
        self.refresh_test_results();
        let framework = if self.test_framework.is_empty() {
            self.workspace_framework().to_string()
        } else {
            self.test_framework.clone()
        };
        let argv = crate::core::test_explorer::rerun_failed_argv(&framework, &self.test_results);
        if argv.is_empty() {
            self.toast("No failed tests to rerun", ToastKind::Info);
            return;
        }
        self.run_argv_in_terminal(&argv);
    }

    // ---- UE-289: tasks ----

    pub(in crate::app) fn all_tasks(&self) -> Vec<crate::core::tasks::Task> {
        let root = &self.explorer.root;
        let mut tasks = crate::core::tasks::discover_all(root);
        for builtin in crate::core::tasks::builtin_tasks(root) {
            if !tasks.iter().any(|t| t.label == builtin.label) {
                tasks.push(builtin);
            }
        }
        tasks
    }

    pub(in crate::app) fn task_run_list(&mut self) {
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before running tasks",
                ToastKind::Error,
            );
            return;
        }
        let tasks = self.all_tasks();
        if tasks.is_empty() {
            self.toast(
                "No tasks found (tasks.json or project markers)",
                ToastKind::Info,
            );
            return;
        }
        let rows = tasks
            .iter()
            .map(|t| {
                (
                    format!("⚙ {}", t.label),
                    format!("{} — {}", t.group, t.display()),
                    t.label.clone(),
                )
            })
            .collect();
        self.task_cache = tasks;
        self.open_list(ListKind::Tasks, rows);
    }

    pub(in crate::app) fn run_task_label(&mut self, label: &str) {
        let root = self.explorer.root.clone();
        match crate::core::tasks::resolve_order(&self.task_cache, label) {
            Ok(order) => {
                let lines: Vec<String> = order
                    .iter()
                    .map(|t| crate::core::tasks::shell_line(t, &root))
                    .collect();
                // UE-347: output channel records every task run.
                self.task_output_push(format!("▶ task '{label}'"));
                for line in &lines {
                    self.task_output_push(format!("$ {line}"));
                }
                self.run_shell_line(&lines.join(" && "));
                if let Some(t) = order.last() {
                    self.last_task_matcher = t.problem_matcher.clone();
                }
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn run_shell_line(&mut self, line: &str) {
        if self.terminals.is_empty() {
            self.new_terminal();
        }
        if let Some(t) = self.terminals.last_mut() {
            t.input = line.to_string();
            t.input_cursor = t.input.len();
            t.submit_input();
        }
        self.focus = Focus::Terminal;
    }

    pub(in crate::app) fn task_problems_list(&mut self) {
        let Some(t) = self.terminals.last() else {
            self.toast("Run a task in the terminal first", ToastKind::Info);
            return;
        };
        let text = t.lines.join("\n");
        let matcher = if self.last_task_matcher.is_empty() {
            "$rustc".to_string()
        } else {
            self.last_task_matcher.clone()
        };
        let problems = crate::core::tasks::match_problems(&matcher, &text);
        if problems.is_empty() {
            self.toast("No problems parsed from terminal output", ToastKind::Info);
            return;
        }
        let rows = problems
            .iter()
            .map(|p| {
                (
                    format!("{} {}", if p.is_error() { "✗" } else { "⚠" }, p.label()),
                    p.severity.clone(),
                    format!("{}\t{}", p.path, p.line.saturating_sub(1)),
                )
            })
            .collect();
        self.open_list(ListKind::Problems, rows);
    }

    // ---- UE-290: HTTP client ----

    pub(in crate::app) fn http_requests(&mut self) -> Vec<crate::core::http_client::HttpRequest> {
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let text = e.doc.rope.to_string();
        crate::core::http_client::parse_http_file(&text)
    }

    pub(in crate::app) fn http_run_list(&mut self, copy_curl: bool) {
        let requests = self.http_requests();
        if requests.is_empty() {
            self.toast("Open a .http file with requests first", ToastKind::Info);
            return;
        }
        let rows = requests
            .iter()
            .enumerate()
            .map(|(i, r)| {
                (
                    format!("🌐 {}", r.display_name()),
                    if copy_curl {
                        "Enter copies curl command".into()
                    } else {
                        "Enter executes".into()
                    },
                    i.to_string(),
                )
            })
            .collect();
        self.http_cache = requests;
        self.open_list(
            if copy_curl {
                ListKind::HttpCurl
            } else {
                ListKind::HttpRequests
            },
            rows,
        );
    }

    pub(in crate::app) fn http_execute(&mut self, index: usize) {
        let Some(raw_req) = self.http_cache.get(index).cloned() else {
            return;
        };
        // UE-337: selected environment actually substitutes now.
        let req = match self.http_env_resolver() {
            Some(resolver) => {
                let (resolved, missing) =
                    crate::core::http_client::apply_environment(&raw_req, &resolver);
                if !missing.is_empty() {
                    self.toast(
                        format!(
                            "HTTP env '{}' missing: {}",
                            self.http_env_name,
                            missing.join(", ")
                        ),
                        ToastKind::Error,
                    );
                }
                resolved
            }
            None => raw_req,
        };
        // UE-290: `< ./payload.json` body refs resolve (capped, honest
        // errors) instead of sending the literal ref line.
        let req = match crate::core::http_client::resolve_body_file_ref(&req, &self.explorer.root) {
            Ok(req) => req,
            Err(e) => {
                self.toast(format!("HTTP body file: {e}"), ToastKind::Error);
                return;
            }
        };
        self.toast(format!("🌐 {} …", req.display_name()), ToastKind::Info);
        match crate::core::http_client::execute(&req) {
            Ok(resp) => {
                // UE-317: record into response history for assertions/diff.
                self.http_history.push(crate::core::http_env::Response {
                    name: req.name.clone(),
                    method: req.method.clone(),
                    url: req.url.clone(),
                    status: resp.status,
                    status_text: resp.status_text.clone(),
                    headers: resp.headers.clone(),
                    body: resp.body.clone(),
                    elapsed_ms: resp.elapsed_ms as u64,
                    timestamp_ms: now_ms(),
                });
                let mut rows = vec![(resp.summary(), req.display_name(), String::new())];
                for line in resp.render().lines().take(300) {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(format!("HTTP request failed: {e}"), ToastKind::Error),
        }
    }

    // ---- UE-291/295: data table SQL / export / profile / pivot ----

    pub(crate) fn data_table_query_sql(&mut self, sql: &str) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        match crate::core::table_query::query(table, sql.trim()) {
            Ok(result) => {
                let (rows_n, cols_n) = result.shape();
                let mut rows = vec![(
                    format!("▦ Query result — {rows_n} row(s) × {cols_n} column(s)"),
                    sql.trim().to_string(),
                    String::new(),
                )];
                for line in result.render(200).lines() {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.data_table = Some(result);
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(format!("SQL error: {e}"), ToastKind::Error),
        }
    }

    pub(in crate::app) fn data_table_export_list(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let rows = ["csv", "tsv", "json", "markdown", "html"]
            .iter()
            .map(|f| {
                (
                    format!("Export as {}", f.to_uppercase()),
                    "Enter copies to clipboard".into(),
                    f.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::DataExport, rows);
    }

    pub(in crate::app) fn data_table_profile(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let rows = crate::core::table_query::profile(table)
            .iter()
            .map(|p| (p.summary(), p.inferred_type.clone(), String::new()))
            .collect();
        self.open_list(ListKind::Info, rows);
    }

    pub(crate) fn data_table_pivot_spec(&mut self, spec: &str) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        if parts.len() < 2 {
            self.toast(
                "Pivot spec: rowColumn, colColumn[, valueColumn]",
                ToastKind::Error,
            );
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        match crate::core::table_query::pivot(table, parts[0], parts[1], parts.get(2).copied()) {
            Ok(result) => {
                let mut rows = vec![(
                    format!("▦ Pivot {} × {}", parts[0], parts[1]),
                    String::new(),
                    String::new(),
                )];
                for line in result.render(200).lines() {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.data_table = Some(result);
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    // ---- UE-293: keybinding recorder ----

    pub(crate) fn keybinding_record_bind(&mut self, keys: &str, command_id: &str) {
        let command_id = command_id.trim();
        if crate::core::registry::by_id(command_id).is_none() {
            self.toast(
                format!("Unknown command id `{command_id}`"),
                ToastKind::Error,
            );
            return;
        }
        let path = self.keybindings_path();
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        let updated = crate::core::keybindings::upsert_binding_text(&existing, keys, command_id);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&path, updated) {
            Ok(()) => {
                self.keybindings_reload(false);
                self.toast(format!("Bound {keys} → {command_id}"), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Cannot write keybindings: {e}"), ToastKind::Error),
        }
    }

    // ---- UE-294: macro repeat / edit / import / export ----

    pub(crate) fn macro_repeat_n(&mut self, input: &str) {
        let Ok(n) = input.trim().parse::<usize>() else {
            self.toast("Enter a repeat count", ToastKind::Error);
            return;
        };
        let steps = crate::core::macros::repeat_plan(&self.macro_last, n);
        if steps.is_empty() {
            self.toast("Record a macro first", ToastKind::Info);
            return;
        }
        self.play_macro(&steps);
    }

    pub(in crate::app) fn macro_edit_list(&mut self) {
        if self.macro_store.macros.is_empty() {
            self.toast("No named macros to edit", ToastKind::Info);
            return;
        }
        let rows = self
            .macro_store
            .macros
            .iter()
            .map(|m| {
                (
                    format!("✎ {}", m.name),
                    format!("{} step(s)", m.steps.len()),
                    m.name.clone(),
                )
            })
            .collect();
        self.open_list(ListKind::MacroEdit, rows);
    }

    pub(in crate::app) fn macro_steps_list(&mut self, name: &str) {
        self.macro_edit_name = Some(name.to_string());
        let Some(m) = self.macro_store.get(name) else {
            return;
        };
        let mut rows = vec![(
            format!("✎ {name} — Enter deletes a step"),
            String::new(),
            String::new(),
        )];
        for (i, line) in m.step_lines().into_iter().enumerate() {
            rows.push((line, "Enter deletes".into(), i.to_string()));
        }
        self.open_list(ListKind::MacroSteps, rows);
    }

    pub(in crate::app) fn macro_export_list(&mut self) {
        if self.macro_store.macros.is_empty() {
            self.toast("No named macros to export", ToastKind::Info);
            return;
        }
        let rows = self
            .macro_store
            .names()
            .into_iter()
            .map(|n| (format!("⇪ {n}"), "Enter copies JSON".into(), n))
            .collect();
        self.open_list(ListKind::MacroExport, rows);
    }

    pub(in crate::app) fn macro_import_clipboard(&mut self) {
        let text = self.clipboard.get();
        match self.macro_store.import_json(&text) {
            Ok(name) => {
                let path = crate::config::config_dir().join("macros.txt");
                match self.macro_store.save(&path) {
                    Ok(()) => self.toast(format!("Macro `{name}` imported"), ToastKind::Success),
                    Err(e) => self.toast(
                        format!("Macro imported in memory but save failed: {e}"),
                        ToastKind::Error,
                    ),
                }
            }
            Err(e) => self.toast(format!("Macro import failed: {e}"), ToastKind::Error),
        }
    }

    // ---- UE-296: perf graph / startup ----

    pub(in crate::app) fn perf_graph(&mut self) {
        let lines = self.perf.graph_report(30, 40, 16.7);
        if lines.is_empty() {
            self.toast("No performance samples yet", ToastKind::Info);
            return;
        }
        let mut rows = vec![(
            "⏱ Command frame graph (last samples, budget 16.7ms)".into(),
            String::new(),
            String::new(),
        )];
        rows.extend(lines.into_iter().map(|l| (l, String::new(), String::new())));
        self.open_list(ListKind::Info, rows);
    }

    pub(in crate::app) fn perf_startup(&mut self) {
        let mut rows = vec![(
            format!(
                "🚀 Startup trace — {:.1}ms total",
                self.startup_trace.total_ms()
            ),
            String::new(),
            String::new(),
        )];
        rows.extend(
            self.startup_trace
                .report()
                .into_iter()
                .map(|l| (l, String::new(), String::new())),
        );
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE-297: fold to level ----

    pub(crate) fn fold_to_level(&mut self, input: &str) {
        let Ok(level) = input.trim().parse::<usize>() else {
            self.toast("Enter a fold level (1 = top level only)", ToastKind::Error);
            return;
        };
        let lines = self.doc_lines();
        let ranges = crate::core::folding::fold_ranges(&lines);
        // Depth of a header = number of other ranges containing it.
        let headers: Vec<usize> = ranges
            .iter()
            .filter(|(h, _)| {
                let depth = ranges.iter().filter(|(oh, oe)| oh < h && h <= oe).count() + 1;
                depth >= level.max(1)
            })
            .map(|(h, _)| *h)
            .collect();
        if let Some(state) = self.fold_state_mut() {
            state.unfold_all();
            for h in &headers {
                if !state.is_folded(*h) {
                    state.toggle(*h);
                }
            }
            self.toast(
                format!("Folded {} region(s) at level {level}+", headers.len()),
                ToastKind::Success,
            );
        }
    }

    // ---- UE-298/299: theme lab + accessibility ----

    pub(in crate::app) fn theme_tokens(&self) -> Vec<(String, (u8, u8, u8))> {
        let p = &self.theme.palette;
        let raw: Vec<(&str, ratatui::style::Color)> = vec![
            ("editor.background", p.bg),
            ("editor.foreground", p.fg),
            ("editorLineNumber.foreground", p.gutter_fg),
            ("editorLineNumber.activeForeground", p.gutter_fg_active),
            ("editor.lineHighlightBackground", p.line_highlight),
            ("editor.selectionBackground", p.selection),
            ("sideBar.background", p.sidebar_bg),
            ("sideBar.foreground", p.sidebar_fg),
            ("sideBar.dimForeground", p.sidebar_dim),
            ("titleBar.background", p.titlebar_bg),
            ("tab.activeBackground", p.tab_active_bg),
            ("tab.activeForeground", p.tab_active_fg),
            ("tab.inactiveForeground", p.tab_inactive_fg),
            ("accent", p.accent),
            ("accentForeground", p.accent_fg),
            ("statusBar.background", p.status_bg),
            ("statusBar.foreground", p.status_fg),
            ("editorWidget.border", p.border),
            ("editorWidget.background", p.popup_bg),
            ("editorWidget.foreground", p.popup_fg),
            ("errorForeground", p.error),
            ("warningForeground", p.warning),
            ("successForeground", p.success),
        ];
        raw.into_iter()
            .map(|(name, c)| (name.to_string(), theme::rgb(c)))
            .collect()
    }

    pub(in crate::app) fn theme_audit(&mut self) {
        let tokens = self.theme_tokens();
        let bg = theme::rgb(self.theme.palette.bg);
        let audits = crate::core::theme_lab::audit_tokens(&tokens, bg);
        let mut rows = vec![(
            format!(
                "🎨 {} — {}",
                self.theme.name,
                crate::core::theme_lab::audit_summary(&audits)
            ),
            "Worst contrast first; Enter copies a suggested fix".into(),
            String::new(),
        )];
        for a in &audits {
            let fix = crate::core::theme_lab::suggest_fix(a.fg, a.bg, 4.5);
            rows.push((
                a.line(),
                format!("fix → {}", crate::core::theme_lab::to_hex(fix)),
                crate::core::theme_lab::to_hex(fix),
            ));
        }
        self.open_list(ListKind::ThemeFix, rows);
    }

    pub(in crate::app) fn theme_harmonies(&mut self) {
        let accent = theme::rgb(self.theme.palette.accent);
        let mut rows = vec![(
            format!(
                "🎨 Harmonies of accent {}",
                crate::core::theme_lab::to_hex(accent)
            ),
            "Enter copies hex".into(),
            String::new(),
        )];
        for (name, c) in crate::core::theme_lab::harmonies(accent) {
            let hex = crate::core::theme_lab::to_hex(c);
            rows.push((format!("{name}  {hex}"), String::new(), hex));
        }
        self.open_list(ListKind::ThemeFix, rows);
    }

    pub(in crate::app) fn theme_export(&mut self) {
        let tokens = self.theme_tokens();
        let json = crate::core::theme_lab::export_theme_json(&self.theme.name, &tokens);
        let css = crate::core::theme_lab::export_css_variables(&tokens);
        self.clipboard.set(json, false);
        let rows = vec![
            (
                format!(
                    "🎨 {} exported as VS Code theme JSON (copied)",
                    self.theme.name
                ),
                String::new(),
                String::new(),
            ),
            (
                "CSS variables below — Enter copies CSS".into(),
                String::new(),
                css.clone(),
            ),
        ];
        self.open_list(ListKind::ThemeCss, rows);
        let _ = css;
    }

    pub(in crate::app) fn a11y_audit(&mut self) {
        let tokens = self.theme_tokens();
        let bg = theme::rgb(self.theme.palette.bg);
        let audits = crate::core::theme_lab::audit_tokens(&tokens, bg);
        let p = &self.theme.palette;
        let pairs: Vec<(&str, (u8, u8, u8), (u8, u8, u8))> = vec![
            (
                "error vs success",
                theme::rgb(p.error),
                theme::rgb(p.success),
            ),
            (
                "error vs warning",
                theme::rgb(p.error),
                theme::rgb(p.warning),
            ),
            (
                "diff added vs deleted",
                theme::rgb(p.diff_added),
                theme::rgb(p.diff_deleted),
            ),
            ("accent vs error", theme::rgb(p.accent), theme::rgb(p.error)),
        ];
        let mut rows = vec![(
            format!(
                "♿ Accessibility — {}",
                crate::core::theme_lab::audit_summary(&audits)
            ),
            String::new(),
            String::new(),
        )];
        for a in audits.iter().filter(|a| a.fails_aa()) {
            rows.push((
                format!("✗ {}", a.line()),
                "fails WCAG AA".into(),
                String::new(),
            ));
        }
        for kind in ["protanopia", "deuteranopia", "tritanopia", "achromatopsia"] {
            for (label, a, b) in &pairs {
                let d = crate::core::theme_lab::distinguishable(*a, *b, kind);
                rows.push((
                    format!(
                        "{} {label} under {kind}: {:.0}% distinguishable",
                        if d < 0.15 { "⚠" } else { "✓" },
                        d * 100.0
                    ),
                    String::new(),
                    String::new(),
                ));
            }
        }
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE-300: profiles + workspace trust ----

    pub(in crate::app) fn profiles_path(&self) -> PathBuf {
        crate::config::config_dir().join("profiles.txt")
    }

    pub(in crate::app) fn trust_path(&self) -> PathBuf {
        crate::config::config_dir().join("workspace-trust.txt")
    }

    pub fn workspace_restricted(&self) -> bool {
        self.trust_store.decision(&self.explorer.root) == crate::core::profiles::Trust::Restricted
    }

    pub(in crate::app) fn capture_profile_settings(&self) -> Vec<(String, String)> {
        let e = &self.preferences.editor;
        vec![
            ("theme".into(), self.theme.name.clone()),
            ("minimap".into(), e.minimap.to_string()),
            ("whitespace".into(), e.whitespace.to_string()),
            ("indent_guides".into(), e.indent_guides.to_string()),
            ("line_numbers".into(), e.line_numbers.to_string()),
            ("word_wrap".into(), self.word_wrap().to_string()),
            ("sticky_scroll".into(), e.sticky_scroll.to_string()),
            ("ai_menus".into(), e.ai_menus.to_string()),
            ("ai_menu_cap".into(), e.ai_menu_cap.to_string()),
            ("zoom".into(), format!("{:.2}", self.zoom)),
            ("reduced_motion".into(), self.reduced_motion.to_string()),
            (
                "cursor_line_highlight".into(),
                self.cursor_line_highlight.to_string(),
            ),
            (
                "relative_line_numbers".into(),
                self.relative_line_numbers.to_string(),
            ),
        ]
    }

    pub(crate) fn profile_save_named(&mut self, name: &str) {
        let settings = self.capture_profile_settings();
        match self.profile_store.upsert(name.trim(), settings) {
            Ok(()) => {
                let _ = self.profile_store.set_active(name.trim());
                match self.profile_store.save(&self.profiles_path()) {
                    Ok(()) => self.toast(
                        format!("Profile `{}` saved and active", name.trim()),
                        ToastKind::Success,
                    ),
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn profile_list(&mut self) {
        let mut rows = Vec::new();
        for name in self.profile_store.names() {
            let active = name == self.profile_store.active;
            let count = self.profile_store.get(&name).map(|p| p.len()).unwrap_or(0);
            rows.push((
                format!("{} {name}", if active { "●" } else { "○" }),
                format!("{count} setting(s) — Enter applies"),
                name,
            ));
        }
        if rows.is_empty() {
            rows.push(("No profiles yet".into(), String::new(), String::new()));
        }
        self.open_list(ListKind::Profiles, rows);
    }

    pub(in crate::app) fn profile_apply(&mut self, name: &str) {
        let Some(profile) = self.profile_store.get(name).cloned() else {
            return;
        };
        let get = |k: &str| profile.get(k).map(str::to_string);
        let bool_of = |k: &str| get(k).and_then(|v| v.parse::<bool>().ok());
        if let Some(theme_name) = get("theme")
            && !theme_name.is_empty()
        {
            self.set_theme(&theme_name);
        }
        if let Some(v) = bool_of("minimap") {
            self.settings.minimap = v;
            self.preferences.editor.minimap = v;
        }
        if let Some(v) = bool_of("whitespace") {
            self.settings.whitespace = v;
            self.preferences.editor.whitespace = v;
        }
        if let Some(v) = bool_of("indent_guides") {
            self.settings.indent_guides = v;
            self.preferences.editor.indent_guides = v;
        }
        if let Some(v) = bool_of("line_numbers") {
            self.settings.line_numbers = v;
            self.preferences.editor.line_numbers = v;
        }
        if let Some(v) = bool_of("word_wrap") {
            self.settings.word_wrap = Some(v);
        }
        if let Some(v) = bool_of("sticky_scroll") {
            self.preferences.editor.sticky_scroll = v;
        }
        if let Some(v) = bool_of("ai_menus") {
            self.preferences.editor.ai_menus = v;
        }
        if let Some(v) = get("ai_menu_cap").and_then(|v| v.parse::<u16>().ok()) {
            self.preferences.editor.ai_menu_cap = v;
        }
        if let Some(v) = get("zoom").and_then(|v| v.parse::<f32>().ok()) {
            self.zoom = v.clamp(0.5, 3.0);
        }
        if let Some(v) = bool_of("reduced_motion") {
            self.reduced_motion = v;
        }
        if let Some(v) = bool_of("cursor_line_highlight") {
            self.cursor_line_highlight = v;
        }
        if let Some(v) = bool_of("relative_line_numbers") {
            self.relative_line_numbers = v;
        }
        let _ = self.profile_store.set_active(name);
        let saved = self.profile_store.save(&self.profiles_path());
        self.persist_editor_preferences();
        match saved {
            Ok(()) => self.toast(format!("Profile `{name}` applied"), ToastKind::Success),
            Err(e) => self.toast(
                format!("Profile `{name}` applied but save failed: {e}"),
                ToastKind::Error,
            ),
        }
    }

    pub(in crate::app) fn trust_set(&mut self, trust: crate::core::profiles::Trust) {
        let root = self.explorer.root.clone();
        self.trust_store.set(&root, trust);
        if let Err(e) = self.trust_store.save(&self.trust_path()) {
            self.toast(
                format!("Trust set in memory but save failed: {e}"),
                ToastKind::Error,
            );
            return;
        }
        self.toast(
            format!(
                "Workspace {}: {}",
                match trust {
                    crate::core::profiles::Trust::Trusted => "trusted",
                    crate::core::profiles::Trust::Restricted => "restricted",
                    crate::core::profiles::Trust::Unknown => "trust cleared",
                },
                root.display()
            ),
            ToastKind::Success,
        );
    }

    // ---- UE-283/284 support: split layout persistence + focus prev ----

    pub(in crate::app) fn split_focus_prev(&mut self) {
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        let group = self.split_layout.focus_prev();
        self.split_activate_group_editor();
        self.toast(format!("Editor group #{group} focused"), ToastKind::Info);
    }

    pub(in crate::app) fn split_layout_path(&self) -> PathBuf {
        crate::config::config_dir().join("split-layout.txt")
    }

    pub(in crate::app) fn split_layout_save(&mut self) {
        let text = format!(
            "{}\n{}",
            self.split_layout.serialize(),
            self.split_group_editors
                .iter()
                .map(|(g, i)| format!("{g}:{i}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        match std::fs::write(self.split_layout_path(), text) {
            Ok(()) => self.toast(self.split_summary(), ToastKind::Success),
            Err(e) => self.toast(format!("Cannot save split layout: {e}"), ToastKind::Error),
        }
    }

    pub(in crate::app) fn split_layout_restore(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.split_layout_path()) else {
            self.toast("No saved split layout", ToastKind::Info);
            return;
        };
        let mut lines = text.lines();
        let Some(serialized) = lines.next() else {
            return;
        };
        match crate::core::splits::SplitLayout::deserialize(serialized) {
            Ok(layout) => {
                self.split_layout = layout;
                if let Some(map) = lines.next() {
                    self.split_group_editors = map
                        .split(',')
                        .filter_map(|pair| {
                            let (g, i) = pair.split_once(':')?;
                            Some((g.parse().ok()?, i.parse().ok()?))
                        })
                        .collect();
                }
                self.split_activate_group_editor();
                self.toast(self.split_summary(), ToastKind::Success);
            }
            Err(e) => self.toast(
                format!("Saved split layout is invalid: {e}"),
                ToastKind::Error,
            ),
        }
    }

    /// UE-283: focus the editor group whose pane contains (x, y) in the
    /// last painted split rects. Returns true when focus changed.
    pub fn split_focus_at(&mut self, x: u16, y: u16) -> bool {
        let hit = self
            .split_pane_rects
            .iter()
            .find(|(_, r)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .map(|(g, _)| *g);
        let Some(group) = hit else { return false };
        if group == self.split_layout.active_group {
            return false;
        }
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        if self.split_layout.focus_group(group) {
            self.split_activate_group_editor();
            true
        } else {
            false
        }
    }
}
