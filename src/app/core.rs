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
    fn cached_project_files(&mut self, limit: usize) -> &[String] {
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

    fn open_ai_lines(&mut self, title: &str, subtitle: &str, lines: Vec<String>) {
        let mut rows = vec![(title.to_string(), subtitle.to_string(), String::new())];
        for line in lines {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    fn working_tree_proof(&self) -> crate::core::research::PatchProof {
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
    fn root_file_names(&self) -> Vec<String> {
        std::fs::read_dir(&self.explorer.root)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn edit_ledger_store(&mut self) -> &mut crate::core::edit_transactions::Ledger {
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

    fn load_coverage(&mut self) -> bool {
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

    fn coverage_list(&mut self) {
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

    fn coverage_uncovered(&mut self) {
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

    fn open_list(&mut self, kind: ListKind, rows: Vec<(String, String, String)>) {
        self.list_kind = kind;
        self.list_rows = rows;
        self.open_palette(PaletteMode::List);
    }

    fn prompt_edit(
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

    fn rel_current_file(&self) -> Option<String> {
        let path = self.editor()?.doc.path.clone()?;
        Some(crate::search::relative(&self.explorer.root, &path))
    }

    fn play_macro(&mut self, steps: &[String]) {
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
            if let Some(entry) = crate::core::registry::by_id(id) {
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

    fn macro_list(&mut self, delete: bool) {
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
    fn install_built_index(&mut self, text: &str) {
        self.index_building = false;
        let mut lines = text.lines();
        let (files_scanned, bytes_scanned) = lines
            .next()
            .and_then(|head| {
                let mut parts = head.splitn(2, '\t');
                Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
            })
            .unwrap_or((0, 0));
        let entries = lines
            .filter_map(|line| {
                let mut parts = line.splitn(5, '\t');
                Some(crate::core::workspace_index::IndexEntry {
                    path: parts.next()?.to_string(),
                    line: parts.next()?.parse().ok()?,
                    kind: parts.next()?.to_string(),
                    name: parts.next()?.to_string(),
                    signature: parts.next().unwrap_or_default().to_string(),
                })
            })
            .collect();
        self.workspace_index = Some(crate::core::workspace_index::WorkspaceIndex {
            entries,
            files_scanned,
            bytes_scanned,
            stamps: Default::default(),
        });
        self.toast("Workspace index ready", ToastKind::Success);
    }

    fn test_results_summary(&mut self) {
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

    fn perf_report(&mut self) {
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

    fn edit_command(&mut self, cmd: Command) {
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
    fn buffer_overrides(&self) -> Vec<(PathBuf, String)> {
        self.editors
            .iter()
            .filter_map(|e| e.doc.path.clone().map(|p| (p, e.doc.rope.to_string())))
            .collect()
    }

    /// Analyse the project for obvious problems and show what it found. Every
    /// suggestion is a proposal: nothing is written.
    fn review_project(&mut self) {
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
    fn ai_menu_path_is_secret(path: &Path) -> bool {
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

    fn record_nav(&mut self) {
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

    fn jump_nav(&mut self, forward: bool) {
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

    fn toggle_zen(&mut self) {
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
    fn cycle_rust_check(&mut self) {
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

    fn refilter(&mut self) {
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
    fn scan_find_matches(matches: &mut Vec<(usize, usize)>, rope: &ropey::Rope, re: &Regex) {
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

    fn answer_permission(&mut self, entry: usize, option: Option<&str>) {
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

    fn open_info_list(&mut self, _title: &str, rows: Vec<(String, String)>) {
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
        });
        self.lsp.list_actions = vec![crate::intellisense::ListAction::None; 256];
    }
}
