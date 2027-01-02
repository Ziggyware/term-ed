//! Setting selection and edit acceptance, including agent-field writes.

use super::*;

impl App {
    fn select_global_field(&mut self, field: GlobalField, label: &str) -> Result<()> {
        if matches!(field, GlobalField::Theme) {
            self.open_palette(PaletteMode::Themes);
            return Ok(());
        }
        if let Some(options) = global_options(field) {
            let current = match field {
                GlobalField::WordWrap => tri_state(self.preferences.editor.word_wrap),
                GlobalField::Toolbar => tri_state(self.preferences.editor.toolbar),
                GlobalField::Truecolor => tri_state(self.preferences.editor.truecolor),
                _ => global_value(field, &self.preferences),
            };
            self.open_picker(PickerState {
                title: label.into(),
                checked: vec![false; options.len()],
                options,
                multi: false,
                current,
                target: EditTarget::Global(field),
                return_mode: PaletteMode::Settings,
            });
            return Ok(());
        }
        let toggle = matches!(
            field,
            GlobalField::Minimap
                | GlobalField::Whitespace
                | GlobalField::IndentGuides
                | GlobalField::LineNumbers
                | GlobalField::NerdFont
                | GlobalField::Mobile
                | GlobalField::SearchIgnoreBinary
                | GlobalField::AutofixEnabled
                | GlobalField::AutofixApplyHighConfidence
                | GlobalField::IntelEnabled
                | GlobalField::IntelCompletionAuto
                | GlobalField::IntelSnippets
                | GlobalField::IntelHover
                | GlobalField::IntelDiagnostics
                | GlobalField::IntelDiagUnderline
                | GlobalField::IntelDiagGutter
                | GlobalField::IntelInlayHints
                | GlobalField::IntelSemanticTokens
                | GlobalField::IntelSignatureHelp
                | GlobalField::IntelFormatOnSave
                | GlobalField::IntelRustAllFeatures
                | GlobalField::IntelRustProcMacro
                | GlobalField::IntelRustAutoimport
                | GlobalField::IntelRustPostfix
                | GlobalField::IntelCargoCompletion
                | GlobalField::MlcEnabled
                | GlobalField::MlcTui
                | GlobalField::MlcDesktop
                | GlobalField::MlcAutoTrigger
                | GlobalField::MlcSourceLocalModel
                | GlobalField::MlcSourceAiProvider
                | GlobalField::MlcSourceLspSnippets
                | GlobalField::MlcSourceStructure
                | GlobalField::MlcSourcePattern
                | GlobalField::MlcUseWorkspaceIndex
                | GlobalField::MlcUseDiagnostics
                | GlobalField::MlcUseRecentEdits
                | GlobalField::MlcDegradeSingleLine
                | GlobalField::MlcGhostItalic
                | GlobalField::MlcShowConfidence
                | GlobalField::MlcTelemetry
                | GlobalField::MlcWorkspaceOverrides
                | GlobalField::RestoreSession
                | GlobalField::AutosaveFocusLoss
                | GlobalField::AiMenus
                | GlobalField::PaletteDetail
                | GlobalField::PaletteFilterChips
                | GlobalField::StickyScroll
                | GlobalField::LudicrousEnabled
                | GlobalField::LudicrousGhost
                | GlobalField::LudicrousSovereigntyLog
        );
        if toggle {
            let mut prefs = self.preferences.clone();
            match field {
                GlobalField::Minimap => prefs.editor.minimap = !prefs.editor.minimap,
                GlobalField::Whitespace => prefs.editor.whitespace = !prefs.editor.whitespace,
                GlobalField::IndentGuides => {
                    prefs.editor.indent_guides = !prefs.editor.indent_guides
                }
                GlobalField::LineNumbers => prefs.editor.line_numbers = !prefs.editor.line_numbers,
                GlobalField::WordWrap => prefs.editor.word_wrap = cycle(prefs.editor.word_wrap),
                GlobalField::Toolbar => prefs.editor.toolbar = cycle(prefs.editor.toolbar),
                GlobalField::NerdFont => prefs.editor.nerd_font = !prefs.editor.nerd_font,
                GlobalField::Mobile => prefs.editor.mobile = !prefs.editor.mobile,
                GlobalField::Truecolor => prefs.editor.truecolor = cycle(prefs.editor.truecolor),
                GlobalField::SearchIgnoreBinary => {
                    prefs.search.ignore_binary = !prefs.search.ignore_binary
                }
                GlobalField::AutofixEnabled => prefs.autofix.enabled = !prefs.autofix.enabled,
                GlobalField::AutofixApplyHighConfidence => {
                    prefs.autofix.apply_high_confidence = !prefs.autofix.apply_high_confidence
                }
                GlobalField::IntelEnabled => {
                    prefs.intellisense.enabled = !prefs.intellisense.enabled
                }
                GlobalField::IntelCompletionAuto => {
                    prefs.intellisense.completion_auto_trigger =
                        !prefs.intellisense.completion_auto_trigger
                }
                GlobalField::IntelSnippets => {
                    prefs.intellisense.completion_snippets = !prefs.intellisense.completion_snippets
                }
                GlobalField::IntelHover => prefs.intellisense.hover = !prefs.intellisense.hover,
                GlobalField::IntelDiagnostics => {
                    prefs.intellisense.diagnostics = !prefs.intellisense.diagnostics
                }
                GlobalField::IntelDiagUnderline => {
                    prefs.intellisense.diagnostics_underline =
                        !prefs.intellisense.diagnostics_underline
                }
                GlobalField::IntelDiagGutter => {
                    prefs.intellisense.diagnostics_gutter = !prefs.intellisense.diagnostics_gutter
                }
                GlobalField::IntelInlayHints => {
                    prefs.intellisense.inlay_hints = !prefs.intellisense.inlay_hints
                }
                GlobalField::IntelSemanticTokens => {
                    prefs.intellisense.semantic_tokens = !prefs.intellisense.semantic_tokens
                }
                GlobalField::IntelSignatureHelp => {
                    prefs.intellisense.signature_help = !prefs.intellisense.signature_help
                }
                GlobalField::IntelFormatOnSave => {
                    prefs.intellisense.format_on_save = !prefs.intellisense.format_on_save
                }
                GlobalField::IntelRustAllFeatures => {
                    prefs.intellisense.rust_all_features = !prefs.intellisense.rust_all_features
                }
                GlobalField::IntelRustProcMacro => {
                    prefs.intellisense.rust_proc_macro = !prefs.intellisense.rust_proc_macro
                }
                GlobalField::IntelRustAutoimport => {
                    prefs.intellisense.rust_autoimport = !prefs.intellisense.rust_autoimport
                }
                GlobalField::IntelRustPostfix => {
                    prefs.intellisense.rust_postfix = !prefs.intellisense.rust_postfix
                }
                GlobalField::IntelCargoCompletion => {
                    prefs.intellisense.cargo_completion = !prefs.intellisense.cargo_completion
                }
                GlobalField::MlcEnabled => {
                    prefs.intellisense.multiline.enabled = !prefs.intellisense.multiline.enabled
                }
                GlobalField::MlcTui => {
                    prefs.intellisense.multiline.tui = !prefs.intellisense.multiline.tui
                }
                GlobalField::MlcDesktop => {
                    prefs.intellisense.multiline.desktop = !prefs.intellisense.multiline.desktop
                }
                GlobalField::MlcAutoTrigger => {
                    prefs.intellisense.multiline.auto_trigger =
                        !prefs.intellisense.multiline.auto_trigger
                }
                GlobalField::MlcSourceLocalModel => {
                    prefs.intellisense.multiline.source_local_model =
                        !prefs.intellisense.multiline.source_local_model
                }
                GlobalField::MlcSourceAiProvider => {
                    prefs.intellisense.multiline.source_ai_provider =
                        !prefs.intellisense.multiline.source_ai_provider
                }
                GlobalField::MlcSourceLspSnippets => {
                    prefs.intellisense.multiline.source_lsp_snippets =
                        !prefs.intellisense.multiline.source_lsp_snippets
                }
                GlobalField::MlcSourceStructure => {
                    prefs.intellisense.multiline.source_structure =
                        !prefs.intellisense.multiline.source_structure
                }
                GlobalField::MlcSourcePattern => {
                    prefs.intellisense.multiline.source_pattern =
                        !prefs.intellisense.multiline.source_pattern
                }
                GlobalField::MlcUseWorkspaceIndex => {
                    prefs.intellisense.multiline.use_workspace_index =
                        !prefs.intellisense.multiline.use_workspace_index
                }
                GlobalField::MlcUseDiagnostics => {
                    prefs.intellisense.multiline.use_diagnostics =
                        !prefs.intellisense.multiline.use_diagnostics
                }
                GlobalField::MlcUseRecentEdits => {
                    prefs.intellisense.multiline.use_recent_edits =
                        !prefs.intellisense.multiline.use_recent_edits
                }
                GlobalField::MlcDegradeSingleLine => {
                    prefs.intellisense.multiline.degrade_single_line =
                        !prefs.intellisense.multiline.degrade_single_line
                }
                GlobalField::MlcGhostItalic => {
                    prefs.intellisense.multiline.ghost_italic =
                        !prefs.intellisense.multiline.ghost_italic
                }
                GlobalField::MlcShowConfidence => {
                    prefs.intellisense.multiline.show_confidence =
                        !prefs.intellisense.multiline.show_confidence
                }
                GlobalField::MlcTelemetry => {
                    prefs.intellisense.multiline.telemetry = !prefs.intellisense.multiline.telemetry
                }
                GlobalField::MlcWorkspaceOverrides => {
                    prefs.intellisense.multiline.workspace_overrides =
                        !prefs.intellisense.multiline.workspace_overrides
                }
                GlobalField::RestoreSession => {
                    prefs.editor.restore_session = !prefs.editor.restore_session
                }
                GlobalField::AutosaveFocusLoss => {
                    prefs.editor.autosave_on_focus_loss = !prefs.editor.autosave_on_focus_loss
                }
                GlobalField::AiMenus => prefs.editor.ai_menus = !prefs.editor.ai_menus,
                GlobalField::StickyScroll => {
                    prefs.editor.sticky_scroll = !prefs.editor.sticky_scroll
                }
                GlobalField::PaletteDetail => {
                    prefs.editor.palette_detail = !prefs.editor.palette_detail
                }
                GlobalField::PaletteFilterChips => {
                    prefs.editor.palette_filter_chips = !prefs.editor.palette_filter_chips
                }
                GlobalField::LudicrousEnabled => prefs.ludicrous.enabled = !prefs.ludicrous.enabled,
                GlobalField::LudicrousGhost => {
                    prefs.ludicrous.ghost_completions = !prefs.ludicrous.ghost_completions
                }
                GlobalField::LudicrousSovereigntyLog => {
                    prefs.ludicrous.sovereignty_log = !prefs.ludicrous.sovereignty_log
                }
                _ => unreachable!("toggle set checked above"),
            }
            self.save_preferences(prefs)?;
            self.open_palette(PaletteMode::Settings);
        } else {
            let value = global_value(field, &self.preferences);
            self.edit_value(
                EditTarget::Global(field),
                label,
                &global_field_hint(field),
                value,
            );
        }
        Ok(())
    }

    fn edit_value(&mut self, target: EditTarget, title: &str, hint: &str, value: String) {
        self.management.edit = Some(Edit {
            title: title.into(),
            hint: hint.into(),
            value,
            secret: false,
            target,
        });
        self.open_palette(PaletteMode::Input);
    }

    pub(crate) fn select_field(&mut self, field: Field, label: &str, sub: bool) -> Result<()> {
        let id = self.management.sub_agent.clone().unwrap_or_default();
        if let Some(options) = field_options(field, &self.agent.available) {
            let config = if sub {
                self.preferences
                    .sub_agents
                    .iter()
                    .find(|p| p.id == id)
                    .map(|p| &p.agent)
                    .unwrap_or(&self.preferences.agent)
            } else {
                &self.preferences.agent
            };
            let current = value(field, config);
            let multi = matches!(field_kind(field), FieldKind::MultiEnum);
            let checked = options
                .iter()
                .map(|o| current.split(',').map(str::trim).any(|v| v == o.value))
                .collect();
            self.open_picker(PickerState {
                title: label.into(),
                options,
                multi,
                checked,
                current,
                target: if sub {
                    EditTarget::Sub(id, field)
                } else {
                    EditTarget::Main(field)
                },
                return_mode: if sub {
                    PaletteMode::SubAgentSettings
                } else {
                    PaletteMode::AgentSettings
                },
            });
            return Ok(());
        }
        // Toggle fields mutate and save immediately; the rest only open a
        // text editor, so they read the live config and never pay for a
        // full Preferences clone.
        let toggle = matches!(
            field,
            Field::ReadOnly
                | Field::Plugins
                | Field::SubAgents
                | Field::GeneratedTools
                | Field::AutoContext
                | Field::OnnxPrefixCache
                | Field::OnnxAdminHacks
                | Field::OnnxSharedMemoryIpc
                | Field::RetrievalHybrid
                | Field::RetrievalAgentContext
                | Field::OnnxOptimizedCache
                | Field::OnnxEpContextCache
                | Field::OnnxAllowSpinning
                | Field::OnnxMemoryPattern
                | Field::OnnxCpuArena
                | Field::OnnxDenormalAsZero
                | Field::OnnxPrepacking
                | Field::OnnxDeterministic
                | Field::OnnxWarmup
                | Field::OnnxLockWeights
                | Field::OnnxLargePages
                | Field::OnnxMmapWeights
                | Field::OnnxPCorePinning
                | Field::OnnxPriorityBoost
                | Field::OnnxNumaAware
                | Field::OnnxGpuPinnedMemory
                | Field::OnnxPrefetch
                | Field::OnnxProtectIndexAndCache
                | Field::RetrievalPersistIndex
        );
        if toggle {
            let mut prefs = self.preferences.clone();
            let config = if sub {
                &mut prefs
                    .sub_agents
                    .iter_mut()
                    .find(|p| p.id == id)
                    .ok_or_else(|| anyhow::anyhow!("Profile no longer exists"))?
                    .agent
            } else {
                &mut prefs.agent
            };
            let onnx_before = config.onnx.clone();
            match field {
                Field::ReadOnly => config.read_only = !config.read_only,
                Field::Plugins => config.plugins = !config.plugins,
                Field::SubAgents => config.sub_agents = !config.sub_agents,
                Field::GeneratedTools => config.generated_tools = !config.generated_tools,
                Field::AutoContext => config.auto_context = !config.auto_context,
                Field::OnnxPrefixCache => config.onnx.prefix_cache = !config.onnx.prefix_cache,
                Field::OnnxAdminHacks => {
                    config.onnx.memory.admin_opt_in = !config.onnx.memory.admin_opt_in
                }
                Field::OnnxSharedMemoryIpc => {
                    config.onnx.memory.shared_memory_ipc = !config.onnx.memory.shared_memory_ipc
                }
                Field::RetrievalHybrid => config.retrieval.hybrid = !config.retrieval.hybrid,
                Field::RetrievalAgentContext => {
                    config.retrieval.agent_context = !config.retrieval.agent_context
                }
                Field::OnnxOptimizedCache => {
                    config.onnx.optimized_cache = !config.onnx.optimized_cache
                }
                Field::OnnxEpContextCache => {
                    config.onnx.ep_context_cache = !config.onnx.ep_context_cache
                }
                Field::OnnxAllowSpinning => {
                    config.onnx.allow_spinning = !config.onnx.allow_spinning
                }
                Field::OnnxMemoryPattern => {
                    config.onnx.memory_pattern = !config.onnx.memory_pattern
                }
                Field::OnnxCpuArena => config.onnx.cpu_arena = !config.onnx.cpu_arena,
                Field::OnnxDenormalAsZero => {
                    config.onnx.denormal_as_zero = !config.onnx.denormal_as_zero
                }
                Field::OnnxPrepacking => config.onnx.prepacking = !config.onnx.prepacking,
                Field::OnnxDeterministic => config.onnx.deterministic = !config.onnx.deterministic,
                Field::OnnxWarmup => config.onnx.warmup = !config.onnx.warmup,
                Field::OnnxLockWeights => {
                    config.onnx.memory.lock_weights = !config.onnx.memory.lock_weights
                }
                Field::OnnxLargePages => {
                    config.onnx.memory.large_pages = !config.onnx.memory.large_pages
                }
                Field::OnnxMmapWeights => {
                    config.onnx.memory.mmap_weights = !config.onnx.memory.mmap_weights
                }
                Field::OnnxPCorePinning => {
                    config.onnx.memory.p_core_pinning = !config.onnx.memory.p_core_pinning
                }
                Field::OnnxPriorityBoost => {
                    config.onnx.memory.priority_boost = !config.onnx.memory.priority_boost
                }
                Field::OnnxNumaAware => {
                    config.onnx.memory.numa_aware = !config.onnx.memory.numa_aware
                }
                Field::OnnxGpuPinnedMemory => {
                    config.onnx.memory.gpu_pinned_memory = !config.onnx.memory.gpu_pinned_memory
                }
                Field::OnnxPrefetch => config.onnx.memory.prefetch = !config.onnx.memory.prefetch,
                Field::OnnxProtectIndexAndCache => {
                    config.onnx.memory.protect_index_and_cache =
                        !config.onnx.memory.protect_index_and_cache
                }
                Field::RetrievalPersistIndex => {
                    config.retrieval.persist_index = !config.retrieval.persist_index
                }
                Field::Commands => {
                    config.commands = match config.commands {
                        CommandPolicy::Ask => CommandPolicy::Deny,
                        CommandPolicy::Deny => CommandPolicy::RiskAssessed,
                        CommandPolicy::RiskAssessed => CommandPolicy::Allow,
                        CommandPolicy::Allow => CommandPolicy::Ask,
                    };
                }
                _ => unreachable!("toggle set checked above"),
            }
            if config.onnx != onnx_before {
                config.onnx.preset = "custom".into();
            }
            self.save_preferences(prefs)?;
            self.open_palette(if sub {
                PaletteMode::SubAgentSettings
            } else {
                PaletteMode::AgentSettings
            });
        } else {
            let config = if sub {
                &self
                    .preferences
                    .sub_agents
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or_else(|| anyhow::anyhow!("Profile no longer exists"))?
                    .agent
            } else {
                &self.preferences.agent
            };
            let value = value(field, config);
            self.edit_value(
                if sub {
                    EditTarget::Sub(id, field)
                } else {
                    EditTarget::Main(field)
                },
                label,
                &field_hint(field),
                value,
            );
        }
        Ok(())
    }

    pub(crate) fn cancel_setting_edit(&mut self) {
        let mode = match self.management.edit.as_ref().map(|e| e.target.clone()) {
            Some(EditTarget::CreateSkill) => Some(PaletteMode::Skills),
            Some(EditTarget::CreateSub) => Some(PaletteMode::SubAgents),
            Some(EditTarget::Main(_)) => Some(PaletteMode::AgentSettings),
            Some(EditTarget::RenameSymbol { .. }) => None,
            Some(
                EditTarget::ExplorerNewFile { .. }
                | EditTarget::ExplorerNewFolder { .. }
                | EditTarget::ExplorerRename { .. }
                | EditTarget::ScmCommit
                | EditTarget::ScmCreateBranch
                | EditTarget::MacroSaveLast
                | EditTarget::BreakpointCondition { .. }
                | EditTarget::DebugEvaluate
                | EditTarget::WorkspaceRename { .. }
                | EditTarget::DataTableQuery
                | EditTarget::DataTablePivot
                | EditTarget::MacroRepeat
                | EditTarget::ProfileSave
                | EditTarget::FoldToLevel
                | EditTarget::KeybindingRecord { .. }
                | EditTarget::CollabComment
                | EditTarget::HttpAssertion
                | EditTarget::DebugWatchAdd
                | EditTarget::DebugConsoleInput
                | EditTarget::RemoteConnect
                | EditTarget::CollabSocketJoin,
            ) => None,
            Some(EditTarget::Ludicrous(_)) => None,
            Some(EditTarget::EmbeddingModel) => Some(PaletteMode::Backends),
            Some(EditTarget::Global(_)) => Some(PaletteMode::Settings),
            Some(_) => Some(PaletteMode::SubAgentSettings),
            None => return,
        };
        self.management.edit = None;
        if let Some(mode) = mode {
            self.open_palette(mode);
        }
    }

    pub(crate) fn management_accept(
        &mut self,
        mode: PaletteMode,
        index: Option<usize>,
        input: String,
    ) {
        if mode == PaletteMode::Input
            && let Some(edit) = &mut self.management.edit
        {
            edit.value = input.clone();
        }
        let result = self.management_action(mode, index, input);
        if let Err(e) = result {
            self.toast(crate::app::human_error(&e), ToastKind::Error);
            self.open_palette(mode);
        }
        if let (Some(index), Some(p)) = (index, self.palette.as_mut())
            && p.mode == mode
            && mode != PaletteMode::Input
            && let Some(selected) = p.filtered.iter().position(|item| item.index == index)
        {
            p.selected = selected;
        }
    }

    fn management_action(
        &mut self,
        mode: PaletteMode,
        index: Option<usize>,
        input: String,
    ) -> Result<()> {
        let i = index.unwrap_or(0);
        match mode {
            PaletteMode::Settings => match i {
                0 => self.open_palette(PaletteMode::AgentSettings),
                1 => self.open_palette(PaletteMode::SubAgents),
                2 => self.open_palette(PaletteMode::Skills),
                3 => self.open_palette(PaletteMode::Plugins),
                4 => self.open_palette(PaletteMode::Backends),
                _ if i < 5 + GLOBAL_FIELDS.len() => {
                    let (field, label, _) = GLOBAL_FIELDS[i - 5];
                    self.select_global_field(field, label)?;
                }
                _ if i == 5 + GLOBAL_FIELDS.len() => {
                    let path = config::user_settings_path();
                    if !path.exists() {
                        self.save_preferences(self.preferences.clone())?;
                    }
                    self.open_file(&path);
                }
                _ if i == 6 + GLOBAL_FIELDS.len() => {
                    self.reload_preferences();
                    self.open_palette(mode);
                }
                _ => {}
            },
            PaletteMode::AgentSettings | PaletteMode::SubAgentSettings => {
                let sub = mode == PaletteMode::SubAgentSettings;
                if i == 0 { self.open_palette(if sub { PaletteMode::SubAgents } else { PaletteMode::Settings }); }
                else if sub && i <= 3 {
                    let id = self.management.sub_agent.clone().unwrap_or_default();
                    let mut prefs = self.preferences.clone();
                    let profile = prefs.sub_agents.iter_mut().find(|p| p.id == id).ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                    match i {
                        1 => { profile.enabled = !profile.enabled; self.save_preferences(prefs)?; self.open_palette(mode); }
                        2 => self.edit_value(EditTarget::SubName(id),"Sub-agent name","Display name",profile.name.clone()),
                        _ => self.edit_value(EditTarget::SubDescription(id),"Sub-agent description","When should the main agent delegate to this specialist?",profile.description.clone()),
                    }
                } else {
                    let field_index = if sub { i - 2 } else { i - 1 };
                    if let Some(&(field,label,_)) = FIELDS.get(field_index) { self.select_field(field,label,sub)?; }
                    else if sub { self.open_palette(PaletteMode::ConfirmRemoveSubAgent); }
                    else { match field_index - FIELDS.len() {
                        0 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.use_local();
                            self.save_preferences(prefs)?;
                            self.toast("Local ONNX inference selected; the server starts automatically when chat or embeddings are first used",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        1 => {
                            let summary=serde_json::to_string_pretty(&self.automation.overwatch.snapshot(None))?;
                            self.agent.entries.push(crate::agent::Entry::Notice{text:format!("Agent overwatch\n{summary}"),error:false});
                            self.palette=None;self.show_agent=true;self.focus=crate::app::Focus::Agent;
                        }
                        2 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.onnx.apply_preset("balanced")?;
                            self.save_preferences(prefs)?;
                            self.toast("ONNX runtime mode: balanced",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        3 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent.retrieval = crate::config::RetrievalConfig::default();
                            self.save_preferences(prefs)?;
                            self.toast("Retrieval settings reset to defaults",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        4 => {
                            let mut prefs=self.preferences.clone();
                            prefs.agent = AgentConfig::default();
                            self.save_preferences(prefs)?;
                            self.toast("Agent configuration reset to defaults",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        5 => {
                            if self.agent.is_working()||self.automation.busy(){bail!("Stop the AI turn before removing credentials");}
                            crate::credentials::remove_saved()?;
                            self.toast("Saved API key removed",ToastKind::Success);
                            self.open_palette(mode);
                        }
                        _=>{}
                    }}
                }
            }
            PaletteMode::SubAgents => match i {
                0 => self.open_palette(PaletteMode::Settings),
                1 => self.edit_value(EditTarget::CreateSub,"New sub-agent","Unique ID: letters, digits, '-' or '_'; built-in worker with its own model and role",String::new()),
                _ => if let Some(profile) = self.preferences.sub_agents.get(i-2) { self.management.sub_agent=Some(profile.id.clone()); self.open_palette(PaletteMode::SubAgentSettings); },
            },
            PaletteMode::Skills => match i {
                0 => self.open_palette(PaletteMode::Settings),
                1 => self.edit_value(EditTarget::CreateSkill,"New skill","Unique ID: letters, digits, '-' or '_'; opens SKILL.md for editing",String::new()),
                2 => { self.reload_skills(); self.open_palette(mode); }
                _ => if let Some(skill) = self.skills.get(i-3) { self.management.skill=Some(skill.id.clone()); self.open_palette(PaletteMode::SkillActions); },
            },
            PaletteMode::SkillActions => {
                if i == 0 { self.open_palette(PaletteMode::Skills); return Ok(()); }
                let skill = self.management.skill.as_ref().and_then(|id| self.skills.iter().find(|s| &s.id == id)).cloned().ok_or_else(|| anyhow::anyhow!("Skill no longer exists"))?;
                match i {
                    1 => {
                        let mut prefs = self.preferences.clone();
                        prefs.disabled_skills.retain(|id| id != &skill.id);
                        if skill.enabled { prefs.disabled_skills.push(skill.id); }
                        self.save_preferences(prefs)?; self.open_palette(mode);
                    }
                    2 => self.open_file(&skill.path),
                    3 => {
                        let mut prefs = self.preferences.clone();
                        if prefs.agent.skills.contains(&skill.id) { prefs.agent.skills.retain(|id| id != &skill.id); }
                        else { prefs.agent.skills.push(skill.id); }
                        self.save_preferences(prefs)?; self.open_palette(mode);
                    }
                    4 => { if !skill.workspace { bail!("Global skills can only be disabled here"); } self.open_palette(PaletteMode::ConfirmRemoveSkill); }
                    _ => {}
                }
            }
            PaletteMode::PluginActions => {
                if i == 0 { self.open_palette(PaletteMode::Plugins); return Ok(()); }
                let pi = self.management.plugin.ok_or_else(|| anyhow::anyhow!("Plugin not selected"))?;
                let plugin = self.plugins.plugins.get(pi).cloned().ok_or_else(|| anyhow::anyhow!("Plugin no longer exists"))?;
                match i {
                    1 => { self.cancel_automation(); self.plugins.try_set_enabled(pi,!plugin.enabled)?; self.open_palette(mode); }
                    2 => { if !plugin.enabled || !plugin.runnable() { bail!("{}",plugin.status()); } self.open_palette(PaletteMode::PluginCommands); }
                    3 => {
                        let mut prefs=self.preferences.clone();
                        if prefs.agent.denied_plugins.contains(&plugin.name) { prefs.agent.denied_plugins.retain(|n| n != &plugin.name); }
                        else { prefs.agent.denied_plugins.push(plugin.name); }
                        self.save_preferences(prefs)?; self.open_palette(mode);
                    }
                    4 => { let native=plugin.dir.join("plugin.json"); self.open_file(&if native.exists() { native } else { plugin.dir.join("package.json") }); }
                    _ => {}
                }
            }
            PaletteMode::PluginCommands => {
                if i==0 { self.open_palette(PaletteMode::PluginActions); }
                else if let Some(pi)=self.management.plugin { self.run_plugin(pi,i-1); }
            }
            PaletteMode::ConfirmRemoveSkill => {
                if i==1 {
                    let skill=self.management.skill.as_ref().and_then(|id| self.skills.iter().find(|s| &s.id==id)).cloned().ok_or_else(||anyhow::anyhow!("Skill not found"))?;
                    if self.editors.iter().any(|e| e.doc.path.as_ref()==Some(&skill.path) && e.doc.is_dirty()) { bail!("Save or discard the skill's unsaved edits before deleting it"); }
                    if self.agent.is_working() || self.automation.busy() { bail!("Stop the AI turn before deleting skills"); }
                    let previous = self.preferences.clone();
                    let mut prefs=self.preferences.clone();
                    prefs.agent.skills.retain(|id| id != &skill.id);
                    for profile in &mut prefs.sub_agents { profile.agent.skills.retain(|id| id != &skill.id); }
                    prefs.disabled_skills.retain(|id| id != &skill.id);
                    self.save_preferences(prefs)?;
                    if let Err(e) = crate::skills::remove(&self.explorer.root, &skill) {
                        let _ = self.save_preferences(previous);
                        return Err(e);
                    }
                    self.editors.retain(|e| e.doc.path.as_ref() != Some(&skill.path));
                    self.active = self.active.min(self.editors.len().saturating_sub(1));
                    self.reload_skills(); self.open_palette(PaletteMode::Skills);
                } else { self.open_palette(PaletteMode::SkillActions); }
            }
            PaletteMode::ConfirmRemoveSubAgent => {
                if i==1 {
                    let mut prefs=self.preferences.clone(); prefs.sub_agents.retain(|p|Some(&p.id)!=self.management.sub_agent.as_ref());
                    self.save_preferences(prefs)?; self.open_palette(PaletteMode::SubAgents);
                } else { self.open_palette(PaletteMode::SubAgentSettings); }
            }
            PaletteMode::Backends => match self.backend_rows().get(i).map(|r| r.id) {
                Some(BackendRowId::Back) => self.open_palette(PaletteMode::Settings),
                Some(BackendRowId::Jev) => self.edit_value(
                    EditTarget::Main(Field::JevUrl),
                    "Jev endpoint",
                    hint(Field::JevUrl),
                    self.preferences.agent.jev_url.clone(),
                ),
                Some(BackendRowId::Mcp) => {
                    self.reload_plugins_and_report();
                    self.open_palette(PaletteMode::Backends);
                }
                Some(BackendRowId::Embeddings) => self.edit_value(
                    EditTarget::EmbeddingModel,
                    "Embedding model",
                    "Hugging Face repo id or local directory; used for semantic search",
                    self.preferences.agent.embedding_model.clone(),
                ),
                Some(BackendRowId::Unattended) => self.toggle_automation()?,
                None => {}
            },
            PaletteMode::Input => self.accept_edit(input)?,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn accept_edit(&mut self, input: String) -> Result<()> {
        let edit = self
            .management
            .edit
            .clone()
            .ok_or_else(|| anyhow::anyhow!("No setting selected"))?;
        // Embedding prefixes keep their exact whitespace: a single space
        // is the documented "force no prefix" value, and a trailing space
        // in a real prefix is meaningful. Everything else is trimmed.
        let raw = input.clone();
        let input = input.trim();
        let return_mode = match edit.target {
            EditTarget::EmbeddingModel => {
                let mut prefs = self.preferences.clone();
                prefs.agent.embedding_model = input.to_string();
                self.save_preferences(prefs)?;
                self.toast(
                    format!(
                        "Semantic search model: {}",
                        if input.is_empty() { "default" } else { input }
                    ),
                    ToastKind::Success,
                );
                self.open_palette(PaletteMode::Backends);
                return Ok(());
            }
            EditTarget::RenameSymbol { word, line, .. } => {
                self.management.edit = None;
                self.apply_rename(&word, input, line)?;
                return Ok(());
            }
            EditTarget::ExplorerNewFile { dir } => {
                self.management.edit = None;
                self.explorer_create(&dir, input, false);
                return Ok(());
            }
            EditTarget::ExplorerNewFolder { dir } => {
                self.management.edit = None;
                self.explorer_create(&dir, input, true);
                return Ok(());
            }
            EditTarget::ExplorerRename { path } => {
                self.management.edit = None;
                self.explorer_rename(&path, input);
                return Ok(());
            }
            EditTarget::Ludicrous(id) => {
                self.management.edit = None;
                self.ludicrous_run(&id, input);
                return Ok(());
            }
            EditTarget::ScmCommit => {
                self.management.edit = None;
                self.scm_commit_with(input);
                return Ok(());
            }
            EditTarget::ScmCreateBranch => {
                self.management.edit = None;
                self.scm_create_branch_named(input);
                return Ok(());
            }
            EditTarget::MacroSaveLast => {
                self.management.edit = None;
                self.macro_save_last_named(input);
                return Ok(());
            }
            EditTarget::BreakpointCondition { path, line } => {
                self.management.edit = None;
                self.breakpoint_condition_set(&path, line, input);
                return Ok(());
            }
            EditTarget::DebugEvaluate => {
                self.management.edit = None;
                self.debug_evaluate_expr(input);
                return Ok(());
            }
            EditTarget::WorkspaceRename { old } => {
                self.management.edit = None;
                self.workspace_rename_preview(&old, input);
                return Ok(());
            }
            EditTarget::DataTableQuery => {
                self.management.edit = None;
                self.data_table_query_sql(input);
                return Ok(());
            }
            EditTarget::DataTablePivot => {
                self.management.edit = None;
                self.data_table_pivot_spec(input);
                return Ok(());
            }
            EditTarget::MacroRepeat => {
                self.management.edit = None;
                self.macro_repeat_n(input);
                return Ok(());
            }
            EditTarget::ProfileSave => {
                self.management.edit = None;
                self.profile_save_named(input);
                return Ok(());
            }
            EditTarget::FoldToLevel => {
                self.management.edit = None;
                self.fold_to_level(input);
                return Ok(());
            }
            EditTarget::KeybindingRecord { keys } => {
                self.management.edit = None;
                self.keybinding_record_bind(&keys, input);
                return Ok(());
            }
            EditTarget::CollabComment => {
                self.management.edit = None;
                self.collab_comment_add(input);
                return Ok(());
            }
            EditTarget::HttpAssertion => {
                self.management.edit = None;
                self.http_assertions_run(input);
                return Ok(());
            }
            EditTarget::DebugWatchAdd => {
                self.management.edit = None;
                self.debug_watch_add(input);
                return Ok(());
            }
            EditTarget::DebugConsoleInput => {
                self.management.edit = None;
                self.debug_console_submit(input);
                return Ok(());
            }
            EditTarget::RemoteConnect => {
                self.management.edit = None;
                self.remote_connect_target(input);
                return Ok(());
            }
            EditTarget::CollabSocketJoin => {
                self.management.edit = None;
                self.collab_socket_join(input);
                return Ok(());
            }
            EditTarget::CreateSkill => {
                if self.skills.iter().any(|s| s.id == input) {
                    bail!("A skill with that ID already exists");
                }
                let path = crate::skills::create(&self.explorer.root, input)?;
                self.reload_skills();
                self.open_file(&path);
                self.management.edit = None;
                return Ok(());
            }
            target => {
                // Only the profile/field edits below need a draft of the
                // preferences; every target above returns early and never
                // pays for the clone.
                let mut prefs = self.preferences.clone();
                let mode = match target {
                    EditTarget::CreateSub => {
                        if !config::valid_id(input)
                            || prefs.sub_agents.iter().any(|p| p.id == input)
                        {
                            bail!("Use a unique ID containing letters, digits, '-' or '_'");
                        }
                        prefs.sub_agents.push(SubAgentConfig {
                            id: input.into(),
                            name: input.replace('-', " "),
                            ..Default::default()
                        });
                        self.management.sub_agent = Some(input.into());
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::SubName(id) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        profile.name = input.into();
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::SubDescription(id) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        profile.description = input.into();
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::Main(field) => {
                        set_field(&mut prefs.agent, field, field_input(field, input, &raw))?;
                        PaletteMode::AgentSettings
                    }
                    EditTarget::Sub(id, field) => {
                        let profile = prefs
                            .sub_agents
                            .iter_mut()
                            .find(|p| p.id == id)
                            .ok_or_else(|| anyhow::anyhow!("Profile not found"))?;
                        set_field(&mut profile.agent, field, field_input(field, input, &raw))?;
                        PaletteMode::SubAgentSettings
                    }
                    EditTarget::Global(field) => {
                        set_global_field(&mut prefs, field, input)?;
                        PaletteMode::Settings
                    }
                    _ => unreachable!("every other target returned above"),
                };
                self.save_preferences(prefs)?;
                mode
            }
        };
        self.management.edit = None;
        self.open_palette(return_mode);
        Ok(())
    }
}

fn field_input<'a>(field: Field, trimmed: &'a str, raw: &'a str) -> &'a str {
    match field {
        Field::EmbeddingQueryPrefix | Field::EmbeddingPassagePrefix => raw,
        _ => trimmed,
    }
}

fn set_field(a: &mut AgentConfig, field: Field, input: &str) -> Result<()> {
    let onnx_before = a.onnx.clone();
    match field {
        Field::Backend => a.backend = input.into(),
        Field::Commands => {
            a.commands = match input.trim() {
                "ask" => CommandPolicy::Ask,
                "deny" => CommandPolicy::Deny,
                "risk_assessed" => CommandPolicy::RiskAssessed,
                "allow" => CommandPolicy::Allow,
                other => bail!("Unknown command policy {other}"),
            }
        }
        Field::Provider => a.set_provider(input)?,
        Field::MaxDepth => {
            a.max_agent_depth = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a depth from 1 to 3"))?
        }
        Field::Concurrency => {
            a.max_concurrent_tasks = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a concurrency limit from 1 to 32"))?
        }
        Field::StallTimeout => {
            a.stall_timeout_secs = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a stall timeout from 15 to 600 seconds"))?
        }
        Field::OutputTokens => {
            a.max_output_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an output token budget from 256 to 16384"))?
        }
        Field::Command => a.command = input.into(),
        Field::Model => {
            // Local provider only: a custom server's model names are its
            // own business. An embedding encoder as the chat model can
            // never produce a first token — refuse it at save time.
            if matches!(a.provider.as_str(), "local" | "onnx" | "auto") {
                crate::local_server::check_model_roles(input, "").map_err(anyhow::Error::msg)?;
            }
            a.model = input.into();
        }
        Field::LocalEndpoint => {
            let endpoint = input.trim().trim_end_matches('/');
            if !(endpoint.is_empty()
                || endpoint.starts_with("https://")
                || endpoint.starts_with("http://"))
            {
                bail!("The local ONNX endpoint must start with http:// or https://");
            }
            a.local_endpoint = endpoint.into();
        }
        Field::Endpoint => {
            let endpoint = input.trim().trim_end_matches('/');
            if endpoint.is_empty() {
                // Clearing the URL must not strand a configuration that is
                // only custom because of that URL: `custom` without an
                // endpoint fails validation and blocks every later save.
                if a.provider == "custom" {
                    a.use_local();
                }
            } else {
                // Naming a server is choosing it: select the custom
                // provider and drop any remote lane model id.
                a.provider = "custom".into();
                if AgentConfig::remote_model_id(&a.model) {
                    a.model.clear();
                }
            }
            a.endpoint = endpoint.into();
        }
        Field::ApiKeyEnv => a.api_key_env = input.into(),
        Field::Instructions => a.instructions = input.into(),
        Field::MaxSteps => {
            a.max_steps = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a step budget from 1 to 10000"))?
        }
        Field::OnnxPreset => a.onnx.apply_preset(input)?,
        Field::OnnxProviders => {
            a.onnx.execution_providers = if input.trim().eq_ignore_ascii_case("auto") {
                Vec::new()
            } else {
                csv(input).iter().map(|p| p.to_ascii_lowercase()).collect()
            };
        }
        Field::OnnxPrecision => a.onnx.precision = input.trim().to_ascii_lowercase(),
        Field::OnnxThreads => {
            a.onnx.intra_threads = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a thread count (0 = physical cores)"))?
        }
        Field::OnnxContext => {
            a.onnx.context_length = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a context length (0 = model max)"))?
        }
        Field::OnnxTemperature => {
            a.onnx.temperature = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a temperature from 0 to 2"))?
        }
        Field::OnnxTopP => {
            a.onnx.top_p = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter top-p from 0 to 1"))?
        }
        Field::OnnxTopK => {
            a.onnx.top_k = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter top-k (0 = off)"))?
        }
        Field::OnnxMinP => {
            a.onnx.min_p = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter min-p from 0 to 1"))?
        }
        Field::OnnxDraftModel => {
            // The draft model generates tokens too; an encoder there is
            // the same mix-up as in the chat model field.
            crate::local_server::check_model_roles(input, "").map_err(anyhow::Error::msg)?;
            a.onnx.draft_model = input.into();
        }
        Field::EmbeddingPooling => a.onnx.embedding_pooling = input.trim().to_ascii_lowercase(),
        Field::AllowedPlugins => a.allowed_plugins = csv(input),
        Field::Skills => a.skills = csv(input),
        Field::MaxDelegations => {
            a.max_delegations = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a delegation budget from 1 to 64"))?
        }
        Field::Timeout => {
            a.task_timeout_secs = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a timeout in seconds"))?
        }
        Field::AutoAllowThreshold => {
            a.auto_allow_threshold = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an auto-allow threshold from 0 to 1"))?
        }
        Field::BlockThreshold => {
            a.block_threshold = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a block threshold from 0 to 1"))?
        }
        Field::ShellCommand => a.shell_command = input.into(),
        Field::PythonCommand => a.python_command = input.into(),
        Field::JevUrl => a.jev_url = input.into(),
        Field::DeniedPlugins => a.denied_plugins = csv(input),
        Field::EmbeddingModel => {
            crate::local_server::check_model_roles("", input).map_err(anyhow::Error::msg)?;
            a.embedding_model = input.into();
        }
        Field::OnnxDeviceId => {
            a.onnx.device_id = if input.trim().is_empty() {
                None
            } else {
                Some(input.trim().parse().map_err(|_| {
                    anyhow::anyhow!("Enter a device index, or empty for the provider default")
                })?)
            }
        }
        Field::OnnxInterThreads => {
            a.onnx.inter_threads = input.parse().map_err(|_| {
                anyhow::anyhow!("Enter an inter-op thread count (0 = runtime default)")
            })?
        }
        Field::OnnxGraphOptimization => {
            a.onnx.graph_optimization = input.trim().to_ascii_lowercase()
        }
        Field::OnnxSpinDuration => {
            a.onnx.spin_duration_us = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a spin duration in microseconds"))?
        }
        Field::OnnxThreadAffinity => a.onnx.thread_affinity = input.into(),
        Field::OnnxProfiling => a.onnx.profiling = input.into(),
        Field::OnnxChunkedPrefill => {
            a.onnx.chunked_prefill_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a prefill chunk size (0 = single prefill)"))?
        }
        Field::OnnxPrefixCacheEntries => {
            a.onnx.prefix_cache_entries = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a prefix cache entry count"))?
        }
        Field::OnnxPrefixCacheMb => {
            a.onnx.prefix_cache_mb = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a prefix cache size in MiB"))?
        }
        Field::OnnxRepetitionPenalty => {
            a.onnx.repetition_penalty = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a repetition penalty from 0.5 to 2"))?
        }
        Field::OnnxFrequencyPenalty => {
            a.onnx.frequency_penalty = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a frequency penalty from -2 to 2"))?
        }
        Field::OnnxPresencePenalty => {
            a.onnx.presence_penalty = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a presence penalty from -2 to 2"))?
        }
        Field::OnnxSeed => {
            a.onnx.seed =
                if input.trim().is_empty() {
                    None
                } else {
                    Some(input.trim().parse().map_err(|_| {
                        anyhow::anyhow!("Enter a seed, or empty for random sampling")
                    })?)
                }
        }
        Field::OnnxSpeculativeTokens => {
            a.onnx.speculative_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter speculative tokens per step"))?
        }
        Field::EmbeddingQueryPrefix => {
            a.onnx.embedding_query_prefix = if input.is_empty() {
                None
            } else {
                Some(input.into())
            }
        }
        Field::EmbeddingPassagePrefix => {
            a.onnx.embedding_passage_prefix = if input.is_empty() {
                None
            } else {
                Some(input.into())
            }
        }
        Field::EmbeddingDimensions => {
            a.onnx.embedding_dimensions = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter embedding dimensions (0 = full width)"))?
        }
        Field::EmbeddingBatchTokens => {
            a.onnx.embedding_batch_tokens = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an embedding batch token budget"))?
        }
        Field::EmbeddingMaxLength => {
            a.onnx.embedding_max_length = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an embedding max length"))?
        }
        Field::RerankModel => a.onnx.rerank_model = input.into(),
        Field::OnnxTimerResolution => {
            a.onnx.memory.timer_resolution_ms = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a timer resolution in ms (0 = OS default)"))?
        }
        Field::OnnxMaxLockedMb => {
            a.onnx.memory.max_locked_mb = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a locked-memory cap in MiB (0 = automatic)"))?
        }
        Field::RetrievalMmrLambda => {
            a.retrieval.mmr_lambda = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an MMR lambda from 0 to 1"))?
        }
        Field::RetrievalChunkBytes => {
            a.retrieval.chunk_bytes = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a chunk size in bytes"))?
        }
        Field::RetrievalChunkOverlapLines => {
            a.retrieval.chunk_overlap_lines = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter chunk overlap lines"))?
        }
        Field::RetrievalMinScore => {
            a.retrieval.min_score = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a minimum score from -1 to 1"))?
        }
        Field::RetrievalMaxHitsPerFile => {
            a.retrieval.max_hits_per_file = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter max hits per file"))?
        }
        Field::RetrievalAgentContextBytes => {
            a.retrieval.agent_context_bytes = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a retrieved-context byte budget"))?
        }
        _ => bail!("This setting is a toggle"),
    }
    // Editing any advanced ONNX knob by hand means the runtime mode is
    // no longer the named preset: label it custom (knobs stay as set).
    if !matches!(field, Field::OnnxPreset) && a.onnx != onnx_before {
        a.onnx.preset = "custom".into();
    }
    Ok(())
}
