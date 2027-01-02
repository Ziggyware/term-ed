//! App methods: lifecycle (split from app.rs by cohesion).

use super::*;

impl App {
    pub fn new(root: PathBuf, files: Vec<PathBuf>, theme_name: &str, nerd_font: bool) -> Self {
        let root = search::absolute_path(&root);
        let (preferences, config_error) = match Preferences::load(&root) {
            Ok(p) => (p, None),
            Err(e) => (Preferences::default(), Some(format!("{e:#}"))),
        };
        let saved = &preferences.editor;
        let theme_name = if theme_name == "Visual Studio Dark" && !saved.theme.is_empty() {
            &saved.theme
        } else {
            theme_name
        };
        let theme =
            theme::load(theme_name).unwrap_or_else(|| theme::load("Visual Studio Dark").unwrap());
        let mut graphics = crate::graphics::GraphicsState::default();
        if std::env::var_os("TERMED_DPI").is_none() {
            graphics.dpi_scale = preferences.editor.dpi_scale;
        }
        if std::env::var_os("TERMED_IMAGE_PROTOCOL").is_none()
            && let Some(protocol) =
                crate::graphics::Protocol::from_config(&preferences.editor.image_protocol)
        {
            graphics.protocol = protocol;
        }
        let autofix = crate::autofix::Policy {
            enabled: preferences.autofix.enabled,
            apply_high_confidence: preferences.autofix.apply_high_confidence,
            max_file_bytes: preferences.autofix.max_file_bytes,
            max_proposals: preferences.autofix.max_proposals,
        };
        let mut app = Self {
            image_cell_pixels: crate::graphics::parse_cell_pixels(&preferences.editor.cell_pixels)
                .unwrap_or(crate::graphics::DEFAULT_CELL_PIXELS),
            graphics,
            editors: Vec::new(),
            active: 0,
            explorer: Explorer::new(root.clone()),
            show_sidebar: true,
            alt_paste: false,
            sidebar_width: 30,
            focus: Focus::Editor,
            theme,
            palette: None,
            dialog: None,
            find: FindState {
                case_sensitive: false,
                ..Default::default()
            },
            search: SearchState {
                options: search::SearchOptions {
                    max_results: preferences.search.max_results,
                    ignore_binary: preferences.search.ignore_binary,
                    ..Default::default()
                },
                limit_input: preferences.search.max_results.to_string(),
                ..Default::default()
            },
            toasts: Vec::new(),
            settings: Settings {
                minimap: saved.minimap,
                whitespace: saved.whitespace,
                indent_guides: saved.indent_guides,
                line_numbers: saved.line_numbers,
                nerd_font: nerd_font || saved.nerd_font,
                word_wrap: saved.word_wrap,
                toolbar: saved.toolbar,
                force_compact: saved.mobile,
            },
            skills: crate::skills::discover(&root, &preferences.disabled_skills),
            preferences,
            management: Management::default(),
            lsp: crate::intellisense::IntelliSense::default(),
            closed_tabs: Vec::new(),
            autofix,
            automation: Automation::default(),
            compact: false,
            mods: StickyMods::default(),
            agent: Agent::new(root.clone()),
            local_diagnostics: None,
            diagnostics_rx: None,
            diagnostics_loading: false,
            agent_selection: None,
            agent_selection_text: String::new(),
            agent_transcript_text: String::new(),
            agent_expanded: false,
            plugins: PluginHost::new(root.clone()),
            show_agent: false,
            toolbar_page: 0,
            drawer_init: false,
            git_branch: git_branch(&root),
            layout: Layout::default(),
            quit: false,
            clipboard: Clipboard::default(),
            chord: false,
            drag: None,
            last_click: None,
            project_files: None,
            neon: Neon::new(),
            neon_guardian: crate::neon::Creature::new(crate::neon::CreatureKind::Guardian),
            dock: Dock::new(),
            terminals: Vec::new(),
            next_terminal_id: 1,
            terminal_focused: false,
            bookmarks: Vec::new(),
            pinned_tabs: Vec::new(),
            zen_restore: None,
            reduced_motion: false,
            zoom: 1.0,
            recent_files: Vec::new(),
            command_usage: std::collections::HashMap::new(),
            nav_history: Vec::new(),
            cursor_line_highlight: true,
            relative_line_numbers: false,
            bracket_pair_highlight: true,
            selection_stack: Vec::new(),
            pre_high_contrast_theme: None,
            ai_pick_history: crate::core::ai_menu::PickHistory::default(),
            folds: Vec::new(),
            macro_recorder: Default::default(),
            macro_store: crate::core::macros::MacroStore::load(
                &crate::config::config_dir().join("macros.txt"),
            ),
            macro_last: Vec::new(),
            macro_playing: false,
            user_keybindings: Vec::new(),
            keybinding_errors: Vec::new(),
            workspace_index: None,
            multiline: Default::default(),
            test_cases: Vec::new(),
            breakpoints: crate::core::debug::BreakpointStore::load(
                &crate::config::config_dir().join("breakpoints.txt"),
            ),
            split_layout: Default::default(),
            split_group_editors: vec![(0, 0)],
            data_table: None,
            data_table_source: String::new(),
            perf: Default::default(),
            explorer_clipboard: None,
            list_kind: ListKind::Info,
            list_rows: Vec::new(),
            dap_session: None,
            dap_stopped: None,
            launch_cache: Vec::new(),
            test_results: Vec::new(),
            test_framework: String::new(),
            task_cache: Vec::new(),
            last_task_matcher: String::new(),
            http_cache: Vec::new(),
            rename_plan: None,
            conflict_target: None,
            macro_edit_name: None,
            chord_dispatcher: crate::core::keybindings::ChordDispatcher::new(),
            chord_pending_since: None,
            keybinding_recording: false,
            profile_store: crate::core::profiles::ProfileStore::load(
                &crate::config::config_dir().join("profiles.txt"),
            ),
            trust_store: crate::core::profiles::TrustStore::load(
                &crate::config::config_dir().join("workspace-trust.txt"),
            ),
            startup_trace: crate::core::perf::StartupTrace::new(),
            split_pane_rects: Vec::new(),
            extension_registry: crate::core::extensions::ExtensionRegistry::new(),
            collab_presence: crate::core::collab::PresenceStore::new(),
            collab_threads: crate::core::collab::ThreadStore::new(),
            http_history: crate::core::http_env::HistoryStore::new(),
            http_env_name: String::new(),
            debug_console: crate::core::debug_console::DebugConsole::new(),
            coverage_report: None,
            scm_branch_cache: None,
            scm_rows_cache: Vec::new(),
            watch_eval_queue: std::collections::VecDeque::new(),
            watch_eval_inflight: None,
            notebook_kernel: None,
            job_runner: crate::core::jobs::JobRunner::new(),
            remote_browse: None,
            task_watcher: None,
            collab_peer_id: format!(
                "{}-{}",
                std::env::var("USER").unwrap_or_else(|_| "me".into()),
                std::process::id()
            ),
            task_output_lines: Vec::new(),
            test_run: None,
            task_channel_run: None,
            collab_socket: None,
            remote_origins: std::collections::HashMap::new(),
            git_changed_cache: 0,
            index_building: false,
            tests_discovering: false,
            agent_roster: crate::core::agent_roster::Roster::default(),
            decipher_preview: None,
            agent_contracts: Vec::new(),
            agent_trace: crate::core::agent_trace::TraceLog::default(),
            mcp_hub_view: crate::core::mcp_hub::Hub::default(),
            mcp_sampling: crate::core::mcp_hub::SamplingPolicy::default(),
            mcp_utility: None,
            mcp_utility_bridge: None,
            ai_verify_plan: None,
            repo_context: crate::core::research::RepoContext::default(),
            trajectory: crate::core::research::TrajectoryMonitor::default(),
            authority_lattice: crate::core::research::AuthorityLattice::default(),
            run_economics: crate::core::research::RunEconomics::default(),
            agent_memory: None,
            edit_ledger: None,
            nav_index: None,
        };
        if let Err(e) = app.agent.configure(
            app.preferences.agent.clone(),
            crate::skills::context(&app.skills, &app.preferences.agent.skills),
        ) {
            app.agent.state = AgentState::Failed(e.clone());
            app.toast(e, ToastKind::Error);
        }
        if let Some(error) = config_error {
            app.management.load_error = Some(error.clone());
            app.toast(format!("Settings not loaded: {error}"), ToastKind::Error);
        } else if crate::config::user_settings_path().exists()
            && crate::config::settings_path(&root).exists()
            && search::absolute_path(&crate::config::user_settings_path())
                != search::absolute_path(&crate::config::settings_path(&root))
        {
            app.toast(
                "User settings active; legacy workspace restrictions and settings are not applied",
                ToastKind::Info,
            );
        }
        for f in files {
            app.open_file(&f);
        }
        app.restore_session();
        if app.editors.is_empty() {
            app.focus = Focus::Explorer;
        }
        // Plugins that asked for `startup` can begin before the first frame.
        app.plugins.warm_up();
        // UE-269: user keybindings active from startup.
        app.keybindings_reload(false);
        app.a2a_listener_autostart();
        // UE-326: surface quarantined corrupt stores exactly once.
        for quarantined in [
            app.macro_store.take_last_quarantine(),
            app.breakpoints.take_last_quarantine(),
            app.profile_store.take_last_quarantine(),
            app.trust_store.take_last_quarantine(),
        ]
        .into_iter()
        .flatten()
        {
            app.toast(
                format!(
                    "Corrupt store quarantined (not overwritten): {}",
                    quarantined.display()
                ),
                ToastKind::Error,
            );
        }
        // UE-296: startup trace phases.
        app.startup_trace.mark("config+session");
        app.startup_trace.mark("keybindings");
        app.startup_trace.mark("ready");
        app
    }

    /// Background work (highlighting) wants another frame.
    pub fn busy(&self) -> bool {
        self.editor().is_some_and(|e| e.hl_pending)
            || self.search.job.as_ref().is_some_and(|j| j.running)
    }

    /// Expire old notifications; returns true if anything changed.
    pub fn tick(&mut self) -> bool {
        // UE-327/335/340: background job results + task watch polling.
        let jobs_changed = self.poll_jobs();
        let watch_changed = self.poll_task_watcher();
        // UE-281: live debug session events + UE-293 chord timeout.
        let dap_changed = self.dap_poll() || jobs_changed || watch_changed;
        if self.chord_dispatcher.is_pending()
            && self
                .chord_pending_since
                .is_some_and(|t| t.elapsed() > Duration::from_millis(900))
        {
            self.chord_pending_since = None;
            if let crate::core::keybindings::ChordOutcome::Fired(id) = self
                .chord_dispatcher
                .timeout(&self.user_keybindings.clone())
                && let Some(entry) = crate::core::registry::by_id(&id)
            {
                self.run(entry.cmd);
            }
        }
        let lsp_changed = self.lsp_poll() || dap_changed || self.mlc_poll();
        if self.mcp_utility.is_some() {
            self.mcp_utility_poll();
        }
        self.update_search();
        let search_changed = self.pump_search() || self.poll_menu_enrichment();
        let mut diagnostics_changed = false;
        let diagnostic_result = self.diagnostics_rx.as_ref().map(|rx| rx.try_recv());
        match diagnostic_result {
            Some(Ok(report)) => {
                self.local_diagnostics = Some(report);
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
                self.agent_expanded = true;
                self.agent.scroll = 0;
                diagnostics_changed = true;
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
                self.toast(
                    "Local diagnostics stopped without a report",
                    ToastKind::Error,
                );
                diagnostics_changed = true;
            }
            _ => {}
        }
        let before = self.toasts.len();
        self.toasts
            .retain(|t| t.at.elapsed() < Duration::from_millis(3500));

        // Animate neon creatures and poll terminal output.
        // Reduced motion freezes the neon clock (UE-19).
        let now = if self.reduced_motion {
            0.0
        } else {
            self.neon.t()
        };
        let mut changed = false;
        self.neon_guardian.tick(
            now,
            false,
            self.focus == Focus::Editor || self.focus == Focus::Terminal,
        );
        if self.neon_guardian.mood != Mood::Idle {
            changed = true;
        }
        let active = self.terminals.iter().any(|t| !t.input.is_empty());
        for t in &mut self.terminals {
            t.poll_output();
            let focused = t.focused;
            t.creature.tick(now, active || !t.lines.is_empty(), focused);
            if t.creature.mood != Mood::Idle {
                changed = true;
            }
        }
        self.dock.sync_focus_from_terminals(&self.terminals);

        // Keep redrawing while terminals exist so the neon aurora and
        // creatures stay alive even when nothing else is happening.
        before != self.toasts.len()
            || lsp_changed
            || search_changed
            || diagnostics_changed
            || changed
            || !self.terminals.is_empty()
            || self.diagnostics_loading
    }

    // ---- UE round 17 integration (UE-327..UE-340) ----

    pub(in crate::app) fn poll_jobs(&mut self) -> bool {
        let done = self.job_runner.poll();
        if done.is_empty() {
            return false;
        }
        for job in done {
            if job.name.starts_with("remote-browse:") {
                match job.result {
                    Ok(text) => self.remote_browse_show(&text),
                    Err(e) => self.toast(format!("Remote browse failed: {e}"), ToastKind::Error),
                }
            } else if job.name.starts_with("remote-open:") {
                match job.result {
                    Ok(path) => {
                        // UE-350: remember origin for save-back upload.
                        if let Some(rest) = job.name.strip_prefix("remote-open:")
                            && let Some((alias, remote_path)) = rest.split_once(':')
                        {
                            self.remote_origins.insert(
                                PathBuf::from(&path),
                                (alias.to_string(), remote_path.to_string()),
                            );
                        }
                        self.open_file(std::path::Path::new(&path));
                        self.focus = Focus::Editor;
                    }
                    Err(e) => self.toast(format!("Remote open failed: {e}"), ToastKind::Error),
                }
            } else if job.name == "index-build" {
                match job.result {
                    Ok(text) => self.install_built_index(&text),
                    Err(e) => {
                        self.index_building = false;
                        self.toast(format!("Index build failed: {e}"), ToastKind::Error);
                    }
                }
            } else if job.name == "test-discovery" {
                self.tests_discovering = false;
                match job.result {
                    Ok(text) => {
                        self.test_cases = text
                            .lines()
                            .filter_map(|line| {
                                let mut parts = line.splitn(4, '\t');
                                Some(crate::core::test_explorer::TestCase {
                                    name: parts.next()?.to_string(),
                                    path: parts.next()?.to_string(),
                                    line: parts.next()?.parse().ok()?,
                                    framework: parts.next()?.to_string(),
                                })
                            })
                            .collect();
                        self.toast(
                            format!("{} test(s) discovered", self.test_cases.len()),
                            ToastKind::Success,
                        );
                    }
                    Err(e) => self.toast(format!("Test discovery failed: {e}"), ToastKind::Error),
                }
            } else if job.name.starts_with("remote-upload:") {
                match job.result {
                    Ok(msg) => self.toast(msg, ToastKind::Success),
                    Err(e) => self.toast(format!("Remote upload failed: {e}"), ToastKind::Error),
                }
            } else if job.name == "scm-refresh" {
                if let Ok(text) = job.result {
                    let mut lines = text.lines();
                    self.scm_branch_cache = lines.next().map(str::to_string);
                    let lines: Vec<&str> = lines.collect();
                    self.git_changed_cache = lines.len();
                    self.scm_rows_cache = lines
                        .into_iter()
                        .filter_map(|l| {
                            let mut parts = l.splitn(4, '\t');
                            Some((
                                parts.next()?.to_string(),
                                parts.next()?.to_string(),
                                parts.next()? == "1",
                                parts.next()? == "1",
                            ))
                        })
                        .collect();
                }
            } else if let Err(e) = job.result {
                self.toast(format!("{}: {e}", job.name), ToastKind::Error);
            }
        }
        true
    }

    pub(crate) fn macro_save_last_named(&mut self, name: &str) {
        let steps = self.macro_last.clone();
        match self.macro_store.add(name.trim(), steps) {
            Ok(()) => {
                let path = crate::config::config_dir().join("macros.txt");
                match self.macro_store.save(&path) {
                    Ok(()) => {
                        self.toast(format!("Macro `{}` saved", name.trim()), ToastKind::Success)
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(in crate::app) fn close_editors(&mut self, mode: &str) {
        let active = self.active;
        let active_id = self.editors.get(active).map(|e| e.doc.id);
        let mut kept_dirty = 0usize;
        let mut kept_pinned = 0usize;
        let mut closed = 0usize;
        let mut i = 0usize;
        while i < self.editors.len() {
            let e = &self.editors[i];
            let in_scope = match mode {
                "others" => i != active,
                "right" => i > active,
                _ => true, // saved
            };
            if !in_scope {
                i += 1;
                continue;
            }
            if self.pinned_tabs.contains(&e.doc.id) {
                kept_pinned += 1;
                i += 1;
                continue;
            }
            if e.doc.is_dirty() {
                kept_dirty += 1;
                i += 1;
                continue;
            }
            if let Some(p) = e.doc.path.clone() {
                self.closed_tabs.push(p);
            }
            self.editors.remove(i);
            closed += 1;
        }
        if self.editors.is_empty() {
            self.active = 0;
            self.focus = Focus::Explorer;
        } else {
            // Keep the previously active editor active when it survived.
            self.active = active_id
                .and_then(|id| self.editors.iter().position(|e| e.doc.id == id))
                .unwrap_or_else(|| self.active.min(self.editors.len() - 1));
            self.focus = Focus::Editor;
        }
        let mut msg = format!("Closed {closed} editor(s)");
        if kept_dirty > 0 {
            msg.push_str(&format!("; kept {kept_dirty} unsaved"));
        }
        if kept_pinned > 0 {
            msg.push_str(&format!("; kept {kept_pinned} pinned"));
        }
        self.toast(msg, ToastKind::Info);
    }

    pub(in crate::app) fn save_active(&mut self) {
        if self.preferences.intellisense.format_on_save && self.lsp_format(true) {
            return;
        }
        self.save_active_now();
    }

    pub(crate) fn save_active_now(&mut self) {
        // UE round 41 pre-save coupled-span gate: warn (never trap
        // the user in an unsavable state) when strongly coupled
        // spans were not edited alongside the pending change.
        let gate_warning = self.editor().and_then(|e| {
            if e.doc.path.is_none() || !e.doc.is_dirty() {
                return None;
            }
            let text: String = e.doc.rope.to_string().chars().take(2_000_000).collect();
            let edited: std::collections::BTreeSet<usize> = text
                .lines()
                .zip(e.doc.saved_text.lines())
                .enumerate()
                .filter(|(_, (now, saved))| now != saved)
                .map(|(i, _)| i)
                .collect();
            if edited.is_empty() {
                return None;
            }
            let gate = crate::core::ai_decipher_views_r41::pre_save_gate(
                &text,
                e.cursor().0,
                &edited,
                0.7,
                0.9,
            );
            match gate.verdict {
                crate::core::ai_decipher_views_r41::GateVerdict::Allow => None,
                _ => Some(gate.reason),
            }
        });
        if let Some(warning) = gate_warning {
            self.toast(format!("Save gate: {warning}"), ToastKind::Info);
        }
        let Some(e) = self.editor_mut() else { return };
        if e.doc.path.is_none() {
            self.open_palette(PaletteMode::SaveAs);
            return;
        }
        match e.doc.save() {
            Ok(()) => {
                let name = e.doc.name();
                let lines = e.doc.len_lines();
                let saved = e.doc.path.clone();
                self.toast(
                    format!("Saved {name}  ·  {lines} lines"),
                    ToastKind::Success,
                );
                self.project_files = None;
                if let Some(path) = saved {
                    self.lsp_did_save(&path);
                    self.plugins
                        .broadcast("save", json!({ "path": path.to_string_lossy() }));
                }
            }
            Err(err) => self.toast(format!("Save failed: {err:#}"), ToastKind::Error),
        }
    }

    /// Save all dirty, path-backed documents without hiding individual
    /// failures. Returns the saved count, error messages, and the number of
    /// untitled buffers that still need an explicit Save As.
    pub(in crate::app) fn save_dirty_documents(&mut self) -> (usize, Vec<String>, usize) {
        let mut saved = 0;
        let mut paths = Vec::new();
        let mut errors = Vec::new();
        let mut untitled = 0;
        for e in &mut self.editors {
            if !e.doc.is_dirty() {
                continue;
            }
            let name = e.doc.name();
            let Some(path) = e.doc.path.clone() else {
                untitled += 1;
                continue;
            };
            match e.doc.save() {
                Ok(()) => {
                    saved += 1;
                    paths.push(path);
                }
                Err(err) => errors.push(format!("{name}: {err:#}")),
            }
        }
        if saved > 0 {
            self.project_files = None;
        }
        // Match the single-file save path: notify LSP clients as well as
        // plugins after every successful write, including Save All and agent
        // handoff. The editor borrow has ended before these &mut self calls.
        for path in &paths {
            self.lsp_did_save(path);
            self.plugins
                .broadcast("save", json!({ "path": path.to_string_lossy() }));
        }
        (saved, errors, untitled)
    }

    pub(in crate::app) fn request_close(&mut self, what: PendingClose) {
        let dirty: Vec<usize> = match what {
            PendingClose::Tab(i) => self
                .editors
                .get(i)
                .filter(|e| e.doc.is_dirty())
                .map(|_| vec![i])
                .unwrap_or_default(),
            PendingClose::Quit => (0..self.editors.len())
                .filter(|i| self.editors[*i].doc.is_dirty())
                .collect(),
            PendingClose::DeleteExplorer(_) => Vec::new(),
        };
        if dirty.is_empty() {
            self.do_close(what);
            return;
        }
        let message = if dirty.len() == 1 {
            format!(
                "Do you want to save the changes you made to {}?",
                self.editors[dirty[0]].doc.name()
            )
        } else {
            format!("Do you want to save the changes to {} files?", dirty.len())
        };
        self.dialog = Some(Dialog {
            title: "Unsaved Changes".into(),
            message,
            action: what,
            selected: 0,
        });
    }

    pub(in crate::app) fn do_close(&mut self, what: PendingClose) {
        match what {
            PendingClose::DeleteExplorer(path) => self.explorer_delete_confirmed(&path),
            PendingClose::Quit => {
                self.cancel_automation();
                self.agent.stop();
                // UE-61..UE-65: persist session state on quit, not only
                // on focus loss.
                self.save_session();
                self.quit = true;
            }
            PendingClose::Tab(i) => {
                if i < self.editors.len() {
                    if let Some(path) = self.editors[i].doc.path.clone() {
                        self.lsp_did_close(&path);
                        self.closed_tabs.push(path);
                        if self.closed_tabs.len() > 20 {
                            self.closed_tabs.remove(0);
                        }
                    }
                    self.editors.remove(i);
                    if self.active >= self.editors.len() {
                        self.active = self.editors.len().saturating_sub(1);
                    } else if i < self.active {
                        self.active -= 1;
                    }
                    if self.editors.is_empty() {
                        self.focus = Focus::Explorer;
                        self.find.visible = false;
                    }
                }
            }
        }
    }

    /// Store "never ask" in the user settings without restarting the running
    /// turn. The live agent already has the same permission for this session.
    pub(in crate::app) fn persist_never_ask(&mut self) {
        let mut prefs = self.preferences.clone();
        prefs.agent.commands = crate::config::CommandPolicy::Allow;
        let saved = self
            .ensure_preferences_writable()
            .and_then(|()| prefs.validate())
            .and_then(|()| prefs.save(&self.explorer.root));
        match saved {
            Ok(()) => {
                self.preferences.agent.commands = crate::config::CommandPolicy::Allow;
                // Keep the live configuration in step with the saved file so a
                // later agent restart does not start asking again.
                self.agent.options.commands = crate::config::CommandPolicy::Allow;
                self.toast(
                    "Never ask saved: the AI runs commands without approval (destructive ones are still blocked)",
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Settings: {e:#}"), ToastKind::Error),
        }
    }

    pub(crate) fn save_all_dirty(&mut self) {
        let (saved, errors, untitled) = self.save_dirty_documents();
        let had_errors = !errors.is_empty();
        let mut problems = errors;
        if untitled > 0 {
            problems.push(format!("{untitled} untitled buffer(s) still need Save As"));
        }
        if !problems.is_empty() {
            self.toast(
                format!("Autosave: {saved} file(s) saved; {}", problems.join("; ")),
                if had_errors {
                    ToastKind::Error
                } else {
                    ToastKind::Info
                },
            );
        }
    }

    /// First-run / setup diagnostics: what is missing and the exact fix.
    pub(crate) fn setup_check(&mut self) {
        let mut rows: Vec<(String, String)> = Vec::new();
        let configured_python =
            crate::local_server::configured_python(&self.preferences.agent.python_command);
        let python = crate::plugin::which_program(&configured_python);
        rows.push((
            format!(
                "Python: {}",
                python
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "NOT FOUND".into())
            ),
            if python.is_some() {
                "termed manages the local server automatically (managed Python packages if needed)".into()
            } else {
                "Install Python 3.10+ and put it on PATH (Windows: winget install Python.Python.3.12); termed then manages the server and its packages itself".into()
            },
        ));
        let endpoint = crate::provider::local_endpoint(&self.preferences.agent);
        let http: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(2)))
            .build()
            .into();
        let health = crate::local_server::probe(&http, &endpoint);
        rows.push((
            format!(
                "Local inference server ({endpoint}): {}",
                if health.is_some() { "responding" } else { "not started yet" }
            ),
            match &health {
                Some(body) => format!(
                    "EP {}, variant {}, context {}",
                    body["execution_provider"].as_str().unwrap_or("?"),
                    body["precision"].as_str().unwrap_or("?"),
                    body["context_length"].as_u64().unwrap_or(0),
                ),
                None => "Starts automatically on first chat or embedding use; first run downloads the model (progress in agent panel)".into(),
            },
        ));
        for language in [
            "rust",
            "typescript",
            "python",
            "go",
            "c",
            "csharp",
            "toml",
            "json",
            "yaml",
        ] {
            let server = crate::lsp::resolve_server(language, &self.preferences.intellisense);
            rows.push((
                format!(
                    "Language server {language}: {}",
                    server
                        .as_ref()
                        .map(|cmd| cmd.join(" "))
                        .unwrap_or_else(|| "not installed (built-in fallback)".into())
                ),
                "Install commands in docs/intellisense.md; override in Settings".into(),
            ));
        }
        self.open_info_list("Setup Check", rows);
    }
}
