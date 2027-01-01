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
        }
    }
}
