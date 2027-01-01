//! Field display values, hints, parsing and global-field writes.

use super::*;

pub(super) fn global_value(field: GlobalField, prefs: &Preferences) -> String {
    match field {
        GlobalField::Theme => prefs.editor.theme.clone(),
        GlobalField::Minimap => on(prefs.editor.minimap).into(),
        GlobalField::Whitespace => on(prefs.editor.whitespace).into(),
        GlobalField::IndentGuides => on(prefs.editor.indent_guides).into(),
        GlobalField::LineNumbers => on(prefs.editor.line_numbers).into(),
        GlobalField::WordWrap => auto(prefs.editor.word_wrap).into(),
        GlobalField::Toolbar => auto(prefs.editor.toolbar).into(),
        GlobalField::NerdFont => on(prefs.editor.nerd_font).into(),
        GlobalField::Mobile => on(prefs.editor.mobile).into(),
        GlobalField::Truecolor => auto(prefs.editor.truecolor).into(),
        GlobalField::DpiScale => prefs.editor.dpi_scale.to_string(),
        GlobalField::ImageProtocol => prefs.editor.image_protocol.clone(),
        GlobalField::CellPixels => prefs.editor.cell_pixels.clone(),
        GlobalField::SearchMaxResults => prefs.search.max_results.to_string(),
        GlobalField::SearchIgnoreBinary => on(prefs.search.ignore_binary).into(),
        GlobalField::DisabledSkills => prefs.disabled_skills.join(", "),
        GlobalField::AutofixEnabled => on(prefs.autofix.enabled).into(),
        GlobalField::AutofixApplyHighConfidence => on(prefs.autofix.apply_high_confidence).into(),
        GlobalField::AutofixMaxFileBytes => prefs.autofix.max_file_bytes.to_string(),
        GlobalField::AutofixMaxProposals => prefs.autofix.max_proposals.to_string(),
        GlobalField::AguiPort => prefs.agui_port.map(|v| v.to_string()).unwrap_or_default(),
        GlobalField::IntelEnabled => on(prefs.intellisense.enabled).into(),
        GlobalField::IntelServers => prefs
            .intellisense
            .servers
            .iter()
            .map(|(lang, cmd)| format!("{lang}={cmd}"))
            .collect::<Vec<_>>()
            .join("; "),
        GlobalField::IntelCompletionAuto => on(prefs.intellisense.completion_auto_trigger).into(),
        GlobalField::IntelTriggerChars => prefs.intellisense.completion_trigger_chars.clone(),
        GlobalField::IntelMaxItems => prefs.intellisense.completion_max_items.to_string(),
        GlobalField::IntelSnippets => on(prefs.intellisense.completion_snippets).into(),
        GlobalField::IntelHover => on(prefs.intellisense.hover).into(),
        GlobalField::IntelDiagnostics => on(prefs.intellisense.diagnostics).into(),
        GlobalField::IntelDiagUnderline => on(prefs.intellisense.diagnostics_underline).into(),
        GlobalField::IntelDiagGutter => on(prefs.intellisense.diagnostics_gutter).into(),
        GlobalField::IntelInlayHints => on(prefs.intellisense.inlay_hints).into(),
        GlobalField::IntelSemanticTokens => on(prefs.intellisense.semantic_tokens).into(),
        GlobalField::IntelSignatureHelp => on(prefs.intellisense.signature_help).into(),
        GlobalField::IntelFormatOnSave => on(prefs.intellisense.format_on_save).into(),
        GlobalField::IntelRustAllFeatures => on(prefs.intellisense.rust_all_features).into(),
        GlobalField::IntelRustFeatures => prefs.intellisense.rust_features.join(", "),
        GlobalField::IntelRustCheck => prefs.intellisense.rust_check.clone(),
        GlobalField::IntelRustProcMacro => on(prefs.intellisense.rust_proc_macro).into(),
        GlobalField::IntelRustAutoimport => on(prefs.intellisense.rust_autoimport).into(),
        GlobalField::IntelRustPostfix => on(prefs.intellisense.rust_postfix).into(),
        GlobalField::IntelCargoCompletion => on(prefs.intellisense.cargo_completion).into(),
        GlobalField::IntelCargoTtl => prefs.intellisense.cargo_index_ttl_hours.to_string(),
        GlobalField::MlcPreset => prefs.intellisense.multiline.preset.clone(),
        GlobalField::MlcEnabled => on(prefs.intellisense.multiline.enabled).into(),
        GlobalField::MlcTui => on(prefs.intellisense.multiline.tui).into(),
        GlobalField::MlcDesktop => on(prefs.intellisense.multiline.desktop).into(),
        GlobalField::MlcAutoTrigger => on(prefs.intellisense.multiline.auto_trigger).into(),
        GlobalField::MlcTriggerDelayMs => prefs.intellisense.multiline.trigger_delay_ms.to_string(),
        GlobalField::MlcTriggerChars => prefs.intellisense.multiline.trigger_chars.clone(),
        GlobalField::MlcMinPrefixChars => prefs.intellisense.multiline.min_prefix_chars.to_string(),
        GlobalField::MlcSourceLocalModel => {
            on(prefs.intellisense.multiline.source_local_model).into()
        }
        GlobalField::MlcSourceAiProvider => {
            on(prefs.intellisense.multiline.source_ai_provider).into()
        }
        GlobalField::MlcSourceLspSnippets => {
            on(prefs.intellisense.multiline.source_lsp_snippets).into()
        }
        GlobalField::MlcSourceStructure => on(prefs.intellisense.multiline.source_structure).into(),
        GlobalField::MlcSourcePattern => on(prefs.intellisense.multiline.source_pattern).into(),
        GlobalField::MlcWeightLocalModel => {
            prefs.intellisense.multiline.weight_local_model.to_string()
        }
        GlobalField::MlcWeightAiProvider => {
            prefs.intellisense.multiline.weight_ai_provider.to_string()
        }
        GlobalField::MlcWeightLspSnippets => {
            prefs.intellisense.multiline.weight_lsp_snippets.to_string()
        }
        GlobalField::MlcWeightStructure => {
            prefs.intellisense.multiline.weight_structure.to_string()
        }
        GlobalField::MlcWeightPattern => prefs.intellisense.multiline.weight_pattern.to_string(),
        GlobalField::MlcMaxLines => prefs.intellisense.multiline.max_lines.to_string(),
        GlobalField::MlcMaxChars => prefs.intellisense.multiline.max_chars.to_string(),
        GlobalField::MlcMinConfidence => prefs.intellisense.multiline.min_confidence.to_string(),
        GlobalField::MlcPrefixLines => prefs.intellisense.multiline.prefix_lines.to_string(),
        GlobalField::MlcSuffixLines => prefs.intellisense.multiline.suffix_lines.to_string(),
        GlobalField::MlcUseWorkspaceIndex => {
            on(prefs.intellisense.multiline.use_workspace_index).into()
        }
        GlobalField::MlcUseDiagnostics => on(prefs.intellisense.multiline.use_diagnostics).into(),
        GlobalField::MlcUseRecentEdits => on(prefs.intellisense.multiline.use_recent_edits).into(),
        GlobalField::MlcTemperatureMilli => {
            prefs.intellisense.multiline.temperature_milli.to_string()
        }
        GlobalField::MlcTopPMilli => prefs.intellisense.multiline.top_p_milli.to_string(),
        GlobalField::MlcMaxTokens => prefs.intellisense.multiline.max_tokens.to_string(),
        GlobalField::MlcModel => prefs.intellisense.multiline.model.clone(),
        GlobalField::MlcCacheEntries => prefs.intellisense.multiline.cache_entries.to_string(),
        GlobalField::MlcCacheTtlSecs => prefs.intellisense.multiline.cache_ttl_secs.to_string(),
        GlobalField::MlcLatencyBudgetMs => {
            prefs.intellisense.multiline.latency_budget_ms.to_string()
        }
        GlobalField::MlcDegradeSingleLine => {
            on(prefs.intellisense.multiline.degrade_single_line).into()
        }
        GlobalField::MlcGhostOpacity => prefs.intellisense.multiline.ghost_opacity.to_string(),
        GlobalField::MlcGhostItalic => on(prefs.intellisense.multiline.ghost_italic).into(),
        GlobalField::MlcGhostColor => prefs.intellisense.multiline.ghost_color.clone(),
        GlobalField::MlcShowConfidence => on(prefs.intellisense.multiline.show_confidence).into(),
        GlobalField::MlcTelemetry => on(prefs.intellisense.multiline.telemetry).into(),
        GlobalField::MlcKeyInvoke => prefs.intellisense.multiline.key_invoke.clone(),
        GlobalField::MlcKeyAcceptAll => prefs.intellisense.multiline.key_accept_all.clone(),
        GlobalField::MlcKeyAcceptLine => prefs.intellisense.multiline.key_accept_line.clone(),
        GlobalField::MlcKeyAcceptBlock => prefs.intellisense.multiline.key_accept_block.clone(),
        GlobalField::MlcKeyAcceptWord => prefs.intellisense.multiline.key_accept_word.clone(),
        GlobalField::MlcKeyNext => prefs.intellisense.multiline.key_next.clone(),
        GlobalField::MlcKeyPrev => prefs.intellisense.multiline.key_prev.clone(),
        GlobalField::MlcKeyDismiss => prefs.intellisense.multiline.key_dismiss.clone(),
        GlobalField::MlcLanguageOverrides => prefs.intellisense.multiline.language_overrides
            .iter()
            .map(|(lang, spec)| format!("{lang}={spec}"))
            .collect::<Vec<_>>()
            .join("; "),
        GlobalField::MlcWorkspaceOverrides => {
            on(prefs.intellisense.multiline.workspace_overrides).into()
        }
        GlobalField::RestoreSession => on(prefs.editor.restore_session).into(),
        GlobalField::AutosaveFocusLoss => on(prefs.editor.autosave_on_focus_loss).into(),
        GlobalField::MouseWheelLines => prefs.editor.mouse_wheel_lines.to_string(),
        GlobalField::AiMenus => on(prefs.editor.ai_menus).into(),
        GlobalField::AiMenuCap => prefs.editor.ai_menu_cap.to_string(),
        GlobalField::StickyScroll => on(prefs.editor.sticky_scroll).into(),
        GlobalField::PaletteSize => prefs.editor.palette_size.clone(),
        GlobalField::PaletteDensity => prefs.editor.palette_density.clone(),
        GlobalField::PaletteDetail => on(prefs.editor.palette_detail).into(),
        GlobalField::PaletteFilterChips => on(prefs.editor.palette_filter_chips).into(),
        GlobalField::McpUtilityDensity => prefs.editor.mcp_utility_density.clone(),
        GlobalField::McpUtilityHistoryCap => prefs.editor.mcp_utility_history_cap.to_string(),
        GlobalField::McpUtilityAutoRefresh => {
            prefs.editor.mcp_utility_auto_refresh_secs.to_string()
        }
        GlobalField::LudicrousEnabled => on(prefs.ludicrous.enabled).into(),
        GlobalField::LudicrousDisabled => prefs.ludicrous.disabled.join(", "),
        GlobalField::LudicrousGhost => on(prefs.ludicrous.ghost_completions).into(),
        GlobalField::LudicrousSovereigntyLog => on(prefs.ludicrous.sovereignty_log).into(),
    }
}

pub(super) fn global_hint(field: GlobalField) -> &'static str {
    match field {
        GlobalField::Theme => "Choose an editor theme (live preview)",
        GlobalField::Minimap => "Enter to change; saved for this user across folders",
        GlobalField::Whitespace => "Render whitespace glyphs in the editor",
        GlobalField::IndentGuides => "Vertical guides at each indentation level",
        GlobalField::LineNumbers => "Line numbers in the editor gutter",
        GlobalField::WordWrap => "Automatic = on in the compact/phone layout; Enter cycles",
        GlobalField::Toolbar => "Automatic = on in the compact/phone layout; Enter cycles",
        GlobalField::NerdFont => {
            "Nerd Font file icons; --nerd-font / TERMED_NERD_FONT also enable at startup"
        }
        GlobalField::Mobile => {
            "Always use the compact phone layout; --mobile / TERMED_MOBILE also enable at startup"
        }
        GlobalField::Truecolor => {
            "Automatic = detect from the terminal; TERMED_TRUECOLOR forces on; Enter cycles"
        }
        GlobalField::DpiScale => {
            "Supersampling for native image graphics, 1.0–4.0; --dpi / TERMED_DPI override"
        }
        GlobalField::ImageProtocol => {
            "auto, kitty, iterm2, quadrant or half-block; empty = auto. TERMED_IMAGE_PROTOCOL overrides"
        }
        GlobalField::CellPixels => {
            "Cell size override like 10x20; empty = detect. TERMED_CELL_PIXELS overrides"
        }
        GlobalField::SearchMaxResults => "Maximum find-in-files results, 1–100000",
        GlobalField::SearchIgnoreBinary => "Skip files containing NUL bytes in find-in-files",
        GlobalField::DisabledSkills => {
            "Comma-separated skill IDs never exposed to the AI; also toggled in the Skills menu"
        }
        GlobalField::AutofixEnabled => {
            "Background analysis for obvious problems; proposals need approval unless high-confidence apply is on"
        }
        GlobalField::AutofixApplyHighConfidence => {
            "Apply high-confidence unattended fixes without asking"
        }
        GlobalField::AutofixMaxFileBytes => "Refuse to analyse files larger than this many bytes",
        GlobalField::AutofixMaxProposals => "Stop after this many unattended-fix proposals",
        GlobalField::AguiPort => {
            "AG-UI streaming server port, started at launch; empty = off. --agui-port / TERMED_AGUI_PORT override; changes apply next launch"
        }
        GlobalField::IntelEnabled => {
            "Language-server completion, hover, diagnostics and navigation; missing servers fall back silently"
        }
        GlobalField::IntelServers => {
            "Per-language overrides like rust=rust-analyzer; python=pylsp — empty command disables that language"
        }
        GlobalField::IntelCompletionAuto => {
            "Open completion while typing trigger characters (Ctrl+Space always works)"
        }
        GlobalField::IntelTriggerChars => {
            "Characters that open completion, e.g. .: for Rust paths and methods"
        }
        GlobalField::IntelMaxItems => "Completion popup item cap, 1–1000",
        GlobalField::IntelSnippets => "Expand snippet completions with Tab through placeholders",
        GlobalField::IntelHover => "Hover popup (Ctrl+K Ctrl+I or mouse dwell)",
        GlobalField::IntelDiagnostics => {
            "Language-server diagnostics in the editor and problems list"
        }
        GlobalField::IntelDiagUnderline => "Underline diagnostic ranges in the editor",
        GlobalField::IntelDiagGutter => "Error/warning signs in the gutter",
        GlobalField::IntelInlayHints => "Inline type/parameter hints from the language server",
        GlobalField::IntelSemanticTokens => {
            "Semantic highlighting layered over syntax highlighting"
        }
        GlobalField::IntelSignatureHelp => "Parameter hints while typing a call",
        GlobalField::IntelFormatOnSave => "Run the language server formatter before saving",
        GlobalField::IntelRustAllFeatures => "rust-analyzer cargo.allFeatures",
        GlobalField::IntelRustFeatures => "Comma-separated Cargo features for rust-analyzer",
        GlobalField::IntelRustCheck => "clippy, check or none (rust-analyzer check on save)",
        GlobalField::IntelRustProcMacro => "rust-analyzer procMacro.enable",
        GlobalField::IntelRustAutoimport => "rust-analyzer completion.autoimport.enable",
        GlobalField::IntelRustPostfix => "rust-analyzer completion.postfix.enable",
        GlobalField::IntelCargoCompletion => {
            "Built-in dependency name/version/feature completion in Cargo.toml"
        }
        GlobalField::IntelCargoTtl => {
            "crates.io sparse-index cache lifetime in hours; offline uses the local registry cache"
        }
        GlobalField::MlcPreset => {
            "off, conservative, balanced, aggressive, local-only or ai-max rewrites the multi-line knobs below (keys, ghost style, language overrides and model are kept); custom just labels hand-tuned knobs. Editing a knob by hand relabels the preset custom"
        }
        GlobalField::MlcEnabled => {
            "Master switch for multi-line ghost completions (whole-block predictions); off stops every source"
        }
        GlobalField::MlcTui => "Show multi-line ghost completions in the terminal UI",
        GlobalField::MlcDesktop => "Show multi-line ghost completions in the desktop window",
        GlobalField::MlcAutoTrigger => {
            "Predict automatically after a typing pause; the invoke key still works when this is off"
        }
        GlobalField::MlcTriggerDelayMs => {
            "Typing pause before auto-trigger predicts, in milliseconds, 0-10000"
        }
        GlobalField::MlcTriggerChars => {
            "Characters that (re)arm prediction when typed at the caret, e.g. {([:,.="
        }
        GlobalField::MlcMinPrefixChars => {
            "Minimum word-prefix length before auto-trigger fires; 0 = no minimum"
        }
        GlobalField::MlcSourceLocalModel => "Candidate source: the on-device local model",
        GlobalField::MlcSourceAiProvider => {
            "Candidate source: the configured AI provider (network/API); off keeps predictions local and deterministic"
        }
        GlobalField::MlcSourceLspSnippets => {
            "Candidate source: language-server snippet completions"
        }
        GlobalField::MlcSourceStructure => {
            "Candidate source: deterministic candidates derived from the surrounding code structure"
        }
        GlobalField::MlcSourcePattern => {
            "Candidate source: repetition patterns mined from nearby code"
        }
        GlobalField::MlcWeightLocalModel => {
            "Ranking multiplier for local-model candidates, 0-400 (100 = neutral; higher ranks them first)"
        }
        GlobalField::MlcWeightAiProvider => {
            "Ranking multiplier for AI-provider candidates, 0-400 (100 = neutral; higher ranks them first)"
        }
        GlobalField::MlcWeightLspSnippets => {
            "Ranking multiplier for LSP-snippet candidates, 0-400 (100 = neutral; higher ranks them first)"
        }
        GlobalField::MlcWeightStructure => {
            "Ranking multiplier for structure candidates, 0-400 (100 = neutral; higher ranks them first)"
        }
        GlobalField::MlcWeightPattern => {
            "Ranking multiplier for pattern candidates, 0-400 (100 = neutral; higher ranks them first)"
        }
        GlobalField::MlcMaxLines => "Longest ghost block offered, in lines, 1-200",
        GlobalField::MlcMaxChars => "Longest ghost block offered, in characters, 1-50000",
        GlobalField::MlcMinConfidence => "Suppress candidates below this confidence, 0-100",
        GlobalField::MlcPrefixLines => {
            "Lines of code before the caret used as prediction context, 0-1000"
        }
        GlobalField::MlcSuffixLines => {
            "Lines of code after the caret used as prediction context, 0-1000"
        }
        GlobalField::MlcUseWorkspaceIndex => {
            "Include workspace-index context when composing predictions"
        }
        GlobalField::MlcUseDiagnostics => "Include current diagnostics in the prediction context",
        GlobalField::MlcUseRecentEdits => "Include your recent edits in the prediction context",
        GlobalField::MlcTemperatureMilli => {
            "Model sampling temperature x1000 (200 = 0.2), 0-2000; lower is more deterministic"
        }
        GlobalField::MlcTopPMilli => "Model nucleus-sampling top-p x1000 (950 = 0.95), 0-1000",
        GlobalField::MlcMaxTokens => "Token budget for one model prediction, 1-8192",
        GlobalField::MlcModel => {
            "Model id override for predictions; empty = the agent's configured model"
        }
        GlobalField::MlcCacheEntries => "Cached predictions kept, 0-10000; 0 keeps none",
        GlobalField::MlcCacheTtlSecs => "Seconds a cached prediction stays reusable",
        GlobalField::MlcLatencyBudgetMs => {
            "Hard budget for a model round-trip in milliseconds, 0-60000; past it the deterministic candidates stand alone"
        }
        GlobalField::MlcDegradeSingleLine => {
            "When the model misses the latency budget, degrade the ghost to a single line"
        }
        GlobalField::MlcGhostOpacity => "Ghost text opacity percent, 0-100",
        GlobalField::MlcGhostItalic => "Render ghost text in italics",
        GlobalField::MlcGhostColor => "Ghost text colour name or hex; empty = theme dim colour",
        GlobalField::MlcShowConfidence => "Show the candidate's confidence beside the ghost text",
        GlobalField::MlcTelemetry => "Record completion telemetry (shown, accepted, dismissed)",
        GlobalField::MlcKeyInvoke => {
            "Key that explicitly requests a multi-line prediction, e.g. Alt+\\; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyAcceptAll => {
            "Key that accepts the whole ghost block, e.g. Tab; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyAcceptLine => {
            "Key that accepts only the first ghost line, e.g. Alt+Enter; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyAcceptBlock => {
            "Key that accepts one block of the ghost text, e.g. Ctrl+Alt+Enter; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyAcceptWord => {
            "Key that accepts the next word of the ghost, e.g. Alt+Right; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyNext => {
            "Key that cycles to the next candidate, e.g. Alt+]; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyPrev => {
            "Key that cycles to the previous candidate, e.g. Alt+[; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcKeyDismiss => {
            "Key that dismisses the ghost, e.g. Esc; empty disables the binding (the palette command still works)"
        }
        GlobalField::MlcLanguageOverrides => {
            "Per-language overrides like rust=max_lines=20; markdown=off; python=preset=aggressive — keys: off, preset, max_lines, max_chars, min_confidence, trigger_delay_ms, auto_trigger"
        }
        GlobalField::MlcWorkspaceOverrides => {
            "Honour a workspace .termed/completions.json overlay on top of these settings"
        }
        GlobalField::RestoreSession => {
            "Reopen the files and cursors from the last session at startup"
        }
        GlobalField::AutosaveFocusLoss => "Save dirty files when the terminal window loses focus",
        GlobalField::MouseWheelLines => "Lines scrolled per mouse-wheel notch, e.g. 3",
        GlobalField::AiMenus => "Invent context-aware AI actions in the palette and context menus",
        GlobalField::AiMenuCap => "Most invented AI entries shown per menu, 1 to 24",
        GlobalField::StickyScroll => {
            "Pin enclosing scope lines at the top of the editor while scrolling"
        }
        GlobalField::PaletteSize => {
            "Palette size: large (near-fullscreen, readable descriptions), fullscreen, or compact"
        }
        GlobalField::PaletteDensity => {
            "Palette rows: comfortable (title + description) or compact (single line)"
        }
        GlobalField::PaletteDetail => {
            "Show the selected command's full description, metadata and related commands beside the list"
        }
        GlobalField::PaletteFilterChips => {
            "Show filter chips (domain, recent, bound, invented, effect) above the palette list"
        }
        GlobalField::McpUtilityDensity => {
            "MCP Utility rows: comfortable (wrapped descriptions) or compact (single line)"
        }
        GlobalField::McpUtilityHistoryCap => {
            "MCP Utility call-history records kept on the page, 10-5000"
        }
        GlobalField::McpUtilityAutoRefresh => {
            "MCP Utility re-pings servers every N seconds while open; 0 = manual only"
        }
        GlobalField::LudicrousEnabled => {
            "Master switch for the twenty ludicrous AI commands (docs/ludicrous-ai.md)"
        }
        GlobalField::LudicrousDisabled => "Feature ids switched off, e.g. L-02, L-17",
        GlobalField::LudicrousGhost => "Pair-Programmer Telepathy ghost completion candidates",
        GlobalField::LudicrousSovereigntyLog => {
            "Log every ludicrous invocation to .termed/ludicrous/sovereignty.log"
        }
    }
}

pub(super) fn tri_state(value: Option<bool>) -> String {
    match value {
        None => String::new(),
        Some(true) => "on".into(),
        Some(false) => "off".into(),
    }
}

fn parse_tri_state(input: &str) -> Option<bool> {
    match input.trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Parse a multi-line-completion number, enforcing the same range as
/// `MultilineCompletionConfig::validate` so the UI rejects out-of-range
/// values with a specific message instead of a generic save failure.
fn mlc_number(input: &str, min: u64, max: u64, what: &str) -> Result<u64> {
    let value: u64 = input
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("Enter {what} from {min} to {max}"))?;
    if !(min..=max).contains(&value) {
        bail!("Enter {what} from {min} to {max}");
    }
    Ok(value)
}

pub(super) fn set_global_field(prefs: &mut Preferences, field: GlobalField, input: &str) -> Result<()> {
    match field {
        GlobalField::WordWrap => prefs.editor.word_wrap = parse_tri_state(input),
        GlobalField::Toolbar => prefs.editor.toolbar = parse_tri_state(input),
        GlobalField::Truecolor => prefs.editor.truecolor = parse_tri_state(input),
        GlobalField::DpiScale => {
            prefs.editor.dpi_scale = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a DPI scale from 1.0 to 4.0"))?
        }
        GlobalField::ImageProtocol => {
            prefs.editor.image_protocol = input.trim().to_ascii_lowercase()
        }
        GlobalField::CellPixels => prefs.editor.cell_pixels = input.trim().into(),
        GlobalField::SearchMaxResults => {
            prefs.search.max_results = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a search result limit from 1 to 100000"))?
        }
        GlobalField::DisabledSkills => prefs.disabled_skills = csv(input),
        GlobalField::AutofixMaxFileBytes => {
            prefs.autofix.max_file_bytes = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a max file size in bytes"))?
        }
        GlobalField::AutofixMaxProposals => {
            prefs.autofix.max_proposals = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a max proposal count"))?
        }
        GlobalField::AguiPort => {
            prefs.agui_port = if input.trim().is_empty() {
                None
            } else {
                Some(
                    input
                        .trim()
                        .parse()
                        .map_err(|_| anyhow::anyhow!("Enter a port number, or empty for off"))?,
                )
            }
        }
        GlobalField::IntelServers => {
            let mut servers = std::collections::BTreeMap::new();
            for part in input.split(';') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (lang, cmd) = part.split_once('=').ok_or_else(|| {
                    anyhow::anyhow!("Use language=command pairs separated by ';'")
                })?;
                servers.insert(lang.trim().to_ascii_lowercase(), cmd.trim().to_string());
            }
            prefs.intellisense.servers = servers;
        }
        GlobalField::IntelTriggerChars => {
            prefs.intellisense.completion_trigger_chars = input.into()
        }
        GlobalField::IntelMaxItems => {
            prefs.intellisense.completion_max_items = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a number"))?
        }
        GlobalField::IntelRustFeatures => prefs.intellisense.rust_features = csv(input),
        GlobalField::IntelRustCheck => {
            prefs.intellisense.rust_check = input.trim().to_ascii_lowercase()
        }
        GlobalField::MouseWheelLines => {
            prefs.editor.mouse_wheel_lines = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter wheel lines from 1 to 20"))?
        }
        GlobalField::AiMenuCap => {
            prefs.editor.ai_menu_cap = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter an entry cap from 1 to 24"))?
        }
        GlobalField::IntelCargoTtl => {
            prefs.intellisense.cargo_index_ttl_hours = input
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a number"))?
        }
        GlobalField::PaletteSize => {
            let v = input.trim().to_ascii_lowercase();
            if !matches!(v.as_str(), "large" | "fullscreen" | "compact") {
                bail!("Enter large, fullscreen or compact");
            }
            prefs.editor.palette_size = v;
        }
        GlobalField::PaletteDensity => {
            let v = input.trim().to_ascii_lowercase();
            if !matches!(v.as_str(), "comfortable" | "compact") {
                bail!("Enter comfortable or compact");
            }
            prefs.editor.palette_density = v;
        }
        GlobalField::McpUtilityDensity => {
            let v = input.trim().to_ascii_lowercase();
            if !matches!(v.as_str(), "comfortable" | "compact") {
                bail!("Enter comfortable or compact");
            }
            prefs.editor.mcp_utility_density = v;
        }
        GlobalField::McpUtilityHistoryCap => {
            let v: usize = input
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a history cap from 10 to 5000"))?;
            if !(10..=5000).contains(&v) {
                bail!("Enter a history cap from 10 to 5000");
            }
            prefs.editor.mcp_utility_history_cap = v;
        }
        GlobalField::McpUtilityAutoRefresh => {
            prefs.editor.mcp_utility_auto_refresh_secs = input
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter seconds, 0 = manual only"))?;
        }
        GlobalField::MlcPreset => {
            let v = input.trim().to_ascii_lowercase();
            match v.as_str() {
                // "custom" only relabels the hand-tuned knobs; a named
                // preset rewrites the whole bundle (apply_preset keeps
                // keys, ghost style, overrides and model).
                "custom" => prefs.intellisense.multiline.preset = v,
                "off" | "conservative" | "balanced" | "aggressive" | "local-only"
                | "ai-max" => prefs.intellisense.multiline.apply_preset(&v),
                _ => bail!(
                    "Enter off, conservative, balanced, aggressive, local-only, ai-max or custom"
                ),
            }
        }
        GlobalField::MlcTriggerDelayMs => {
            prefs.intellisense.multiline.trigger_delay_ms =
                mlc_number(input, 0, 10000, "a trigger delay")?;
        }
        GlobalField::MlcTriggerChars => prefs.intellisense.multiline.trigger_chars = input.into(),
        GlobalField::MlcMinPrefixChars => {
            prefs.intellisense.multiline.min_prefix_chars = input
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a minimum prefix length in characters"))?;
        }
        GlobalField::MlcWeightLocalModel => {
            prefs.intellisense.multiline.weight_local_model =
                mlc_number(input, 0, 400, "a local-model weight")? as u32;
        }
        GlobalField::MlcWeightAiProvider => {
            prefs.intellisense.multiline.weight_ai_provider =
                mlc_number(input, 0, 400, "an AI-provider weight")? as u32;
        }
        GlobalField::MlcWeightLspSnippets => {
            prefs.intellisense.multiline.weight_lsp_snippets =
                mlc_number(input, 0, 400, "an LSP-snippet weight")? as u32;
        }
        GlobalField::MlcWeightStructure => {
            prefs.intellisense.multiline.weight_structure =
                mlc_number(input, 0, 400, "a structure weight")? as u32;
        }
        GlobalField::MlcWeightPattern => {
            prefs.intellisense.multiline.weight_pattern =
                mlc_number(input, 0, 400, "a pattern weight")? as u32;
        }
        GlobalField::MlcMaxLines => {
            prefs.intellisense.multiline.max_lines =
                mlc_number(input, 1, 200, "max lines")? as usize;
        }
        GlobalField::MlcMaxChars => {
            prefs.intellisense.multiline.max_chars =
                mlc_number(input, 1, 50000, "max characters")? as usize;
        }
        GlobalField::MlcMinConfidence => {
            prefs.intellisense.multiline.min_confidence =
                mlc_number(input, 0, 100, "a minimum confidence")? as u32;
        }
        GlobalField::MlcPrefixLines => {
            prefs.intellisense.multiline.prefix_lines =
                mlc_number(input, 0, 1000, "prefix context lines")? as usize;
        }
        GlobalField::MlcSuffixLines => {
            prefs.intellisense.multiline.suffix_lines =
                mlc_number(input, 0, 1000, "suffix context lines")? as usize;
        }
        GlobalField::MlcTemperatureMilli => {
            prefs.intellisense.multiline.temperature_milli =
                mlc_number(input, 0, 2000, "a temperature (x1000)")? as u32;
        }
        GlobalField::MlcTopPMilli => {
            prefs.intellisense.multiline.top_p_milli =
                mlc_number(input, 0, 1000, "a top-p (x1000)")? as u32;
        }
        GlobalField::MlcMaxTokens => {
            prefs.intellisense.multiline.max_tokens =
                mlc_number(input, 1, 8192, "max tokens")? as u32;
        }
        GlobalField::MlcModel => prefs.intellisense.multiline.model = input.trim().into(),
        GlobalField::MlcCacheEntries => {
            prefs.intellisense.multiline.cache_entries =
                mlc_number(input, 0, 10000, "cache entries")? as usize;
        }
        GlobalField::MlcCacheTtlSecs => {
            prefs.intellisense.multiline.cache_ttl_secs = input
                .trim()
                .parse()
                .map_err(|_| anyhow::anyhow!("Enter a cache TTL in seconds"))?;
        }
        GlobalField::MlcLatencyBudgetMs => {
            prefs.intellisense.multiline.latency_budget_ms =
                mlc_number(input, 0, 60000, "a latency budget")?;
        }
        GlobalField::MlcGhostOpacity => {
            prefs.intellisense.multiline.ghost_opacity =
                mlc_number(input, 0, 100, "a ghost opacity")? as u32;
        }
        GlobalField::MlcGhostColor => {
            prefs.intellisense.multiline.ghost_color = input.trim().into()
        }
        GlobalField::MlcKeyInvoke => prefs.intellisense.multiline.key_invoke = input.trim().into(),
        GlobalField::MlcKeyAcceptAll => {
            prefs.intellisense.multiline.key_accept_all = input.trim().into()
        }
        GlobalField::MlcKeyAcceptLine => {
            prefs.intellisense.multiline.key_accept_line = input.trim().into()
        }
        GlobalField::MlcKeyAcceptBlock => {
            prefs.intellisense.multiline.key_accept_block = input.trim().into()
        }
        GlobalField::MlcKeyAcceptWord => {
            prefs.intellisense.multiline.key_accept_word = input.trim().into()
        }
        GlobalField::MlcKeyNext => prefs.intellisense.multiline.key_next = input.trim().into(),
        GlobalField::MlcKeyPrev => prefs.intellisense.multiline.key_prev = input.trim().into(),
        GlobalField::MlcKeyDismiss => {
            prefs.intellisense.multiline.key_dismiss = input.trim().into()
        }
        GlobalField::MlcLanguageOverrides => {
            let mut overrides = std::collections::BTreeMap::new();
            for part in input.split(';') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (lang, spec) = part.split_once('=').ok_or_else(|| {
                    anyhow::anyhow!(
                        "Use language=spec pairs separated by ';', e.g. rust=max_lines=20; markdown=off"
                    )
                })?;
                overrides.insert(lang.trim().to_ascii_lowercase(), spec.trim().to_string());
            }
            prefs.intellisense.multiline.language_overrides = overrides;
        }
        GlobalField::LudicrousDisabled => prefs.ludicrous.disabled = csv(input),
        _ => bail!("This setting is a toggle"),
    }
    Ok(())
}

pub(super) fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}
pub(super) fn auto(b: Option<bool>) -> &'static str {
    match b {
        None => "automatic",
        Some(true) => "on",
        Some(false) => "off",
    }
}
pub(super) fn cycle(b: Option<bool>) -> Option<bool> {
    match b {
        None => Some(true),
        Some(true) => Some(false),
        Some(false) => None,
    }
}
pub(super) fn csv(s: &str) -> Vec<String> {
    s.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}
/// Task-oriented settings group for an agent-config path. The panel is
/// organized by what the user is trying to do, not config-file order:
/// the ONNX runtime mode first, its advanced knobs grouped after it.
pub(super) fn agent_group(path: &str) -> &'static str {
    if path == "agent.onnx.preset" {
        "ONNX Runtime"
    } else if path.starts_with("agent.onnx.memory.") {
        "ONNX Advanced · Memory"
    } else if path.starts_with("agent.onnx.") {
        "ONNX Advanced"
    } else if path.starts_with("agent.retrieval.") {
        "Retrieval"
    } else {
        "Agent"
    }
}

/// Task-oriented settings group for a global-config path.
pub(super) fn global_group(path: &str) -> &'static str {
    if path.starts_with("editor.") {
        "Editor"
    } else if path.starts_with("intellisense.multiline.") {
        "Multi-line completions"
    } else if path.starts_with("intellisense.") {
        "IntelliSense"
    } else if path.starts_with("ludicrous.") {
        "Ludicrous AI"
    } else if path.starts_with("autofix.") {
        "Unattended fixes"
    } else if path.starts_with("search.") {
        "Search"
    } else {
        "General"
    }
}

pub(super) fn value(field: Field, a: &AgentConfig) -> String {
    match field {
        Field::Backend => a.backend.clone(),
        Field::Command => a.command.clone(),
        Field::Model => a.model.clone(),
        Field::Endpoint => a.endpoint.clone(),
        Field::LocalEndpoint => a.local_endpoint.clone(),
        Field::ApiKeyEnv => a.api_key_env.clone(),
        Field::Instructions => a.instructions.clone(),
        Field::MaxSteps => a.max_steps.to_string(),
        Field::ReadOnly => on(a.read_only).into(),
        Field::Commands => match a.commands {
            CommandPolicy::Ask => "ask",
            CommandPolicy::Deny => "deny",
            CommandPolicy::RiskAssessed => "risk_assessed",
            CommandPolicy::Allow => "allow",
        }
        .into(),
        Field::Plugins => on(a.plugins).into(),
        Field::AllowedPlugins => a.allowed_plugins.join(", "),
        Field::Skills => a.skills.join(", "),
        Field::SubAgents => on(a.sub_agents).into(),
        Field::MaxDelegations => a.max_delegations.to_string(),
        Field::Timeout => a.task_timeout_secs.to_string(),
        Field::AutoContext => on(a.auto_context).into(),
        Field::Provider => a.provider.clone(),
        Field::MaxDepth => a.max_agent_depth.to_string(),
        Field::Concurrency => a.max_concurrent_tasks.to_string(),
        Field::StallTimeout => a.stall_timeout_secs.to_string(),
        Field::GeneratedTools => on(a.generated_tools).into(),
        Field::OutputTokens => a.max_output_tokens.to_string(),
        Field::OnnxPreset => a.onnx.preset.clone(),
        Field::OnnxProviders => {
            if a.onnx.execution_providers.is_empty() {
                "auto".into()
            } else {
                a.onnx.execution_providers.join(", ")
            }
        }
        Field::OnnxPrecision => a.onnx.precision.clone(),
        Field::OnnxThreads => a.onnx.intra_threads.to_string(),
        Field::OnnxContext => a.onnx.context_length.to_string(),
        Field::OnnxPrefixCache => on(a.onnx.prefix_cache).into(),
        Field::OnnxAdminHacks => on(a.onnx.memory.admin_opt_in).into(),
        Field::OnnxSharedMemoryIpc => on(a.onnx.memory.shared_memory_ipc).into(),
        Field::OnnxTemperature => a.onnx.temperature.to_string(),
        Field::OnnxTopP => a.onnx.top_p.to_string(),
        Field::OnnxTopK => a.onnx.top_k.to_string(),
        Field::OnnxMinP => a.onnx.min_p.to_string(),
        Field::OnnxDraftModel => a.onnx.draft_model.clone(),
        Field::EmbeddingPooling => a.onnx.embedding_pooling.clone(),
        Field::RetrievalHybrid => on(a.retrieval.hybrid).into(),
        Field::RetrievalAgentContext => on(a.retrieval.agent_context).into(),
        Field::AutoAllowThreshold => a.auto_allow_threshold.to_string(),
        Field::BlockThreshold => a.block_threshold.to_string(),
        Field::ShellCommand => a.shell_command.clone(),
        Field::PythonCommand => a.python_command.clone(),
        Field::JevUrl => a.jev_url.clone(),
        Field::DeniedPlugins => a.denied_plugins.join(", "),
        Field::EmbeddingModel => a.embedding_model.clone(),
        Field::OnnxDeviceId => a.onnx.device_id.map(|v| v.to_string()).unwrap_or_default(),
        Field::OnnxInterThreads => a.onnx.inter_threads.to_string(),
        Field::OnnxGraphOptimization => a.onnx.graph_optimization.clone(),
        Field::OnnxOptimizedCache => on(a.onnx.optimized_cache).into(),
        Field::OnnxEpContextCache => on(a.onnx.ep_context_cache).into(),
        Field::OnnxAllowSpinning => on(a.onnx.allow_spinning).into(),
        Field::OnnxSpinDuration => a.onnx.spin_duration_us.to_string(),
        Field::OnnxThreadAffinity => a.onnx.thread_affinity.clone(),
        Field::OnnxMemoryPattern => on(a.onnx.memory_pattern).into(),
        Field::OnnxCpuArena => on(a.onnx.cpu_arena).into(),
        Field::OnnxDenormalAsZero => on(a.onnx.denormal_as_zero).into(),
        Field::OnnxPrepacking => on(a.onnx.prepacking).into(),
        Field::OnnxDeterministic => on(a.onnx.deterministic).into(),
        Field::OnnxProfiling => a.onnx.profiling.clone(),
        Field::OnnxWarmup => on(a.onnx.warmup).into(),
        Field::OnnxChunkedPrefill => a.onnx.chunked_prefill_tokens.to_string(),
        Field::OnnxPrefixCacheEntries => a.onnx.prefix_cache_entries.to_string(),
        Field::OnnxPrefixCacheMb => a.onnx.prefix_cache_mb.to_string(),
        Field::OnnxRepetitionPenalty => a.onnx.repetition_penalty.to_string(),
        Field::OnnxFrequencyPenalty => a.onnx.frequency_penalty.to_string(),
        Field::OnnxPresencePenalty => a.onnx.presence_penalty.to_string(),
        Field::OnnxSeed => a.onnx.seed.map(|v| v.to_string()).unwrap_or_default(),
        Field::OnnxSpeculativeTokens => a.onnx.speculative_tokens.to_string(),
        Field::EmbeddingQueryPrefix => a.onnx.embedding_query_prefix.clone().unwrap_or_default(),
        Field::EmbeddingPassagePrefix => {
            a.onnx.embedding_passage_prefix.clone().unwrap_or_default()
        }
        Field::EmbeddingDimensions => a.onnx.embedding_dimensions.to_string(),
        Field::EmbeddingBatchTokens => a.onnx.embedding_batch_tokens.to_string(),
        Field::EmbeddingMaxLength => a.onnx.embedding_max_length.to_string(),
        Field::RerankModel => a.onnx.rerank_model.clone(),
        Field::OnnxLockWeights => on(a.onnx.memory.lock_weights).into(),
        Field::OnnxLargePages => on(a.onnx.memory.large_pages).into(),
        Field::OnnxMmapWeights => on(a.onnx.memory.mmap_weights).into(),
        Field::OnnxPCorePinning => on(a.onnx.memory.p_core_pinning).into(),
        Field::OnnxPriorityBoost => on(a.onnx.memory.priority_boost).into(),
        Field::OnnxTimerResolution => a.onnx.memory.timer_resolution_ms.to_string(),
        Field::OnnxNumaAware => on(a.onnx.memory.numa_aware).into(),
        Field::OnnxGpuPinnedMemory => on(a.onnx.memory.gpu_pinned_memory).into(),
        Field::OnnxPrefetch => on(a.onnx.memory.prefetch).into(),
        Field::OnnxProtectIndexAndCache => on(a.onnx.memory.protect_index_and_cache).into(),
        Field::OnnxMaxLockedMb => a.onnx.memory.max_locked_mb.to_string(),
        Field::RetrievalMmrLambda => a.retrieval.mmr_lambda.to_string(),
        Field::RetrievalPersistIndex => on(a.retrieval.persist_index).into(),
        Field::RetrievalChunkBytes => a.retrieval.chunk_bytes.to_string(),
        Field::RetrievalChunkOverlapLines => a.retrieval.chunk_overlap_lines.to_string(),
        Field::RetrievalMinScore => a.retrieval.min_score.to_string(),
        Field::RetrievalMaxHitsPerFile => a.retrieval.max_hits_per_file.to_string(),
        Field::RetrievalAgentContextBytes => a.retrieval.agent_context_bytes.to_string(),
    }
}

pub(super) fn hint(field: Field) -> &'static str {
    match field {
        Field::Backend => {
            "auto, builtin, custom, or a detected ACP agent name; external agents must support MCP for plugin tools"
        }
        Field::Command => {
            "Quoted argv is supported, e.g. python3 '/path/my agent.py'; set this before choosing custom"
        }
        Field::Model => {
            "Chat/instruct model ID, e.g. onnx-community/Qwen2.5-Coder-0.5B-Instruct. Empty uses the provider default or discovers a custom server model. Embedding models (bge-, e5-, MiniLM…) belong in Embedding model, not here."
        }
        Field::Endpoint => {
            "Custom provider only: your own OpenAI-compatible server, e.g. http://127.0.0.1:11434; a bare host gets /v1, other paths are used as written."
        }
        Field::LocalEndpoint => {
            "On-device ONNX server (the default provider). Empty = http://127.0.0.1:8080/v1; loopback servers are started and managed automatically (including a managed Python environment if the selected Python lacks the ONNX packages)."
        }
        Field::ApiKeyEnv => {
            "Environment variable NAME only (e.g. OPENAI_API_KEY). Never paste a secret here"
        }
        Field::Instructions => {
            "Role and project conventions. Use Settings JSON for multi-line instructions"
        }
        Field::MaxSteps => {
            "Built-in model/tool rounds, 1–100; external ACP agents control their own budgets"
        }
        Field::ReadOnly => {
            "Built-in: block edits, shell and plugins. External ACP processes are trusted, not sandboxed"
        }
        Field::Commands => {
            "ask (default), deny, risk_assessed (auto-allow low-risk commands), or allow (never ask); destructive commands stay blocked"
        }
        Field::Plugins => {
            "Discover plugins and request execution; every AI plugin command needs approval"
        }
        Field::AllowedPlugins => {
            "Comma-separated plugin names; empty = all enabled, except explicit denials in the Plugins menu"
        }
        Field::Skills => {
            "Comma-separated enabled skill IDs to attach to every prompt; others can be read on demand"
        }
        Field::SubAgents => {
            "Allow supervised delegation; nested coordinators must enable this too; root is depth 0"
        }
        Field::MaxDelegations => {
            "1–32 total specialist tasks shared across the entire root turn, including grandchildren"
        }
        Field::Timeout => {
            "Root turn and inherited specialist deadline, 10–1800 seconds (including approval waits)"
        }
        Field::AutoContext => {
            "Attach the open file and selection to prompts and descendant task briefs"
        }
        Field::Provider => {
            "local (on-device ONNX, default, no key or network) or custom (your own API base URL); auto inherits (sub-agents); external ACP providers are set with Backend"
        }
        Field::MaxDepth => {
            "1–3; root = 0, child = 1, grandchild = 2. Restrictions and deadline propagate at every level"
        }
        Field::Concurrency => {
            "1–8 live tasks including waiting coordinators. A full tree fails new delegation immediately instead of deadlocking"
        }
        Field::StallTimeout => {
            "15–600 seconds without agent activity; waits on children/approvals/plugins are exempt, but absolute deadlines still apply"
        }
        Field::GeneratedTools => {
            "Validated, bounded JSON/text transformation functions only. No generated code, shell, filesystem/network I/O or eval"
        }
        Field::OutputTokens => {
            "256–16384 requested completion tokens (max_tokens); inherited workers cannot increase it"
        }
        Field::OnnxPreset => {
            "High-level runtime mode: balanced, max-performance, low-latency, low-memory, battery-saver, deterministic, cpu-only or gpu. Choosing one rewrites the advanced ONNX knobs below; editing any knob by hand switches the mode to custom"
        }
        Field::OnnxProviders => {
            "Comma-separated preference order (cuda, directml, coreml, rocm, openvino, qnn, xnnpack, cpu); empty/auto = best available chain with fallback"
        }
        Field::OnnxPrecision => {
            "Weight variant: auto (GPU q4f16/fp16, CPU int8), q4, q4f16, int8, q8, fp16 or fp32; only the chosen variant downloads"
        }
        Field::OnnxThreads => "Intra-op threads for ONNX sessions; 0 = physical core count",
        Field::OnnxContext => "Prompt+output token budget for local inference; 0 = model maximum",
        Field::OnnxPrefixCache => {
            "Reuse KV cache for shared prompt prefixes across turns (system prompt + history)"
        }
        Field::OnnxAdminHacks => {
            "Master opt-in for privilege-requiring memory hacks (lock pages, large pages, priority boost); needs a one-time OS grant, safe hacks run regardless"
        }
        Field::OnnxSharedMemoryIpc => {
            "Share weights/index with the local server via shared memory instead of copies; falls back when unavailable"
        }
        Field::OnnxTemperature => "Local sampling temperature, 0–2 (0 = greedy)",
        Field::OnnxTopP => "Local nucleus sampling mass, 0–1",
        Field::OnnxTopK => "Local top-k sampling cutoff; 0 = off",
        Field::OnnxMinP => "Local min-p sampling floor relative to the top token, 0–1",
        Field::OnnxDraftModel => {
            "Optional small draft model repo/directory for speculative decoding; empty = off"
        }
        Field::EmbeddingPooling => {
            "auto (per-model preset), mean, cls or last-token pooling for document embeddings"
        }
        Field::RetrievalHybrid => {
            "Fuse BM25 lexical ranking with dense vectors (reciprocal rank fusion) for code search"
        }
        Field::RetrievalAgentContext => {
            "Inject hybrid-retrieved workspace chunks into agent prompts automatically"
        }
        Field::AutoAllowThreshold => {
            "Shell commands scoring below this risk (0–1) run without asking; 0 = always ask. TERMED_AUTO_ALLOW=0 forces 0"
        }
        Field::BlockThreshold => {
            "Shell commands scoring at or above this risk (0–1) are blocked outright"
        }
        Field::ShellCommand => {
            "Shell program plus leading arguments, e.g. bash -c; empty = detect. TERMED_SHELL overrides"
        }
        Field::PythonCommand => {
            "Python interpreter for the local ONNX server; empty = python3 (python on Windows). TERMED_PYTHON overrides. If it lacks onnxruntime/tokenizers/numpy, termed prepares ~/.config/termed/python-env automatically (TERMED_NO_MANAGED_PYTHON=1 disables)"
        }
        Field::JevUrl => {
            "Jev decision endpoint; empty = default. The key stays environment-only (TERMED_JEV_API_KEY); TERMED_JEV_URL overrides"
        }
        Field::DeniedPlugins => {
            "Comma-separated plugin names the AI may never run; also toggled per plugin in the Plugins menu"
        }
        Field::EmbeddingModel => {
            "Encoder model for semantic search, e.g. Xenova/bge-small-en-v1.5: Hugging Face repo id or local directory; empty = built-in default. Chat models belong in Model, not here. TERMED_EMBEDDING_MODEL overrides"
        }
        Field::OnnxDeviceId => {
            "GPU/NPU device index for providers that take one; empty = provider default"
        }
        Field::OnnxInterThreads => {
            "Inter-op threads for parallel graph execution; 0 = runtime default, at most 256"
        }
        Field::OnnxGraphOptimization => {
            "Graph optimization level: all, extended, basic or disabled"
        }
        Field::OnnxOptimizedCache => {
            "Cache the optimized graph on disk so later loads skip optimization"
        }
        Field::OnnxEpContextCache => {
            "Cache compiled execution-provider context on disk so later loads skip kernel compilation"
        }
        Field::OnnxAllowSpinning => {
            "Let thread pools spin briefly for work (lower latency, more idle CPU)"
        }
        Field::OnnxSpinDuration => {
            "Spin window bound in microseconds when spinning is on; 0 = runtime default"
        }
        Field::OnnxThreadAffinity => {
            "Intra-op thread affinities, e.g. 1,2;3,4; empty = runtime default"
        }
        Field::OnnxMemoryPattern => {
            "Memory-pattern optimization: plan allocations from a warmup shape"
        }
        Field::OnnxCpuArena => "CPU memory arena (BFC allocator) for activation buffers",
        Field::OnnxDenormalAsZero => "Flush denormal floats to zero in CPU kernels",
        Field::OnnxPrepacking => "Prepack constant weights into kernel-friendly layouts at load",
        Field::OnnxDeterministic => "Deterministic compute: reproducible, usually slower",
        Field::OnnxProfiling => "Profiling output path prefix; empty = profiling off",
        Field::OnnxWarmup => {
            "Run a tiny warmup inference after load so lazy allocation misses the first real token"
        }
        Field::OnnxChunkedPrefill => {
            "Prefill chunk size in tokens, at most 65536; 0 = single prefill"
        }
        Field::OnnxPrefixCacheEntries => "Prefix KV cache capacity in entries, at most 1024",
        Field::OnnxPrefixCacheMb => "Prefix KV cache capacity in MiB, at most 65536",
        Field::OnnxRepetitionPenalty => "Local repetition penalty, 0.5–2",
        Field::OnnxFrequencyPenalty => "Local frequency penalty, -2 to 2",
        Field::OnnxPresencePenalty => "Local presence penalty, -2 to 2",
        Field::OnnxSeed => "Fixed sampling seed for reproducible output; empty = random",
        Field::OnnxSpeculativeTokens => "Tokens proposed per speculative-decoding step, at most 32",
        Field::EmbeddingQueryPrefix => {
            "Query instruction prefix; empty = per-model preset, a single space forces no prefix"
        }
        Field::EmbeddingPassagePrefix => {
            "Passage instruction prefix; empty = per-model preset, a single space forces no prefix"
        }
        Field::EmbeddingDimensions => {
            "Matryoshka truncation: keep this many leading dimensions, at most 8192; 0 = full width"
        }
        Field::EmbeddingBatchTokens => "Token budget per embedding batch, 128–1048576",
        Field::EmbeddingMaxLength => "Encoder truncation length in tokens, 16–8192",
        Field::RerankModel => {
            "Optional cross-encoder model for reranking retrieval candidates; empty = no reranker"
        }
        Field::OnnxLockWeights => {
            "Lock weight pages in RAM; privilege-requiring, needs admin opt-in plus the OS grant"
        }
        Field::OnnxLargePages => {
            "Back weights with large (2 MiB) pages; privilege-requiring, needs admin opt-in plus the OS grant"
        }
        Field::OnnxMmapWeights => {
            "Memory-map weight files so the OS page cache is the single shared copy"
        }
        Field::OnnxPCorePinning => {
            "Pin inference threads to performance cores on hybrid CPUs where the OS permits"
        }
        Field::OnnxPriorityBoost => {
            "Raise server scheduling priority; privilege-requiring, needs admin opt-in plus the OS grant"
        }
        Field::OnnxTimerResolution => {
            "Requested OS timer resolution in ms, at most 15; 0 = OS default, 1 = finest"
        }
        Field::OnnxNumaAware => "Place weights and thread pools on the NUMA node that runs them",
        Field::OnnxGpuPinnedMemory => {
            "Page-locked host buffers for GPU transfers; falls back to pageable buffers"
        }
        Field::OnnxPrefetch => "Prefetch/pre-fault weight and index pages at load",
        Field::OnnxProtectIndexAndCache => {
            "Mark loaded index/cache pages read-only where the OS supports it"
        }
        Field::OnnxMaxLockedMb => {
            "Cap on locked memory in MiB, at most 1048576; 0 = server-chosen bound"
        }
        Field::RetrievalMmrLambda => {
            "Maximal-marginal-relevance lambda: 1 = pure relevance, 0 = pure diversity"
        }
        Field::RetrievalPersistIndex => {
            "Persist the embeddings index in the user config directory between runs"
        }
        Field::RetrievalChunkBytes => {
            "Chunk budget in bytes before splitting at a line boundary, 128–65536"
        }
        Field::RetrievalChunkOverlapLines => {
            "Lines of overlap carried into the next chunk, at most 64"
        }
        Field::RetrievalMinScore => {
            "Minimum dense cosine score for a hit to count as related, -1 to 1"
        }
        Field::RetrievalMaxHitsPerFile => {
            "Cap hits per file so one file cannot flood results, at most 1000"
        }
        Field::RetrievalAgentContextBytes => {
            "Byte budget for retrieved context injected per turn, at most 1048576"
        }
    }
}
