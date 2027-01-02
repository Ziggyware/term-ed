//! App methods: dispatch (split from app.rs by cohesion).

use super::*;

impl App {
    pub(in crate::app) fn run_inner(&mut self, cmd: Command) {
        use Command::*;
        *self
            .command_usage
            .entry(crate::core::registry::command_id(cmd))
            .or_insert(0) += 1;
        if matches!(
            cmd,
            GotoDefinition | GotoTypeDefinition | GotoImplementation | FindReferences
        ) {
            self.record_nav();
        }
        match cmd {
            ImageZoomIn | ImageZoomOut | ImageFit | ImageActualSize => {
                let (cw, ch) = self.image_cell_pixels;
                let area = self.layout.text;
                let (vw, vh) = (
                    u32::from(cw) * u32::from(area.width),
                    u32::from(ch) * u32::from(area.height),
                );
                if let Some(crate::document::Preview::Image(image)) =
                    self.editor_mut().and_then(|e| e.doc.preview.as_mut())
                {
                    match cmd {
                        ImageZoomIn => image.zoom_at_size(1, vw, vh),
                        ImageZoomOut => image.zoom_at_size(-1, vw, vh),
                        ImageActualSize => image.actual_size(),
                        _ => image.fit(),
                    }
                } else {
                    self.toast("Open an image to use preview controls", ToastKind::Info);
                }
            }
            OpenArchiveFile => {
                if let Some(e) = self.explorer.selected_entry().cloned()
                    && e.is_archive
                {
                    self.open_file(&e.path);
                    if self.compact {
                        self.show_sidebar = false;
                    }
                } else {
                    self.toast("Select a ZIP in Explorer first", ToastKind::Info);
                }
            }
            QuickOpen => self.open_palette(PaletteMode::Files),
            CommandPalette => self.open_palette(PaletteMode::Commands),
            ShowKeybindings => self.open_palette(PaletteMode::Keybindings),
            GotoLine => {
                if self.editor().is_some() {
                    self.open_palette(PaletteMode::GotoLine);
                }
            }
            SelectTheme => self.open_palette(PaletteMode::Themes),
            SelectLanguage => {
                if self.editor().is_some() {
                    self.open_palette(PaletteMode::Languages);
                }
            }
            SaveAs => {
                if self.editor().is_some() {
                    self.open_palette(PaletteMode::SaveAs);
                }
            }
            NextTheme => {
                let names = theme::theme_names();
                let i = names
                    .iter()
                    .position(|n| *n == self.theme.name)
                    .unwrap_or(0);
                let next = names[(i + 1) % names.len()];
                self.set_theme(next);
                self.toast(format!("Theme: {next}"), ToastKind::Info);
            }
            NewFile => {
                self.editors.push(Editor::new(Document::empty()));
                self.active = self.editors.len() - 1;
                self.focus = Focus::Editor;
            }
            Save => self.save_active(),
            SaveAll => {
                let (saved, errors, untitled) = self.save_dirty_documents();
                let had_errors = !errors.is_empty();
                let mut problems = errors;
                if untitled > 0 {
                    problems.push(format!("{untitled} untitled buffer(s) still need Save As"));
                }
                if !problems.is_empty() {
                    self.toast(
                        format!("Save All: {saved} file(s) saved; {}", problems.join("; ")),
                        if had_errors {
                            ToastKind::Error
                        } else {
                            ToastKind::Info
                        },
                    );
                } else if saved > 0 {
                    self.toast(format!("Saved {saved} file(s)"), ToastKind::Success);
                } else {
                    self.toast("No unsaved files to save", ToastKind::Info);
                }
            }
            CloseTab => self.request_close(PendingClose::Tab(self.active)),
            Quit => self.request_close(PendingClose::Quit),
            NextTab | PrevTab => {
                if !self.editors.is_empty() {
                    let n = self.editors.len();
                    self.active = if cmd == NextTab {
                        (self.active + 1) % n
                    } else {
                        (self.active + n - 1) % n
                    };
                    self.focus = Focus::Editor;
                }
            }
            ToggleSidebar => {
                self.show_sidebar = !self.show_sidebar;
                if !self.show_sidebar && self.focus == Focus::Explorer {
                    self.focus = Focus::Editor;
                }
            }
            FocusExplorer => {
                if self.focus == Focus::Explorer && !self.editors.is_empty() {
                    self.focus = Focus::Editor;
                } else {
                    self.show_sidebar = true;
                    self.focus = Focus::Explorer;
                }
            }
            ToggleMinimap => self.settings.minimap = !self.settings.minimap,
            AgentToggle => {
                if self.show_agent && self.focus == Focus::Agent {
                    self.show_agent = false;
                    self.agent_expanded = false;
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                } else {
                    self.show_agent = true;
                    self.focus = Focus::Agent;
                    if self.compact {
                        self.show_sidebar = false;
                    }
                }
            }
            AgentNewChat => {
                self.local_diagnostics = None;
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
                self.agent_selection = None;
                self.agent_selection_text = String::new();
                self.drag = None;
                self.agent_expanded = false;
                self.cancel_automation();
                self.agent.cancel();
                self.agent.new_chat();
                self.show_agent = true;
                self.focus = Focus::Agent;
            }
            AgentStop => {
                self.agent.cancel();
                self.cancel_automation();
                self.agent.stop();
                self.agent.entries.push(agent::Entry::Notice{text:"Stopped this task tree. Partial edits were kept for review; no side effects were automatically retried. Conversation context is preserved—type 'continue' or ask a follow-up to resume.".into(),error:false});
            }
            AgentDiagnostics => {
                self.local_diagnostics = None;
                self.diagnostics_loading = true;
                self.show_agent = true;
                self.agent_expanded = true;
                self.agent.scroll = 0;
                let (tx, rx) = std::sync::mpsc::channel();
                self.diagnostics_rx = Some(rx);
                let options = self.agent.options.clone();
                let local = self.agent.local_inference.clone();
                let endpoint = local
                    .as_ref()
                    .map(|local| local.endpoint.clone())
                    .unwrap_or_else(|| crate::provider::local_endpoint(&options));
                let requested_model = if let Some(local) = local.as_ref() {
                    local.requested_model.clone()
                } else if options.uses_local() || options.provider == "auto" {
                    self.agent
                        .model
                        .clone()
                        .filter(|model| !model.trim().is_empty())
                        .or_else(|| {
                            (!options.model.trim().is_empty()).then(|| options.model.clone())
                        })
                        .unwrap_or_default()
                } else {
                    // A custom provider's model id is not a local ONNX model
                    // id. Local failover starts with the built-in default.
                    String::new()
                };
                let log_path = crate::local_server::log_path();
                if let Err(e) = std::thread::Builder::new()
                    .name("termed-onnx-diagnostics".into())
                    .spawn(move || {
                        let report =
                            crate::local_server::diagnose(&endpoint, &requested_model, &log_path);
                        let _ = tx.send(report);
                    })
                {
                    self.diagnostics_loading = false;
                    self.diagnostics_rx = None;
                    self.toast(
                        format!("Cannot start local diagnostics: {e}"),
                        ToastKind::Error,
                    );
                }
            }
            AgentModel => {
                if self.agent.models.is_empty() {
                    self.toast(
                        "Send a first message to load the model list",
                        ToastKind::Info,
                    );
                } else {
                    self.open_palette(PaletteMode::AgentModels);
                }
            }
            AgentPick => {
                self.agent.available = agent::detect_agents();
                if self.agent.available.is_empty() {
                    self.show_agent = true;
                    self.agent.state = AgentState::NoAgent;
                } else {
                    self.open_palette(PaletteMode::AgentPicker);
                }
            }
            ToggleWordWrap => {
                let on = !self.word_wrap();
                self.settings.word_wrap = Some(on);
                let state = if on { "on" } else { "off" };
                self.toast(format!("Word wrap {state}"), ToastKind::Info);
            }
            ToggleToolbar => self.settings.toolbar = Some(!self.toolbar_visible()),
            ToggleSelectMode => {
                self.mods.shift = if self.mods.select_mode() {
                    Latch::Off
                } else {
                    Latch::Locked
                };
                if !self.editors.is_empty() {
                    self.focus = Focus::Editor;
                }
            }
            NewTerminal => self.new_terminal(),
            FocusNextTerminal | FocusPrevTerminal => {
                if cmd == FocusNextTerminal {
                    self.dock.focus_next();
                } else {
                    self.dock.focus_prev();
                }
                if let Some(id) = self.dock.focused {
                    self.focus_terminal(id);
                }
            }
            ToggleTerminalDock => {
                self.dock.dock_focused(DockEdge::Bottom);
                if let Some(id) = self.dock.focused {
                    self.focus_terminal(id);
                }
            }
            CloseTerminal => self.close_focused_terminal(),
            ToggleWhitespace => self.settings.whitespace = !self.settings.whitespace,
            ToggleIndentGuides => self.settings.indent_guides = !self.settings.indent_guides,
            ToggleLineNumbers => self.settings.line_numbers = !self.settings.line_numbers,
            RefreshExplorer => self.explorer.refresh(),
            RevealInExplorer => {
                if let Some(p) = self.editor().and_then(|e| e.doc.path.clone()) {
                    self.show_sidebar = true;
                    self.explorer.reveal(&p);
                    self.explorer
                        .ensure_visible(self.layout.sidebar_list.height as usize);
                    self.focus = Focus::Explorer;
                }
            }
            FindInFiles => self.open_search(false),
            ReplaceInFiles => self.open_search(true),
            Plugins => self.open_palette(PaletteMode::Plugins),
            Settings => self.open_palette(PaletteMode::Settings),
            AgentSettings => self.open_palette(PaletteMode::AgentSettings),
            OnnxRuntimeMode => {
                if let Err(e) = self.select_field(
                    crate::management::Field::OnnxPreset,
                    "ONNX runtime mode (preset)",
                    false,
                ) {
                    self.toast(format!("ONNX runtime mode: {e:#}"), ToastKind::Error);
                }
            }
            SubAgents => self.open_palette(PaletteMode::SubAgents),
            Skills => self.open_palette(PaletteMode::Skills),
            Find | Replace => {
                self.search.visible = false;
                self.find.visible = true;
                self.find.show_replace = cmd == Replace;
                self.find.on_replace = false;
                if let Some(e) = self.editor() {
                    let sel = e.selected_text();
                    if !sel.is_empty() && !sel.contains('\n') {
                        self.find.query = sel;
                    } else if sel.is_empty()
                        && let Some((s, en)) = e.word_at(e.sel.head)
                    {
                        self.find.query = e.doc.rope.slice(s..en).to_string();
                    }
                }
                self.find.query_cursor = self.find.query.chars().count();
                self.find.query_selected = !self.find.query.is_empty();
                self.focus = Focus::Find;
                self.update_find();
                self.find_jump(true, true);
            }
            FindNext | FindPrev => {
                if self.find.query.is_empty() {
                    self.run(Find);
                } else {
                    self.update_find();
                    self.find_jump(cmd == FindNext, false);
                }
            }
            ConvertIndentToSpaces | ConvertIndentToTabs => {
                self.convert_indent(cmd == ConvertIndentToTabs)
            }
            ToggleLineEnding => {
                if let Some(e) = self.editor_mut() {
                    e.doc.line_ending = match e.doc.line_ending {
                        LineEnding::Lf => LineEnding::CrLf,
                        LineEnding::CrLf => LineEnding::Lf,
                    };
                    e.doc.mark_modified();
                    let le = e.doc.line_ending;
                    let label = le.label();
                    self.toast(format!("Line endings: {label}"), ToastKind::Info);
                }
            }
            GotoBracket => {
                let bg = self.theme.palette.bg;
                if let Some(e) = self.editors.get_mut(self.active) {
                    let (line, _) = e.cursor();
                    e.hl.ensure(&e.doc.rope, line + 5000, &self.theme.syntax, bg);
                    e.jump_to_bracket();
                    e.scroll_into_view();
                }
            }
            Paste if self.paste_targets_input() => {
                let text = self.clipboard.get();
                self.on_paste(&text);
            }
            Undo | Redo | Cut | Copy | Paste | SelectAll | SelectLine | SelectNextOccurrence
            | ToggleComment | Indent | Outdent | MoveLineUp | MoveLineDown | DuplicateLineDown
            | DuplicateLineUp | DeleteLine | InsertLineBelow | InsertLineAbove => {
                if matches!(cmd, Cut | Copy) && self.focus == Focus::Agent {
                    // Nothing in the transcript can be cut; copy only.
                    self.agent_copy_selection();
                    return;
                }
                self.edit_command(cmd)
            }
            // Code intelligence: editor-independent flows (context menu,
            // semantic search, project review) dispatch straight through.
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
            ReopenClosedTab => {
                if let Some(path) = self.closed_tabs.pop() {
                    self.open_file(&path);
                } else {
                    self.toast("No closed tab to reopen", ToastKind::Info);
                }
            }
            SetupCheck => self.setup_check(),
            ModelManager => self.model_manager(),
            IntentCompiler => self.ludicrous("L-01"),
            CounterfactualBranching => self.ludicrous("L-02"),
            ProofCarryingEdits => self.ludicrous("L-03"),
            SemanticTimeMachine => self.ludicrous("L-04"),
            LivingSpecification => self.ludicrous("L-05"),
            AdversarialTwin => self.ludicrous("L-06"),
            CostLatencyOracle => self.ludicrous("L-07"),
            MemoryPalace => self.ludicrous("L-08"),
            SkillForge => self.ludicrous("L-09"),
            WholeRepoRefactor => self.ludicrous("L-10"),
            BugOracle => self.ludicrous("L-11"),
            TestSynthesizer => self.ludicrous("L-12"),
            DependencySurgeon => self.ludicrous("L-13"),
            PerformanceProphet => self.ludicrous("L-14"),
            NaturalLanguageDebugger => self.ludicrous("L-15"),
            ArchitectureCartographer => self.ludicrous("L-16"),
            GhostTelepathy => self.ludicrous("L-17"),
            MeetingToCode => self.ludicrous("L-18"),
            SelfHealingBuild => self.ludicrous("L-19"),
            SovereigntyDashboard => self.ludicrous("L-20"),
            Completion => self.lsp_completion(true),
            Hover => self.lsp_hover(),
            SignatureHelp => self.lsp_signature_help(),
            CodeActions => self.lsp_code_actions(),
            FormatDocument => {
                if !self.lsp_format(false) {
                    self.toast(
                        "No language server formatter for this file",
                        ToastKind::Info,
                    );
                }
            }
            DocumentSymbols => self.lsp_document_symbols(),
            WorkspaceSymbols => self.lsp_workspace_symbols(""),
            Problems => self.lsp_problems(),
            NextDiagnostic => self.lsp_next_diagnostic(true),
            PrevDiagnostic => self.lsp_next_diagnostic(false),
            GotoTypeDefinition => {
                let word = self
                    .symbol_under_caret()
                    .map(|w| w.text)
                    .unwrap_or_default();
                if !self.lsp_navigate("textDocument/typeDefinition", &word) {
                    self.toast(
                        "No type definition from language server — showing definition",
                        ToastKind::Info,
                    );
                    self.goto_definition();
                }
            }
            GotoImplementation => {
                let word = self
                    .symbol_under_caret()
                    .map(|w| w.text)
                    .unwrap_or_default();
                if !self.lsp_navigate("textDocument/implementation", &word) {
                    self.toast(
                        "No implementation from language server — showing definition",
                        ToastKind::Info,
                    );
                    self.goto_definition();
                }
            }
            ToggleBookmark => self.toggle_bookmark(),
            NextBookmark => self.goto_bookmark(true),
            PrevBookmark => self.goto_bookmark(false),
            ToggleZenMode => self.toggle_zen(),
            TrimTrailingWhitespace => self
                .transform_selected_lines("Trimmed trailing whitespace", |lines| {
                    lines.into_iter().map(|l| l.trim_end().to_owned()).collect()
                }),
            RemoveEmptyLines => self.transform_selected_lines("Removed empty lines", |lines| {
                lines.into_iter().filter(|l| !l.trim().is_empty()).collect()
            }),
            JoinLines => self.transform_selected_lines("Joined lines", |lines| {
                vec![
                    lines
                        .iter()
                        .map(|l| l.trim())
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                ]
            }),
            UppercaseSelection => self.transform_selection_text("Uppercase", |t| t.to_uppercase()),
            LowercaseSelection => self.transform_selection_text("Lowercase", |t| t.to_lowercase()),
            SnakeCaseSelection => self.transform_selection_text("snake_case", |t| {
                let mut out = String::new();
                let mut prev_lower = false;
                for c in t.chars() {
                    if c.is_alphanumeric() {
                        if c.is_uppercase() && prev_lower && !out.ends_with('_') {
                            out.push('_');
                        }
                        out.extend(c.to_lowercase());
                        prev_lower = c.is_lowercase() || c.is_numeric();
                    } else {
                        if !out.is_empty() && !out.ends_with('_') {
                            out.push('_');
                        }
                        prev_lower = false;
                    }
                }
                out.trim_matches('_').to_owned()
            }),
            CamelCaseSelection => self.transform_selection_text("camelCase", |t| {
                let mut out = String::new();
                let mut upper_next = false;
                for c in t.chars() {
                    if c.is_alphanumeric() {
                        if upper_next && !out.is_empty() {
                            out.extend(c.to_uppercase());
                        } else {
                            out.extend(c.to_lowercase());
                        }
                        upper_next = false;
                    } else {
                        upper_next = true;
                    }
                }
                out
            }),
            ExpandSelection => self.expand_selection(),
            CloseOtherEditors => self.close_editors("others"),
            CloseEditorsToRight => self.close_editors("right"),
            CloseSavedEditors => self.close_editors("saved"),
            TogglePinTab => {
                if let Some(e) = self.editor() {
                    let id = e.doc.id;
                    let name = e.doc.name();
                    if let Some(i) = self.pinned_tabs.iter().position(|p| *p == id) {
                        self.pinned_tabs.remove(i);
                        self.toast(format!("Unpinned {name}"), ToastKind::Info);
                    } else {
                        self.pinned_tabs.push(id);
                        self.toast(format!("Pinned {name}"), ToastKind::Success);
                    }
                }
            }
            JumpBack => self.jump_nav(false),
            JumpForward => self.jump_nav(true),
            DocumentStatistics => self.document_statistics(),
            FormatSelection => self.format_selection(),
            RestartLanguageServers => {
                let n = self.lsp.restart_all();
                self.toast(
                    format!("Restarted language servers ({n} stopped; they relaunch on demand)"),
                    ToastKind::Success,
                );
            }
            ToggleReducedMotion => {
                self.reduced_motion = !self.reduced_motion;
                self.toast(
                    if self.reduced_motion {
                        "Reduced motion on — neon animation paused"
                    } else {
                        "Reduced motion off"
                    },
                    ToastKind::Info,
                );
            }
            ZoomIn | ZoomOut | ZoomReset => {
                self.zoom = match cmd {
                    ZoomIn => (self.zoom * 1.1).min(2.5),
                    ZoomOut => (self.zoom / 1.1).max(0.5),
                    _ => 1.0,
                };
                self.save_session();
                self.toast(
                    format!("Zoom {:.0}% (desktop font)", self.zoom * 100.0),
                    ToastKind::Info,
                );
            }
            // ---- UE round 2 (UE-21..UE-40) ----
            ClearAllBookmarks => {
                let n = self.bookmarks.len();
                self.bookmarks.clear();
                self.toast(format!("Cleared {n} bookmark(s)"), ToastKind::Info);
            }
            ShrinkSelection => self.shrink_selection(),
            TitleCaseSelection => self.transform_selection_text("Title Case", |t| {
                t.split_inclusive(|c: char| !c.is_alphanumeric())
                    .map(|w| {
                        let mut cs = w.chars();
                        match cs.next() {
                            Some(f) => {
                                f.to_uppercase().collect::<String>() + &cs.as_str().to_lowercase()
                            }
                            None => String::new(),
                        }
                    })
                    .collect()
            }),
            KebabCaseSelection => self.transform_selection_text("kebab-case", |t| {
                let mut out = String::new();
                let mut prev_lower = false;
                for c in t.chars() {
                    if c.is_alphanumeric() {
                        if c.is_uppercase() && prev_lower && !out.ends_with('-') {
                            out.push('-');
                        }
                        out.extend(c.to_lowercase());
                        prev_lower = c.is_lowercase() || c.is_numeric();
                    } else {
                        if !out.is_empty() && !out.ends_with('-') {
                            out.push('-');
                        }
                        prev_lower = false;
                    }
                }
                out.trim_matches('-').to_owned()
            }),
            PascalCaseSelection => self.transform_selection_text("PascalCase", |t| {
                let mut out = String::new();
                let mut upper_next = true;
                for c in t.chars() {
                    if c.is_alphanumeric() {
                        if upper_next {
                            out.extend(c.to_uppercase());
                        } else {
                            out.extend(c.to_lowercase());
                        }
                        upper_next = false;
                    } else {
                        upper_next = true;
                    }
                }
                out
            }),
            InvertCaseSelection => self.transform_selection_text("Invert case", |t| {
                t.chars()
                    .flat_map(|c| {
                        if c.is_uppercase() {
                            c.to_lowercase().collect::<Vec<_>>()
                        } else {
                            c.to_uppercase().collect::<Vec<_>>()
                        }
                    })
                    .collect()
            }),
            ToggleCursorLineHighlight => {
                self.cursor_line_highlight = !self.cursor_line_highlight;
                self.save_session();
                self.toast(
                    format!(
                        "Cursor line highlight {}",
                        if self.cursor_line_highlight {
                            "on"
                        } else {
                            "off"
                        }
                    ),
                    ToastKind::Info,
                );
            }
            ToggleRelativeLineNumbers => {
                self.relative_line_numbers = !self.relative_line_numbers;
                self.save_session();
                self.toast(
                    format!(
                        "Relative line numbers {}",
                        if self.relative_line_numbers {
                            "on"
                        } else {
                            "off"
                        }
                    ),
                    ToastKind::Info,
                );
            }
            ToggleBracketPairHighlight => {
                self.bracket_pair_highlight = !self.bracket_pair_highlight;
                self.save_session();
                self.toast(
                    format!(
                        "Bracket pair highlight {}",
                        if self.bracket_pair_highlight {
                            "on"
                        } else {
                            "off"
                        }
                    ),
                    ToastKind::Info,
                );
            }
            IncrementNumber => self.adjust_number(1),
            DecrementNumber => self.adjust_number(-1),
            TransposeCharacters => self.transpose_characters(),
            DuplicateSelection => self.duplicate_selection(),
            EnsureFinalNewline => self.ensure_final_newline(),
            HighlightAllOccurrences => self.highlight_all_occurrences(),
            ToggleInlayHints => {
                self.preferences.intellisense.inlay_hints =
                    !self.preferences.intellisense.inlay_hints;
                self.toast(
                    format!(
                        "Inlay hints {}",
                        if self.preferences.intellisense.inlay_hints {
                            "on"
                        } else {
                            "off"
                        }
                    ),
                    ToastKind::Info,
                );
            }
            CopyGitBranch => match self.git_branch.clone() {
                Some(b) => {
                    self.clipboard.set(b.clone(), false);
                    self.toast(format!("Copied branch {b}"), ToastKind::Success);
                }
                None => self.toast("No git branch for this workspace", ToastKind::Info),
            },
            // ---- UE round 3 (UE-41..UE-60) ----
            ListBookmarks => {
                if self.bookmarks.is_empty() {
                    self.toast("No bookmarks — toggle one first", ToastKind::Info);
                } else {
                    self.open_palette(PaletteMode::Bookmarks);
                }
            }
            ListOpenEditors => {
                if self.editors.is_empty() {
                    self.toast("No open editors", ToastKind::Info);
                } else {
                    self.open_palette(PaletteMode::OpenEditors);
                }
            }
            CloseAllEditors => self.close_editors("all"),
            MoveTabLeft => self.move_tab(false),
            MoveTabRight => self.move_tab(true),
            RecenterCursor => {
                if let Some(e) = self.editor_mut() {
                    e.center_on_cursor();
                }
            }
            NextParagraph => self.goto_paragraph(true),
            PrevParagraph => self.goto_paragraph(false),
            DeleteToLineStart => self.delete_to_line_edge(true),
            DeleteToLineEnd => self.delete_to_line_edge(false),
            TransposeLines => self.transpose_lines(),
            FormatJsonSelection => self.json_selection(true),
            MinifyJsonSelection => self.json_selection(false),
            ToggleFormatOnSave => {
                self.preferences.intellisense.format_on_save =
                    !self.preferences.intellisense.format_on_save;
                let on = self.preferences.intellisense.format_on_save;
                let prefs = self.preferences.clone();
                match self.save_preferences(prefs) {
                    Ok(()) => self.toast(
                        format!("Format on save {}", if on { "on" } else { "off" }),
                        ToastKind::Info,
                    ),
                    Err(e) => self.toast(
                        format!(
                            "Format on save {} (not saved: {e:#})",
                            if on { "on" } else { "off" }
                        ),
                        ToastKind::Error,
                    ),
                }
            }
            CopyGitCommitHash => match git_head_hash(&self.explorer.root) {
                Some(hash) => {
                    self.clipboard.set(hash.clone(), false);
                    self.toast(
                        format!("Copied commit {}", &hash[..hash.len().min(12)]),
                        ToastKind::Success,
                    );
                }
                None => self.toast("No git commit found for this workspace", ToastKind::Info),
            },
            SendSelectionToAgent => self.send_selection_to_agent(),
            ToggleHighContrastTheme => {
                if self.theme.name == "High Contrast" {
                    let back = self
                        .pre_high_contrast_theme
                        .take()
                        .unwrap_or_else(|| "Visual Studio Dark".to_owned());
                    self.set_theme(&back);
                    self.toast(format!("High contrast off — {back}"), ToastKind::Info);
                } else {
                    self.pre_high_contrast_theme = Some(self.theme.name.clone());
                    self.set_theme("High Contrast");
                    self.toast("High contrast on", ToastKind::Info);
                }
                self.persist_editor_preferences();
            }
            // ---- UE round 4 (UE-61..UE-80) ----
            ClearRecentFiles => {
                let n = self.recent_files.len();
                self.recent_files.clear();
                self.save_session();
                self.toast(
                    if n == 0 {
                        "Recent files already empty".to_owned()
                    } else {
                        format!("Cleared {n} recent file(s)")
                    },
                    ToastKind::Info,
                );
            }
            NextChange => self.goto_change(true),
            PrevChange => self.goto_change(false),
            SelectParagraph => self.select_paragraph(),
            SelectInsideBrackets => self.select_inside_brackets(),
            SendDiagnosticsToAgent => self.send_diagnostics_to_agent(),
            ToggleDiagnosticsGutter => {
                self.preferences.intellisense.diagnostics_gutter =
                    !self.preferences.intellisense.diagnostics_gutter;
                let on = self.preferences.intellisense.diagnostics_gutter;
                let prefs = self.preferences.clone();
                match self.save_preferences(prefs) {
                    Ok(()) => self.toast(
                        format!("Diagnostics gutter {}", if on { "on" } else { "off" }),
                        ToastKind::Info,
                    ),
                    Err(e) => self.toast(
                        format!(
                            "Diagnostics gutter {} (not saved: {e:#})",
                            if on { "on" } else { "off" }
                        ),
                        ToastKind::Error,
                    ),
                }
            }
            InsertTimestamp => self.insert_at_caret(&utc_timestamp_now(), "Inserted UTC timestamp"),
            InsertUuid => self.insert_at_caret(&new_uuid_v4(), "Inserted UUID"),
            // ---- UE round 5 (UE-81..UE-100) ----
            SortLinesNatural => {
                self.transform_selected_lines("Sorted lines (natural)", |mut lines| {
                    lines.sort_by(|a, b| natural_cmp(a, b));
                    lines
                })
            }
            ToggleDiagnosticsUnderline => self
                .toggle_intellisense_pref("Diagnostics underline", |c| {
                    &mut c.diagnostics_underline
                }),
            ToggleSemanticTokens => {
                self.toggle_intellisense_pref("Semantic tokens", |c| &mut c.semantic_tokens)
            }
            ToggleSignatureHelp => {
                self.toggle_intellisense_pref("Signature help", |c| &mut c.signature_help)
            }
            RefreshGitBranch => {
                self.git_branch = git_branch(&self.explorer.root);
                match &self.git_branch {
                    Some(b) => self.toast(format!("Git branch: {b}"), ToastKind::Info),
                    None => self.toast("No git branch for this workspace", ToastKind::Info),
                }
            }
            ClearBookmarksInFile => self.clear_bookmarks_in_file(),
            CopyCurrentLine => self.copy_current_line(false),
            CutCurrentLine => self.copy_current_line(true),
            SelectWord => self.select_word(),
            // ---- UE round 6 (UE-101..UE-120) ----
            ToggleCompletionAutoTrigger => self
                .toggle_intellisense_pref("Completion auto-trigger", |c| {
                    &mut c.completion_auto_trigger
                }),
            ToggleDiagnostics => {
                self.toggle_intellisense_pref("Diagnostics", |c| &mut c.diagnostics)
            }
            ToggleCompletionSnippets => {
                self.toggle_intellisense_pref("Completion snippets", |c| &mut c.completion_snippets)
            }
            ToggleGhostCompletions => self.toggle_ghost_completions(),
            MlcInvoke => self.mlc_trigger(true),
            MlcAcceptAll => self.mlc_accept(crate::core::multiline_completion::Accept::All),
            MlcAcceptLine => self.mlc_accept(crate::core::multiline_completion::Accept::Line),
            MlcAcceptBlock => self.mlc_accept(crate::core::multiline_completion::Accept::Block),
            MlcAcceptWord => self.mlc_accept(crate::core::multiline_completion::Accept::Word),
            MlcNext => self.mlc_cycle(true),
            MlcPrev => self.mlc_cycle(false),
            MlcDismiss => self.mlc_dismiss(),
            MlcCyclePreset => self.mlc_cycle_preset(),
            MlcPanel => self.mlc_panel(),
            SelectInsideQuotes => self.select_inside_quotes(),
            // ---- UE round 7 (UE-121..UE-140) ----
            ToggleIntellisense => self.toggle_intellisense_pref("IntelliSense", |c| &mut c.enabled),
            ToggleCargoCompletion => {
                self.toggle_intellisense_pref("Cargo completion", |c| &mut c.cargo_completion)
            }
            // ---- UE round 8 (UE-141..UE-160) ----
            ToggleRustProcMacro => self
                .toggle_intellisense_pref("rust-analyzer proc macros", |c| &mut c.rust_proc_macro),
            ToggleRustAutoImport => self
                .toggle_intellisense_pref("rust-analyzer auto-import", |c| &mut c.rust_autoimport),
            ToggleRustPostfix => self
                .toggle_intellisense_pref("rust-analyzer postfix completion", |c| {
                    &mut c.rust_postfix
                }),
            // ---- UE round 9 (UE-161..UE-180) ----
            ToggleRustAllFeatures => self
                .toggle_intellisense_pref("rust-analyzer all features", |c| {
                    &mut c.rust_all_features
                }),
            CycleRustCheck => self.cycle_rust_check(),
            // ---- UE round 10 (UE-181..UE-200) ----
            // ---- UE round 11 (UE-201..UE-220): invented AI menus ----
            OpenAiMenu => self.open_ai_menu(),
            ToggleAiMenus => self.toggle_ai_menus(),
            CycleAiMenuCap => self.cycle_ai_menu_cap(),
            // ---- UE round 12 (UE-221..UE-240) ----
            OpenAiTerminalMenu => {
                self.open_ai_menu_origin(crate::core::ai_menu::MenuOrigin::Terminal)
            }
            OpenAiProblemsMenu => {
                self.open_ai_menu_origin(crate::core::ai_menu::MenuOrigin::Problems)
            }
            OpenAiGitMenu => self.open_ai_menu_origin(crate::core::ai_menu::MenuOrigin::Git),
            OpenAiAgentMenu => self.open_ai_menu_origin(crate::core::ai_menu::MenuOrigin::Agent),
            ClearAiPickHistory => {
                self.ai_pick_history.clear();
                self.save_session();
                self.toast("Invented-action pick history cleared", ToastKind::Info);
            }
            ExplorerNewFile => self.explorer_prompt(false),
            ExplorerNewFolder => self.explorer_prompt(true),
            ExplorerRename => self.explorer_rename_prompt(),
            ExplorerDelete => self.explorer_delete_prompt(),
            ToggleFold => self.toggle_fold(),
            FoldAll => self.set_all_folds(true),
            UnfoldAll => self.set_all_folds(false),
            ToggleStickyScroll => {
                self.preferences.editor.sticky_scroll = !self.preferences.editor.sticky_scroll;
                let on = self.preferences.editor.sticky_scroll;
                let prefs = self.preferences.clone();
                let _ = self.save_preferences(prefs);
                self.toast(
                    format!("Sticky scroll {}", if on { "on" } else { "off" }),
                    ToastKind::Info,
                );
            }
            // ---- UE round 13 (UE-241..UE-260) ----
            // ---- UE round 14 (UE-261..UE-280): flagship subsystems ----
            ScmStatus => self.scm_status_list(),
            ScmStageCurrentFile => self.scm_stage_current(),
            ScmStageAll => self.scm_simple("Staged all changes", |root| {
                crate::core::scm::stage_all(root).map(|()| String::new())
            }),
            ScmUnstageAll => self.scm_simple("Unstaged all changes", |root| {
                crate::core::scm::unstage_all(root).map(|()| String::new())
            }),
            ScmCommit => self.prompt_edit(
                "Commit",
                "Commits staged changes; stage first if needed",
                "",
                crate::management::EditTarget::ScmCommit,
            ),
            ScmDiffStat => self.scm_diff_stat(),
            ScmStashPush => {
                self.scm_simple("Stashed", |root| crate::core::scm::stash_push(root, None))
            }
            ScmStashPop => {
                self.scm_simple("Stash popped", |root| crate::core::scm::stash_pop(root))
            }
            ScmStashList => self.scm_stash_list(),
            ScmBlameLine => self.scm_blame_line(),
            ScmHistory => self.scm_history(),
            ScmSwitchBranch => self.scm_branch_list(),
            ScmCreateBranch => self.prompt_edit(
                "Create Branch",
                "New branch name; switches to it",
                "",
                crate::management::EditTarget::ScmCreateBranch,
            ),
            MacroRecord => {
                self.macro_recorder.start();
                self.toast(
                    "Recording macro — run commands, then Macro: Stop Recording",
                    ToastKind::Info,
                );
            }
            MacroStop => {
                let steps = self.macro_recorder.stop();
                let n = steps.len();
                if n > 0 {
                    self.macro_last = steps;
                }
                self.toast(
                    format!("Macro stopped: {n} step(s) recorded"),
                    ToastKind::Success,
                );
            }
            MacroPlayLast => {
                let steps = self.macro_last.clone();
                self.play_macro(&steps);
            }
            MacroList => self.macro_list(false),
            MacroSaveLast => {
                if self.macro_last.is_empty() {
                    self.toast("Record a macro first", ToastKind::Info);
                } else {
                    self.prompt_edit(
                        "Save Macro As",
                        "Name for the last recording",
                        "",
                        crate::management::EditTarget::MacroSaveLast,
                    );
                }
            }
            MacroDelete => self.macro_list(true),
            KeybindingsReload => self.keybindings_reload(true),
            KeybindingsOpenFile => self.keybindings_open_file(),
            KeybindingsList => self.keybindings_list(),
            WorkspaceIndexSearch => self.workspace_symbol_list(),
            WorkspaceIndexRebuild => {
                self.workspace_index = None;
                self.ensure_workspace_index();
                if let Some(ix) = &self.workspace_index {
                    self.toast(ix.summary(), ToastKind::Success);
                }
            }
            TestExplorer => self.test_explorer_list(),
            TestRunAll => self.test_run_all(),
            TestResultsSummary => self.test_results_summary(),
            BreakpointToggle => self.breakpoint_toggle(),
            BreakpointList => self.breakpoint_list(),
            BreakpointCondition => self.breakpoint_condition_prompt(),
            BreakpointClearAll => {
                let n = self.breakpoints.clear_all();
                self.save_breakpoints();
                self.toast(format!("Cleared {n} breakpoint(s)"), ToastKind::Info);
            }
            LaunchConfigs => self.launch_config_list(),
            SplitVertical => self.split_editor(crate::core::splits::SplitDirection::Vertical),
            SplitHorizontal => self.split_editor(crate::core::splits::SplitDirection::Horizontal),
            SplitClose => self.split_close(),
            SplitFocusNext => self.split_focus_next(),
            SplitEqualize => {
                self.split_layout.equalize();
                self.toast(self.split_summary(), ToastKind::Info);
            }
            SplitResizeGrow => {
                self.split_layout.resize_active(0.05);
                self.toast(self.split_summary(), ToastKind::Info);
            }
            SplitResizeShrink => {
                self.split_layout.resize_active(-0.05);
                self.toast(self.split_summary(), ToastKind::Info);
            }
            DataTableView => self.data_table_view(),
            DataTableSort => self.data_table_columns(),
            PerfReport => self.perf_report(),
            PerfClear => {
                self.perf.clear();
                self.toast("Performance samples cleared", ToastKind::Info);
            }
            ExplorerCopy => self.explorer_clip(false),
            ExplorerCut => self.explorer_clip(true),
            ExplorerPaste => self.explorer_paste(),
            ExplorerDuplicate => self.explorer_duplicate(),
            // ---- UE round 15 (UE-281..UE-300) ----
            DebugLaunchLive => self.debug_launch_live(),
            DebugContinue => self.debug_control("continue"),
            DebugStepOver => self.debug_control("next"),
            DebugStepIn => self.debug_control("step-in"),
            DebugStepOut => self.debug_control("step-out"),
            DebugPause => self.debug_control("pause"),
            DebugStop => {
                if let Some(mut session) = self.dap_session.take() {
                    session.disconnect();
                    self.dap_stopped = None;
                    self.toast("Debug session stopped", ToastKind::Info);
                } else {
                    self.toast("No live debug session", ToastKind::Info);
                }
            }
            DebugCallStack => self.debug_call_stack(),
            DebugVariables => self.debug_variables(),
            DebugEvaluate => self.prompt_edit(
                "Evaluate Expression",
                "Evaluated in the stopped frame (repl context)",
                "",
                crate::management::EditTarget::DebugEvaluate,
            ),
            DebugOutput => self.debug_output(),
            ScmDiffHunks => self.scm_diff_hunks(),
            ScmConflicts => self.scm_conflicts(),
            IndexRefresh => self.index_refresh(),
            IndexedReferences => self.indexed_references(),
            WorkspaceRename => {
                if let Some(word) = self.symbol_under_caret() {
                    self.prompt_edit(
                        "Rename Across Workspace",
                        "New name; a preview list opens before anything is written",
                        &word.text,
                        crate::management::EditTarget::WorkspaceRename {
                            old: word.text.clone(),
                        },
                    );
                } else {
                    self.toast("Put the cursor on a name first", ToastKind::Info);
                }
            }
            TestRunStructured => self.test_run_structured_live(),
            TestRerunFailed => self.test_rerun_failed_live(),
            TestStatus => self.test_status_list_live(),
            TaskRun => self.task_run_list(),
            TaskProblems => self.task_problems_list(),
            HttpRun => self.http_run_list(false),
            HttpCopyCurl => self.http_run_list(true),
            DataTableQuery => self.prompt_edit(
                "Query Table with SQL",
                "SELECT * FROM t WHERE ... ORDER BY ... LIMIT ...",
                "SELECT * FROM t",
                crate::management::EditTarget::DataTableQuery,
            ),
            DataTableExport => self.data_table_export_list(),
            DataTableProfile => self.data_table_profile(),
            DataTablePivot => self.prompt_edit(
                "Pivot Table",
                "rowColumn, colColumn[, valueColumn]",
                "",
                crate::management::EditTarget::DataTablePivot,
            ),
            KeybindingRecord => {
                self.keybinding_recording = true;
                self.toast("Press the key chord to bind (Esc cancels)", ToastKind::Info);
            }
            MacroRepeat => self.prompt_edit(
                "Play Last Macro N Times",
                "Repeat count",
                "5",
                crate::management::EditTarget::MacroRepeat,
            ),
            MacroEditSteps => self.macro_edit_list(),
            MacroExport => self.macro_export_list(),
            MacroImport => self.macro_import_clipboard(),
            PerfGraph => self.perf_graph(),
            PerfStartup => self.perf_startup(),
            FoldToLevel => self.prompt_edit(
                "Fold to Level",
                "1 = only top-level regions stay open",
                "1",
                crate::management::EditTarget::FoldToLevel,
            ),
            ThemeAudit => self.theme_audit(),
            ThemeHarmonies => self.theme_harmonies(),
            ThemeExport => self.theme_export(),
            A11yAudit => self.a11y_audit(),
            ProfileList => self.profile_list(),
            ProfileSave => self.prompt_edit(
                "Save Settings as Profile",
                "Profile name",
                "",
                crate::management::EditTarget::ProfileSave,
            ),
            TrustWorkspace => self.trust_set(crate::core::profiles::Trust::Trusted),
            RestrictWorkspace => self.trust_set(crate::core::profiles::Trust::Restricted),
            SplitLayoutSave => self.split_layout_save(),
            SplitLayoutRestore => self.split_layout_restore(),
            SplitFocusPrev => self.split_focus_prev(),
            ReverseLines => self.transform_selected_lines("Reversed lines", |mut lines| {
                lines.reverse();
                lines
            }),
            CollapseBlankLines => self.transform_selected_lines("Collapsed blank lines", |lines| {
                let mut out: Vec<String> = Vec::new();
                let mut prev_blank = false;
                for l in lines {
                    let blank = l.trim().is_empty();
                    if blank && prev_blank {
                        continue;
                    }
                    prev_blank = blank;
                    out.push(l);
                }
                out
            }),
            CopyGitRemoteUrl => match git_remote_url(&self.explorer.root) {
                Some(url) => {
                    self.clipboard.set(url.clone(), false);
                    self.toast(format!("Copied remote {url}"), ToastKind::Success);
                }
                None => self.toast("No git remote found for this workspace", ToastKind::Info),
            },
            CopyDiagnostics => self.copy_diagnostics(),
            ToggleHover => self.toggle_intellisense_pref("Hover", |c| &mut c.hover),
            ToggleBoolean => self.transform_selection_text("Toggled boolean", toggle_boolean),
            TransformSelection => self.transform_list(),
            NotebookCells => self.notebook_cells(),
            NotebookExport => self.notebook_export_list(),
            CoverageReport => self.coverage_list(),
            CoverageUncovered => self.coverage_uncovered(),
            ExtensionsList => self.extensions_list(),
            ExtensionCommands => self.extension_commands_list(),
            RemoteHosts => self.remote_hosts_list(),
            RemoteConnect => self.prompt_edit(
                "Connect via SSH",
                "host alias from ~/.ssh/config, or user@host",
                "",
                crate::management::EditTarget::RemoteConnect,
            ),
            CollabPanel => self.collab_panel(),
            CollabAddComment => self.prompt_edit(
                "Comment on Selection",
                "Comment text for the selected lines",
                "",
                crate::management::EditTarget::CollabComment,
            ),
            HttpEnvironments => self.http_environments_list(),
            HttpHistory => self.http_history_list(),
            HttpAssertions => self.prompt_edit(
                "HTTP Assertions",
                "e.g. status == 200; json $.id exists (one per line in file, ; here)",
                "status == 200",
                crate::management::EditTarget::HttpAssertion,
            ),
            DebugWatch => self.debug_watch_list(),
            DebugConsole => self.debug_console_list(),
            NotebookRunAll => self.notebook_run_all(),
            ExtensionContributions => self.extension_contributions_list(),
            RemoteBrowse => self.remote_browse_start(),
            CollabSync => self.collab_sync(),
            HttpDiff => self.http_diff_last(),
            TaskWatchToggle => self.task_watch_toggle(),
            AiSemanticDiff => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::SemanticDiffReview)
            }
            AiSelfHealingBuild => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::SelfHealingBuild)
            }
            AiIntentArchaeology => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::IntentArchaeology)
            }
            AiCounterfactual => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::CounterfactualSimulation)
            }
            AgentRoster => self.agent_roster_list(),
            AgentContracts => self.agent_contracts_list(),
            AgentAdversarialReview => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::AdversarialReview)
            }
            AgentTrace => self.agent_trace_list(),
            McpHubPanel => self.mcp_hub_list(),
            McpUtility => self.mcp_utility_open(),
            McpPrompts => self.mcp_prompts_list(),
            McpResources => self.mcp_resources_list(),
            McpSampling => self.mcp_sampling_list(),
            RemoteSaveBack => self.remote_save_back(),
            ExtensionThemeApply => self.extension_theme_apply(),
            TaskOutputPanel => self.task_output_list(),
            DataGridPanel => self.data_grid_list(),
            DebugPanel => self.debug_panel_list(),
            // UE round 19: AI improvements only.
            AiAutonomyRoute => self.ai_autonomy_route_list(),
            AiRepoContext => self.ai_repo_context_list(),
            AiPatchProof => self.ai_patch_proof_list(),
            AiTrajectoryMonitor => self.ai_trajectory_list(),
            McpAuthorityLattice => self.mcp_authority_list(),
            AiRunEconomics => self.ai_run_economics_list(),
            AgentContractEnforce => self.agent_contract_enforce_list(),
            AgentMemoryPanel => self.agent_memory_list(),
            AgentMemoryRemember => self.agent_memory_remember(),
            AgentEditTransactions => self.agent_transactions_list(),
            McpLiveInventory => self.mcp_inventory_list(),
            McpToolTestCall => self.mcp_test_call_list(),
            AiSpecificationMining => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::SpecificationMining)
            }
            AiSecurityAdversary => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::SecurityAdversary)
            }
            AiPerformanceProphecy => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::PerformanceProphecy)
            }
            AiArchitectureOracle => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::ArchitectureOracle)
            }
            AiDependencyOmniscience => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::DependencyOmniscience)
            }
            AiTimeTravelDebug => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::TimeTravelDebug)
            }
            AiProgramSynthesis => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::ProgramSynthesis)
            }
            AiLivingDocumentation => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::LivingDocumentation)
            }
            // UE round 20: AI improvements only (UE-381..UE-400).
            AiVerificationGate => self.ai_verification_gate_list(),
            AiEvidencePortfolio => self.ai_evidence_portfolio_list(),
            AiUsageLedger => self.ai_usage_ledger_list(),
            AiRoutingCalibration => self.ai_routing_calibration_list(),
            AiContextBranches => self.ai_context_branches_list(),
            AiInterventionPlan => self.ai_intervention_plan_list(),
            McpSamplingAuthority => self.mcp_sampling_authority_list(),
            McpRootsElicitation => self.mcp_roots_elicitation_list(),
            McpServerCatalog => self.mcp_server_catalog_list(),
            McpReconnectHealth => self.mcp_reconnect_health_list(),
            A2aTaskStream => self.a2a_task_stream_list(),
            A2aFailureInjection => self.a2a_failure_injection_list(),
            AgentLiveRoster => self.agent_live_roster_list(),
            AgentExecutionPlans => self.agent_execution_plans_list(),
            AgentMemoryConsolidation => self.agent_memory_consolidation_list(),
            AiTranspilation => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::CrossLanguageTranspilation)
            }
            AiNaturalLanguageProgramming => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::NaturalLanguageProgramming)
            }
            AiWholeProgramRefactoring => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::WholeProgramRefactoring)
            }
            AiSemanticMerge => {
                self.ai_spine_task(crate::core::ai_spine::AiTaskKind::SemanticMergeResolution)
            }
            AiMenuEnrichment => self.ai_menu_enrichment_list(),
            // UE round 21: AI improvements only (UE-401..UE-420).
            AiTaskFoundry => self.ai_task_foundry_list(),
            AiEnvironmentCompetence => self.ai_environment_list(),
            AiProofObligations => self.ai_proof_obligations_list(),
            AiContextCompiler => self.ai_context_compiler_list(),
            AiTrajectoryPortfolio => self.ai_trajectory_portfolio_list(),
            AiMutationAdequacy => self.ai_mutation_adequacy_list(),
            AiFailureEarlyWarning => self.ai_failure_warning_list(),
            AiInjectionScanner => self.ai_injection_scanner_list(),
            McpCacheIdempotency => self.mcp_cache_idempotency_list(),
            McpCapabilityMatrix => self.mcp_capability_matrix_list(),
            McpResourceSubscriptions => self.mcp_resource_subscriptions_list(),
            A2aNegotiation => self.a2a_negotiation_list(),
            A2aTrustLedger => self.a2a_trust_ledger_list(),
            A2aCheckpointResume => self.a2a_checkpoint_list(),
            AgentCoEditLeases => self.agent_co_edit_leases_list(),
            AgentTraceReplayDiff => self.agent_trace_replay_diff_list(),
            AiProviderPareto => self.ai_provider_pareto_list(),
            AiIntentGraph => self.ai_intent_graph_list(),
            AiSandboxRecipe => self.ai_sandbox_recipe_list(),
            AiSettingsAudit => self.ai_settings_audit_list(),
            // UE round 22: AI improvements only (UE-421..UE-440).
            AiMutationExecution => self.ai_mutation_execution_list(),
            AiTraceRecorder => self.ai_trace_recorder_list(),
            AgentLeaseAcquisition => self.agent_lease_acquisition_list(),
            AiFoundryCorpus => self.ai_foundry_corpus_list(),
            AiProviderQuality => self.ai_provider_quality_list(),
            AiContextProvenance => self.ai_context_provenance_list(),
            AiPatchProofAttestation => self.ai_patchproof_attestation_list(),
            AiAuthorityAuditReplay => self.ai_authority_replay_list(),
            McpSchemaDrift => self.mcp_schema_drift_list(),
            McpElicitationForm => self.mcp_elicitation_form_list(),
            McpSamplingBudget => self.mcp_sampling_budget_list(),
            A2aDagScheduler => self.a2a_dag_scheduler_list(),
            A2aContractAmendment => self.a2a_contract_amendment_list(),
            A2aCapabilityAttestation => self.a2a_capability_attestation_list(),
            AgentReviewTournament => self.agent_review_tournament_list(),
            AgentMergeQueue => self.agent_merge_queue_list(),
            AiBlastRadius => self.ai_blast_radius_list(),
            AiHealLoopPlanner => self.ai_heal_loop_planner_list(),
            AiDeadCodeTriage => self.ai_dead_code_triage_list(),
            AiSettingsMigration => self.ai_settings_migration_list(),
            // UE round 23: AI improvements only (UE-441..UE-460).
            AiEvidenceBundle => self.ai_evidence_bundle_list(),
            AiContextCompression => self.ai_context_compression_list(),
            AiAutonomyRegret => self.ai_autonomy_regret_list(),
            AiTrajectoryOscillation => self.ai_trajectory_oscillation_list(),
            A2aContractInjection => self.a2a_contract_injection_list(),
            AiRecipeDrift => self.ai_recipe_drift_list(),
            AgentIntentCheckpoint => self.agent_intent_checkpoint_list(),
            AiLeakageAudit => self.ai_leakage_audit_list(),
            McpSchemaSnapshot => self.mcp_schema_snapshot_list(),
            McpDecisionReplay => self.mcp_decision_replay_list(),
            McpSamplingModelRoute => self.mcp_sampling_model_route_list(),
            A2aCanaryProbes => self.a2a_canary_probes_list(),
            AgentTournamentSpawn => self.agent_tournament_spawn_list(),
            AgentLandingSequence => self.agent_landing_sequence_list(),
            AgentMemoryConflictAudit => self.agent_memory_conflict_audit_list(),
            AiSemanticDiffRisk => self.ai_semantic_diff_risk_list(),
            AiSpecMining => self.ai_spec_mining_list(),
            AiHotPathProphecy => self.ai_hot_path_prophecy_list(),
            AiWarningBudget => self.ai_warning_budget_list(),
            AiSettingsConflicts => self.ai_settings_conflicts_list(),
            // UE round 24: AI improvements only (UE-461..UE-480).
            AiFalseAcceptanceAudit => self.ai_false_acceptance_audit_list(),
            AiContextValueAudit => self.ai_context_value_audit_list(),
            AiRegretOutcomeRecorder => self.ai_regret_outcome_recorder_list(),
            AiMilestoneClock => self.ai_milestone_clock_list(),
            A2aDelegationEscrow => self.a2a_delegation_escrow_list(),
            AiToolchainFingerprint => self.ai_toolchain_fingerprint_list(),
            AgentPlanRevisionCapture => self.agent_plan_revision_capture_list(),
            AiFoundryHoldoutGuard => self.ai_foundry_holdout_guard_list(),
            McpSchemaBaselineStore => self.mcp_schema_baseline_store_list(),
            McpAuthorityCeilingSim => self.mcp_authority_ceiling_sim_list(),
            McpSamplingCostLedger => self.mcp_sampling_cost_ledger_list(),
            A2aCanaryVerdictLedger => self.a2a_canary_verdict_ledger_list(),
            AgentReviewerCalibration => self.agent_reviewer_calibration_list(),
            AgentLandingRollback => self.agent_landing_rollback_list(),
            AgentMemoryDecisionStore => self.agent_memory_decision_store_list(),
            AiIntentArchaeologyAudit => self.ai_intent_archaeology_audit_list(),
            AiDependencyMigrationPlan => self.ai_dependency_migration_plan_list(),
            AiSecurityAdversaryPlan => self.ai_security_adversary_plan_list(),
            AiWarningFeedIngest => self.ai_warning_feed_ingest_list(),
            AiSettingsPresetDiff => self.ai_settings_preset_diff_list(),
            // UE round 25: AI improvements only (UE-481..UE-500).
            AiAcceptanceRecord => self.ai_acceptance_record_list(),
            AiContextCitations => self.ai_context_citations_list(),
            AiTurnOutcomeRecorder => self.ai_turn_outcome_recorder_list(),
            AiTrajectoryRecovery => self.ai_trajectory_recovery_list(),
            A2aEscrowBinding => self.a2a_escrow_binding_list(),
            AiCleanReproduction => self.ai_clean_reproduction_list(),
            AgentApprovalScope => self.agent_approval_scope_list(),
            AiFoundrySplit => self.ai_foundry_split_list(),
            McpBaselineRotation => self.mcp_baseline_rotation_list(),
            McpSamplingMeter => self.mcp_sampling_meter_list(),
            McpRootsTrust => self.mcp_roots_trust_list(),
            A2aPeerTrustDecay => self.a2a_peer_trust_decay_list(),
            A2aEvidenceGate => self.a2a_evidence_gate_list(),
            AgentMergeArbiter => self.agent_merge_arbiter_list(),
            AgentMemoryPersistence => self.agent_memory_persistence_list(),
            AiArchitectureDrift => self.ai_architecture_drift_list(),
            AiRefactorTransaction => self.ai_refactor_transaction_list(),
            AiDocsDrift => self.ai_docs_drift_list(),
            AiWarningRatchet => self.ai_warning_ratchet_list(),
            AiSettingsEffective => self.ai_settings_effective_list(),
            // UE round 26: AI improvements only (UE-501..UE-520).
            AgentApprovalHashCapture => self.agent_approval_hash_capture_list(),
            AiContextStaleness => self.ai_context_staleness_list(),
            AiAutonomyEscalationAudit => self.ai_autonomy_escalation_audit_list(),
            AiTrajectoryBudgetGovernor => self.ai_trajectory_budget_governor_list(),
            A2aDelegationRollbackPlan => self.a2a_delegation_rollback_plan_list(),
            AiEnvironmentScorecard => self.ai_environment_scorecard_list(),
            AiMutationGate => self.ai_mutation_gate_list(),
            AiFoundryEnvValidity => self.ai_foundry_env_validity_list(),
            McpBaselineRotationReceipt => self.mcp_baseline_rotation_receipt_list(),
            McpSamplingMeterReconciliation => self.mcp_sampling_meter_reconciliation_list(),
            McpElicitationAuthority => self.mcp_elicitation_authority_list(),
            A2aContractAmendmentAudit => self.a2a_contract_amendment_audit_list(),
            A2aSubdelegationGovernor => self.a2a_subdelegation_governor_list(),
            AgentWorktreeLease => self.agent_worktree_lease_list(),
            AgentMemoryFileIntegrity => self.agent_memory_file_integrity_list(),
            AiBlastRadiusSimulator => self.ai_blast_radius_simulator_list(),
            AiSynthesisVerifier => self.ai_synthesis_verifier_list(),
            AiSelfHealingGovernor => self.ai_self_healing_governor_list(),
            AiDeadCodeWiringAudit => self.ai_dead_code_wiring_audit_list(),
            AiSettingsMigrationValidator => self.ai_settings_migration_validator_list(),
            // UE round 27: AI improvements only (UE-521..UE-540).
            AiTurnOutcomeFeed => self.ai_turn_outcome_feed_list(),
            AiArchitectureEdges => self.ai_architecture_edges_list(),
            AiDocClaims => self.ai_doc_claims_list(),
            AgentApprovalCaptureWrite => self.agent_approval_capture_write_list(),
            AiCallerExtraction => self.ai_caller_extraction_list(),
            AiMutationRunnerFeed => self.ai_mutation_runner_feed_list(),
            AiContextRefresh => self.ai_context_refresh_list(),
            AiAuthorityReceipts => self.ai_authority_receipts_list(),
            McpElicitationRequests => self.mcp_elicitation_requests_list(),
            McpToolCacheInvalidation => self.mcp_tool_cache_invalidation_list(),
            McpCapabilityDrift => self.mcp_capability_drift_list(),
            A2aTaskHeartbeats => self.a2a_task_heartbeats_list(),
            A2aEscrowRelease => self.a2a_escrow_release_list(),
            AgentMemoryConflictResolution => self.agent_memory_conflict_resolution_list(),
            AgentCheckpointReplay => self.agent_checkpoint_replay_list(),
            AiTestSelection => self.ai_test_selection_list(),
            AiDependencyMigrationVerification => self.ai_dependency_migration_verification_list(),
            AiProviderFailover => self.ai_provider_failover_list(),
            AiWarningFeedAudit => self.ai_warning_feed_audit_list(),
            AiLegacySettings => self.ai_legacy_settings_list(),
            // UE round 28: AI improvements only (UE-541..UE-560).
            AiEmissionContract => self.ai_emission_contract_list(),
            AiExtractionJobs => self.ai_extraction_jobs_list(),
            AgentCaptureExecution => self.agent_capture_execution_list(),
            AiMutationInvocation => self.ai_mutation_invocation_list(),
            AiReceiptMinting => self.ai_receipt_minting_list(),
            AiAutonomyRegretPricing => self.ai_autonomy_regret_pricing_list(),
            AiContextSeal => self.ai_context_seal_list(),
            A2aFailureDrills => self.a2a_failure_drills_list(),
            McpSnapshotCapture => self.mcp_snapshot_capture_list(),
            McpSamplingBudgetLedger => self.mcp_sampling_budget_ledger_list(),
            McpRootsAudit => self.mcp_roots_audit_list(),
            A2aHeartbeatSchedule => self.a2a_heartbeat_schedule_list(),
            A2aAgentCards => self.a2a_agent_cards_list(),
            AgentReviewVerdict => self.agent_review_verdict_list(),
            AgentAcceptedLedger => self.agent_accepted_ledger_list(),
            AiIntentArchaeologyPack => self.ai_intent_archaeology_list(),
            AiSecurityAdversaryGate => self.ai_security_adversary_list(),
            AiPerfProphecy => self.ai_perf_prophecy_list(),
            AiWarningBurndown => self.ai_warning_burndown_list(),
            AiPresetCompiler => self.ai_preset_compiler_list(),
            // UE round 29: AI improvements only (UE-561..UE-580).
            AiEmitterRegistration => self.ai_emitter_registration_list(),
            AiExtractionExecution => self.ai_extraction_execution_list(),
            AgentStalePlan => self.agent_stale_plan_list(),
            AiMutationSubprocess => self.ai_mutation_subprocess_list(),
            AiMintingIntegration => self.ai_minting_integration_list(),
            AiRegretCalibration => self.ai_regret_calibration_list(),
            AiSealConsumption => self.ai_seal_consumption_list(),
            A2aDrillExecution => self.a2a_drill_execution_list(),
            McpSnapshotHandshake => self.mcp_snapshot_handshake_list(),
            McpSamplingCharges => self.mcp_sampling_charges_list(),
            McpRootsProvenance => self.mcp_roots_provenance_list(),
            A2aHeartbeatDrift => self.a2a_heartbeat_drift_list(),
            A2aCardFetch => self.a2a_card_fetch_list(),
            AgentReviewerDispatch => self.agent_reviewer_dispatch_list(),
            AgentSpendFeed => self.agent_spend_feed_list(),
            AiBlameArchaeology => self.ai_blame_archaeology_list(),
            AiExploitSandbox => self.ai_exploit_sandbox_list(),
            AiProfileIngestion => self.ai_profile_ingestion_list(),
            AiBurndownFeed => self.ai_burndown_feed_list(),
            AiPresetRegistry => self.ai_preset_registry_list(),
            // UE round 30: AI improvements only (UE-581..UE-600).
            AiEmitterPersistence => self.ai_emitter_persistence_list(),
            AiExtractionFeed => self.ai_extraction_feed_list(),
            AgentPlanPinning => self.agent_plan_pinning_list(),
            AiMutationIsolation => self.ai_mutation_isolation_list(),
            AiMintingCoverage => self.ai_minting_coverage_list(),
            AiRegretLinkage => self.ai_regret_linkage_list(),
            AiSealSite => self.ai_seal_site_list(),
            A2aDrillHarness => self.a2a_drill_harness_list(),
            McpSnapshotOrdering => self.mcp_snapshot_ordering_list(),
            McpSamplingSource => self.mcp_sampling_source_list(),
            McpRootsConsent => self.mcp_roots_consent_list(),
            A2aHeartbeatLifecycle => self.a2a_heartbeat_lifecycle_list(),
            A2aCardKeyRotation => self.a2a_card_key_rotation_list(),
            AgentReviewGateDispatch => self.agent_review_gate_dispatch_list(),
            AgentSpendCompleteness => self.agent_spend_completeness_list(),
            AiBlameCoverage => self.ai_blame_coverage_list(),
            AiExploitAttestation => self.ai_exploit_attestation_list(),
            AiBenchProvenance => self.ai_bench_provenance_list(),
            AiWarningReconciliation => self.ai_warning_reconciliation_list(),
            AiPresetExposure => self.ai_preset_exposure_list(),
            AiDecipher => self.ai_decipher_list(),
            AiDecipherSequences => self.ai_decipher_sequences_list(),
            AiDecipherAnomalies => self.ai_decipher_anomalies_list(),
            AiSemanticScroll => self.ai_semantic_scroll_list(),
            AiSilhouette => self.ai_silhouette_list(),
            AiWhereToLook => self.ai_where_to_look_list(),
            AiNextImportant => self.ai_next_important(),
            AiDecipherFeatures => self.ai_decipher_features_list(),
            AiArchitecture => self.ai_architecture_list(),
            AiPredictNext => self.ai_predict_next_list(),
            AiWhyCluster => self.ask_timeline_list(),
            AiTerrainMap => self.ai_terrain_map_list(),
            AiWeather => self.ai_weather_list(),
            AiTour => self.ai_tour_list(),
            AiDoppelganger => self.ai_doppelganger_list(),
            AiKnowledgeDebt => self.ai_knowledge_debt_list(),
            AiDriftAlarm => self.drift_alarm_live_list(),
            AiMeaningReview => self.ai_meaning_review_list(),
            AiSwarm => self.ai_swarm_list(),
            // UE round 31: AI improvements only (UE-601..UE-620).
            AiDecipherSpectrum => self.ai_decipher_spectrum_list(),
            AiDecipherBoundaries => self.ai_decipher_boundaries_list(),
            AiStallClock => self.ai_stall_clock_list(),
            AiStaleContextGuard => self.ai_stale_context_guard_list(),
            AiProofBundle => self.ai_proof_bundle_list(),
            AiEscalationRegret => self.ai_escalation_regret_list(),
            AiAuthorityAttenuation => self.ai_authority_attenuation_list(),
            AiContractBurn => self.ai_contract_burn_list(),
            AiStalePlan => self.ai_stale_plan_list(),
            McpIdempotency => self.mcp_idempotency_list(),
            McpElicitation => self.mcp_elicitation_list(),
            McpServerAuth => self.mcp_server_auth_list(),
            A2aLifecycle => self.a2a_lifecycle_list(),
            A2aArtifactProvenance => self.a2a_artifact_provenance_list(),
            AgentEditLeases => self.agent_edit_leases_list(),
            AgentMemoryGovernance => self.agent_memory_governance_list(),
            AiCounterfactualGate => self.ai_counterfactual_gate_list(),
            AiSpecOracleIndependence => self.ai_spec_oracle_independence_list(),
            AiWarningBurndownRatchet => self.ai_warning_burndown_ratchet_list(),
            AiPresetConflicts => self.ai_preset_conflicts_list(),
            AiOutline => self.ai_outline_list(),
            AiFoldRepeats => self.ai_fold_repeats_list(),
            AiReadingMode => self.ai_reading_mode_list(),
            AiContextMeter => self.ai_context_meter_list(),
            AiTeleport => self.ai_teleport_list(),
            AiChangePreview => self.ai_change_preview_list(),
            // UE round 32: AI improvements only (UE-621..UE-640).
            AiDecipherTensor => self.ai_decipher_tensor_list(),
            AiDecipherSilhouette => self.ai_decipher_silhouette_list(),
            AiTaskfoundryLeakage => self.ai_taskfoundry_leakage_list(),
            AiEnvCompetence => self.ai_env_competence_list(),
            AiContextValuePack => self.ai_context_value_pack_list(),
            AiMutationAdequacyHorizon => self.ai_mutation_adequacy_horizon_list(),
            McpAuthorityInventory => self.mcp_authority_inventory_list(),
            McpRoutingPlan => self.mcp_routing_plan_list(),
            A2aDelegationGraph => self.a2a_delegation_graph_list(),
            AgentAdversarialReviewHorizon => self.agent_adversarial_review_horizon_list(),
            AgentObservabilityForecast => self.agent_observability_forecast_list(),
            AiIntentArchaeologyHorizon => self.ai_intent_archaeology_horizon_list(),
            AiSemanticDiffRiskHorizon => self.ai_semantic_diff_risk_horizon_list(),
            AiSelfHealingTriage => self.ai_self_healing_triage_list(),
            AiArchitectureDriftHorizon => self.ai_architecture_drift_horizon_list(),
            AiPerfProphecyHorizon => self.ai_perf_prophecy_horizon_list(),
            AiSecurityAdversaryHorizon => self.ai_security_adversary_horizon_list(),
            AiDependencyOmniscienceHorizon => self.ai_dependency_omniscience_horizon_list(),
            AiDeadCodeAudit => self.ai_dead_code_audit_list(),
            AiSettingsSurfaceAudit => self.ai_settings_surface_audit_list(),
            // UE round 41 integration.
            AiDecipherTeleport => self.ai_decipher_teleport_ops_list(),
            AiDecipherFoldAny => self.ai_decipher_fold_any_list(),
            AiDecipherAnomalyPins => self.ai_decipher_anomaly_pins_list(),
            AiDecipherDuplicateCollapse => self.ai_decipher_duplicate_collapse_list(),
            AiDecipherReadingTerrain => self.ai_decipher_reading_terrain_list(),
            AiDecipherBoundarySelection => self.ai_decipher_boundary_selection_list(),
            AiDecipherIntentMinimap => self.ai_decipher_intent_minimap_list(),
            AiDecipherPrefetch => self.ai_decipher_prefetch_list(),
            AiDecipherSemanticDiff => self.ai_decipher_semantic_diff_list(),
            AiDecipherCompressionSummary => self.ai_decipher_compression_summary_list(),
            AiDecipherDrift => self.ai_decipher_drift_list(),
            AiDecipherSequenceUndo => self.ai_decipher_sequence_undo_list(),
            AiDecipherMeaningBookmarks => self.ai_decipher_meaning_bookmarks_list(),
            AiDecipherStructuralSearch => self.ai_decipher_structural_search_list(),
            AiDecipherCrossFile => self.ai_decipher_cross_file_list(),
            AiDecipherFocusTunnel => self.ai_decipher_focus_tunnel_toggle(),
            AiDecipherPlaceAnchor => self.ai_decipher_place_anchor_save(),
            AiDecipherCycleDuplicate => self.ai_decipher_cycle_duplicate(),
            AiDecipherSettings => self.ai_decipher_settings_list(),
            AiDecipherCanvas => self.ai_decipher_canvas_list(),
            AiDecipherOp16Density => self.ai_decipher_op16_list(),
            AiDecipherOp17Zoom => self.ai_decipher_op17_list(),
            AiDecipherOp18Provenance => self.ai_decipher_op18_list(),
            AiDecipherOp19Attention => self.ai_decipher_op19_list(),
            AiDecipherOp20Autocomplete => self.ai_decipher_op20_list(),
            AiDecipherOp21ConceptGraph => self.ai_decipher_op21_list(),
            AiDecipherOp22ChangeImpact => self.ai_decipher_op22_list(),
            AiDecipherOp23Segmentation => self.ai_decipher_op23_list(),
            AiDecipherOp24Redundancy => self.ai_decipher_op24_list(),
            AiDecipherOp25Refactor => self.ai_decipher_op25_list(),
            AiDecipherOp26Alignment => self.ai_decipher_op26_list(),
            AiPredictAccept => self.ai_predict_accept(),
            AiTimeScrubber => self.time_scrubber_list(),
            AiParallelUniverse => self.parallel_universe_list("HEAD"),
            AiSelfWritingTests => self.ai_self_writing_tests_list(),
            AiDemonstrationApply => self.ai_demonstration_apply_list(),
            AiSemanticBisect => self.semantic_bisect_start(""),
            AiBisectGood => self.semantic_bisect_mark("good"),
            AiBisectBad => self.semantic_bisect_mark("bad"),
            AiBisectSkip => self.semantic_bisect_mark("skip"),
            AiDoppelgangerMerge => self.ai_doppelganger_merge_list(),
            AiHealingRefs => self.ai_healing_refs_list(),
            AiSemanticBreakpoints => self.semantic_breakpoints_install(""),
            AiIntentReformat => self.ai_intent_reformat_list(),
            AiCrossRepoSearch => self.ai_cross_repo_search_list(),
            AiSmartScrollbar => self.ai_smart_scrollbar_list(),
            CollabSocketHost => self.collab_socket_host(),
            CollabSocketJoin => self.prompt_edit(
                "Join Collaboration Socket",
                "host:port of the hosting term-ed",
                "",
                crate::management::EditTarget::CollabSocketJoin,
            ),
            CollabSocketStop => self.collab_socket_stop(),
            McpPromptAuthority => self.mcp_prompt_authority_list(),
            McpOauthFlow => self.mcp_oauth_flow_list(),
            AiSettingsManagement => self.ai_settings_management_list(),
            A2aListenerToggle => self.a2a_listener_toggle(),
            A2aListenerStatus => self.a2a_listener_status_list(),
            A2aTasks => self.a2a_tasks_list(),
        }
        if matches!(
            cmd,
            ToggleMinimap
                | ToggleWhitespace
                | ToggleIndentGuides
                | ToggleLineNumbers
                | ToggleWordWrap
                | ToggleToolbar
                | NextTheme
        ) {
            self.persist_editor_preferences();
        }
    }
}
