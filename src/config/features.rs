//! Editor, search, autofix, avant, ludicrous, and IntelliSense feature configuration.
#[allow(unused_imports)]
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorConfig {
    pub theme: String,
    pub minimap: bool,
    pub whitespace: bool,
    pub indent_guides: bool,
    pub line_numbers: bool,
    pub word_wrap: Option<bool>,
    pub toolbar: Option<bool>,
    /// Supersampling factor for native image graphics (1.0–4.0).
    /// `--dpi` / `TERMED_DPI` override at startup.
    pub dpi_scale: f32,
    /// Image graphics protocol: empty/`auto` = detect, or `kitty`,
    /// `iterm2`, `quadrant`, `half-block`. `TERMED_IMAGE_PROTOCOL`
    /// overrides at runtime.
    pub image_protocol: String,
    /// Terminal cell size override as `WIDTHxHEIGHT` pixels, e.g. `10x20`.
    /// Empty = detect from the terminal. `TERMED_CELL_PIXELS` overrides.
    pub cell_pixels: String,
    /// Nerd Font file icons. `--nerd-font` / `TERMED_NERD_FONT` also enable.
    pub nerd_font: bool,
    /// Always use the compact phone layout. `--mobile` / `TERMED_MOBILE`
    /// also enable; `--no-toolbar` still wins for the toolbar itself.
    pub mobile: bool,
    /// Force 24-bit color on/off; empty = detect from the terminal.
    /// `TERMED_TRUECOLOR` forces it on at runtime.
    pub truecolor: Option<bool>,
    /// Restore open files/cursors from the last session at startup.
    pub restore_session: bool,
    /// Save dirty files when the terminal loses focus.
    pub autosave_on_focus_loss: bool,
    /// Lines scrolled per mouse-wheel notch.
    pub mouse_wheel_lines: u16,
    /// Invent context-aware AI entries in menus (UE-201..UE-220).
    pub ai_menus: bool,
    /// Most invented AI entries shown per menu (1-24).
    pub ai_menu_cap: u16,
    /// Pin enclosing scope lines at the top of the editor while scrolling.
    pub sticky_scroll: bool,
    /// Command-palette size: "large" (near-fullscreen, default),
    /// "fullscreen", or "compact" (the old small box).
    pub palette_size: String,
    /// Palette row density: "comfortable" (title + description rows,
    /// default) or "compact" (single-line rows).
    pub palette_density: String,
    /// Show the selected command's detail pane in the palette.
    pub palette_detail: bool,
    /// Show palette filter chips (domain/recent/bound/invented/effect).
    pub palette_filter_chips: bool,
    /// MCP Utility page row density: "comfortable" or "compact".
    pub mcp_utility_density: String,
    /// MCP Utility call-history cap (records kept on the page).
    pub mcp_utility_history_cap: usize,
    /// MCP Utility auto-refresh interval seconds (0 = manual only).
    pub mcp_utility_auto_refresh_secs: u64,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            theme: String::new(),
            minimap: true,
            whitespace: false,
            indent_guides: true,
            line_numbers: true,
            word_wrap: None,
            toolbar: None,
            dpi_scale: crate::graphics::DEFAULT_DPI_SCALE,
            image_protocol: String::new(),
            cell_pixels: String::new(),
            nerd_font: false,
            mobile: false,
            truecolor: None,
            restore_session: true,
            autosave_on_focus_loss: false,
            mouse_wheel_lines: 3,
            ai_menus: true,
            ai_menu_cap: 8,
            sticky_scroll: true,
            palette_size: "large".into(),
            palette_density: "comfortable".into(),
            palette_detail: true,
            palette_filter_chips: true,
            mcp_utility_density: "comfortable".into(),
            mcp_utility_history_cap: 200,
            mcp_utility_auto_refresh_secs: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchConfig {
    pub max_results: usize,
    pub ignore_binary: bool,
}
impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            max_results: crate::search::DEFAULT_RESULT_LIMIT,
            ignore_binary: true,
        }
    }
}

/// Unattended-fix analysis policy (see `autofix::Policy`). Persisted so
/// the Backends toggle and its budgets survive restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutofixConfig {
    pub enabled: bool,
    /// Apply high-confidence fixes without asking. Off by default.
    pub apply_high_confidence: bool,
    /// Refuse to analyse files larger than this many bytes.
    pub max_file_bytes: u64,
    /// Stop after this many proposals.
    pub max_proposals: usize,
}

impl Default for AutofixConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            apply_high_confidence: false,
            max_file_bytes: 512 * 1024,
            max_proposals: 100,
        }
    }
}

/// Avant-garde suite policy (see `avant` module, AV-01..AV-83;
/// catalogues in `docs/avant-garde.md`, `docs/avant-garde-2027.md`,
/// `docs/avant-garde-everyday.md`, `docs/avant-garde-symbiotic.md`,
/// `docs/avant-garde-faces.md`, `docs/avant-garde-paper-post.md`,
/// and `docs/avant-garde-demoscene.md`).
/// The cores are pure and inert until a host
/// calls them, so the suite ships enabled;
/// hosts consult this config before applying any avant-garde
/// behaviour, and individual features can be turned off by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AvantConfig {
    /// Master switch for the whole suite.
    pub enabled: bool,
    /// Feature ids (`"AV-01"`..`"AV-83"`) turned off individually.
    pub disabled: Vec<String>,
}

impl Default for AvantConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
        }
    }
}

impl AvantConfig {
    /// Whether feature `id` (e.g. `"AV-07"`) may act under this config.
    pub fn allows(&self, id: &str) -> bool {
        self.enabled && !self.disabled.iter().any(|d| d.as_str() == id)
    }
}

/// Ludicrous AI features (docs/ludicrous-ai.md): twenty command-driven
/// capabilities built on the avant/ai cores. Every value is editable
/// in Settings; features are individually disable-able by id
/// (`L-01`..`L-20`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LudicrousConfig {
    /// Master switch for the whole suite.
    pub enabled: bool,
    /// Feature ids (`"L-01"`..`"L-20"`) turned off individually.
    pub disabled: Vec<String>,
    /// Ghost-completion (telepathy) suggestions enabled.
    pub ghost_completions: bool,
    /// Log every ludicrous-feature invocation to the sovereignty log.
    pub sovereignty_log: bool,
}

impl Default for LudicrousConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled: Vec::new(),
            ghost_completions: true,
            sovereignty_log: true,
        }
    }
}

impl LudicrousConfig {
    /// Whether feature `id` (e.g. `"L-07"`) may act under this config.
    pub fn allows(&self, id: &str) -> bool {
        self.enabled && !self.disabled.iter().any(|d| d.as_str() == id)
    }
}

/// LSP IntelliSense behaviour. Every value is editable in Settings;
/// missing language servers fall back silently to the built-in
/// regex code intelligence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntellisenseConfig {
    pub enabled: bool,
    /// Per-language server command overrides, e.g.
    /// `{"rust": "rust-analyzer", "python": "pylsp"}`. Empty command
    /// disables that language's server.
    pub servers: std::collections::BTreeMap<String, String>,
    pub completion_auto_trigger: bool,
    /// Characters that open completion while typing.
    pub completion_trigger_chars: String,
    pub completion_max_items: usize,
    pub completion_snippets: bool,
    pub hover: bool,
    pub diagnostics: bool,
    pub diagnostics_underline: bool,
    pub diagnostics_gutter: bool,
    pub inlay_hints: bool,
    pub semantic_tokens: bool,
    pub signature_help: bool,
    pub format_on_save: bool,
    /// rust-analyzer: enable all Cargo features.
    pub rust_all_features: bool,
    /// rust-analyzer: explicit Cargo features (comma-separated in UI).
    pub rust_features: Vec<String>,
    /// rust-analyzer check command: `clippy`, `check` or `none`.
    pub rust_check: String,
    pub rust_proc_macro: bool,
    pub rust_autoimport: bool,
    pub rust_postfix: bool,
    /// Built-in Cargo.toml dependency/version/feature completion.
    pub cargo_completion: bool,
    /// crates.io sparse-index cache lifetime in hours.
    pub cargo_index_ttl_hours: u64,
    /// Advanced multi-line ghost completions (presets + every knob).
    pub multiline: MultilineCompletionConfig,
}

impl Default for IntellisenseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            servers: std::collections::BTreeMap::new(),
            completion_auto_trigger: true,
            completion_trigger_chars: ".:".into(),
            completion_max_items: 100,
            completion_snippets: true,
            hover: true,
            diagnostics: true,
            diagnostics_underline: true,
            diagnostics_gutter: true,
            inlay_hints: true,
            semantic_tokens: true,
            signature_help: true,
            format_on_save: false,
            rust_all_features: false,
            rust_features: Vec::new(),
            rust_check: "clippy".into(),
            rust_proc_macro: true,
            rust_autoimport: true,
            rust_postfix: true,
            cargo_completion: true,
            cargo_index_ttl_hours: 24,
            multiline: MultilineCompletionConfig::default(),
        }
    }
}

/// Advanced multi-line ghost completions: whole-block predictions
/// (function bodies, match arms, test scaffolds, config stanzas)
/// rendered as ghost text, composed from ranked sources. A preset
/// sets the whole bundle; every knob below is individually editable
/// in Settings (group "Multi-line completions") and in settings.json
/// under `intellisense.multiline`. See docs/multiline-completions.md.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MultilineCompletionConfig {
    /// off | conservative | balanced | aggressive | local-only |
    /// ai-max | custom (label reconciled against the knobs on load).
    pub preset: String,
    pub enabled: bool,
    pub tui: bool,
    pub desktop: bool,
    /// Predict after a typing pause; explicit invoke always works.
    pub auto_trigger: bool,
    pub trigger_delay_ms: u64,
    /// Typed characters that (re)arm prediction, e.g. "{(\n" without
    /// the newline: any of these at the caret arms the debounce.
    pub trigger_chars: String,
    /// Minimum word-prefix length before auto-trigger fires.
    pub min_prefix_chars: usize,
    // Sources, each independently switchable.
    pub source_local_model: bool,
    pub source_ai_provider: bool,
    pub source_lsp_snippets: bool,
    pub source_structure: bool,
    pub source_pattern: bool,
    // Ranking weights (0-200, percent-like multipliers).
    pub weight_local_model: u32,
    pub weight_ai_provider: u32,
    pub weight_lsp_snippets: u32,
    pub weight_structure: u32,
    pub weight_pattern: u32,
    pub max_lines: usize,
    pub max_chars: usize,
    /// Candidates below this confidence (0-100) are suppressed.
    pub min_confidence: u32,
    /// Deterministic context spine sizes.
    pub prefix_lines: usize,
    pub suffix_lines: usize,
    pub use_workspace_index: bool,
    pub use_diagnostics: bool,
    pub use_recent_edits: bool,
    /// Model sampling (milli-units: 200 = 0.2).
    pub temperature_milli: u32,
    pub top_p_milli: u32,
    pub max_tokens: u32,
    /// Model id override; empty = the agent's configured model.
    pub model: String,
    pub cache_entries: usize,
    pub cache_ttl_secs: u64,
    /// Hard budget for a model round-trip; past it the deterministic
    /// candidates stand alone (and optionally degrade to one line).
    pub latency_budget_ms: u64,
    pub degrade_single_line: bool,
    /// Ghost rendering: opacity percent, italic, colour name/hex
    /// (empty = theme dim colour).
    pub ghost_opacity: u32,
    pub ghost_italic: bool,
    pub ghost_color: String,
    pub show_confidence: bool,
    pub telemetry: bool,
    /// Accept/cycle keys, e.g. "Tab", "Alt+Enter", "Ctrl+Alt+Enter",
    /// "Alt+Right", "Alt+]", "Alt+[", "Esc", "Alt+\\". Empty disables
    /// that binding (palette commands still work).
    pub key_invoke: String,
    pub key_accept_all: String,
    pub key_accept_line: String,
    pub key_accept_block: String,
    pub key_accept_word: String,
    pub key_next: String,
    pub key_prev: String,
    pub key_dismiss: String,
    /// Per-language overrides, e.g. {"rust": "max_lines=20",
    /// "markdown": "off", "python": "preset=aggressive"}.
    /// Comma-separated key=value pairs; keys: off, preset, max_lines,
    /// max_chars, min_confidence, trigger_delay_ms, auto_trigger.
    pub language_overrides: std::collections::BTreeMap<String, String>,
    /// Honour a workspace `.termed/completions.json` overlay (same
    /// shape as this object) on top of user settings.
    pub workspace_overrides: bool,
}

impl Default for MultilineCompletionConfig {
    fn default() -> Self {
        Self::preset("balanced")
    }
}

impl MultilineCompletionConfig {
    pub const PRESETS: [&'static str; 6] = [
        "off",
        "conservative",
        "balanced",
        "aggressive",
        "local-only",
        "ai-max",
    ];

    /// The full knob bundle for a named preset. Unknown names yield
    /// the balanced bundle labelled custom.
    pub fn preset(name: &str) -> Self {
        let mut c = Self {
            preset: name.to_string(),
            enabled: true,
            tui: true,
            desktop: true,
            auto_trigger: true,
            trigger_delay_ms: 350,
            trigger_chars: "{([:,.= ".into(),
            min_prefix_chars: 0,
            source_local_model: true,
            source_ai_provider: false,
            source_lsp_snippets: true,
            source_structure: true,
            source_pattern: true,
            weight_local_model: 100,
            weight_ai_provider: 110,
            weight_lsp_snippets: 80,
            weight_structure: 70,
            weight_pattern: 60,
            max_lines: 12,
            max_chars: 1200,
            min_confidence: 35,
            prefix_lines: 60,
            suffix_lines: 30,
            use_workspace_index: true,
            use_diagnostics: true,
            use_recent_edits: true,
            temperature_milli: 200,
            top_p_milli: 950,
            max_tokens: 384,
            model: String::new(),
            cache_entries: 128,
            cache_ttl_secs: 300,
            latency_budget_ms: 4000,
            degrade_single_line: true,
            ghost_opacity: 55,
            ghost_italic: true,
            ghost_color: String::new(),
            show_confidence: true,
            telemetry: true,
            key_invoke: "Alt+\\".into(),
            key_accept_all: "Tab".into(),
            key_accept_line: "Alt+Enter".into(),
            key_accept_block: "Ctrl+Alt+Enter".into(),
            key_accept_word: "Alt+Right".into(),
            key_next: "Alt+]".into(),
            key_prev: "Alt+[".into(),
            key_dismiss: "Esc".into(),
            language_overrides: std::collections::BTreeMap::new(),
            workspace_overrides: true,
        };
        match name {
            "off" => {
                c.enabled = false;
                c.auto_trigger = false;
            }
            "conservative" => {
                c.trigger_delay_ms = 700;
                c.min_prefix_chars = 2;
                c.max_lines = 4;
                c.max_chars = 400;
                c.min_confidence = 60;
                c.source_pattern = false;
                c.temperature_milli = 100;
                c.max_tokens = 160;
                c.latency_budget_ms = 2500;
            }
            "aggressive" => {
                c.trigger_delay_ms = 150;
                c.max_lines = 30;
                c.max_chars = 3000;
                c.min_confidence = 20;
                c.source_ai_provider = true;
                c.prefix_lines = 120;
                c.suffix_lines = 60;
                c.temperature_milli = 350;
                c.max_tokens = 768;
                c.latency_budget_ms = 6000;
                c.cache_entries = 256;
            }
            "local-only" => {
                c.source_ai_provider = false;
                c.weight_local_model = 130;
                c.latency_budget_ms = 5000;
            }
            "ai-max" => {
                c.trigger_delay_ms = 200;
                c.max_lines = 40;
                c.max_chars = 4000;
                c.min_confidence = 15;
                c.source_ai_provider = true;
                c.weight_ai_provider = 160;
                c.weight_local_model = 90;
                c.prefix_lines = 160;
                c.suffix_lines = 80;
                c.temperature_milli = 300;
                c.max_tokens = 1024;
                c.latency_budget_ms = 9000;
                c.cache_entries = 512;
                c.degrade_single_line = false;
            }
            "balanced" => {}
            _ => c.preset = "custom".into(),
        }
        c
    }

    /// Apply a preset bundle, preserving identity-ish fields a preset
    /// must not clobber: keybindings, ghost style, language
    /// overrides, model choice and workspace-overlay permission.
    pub fn apply_preset(&mut self, name: &str) {
        let keep = (
            self.key_invoke.clone(),
            self.key_accept_all.clone(),
            self.key_accept_line.clone(),
            self.key_accept_block.clone(),
            self.key_accept_word.clone(),
            self.key_next.clone(),
            self.key_prev.clone(),
            self.key_dismiss.clone(),
            self.ghost_opacity,
            self.ghost_italic,
            self.ghost_color.clone(),
            self.language_overrides.clone(),
            self.model.clone(),
            self.workspace_overrides,
            self.telemetry,
            self.show_confidence,
        );
        *self = Self::preset(name);
        self.key_invoke = keep.0;
        self.key_accept_all = keep.1;
        self.key_accept_line = keep.2;
        self.key_accept_block = keep.3;
        self.key_accept_word = keep.4;
        self.key_next = keep.5;
        self.key_prev = keep.6;
        self.key_dismiss = keep.7;
        self.ghost_opacity = keep.8;
        self.ghost_italic = keep.9;
        self.ghost_color = keep.10;
        self.language_overrides = keep.11;
        self.model = keep.12;
        self.workspace_overrides = keep.13;
        self.telemetry = keep.14;
        self.show_confidence = keep.15;
    }

    /// Preset labels must tell the truth: if the knobs no longer
    /// match the named bundle, the label becomes "custom".
    pub fn reconcile_preset(&mut self) {
        if Self::PRESETS.contains(&self.preset.as_str()) {
            let mut probe = self.clone();
            probe.apply_preset(&self.preset.clone());
            if probe != *self {
                self.preset = "custom".into();
            }
        } else if self.preset != "custom" {
            self.preset = "custom".into();
        }
    }

    /// Resolve per-language overrides for `language` (lowercase id
    /// such as "rust"). Returns None when the language is off.
    pub fn for_language(&self, language: &str) -> Option<Self> {
        let mut c = self.clone();
        if let Some(spec) = self.language_overrides.get(&language.to_ascii_lowercase()) {
            for pair in spec.split(',') {
                let pair = pair.trim();
                if pair.eq_ignore_ascii_case("off") {
                    return None;
                }
                if let Some((k, v)) = pair.split_once('=') {
                    match (k.trim(), v.trim()) {
                        ("preset", v) => c.apply_preset(v),
                        ("max_lines", v) => {
                            if let Ok(n) = v.parse() {
                                c.max_lines = n;
                            }
                        }
                        ("max_chars", v) => {
                            if let Ok(n) = v.parse() {
                                c.max_chars = n;
                            }
                        }
                        ("min_confidence", v) => {
                            if let Ok(n) = v.parse() {
                                c.min_confidence = n;
                            }
                        }
                        ("trigger_delay_ms", v) => {
                            if let Ok(n) = v.parse() {
                                c.trigger_delay_ms = n;
                            }
                        }
                        ("auto_trigger", v) => {
                            c.auto_trigger = matches!(v, "true" | "on" | "1");
                        }
                        _ => {}
                    }
                }
            }
        }
        c.enabled.then_some(c)
    }

    pub fn validate(&self) -> Result<(), String> {
        let bad = |m: &str| Err(m.to_string());
        if self.max_lines == 0 || self.max_lines > 200 {
            return bad("multiline max_lines must be 1-200");
        }
        if self.max_chars == 0 || self.max_chars > 50_000 {
            return bad("multiline max_chars must be 1-50000");
        }
        if self.min_confidence > 100 || self.ghost_opacity > 100 {
            return bad("multiline min_confidence/ghost_opacity must be 0-100");
        }
        if self.temperature_milli > 2000 || self.top_p_milli > 1000 {
            return bad("multiline temperature_milli <= 2000, top_p_milli <= 1000");
        }
        if self.max_tokens == 0 || self.max_tokens > 8192 {
            return bad("multiline max_tokens must be 1-8192");
        }
        if self.trigger_delay_ms > 10_000 || self.latency_budget_ms > 60_000 {
            return bad("multiline delays too large");
        }
        if self.prefix_lines > 1000 || self.suffix_lines > 1000 {
            return bad("multiline context lines must be <= 1000");
        }
        if self.cache_entries > 10_000 {
            return bad("multiline cache_entries must be <= 10000");
        }
        for w in [
            self.weight_local_model,
            self.weight_ai_provider,
            self.weight_lsp_snippets,
            self.weight_structure,
            self.weight_pattern,
        ] {
            if w > 400 {
                return bad("multiline source weights must be 0-400");
            }
        }
        Ok(())
    }
}
