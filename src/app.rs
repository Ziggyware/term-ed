//! Application state and input handling.

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};

use crate::agent::{self, Agent, State as AgentState};
use crate::automation::{Automation, Source};
use crate::clipboard::Clipboard;
use crate::commands::{COMMANDS, Command};
use crate::config::Preferences;
use crate::dock::{Dock, DockEdge, WindowKind};
use crate::document::{Document, Indent, LineEnding, Selection};
use crate::editor::Editor;
use crate::explorer::{self, Explorer};
use crate::fuzzy;
use crate::highlight;
use crate::management::{Edit, Management};
use crate::neon::{Mood, Neon};
use crate::plugin::{self, Host as PluginHost};
use crate::search;
use crate::skills::Skill;
use crate::terminal::Terminal;
use crate::theme::{self, ThemeEntry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Editor,
    Explorer,
    Find,
    /// Typing into the find/replace-in-files panel.
    Search,
    /// Typing into the AI agent panel.
    Agent,
    /// Typing into a focused terminal window.
    Terminal,
    /// The palette owns the input (palette keys are routed earlier).
    Palette,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaletteMode {
    #[default]
    Commands,
    Files,
    GotoLine,
    Themes,
    Languages,
    SaveAs,
    AgentModels,
    AgentPicker,
    /// Manage plugins: reload, reinstall the bundled ones, enable/disable.
    Plugins,
    Settings,
    AgentSettings,
    SubAgents,
    SubAgentSettings,
    Skills,
    SkillActions,
    PluginActions,
    PluginCommands,
    Input,
    ConfirmRemoveSkill,
    ConfirmRemoveSubAgent,
    /// The editor context menu (code intelligence actions).
    ContextMenu,
    /// Project-wide reference results.
    Locations,
    /// A read-only explanation of the symbol under the caret.
    Inspect,
    /// Backend services: Jev decisions, MCP tools, embeddings, automation.
    Backends,
    /// The unattended agent's findings, each awaiting approval.
    Review,
    /// LSP result list: references, symbols, code actions, problems.
    LspList,
    /// Settings dropdown: selectable options for an enum-like field.
    OptionPicker,
    /// Keyboard shortcuts list (title + binding); Enter runs the command.
    Keybindings,
    /// Bookmark list (UE-41); Enter jumps to the bookmark.
    Bookmarks,
    /// Open-editor list (UE-42); Enter switches to that tab.
    OpenEditors,
    /// Invented AI actions only (UE-218); Enter runs one via the agent.
    AiMenu,
    /// UE round 14 generic list (SCM/macros/tests/debug/...): rows in
    /// `App::list_rows`, Enter dispatches by `App::list_kind`.
    List,
}

/// UE round 14: which subsystem a `PaletteMode::List` palette serves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListKind {
    #[default]
    Info,
    Scm,
    Branches,
    Stash,
    History,
    Macros,
    MacroDelete,
    Keybindings,
    Symbols,
    Tests,
    Breakpoints,
    Launch,
    DataColumns,
    Perf,
    // UE round 15.
    LaunchLive,
    DebugStack,
    DebugVars,
    Hunks,
    Conflicts,
    ConflictResolve,
    References,
    RenamePlan,
    TestStatus,
    Tasks,
    Problems,
    HttpRequests,
    HttpCurl,
    DataExport,
    MacroEdit,
    MacroSteps,
    MacroExport,
    ThemeFix,
    ThemeCss,
    Profiles,
    // UE round 16.
    Transform,
    Notebook,
    NotebookExport,
    Coverage,
    Extensions,
    ExtensionCommands,
    Remote,
    Collab,
    HttpEnv,
    HttpHistory,
    Watch,
    // UE round 17.
    RemoteBrowse,
    // UE round 18.
    AgentRoster,
    AgentContracts,
    AgentTrace,
    McpServers,
    McpPrompts,
    McpResources,
    TaskOutput,
    DebugPanel,
    DataGrid,
    // UE round 19.
    AiResearch,
    AgentMemory,
    AgentTransactions,
    McpAuthority,
    McpInventory,
    McpTestCall,
}

impl ListKind {
    /// UE-320: single palette-title source for generic lists, shared by
    /// TUI and desktop (no literal "List" title anywhere).
    pub fn title(self) -> &'static str {
        match self {
            ListKind::Info => "Info",
            ListKind::Scm => "Source Control",
            ListKind::Branches => "Branches",
            ListKind::Stash => "Stashes",
            ListKind::History => "History",
            ListKind::Macros => "Macros",
            ListKind::MacroDelete => "Delete Macro",
            ListKind::Keybindings => "User Keybindings",
            ListKind::Symbols => "Workspace Symbols",
            ListKind::Tests => "Test Explorer",
            ListKind::Breakpoints => "Breakpoints",
            ListKind::Launch => "Launch Configurations",
            ListKind::DataColumns => "Data Table Columns",
            ListKind::Perf => "Performance",
            ListKind::LaunchLive => "Launch Live Session",
            ListKind::DebugStack => "Call Stack",
            ListKind::DebugVars => "Variables",
            ListKind::Hunks => "Diff Hunks",
            ListKind::Conflicts => "Merge Conflicts",
            ListKind::ConflictResolve => "Resolve Conflict",
            ListKind::References => "References",
            ListKind::RenamePlan => "Rename Plan",
            ListKind::TestStatus => "Test Results",
            ListKind::Tasks => "Tasks",
            ListKind::Problems => "Problems",
            ListKind::HttpRequests => "HTTP Requests",
            ListKind::HttpCurl => "Copy as curl",
            ListKind::DataExport => "Export Table",
            ListKind::MacroEdit => "Edit Macro",
            ListKind::MacroSteps => "Macro Steps",
            ListKind::MacroExport => "Export Macro",
            ListKind::ThemeFix => "Theme Fixes",
            ListKind::ThemeCss => "Theme CSS",
            ListKind::Profiles => "Settings Profiles",
            ListKind::Transform => "Transform Selection",
            ListKind::Notebook => "Notebook Cells",
            ListKind::NotebookExport => "Notebook Export",
            ListKind::Coverage => "Coverage",
            ListKind::Extensions => "Extensions",
            ListKind::ExtensionCommands => "Extension Commands",
            ListKind::Remote => "Remote SSH Hosts",
            ListKind::Collab => "Collaboration",
            ListKind::HttpEnv => "HTTP Environments",
            ListKind::HttpHistory => "HTTP History",
            ListKind::Watch => "Watch Expressions",
            ListKind::RemoteBrowse => "Remote Files",
            ListKind::AgentRoster => "Agent Roster and Delegation",
            ListKind::AgentContracts => "Agent Contracts",
            ListKind::AgentTrace => "Agent Observability",
            ListKind::McpServers => "MCP Servers and Tools",
            ListKind::McpPrompts => "MCP Prompts",
            ListKind::McpResources => "MCP Resources",
            ListKind::TaskOutput => "Task Output Channel",
            ListKind::DebugPanel => "Debug Panel",
            ListKind::DataGrid => "Data Table Grid",
            ListKind::AiResearch => "AI Research Systems",
            ListKind::AgentMemory => "Agent Shared Memory",
            ListKind::AgentTransactions => "Agent Edit Transactions",
            ListKind::McpAuthority => "MCP Authority Lattice",
            ListKind::McpInventory => "MCP Live Inventory",
            ListKind::McpTestCall => "MCP Tool Test-Call",
        }
    }
}

#[derive(Default)]
pub struct Palette {
    pub mode: PaletteMode,
    pub input: String,
    pub cursor: usize,
    pub input_selected: bool,
    pub items: Vec<String>,
    pub hints: Vec<String>,
    pub filtered: Vec<fuzzy::Scored>,
    /// The last full (untruncated) ranking: the (query, paths flag, item
    /// count) it was computed for, plus every match past the visible 500
    /// (`filtered` holds the first 500). Lets refilter re-rank only the
    /// previous matches when the query grows by appending.
    pub ranked_query: Option<(String, bool, usize)>,
    pub ranked_tail: Vec<fuzzy::Scored>,
    pub selected: usize,
    pub scroll: usize,
    /// Theme active before a live-preview picker opened (restored on Esc).
    pub restore_theme: Option<String>,
    /// Plugin commands appended to the command list, as (plugin, command).
    pub plugin_cmds: Vec<(usize, usize)>,
    /// Commands mode: item index -> COMMANDS index (frecency order),
    /// or COMMANDS.len() + plugin index. Empty = identity order.
    pub cmd_order: Vec<usize>,
    /// Invented AI entries in this palette (UE-201..UE-220), invented at
    /// open time from the editor context; `ai_rows` maps item index ->
    /// index into this vec for rows that are invented entries.
    pub ai_entries: Vec<crate::core::ai_menu::InventedEntry>,
    pub ai_rows: Vec<Option<usize>>,
    /// Structured per-row metadata (description/category/domain/slug/
    /// keys/usage/kind/effect), parallel to `items`. Populated for the
    /// command palette; empty for modes whose hint is the description.
    pub rows_meta: Vec<crate::core::palette_info::RowMeta>,
    /// Composable focus filters (domain/category/recent/bound/
    /// invented/effect), ANDed with the fuzzy query.
    pub filters: crate::core::palette_info::PaletteFilters,
}

/// A sticky modifier for touch screens: soft keyboards cannot hold Ctrl,
/// Alt or Shift while pressing another key, so a tap latches the modifier.
/// Tap once: applies to the next key. Tap again: locked until tapped off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Latch {
    #[default]
    Off,
    Once,
    Locked,
}

impl Latch {
    pub fn on(self) -> bool {
        self != Latch::Off
    }
    fn tapped(self) -> Self {
        match self {
            Latch::Off => Latch::Once,
            Latch::Once => Latch::Locked,
            Latch::Locked => Latch::Off,
        }
    }
    fn spent(self) -> Self {
        if self == Latch::Once {
            Latch::Off
        } else {
            self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mod {
    Ctrl,
    Alt,
    Shift,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StickyMods {
    pub ctrl: Latch,
    pub alt: Latch,
    pub shift: Latch,
}

impl StickyMods {
    pub fn get(&self, m: Mod) -> Latch {
        match m {
            Mod::Ctrl => self.ctrl,
            Mod::Alt => self.alt,
            Mod::Shift => self.shift,
        }
    }
    pub fn tap(&mut self, m: Mod) {
        let l = match m {
            Mod::Ctrl => &mut self.ctrl,
            Mod::Alt => &mut self.alt,
            Mod::Shift => &mut self.shift,
        };
        *l = l.tapped();
    }
    pub fn any(&self) -> bool {
        self.ctrl.on() || self.alt.on() || self.shift.on()
    }
    /// Alt+Shift locked: box (column) selection mode.
    pub fn box_mode(&self) -> bool {
        self.alt == Latch::Locked && self.shift == Latch::Locked
    }
    /// Shift locked on its own: selection mode.
    pub fn select_mode(&self) -> bool {
        self.shift == Latch::Locked && !self.box_mode()
    }
    fn spend(&mut self) {
        self.ctrl = self.ctrl.spent();
        self.alt = self.alt.spent();
        self.shift = self.shift.spent();
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// What a touch-toolbar button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Cmd(Command),
    Key(KeyCode),
    Mod(Mod),
    /// Toggle box-selection mode (Alt+Shift locked).
    BoxMode,
    /// Switch between the keys page and the actions page.
    Page,
}

#[derive(Clone, Copy, Debug)]
pub struct ToolKey {
    pub label: &'static str,
    /// Used when the button is too narrow for `label`.
    pub short: &'static str,
    pub tool: Tool,
}

const fn key(label: &'static str, short: &'static str, tool: Tool) -> ToolKey {
    ToolKey { label, short, tool }
}

/// The touch keyboard: a fixed 2×9 grid with a laptop-style arrow cluster
/// (↑ sits above ↓, with ← → beside it) and the modifiers on the left, like
/// Termux's extra keys. The second page holds editing actions.
pub const TOOLBAR_PAGES: [[[ToolKey; 9]; 2]; 2] = [
    [
        [
            key("Esc", "Esc", Tool::Key(KeyCode::Esc)),
            key("Ctrl", "Ctl", Tool::Mod(Mod::Ctrl)),
            key("Alt", "Alt", Tool::Mod(Mod::Alt)),
            key("Shift", "⇧", Tool::Mod(Mod::Shift)),
            key("Home", "⇱", Tool::Key(KeyCode::Home)),
            key("↑", "↑", Tool::Key(KeyCode::Up)),
            key("End", "⇲", Tool::Key(KeyCode::End)),
            key("PgUp", "⇞", Tool::Key(KeyCode::PageUp)),
            key("Fn", "Fn", Tool::Page),
        ],
        [
            key("Tab", "⇥", Tool::Key(KeyCode::Tab)),
            key("Box", "▦", Tool::BoxMode),
            key("Undo", "↶", Tool::Cmd(Command::Undo)),
            key("Redo", "↷", Tool::Cmd(Command::Redo)),
            key("←", "←", Tool::Key(KeyCode::Left)),
            key("↓", "↓", Tool::Key(KeyCode::Down)),
            key("→", "→", Tool::Key(KeyCode::Right)),
            key("PgDn", "⇟", Tool::Key(KeyCode::PageDown)),
            key("☰", "☰", Tool::Cmd(Command::ToggleSidebar)),
        ],
    ],
    [
        [
            key("Copy", "Cpy", Tool::Cmd(Command::Copy)),
            key("Cut", "Cut", Tool::Cmd(Command::Cut)),
            key("Paste", "Pst", Tool::Cmd(Command::Paste)),
            key("Save", "Sav", Tool::Cmd(Command::Save)),
            key("Find", "⌕", Tool::Cmd(Command::Find)),
            key("Repl", "⇄", Tool::Cmd(Command::Replace)),
            key("Line#", "#", Tool::Cmd(Command::GotoLine)),
            key("Cmds", "⋯", Tool::Cmd(Command::CommandPalette)),
            key("Keys", "⌨", Tool::Page),
        ],
        [
            key("All", "All", Tool::Cmd(Command::SelectAll)),
            key("Line", "Ln", Tool::Cmd(Command::SelectLine)),
            key("Word", "W", Tool::Cmd(Command::SelectNextOccurrence)),
            key("//", "//", Tool::Cmd(Command::ToggleComment)),
            key("Dup", "Dup", Tool::Cmd(Command::DuplicateLineDown)),
            key("Ln↑", "⇡", Tool::Cmd(Command::MoveLineUp)),
            key("Ln↓", "⇣", Tool::Cmd(Command::MoveLineDown)),
            key("Wrap", "↩", Tool::Cmd(Command::ToggleWordWrap)),
            key("AI", "✦", Tool::Cmd(Command::AgentToggle)),
        ],
    ],
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingClose {
    Tab(usize),
    Quit,
    /// UE-237: confirmed explorer delete (dialog buttons Delete/Keep/Cancel).
    DeleteExplorer(PathBuf),
}

pub struct Dialog {
    pub title: String,
    pub message: String,
    pub action: PendingClose,
    pub selected: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub at: Instant,
}

#[derive(Default)]
pub struct FindState {
    pub visible: bool,
    pub show_replace: bool,
    pub query: String,
    pub replace: String,
    pub query_cursor: usize,
    pub replace_cursor: usize,
    pub on_replace: bool,
    /// The query was pre-filled from the editor and is shown selected.
    pub query_selected: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub error: bool,
    /// Char ranges of matches in the active document.
    pub matches: Vec<(usize, usize)>,
    pub current: Option<usize>,
    key: Option<(String, bool, bool, bool, u64, usize)>,
}

/// Which field of the find-in-files panel receives typing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchField {
    #[default]
    Query,
    Replace,
    /// Where to search (empty = the project root).
    Root,
    /// Directory filter: `src;!bin;!obj` (plain = scope, `!` = skip).
    Dirs,
    /// File filter: `*.cs;!*.csproj`.
    Filter,
    Limit,
}

/// Find/Replace in Files: the query, the file filter and the results.
#[derive(Default)]
pub struct SearchState {
    pub options: search::SearchOptions,
    pub limit_input: String,
    pub limit_error: bool,
    pub job: Option<search::SearchJob>,
    pub pending_since: Option<Instant>,
    pub error_message: Option<String>,
    pub visible: bool,
    /// The replace inputs and buttons are shown.
    pub replace: bool,
    pub query: String,
    pub query_cursor: usize,
    pub replacement: String,
    pub replace_cursor: usize,
    /// Where to search. Empty means the project root; `~` and relative
    /// paths are accepted too (`~/code/app`, `../other`).
    pub root: String,
    pub root_cursor: usize,
    /// Directory filter: `src;!bin;!obj`. A plain entry scopes the search to
    /// that folder, `!` skips it (and everything under it).
    pub dirs: String,
    pub dirs_cursor: usize,
    /// File filter: `*.cs;!*.csproj`. A trailing `/` still means a folder.
    pub filter: String,
    pub filter_cursor: usize,
    pub limit_cursor: usize,
    /// `root` resolved against the project root, for display and searching.
    pub root_path: PathBuf,
    /// The root box names a folder that does not exist.
    pub missing_root: bool,
    pub field: SearchField,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub results: search::Results,
    pub error: bool,
    /// File headers the user collapsed.
    pub collapsed: HashSet<PathBuf>,
    /// Selected file index and match index.
    pub selected: Option<(usize, usize)>,
    pub scroll: usize,
    /// The query was pre-filled from the editor and is shown selected.
    pub query_selected: bool,
    key: Option<SearchKey>,
    /// Bumped whenever `results` or `collapsed` changes; stamps the row
    /// offset cache below.
    rows_version: u64,
    /// (rows_version, per-file header row offsets, total row count) for
    /// the flat results list. Navigation and rendering used to recompute
    /// the prefix offsets over every result file on every move.
    rows_cache: std::cell::RefCell<Option<(u64, Vec<usize>, usize)>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchKey {
    query: search::Query,
    filters: String,
    dirs: String,
    root: String,
    options: search::SearchOptions,
    versions: u64,
    project: PathBuf,
}

/// Screen regions from the last frame, for mouse hit testing.
#[derive(Default, Clone)]
pub struct Layout {
    pub title_search: Rect,
    pub tabs: Vec<(Rect, Rect, usize)>,
    pub sidebar: Rect,
    pub sidebar_list: Rect,
    pub sidebar_scrollbar: Rect,
    pub editor: Rect,
    pub gutter: Rect,
    pub text: Rect,
    pub minimap: Rect,
    pub scrollbar: Rect,
    pub palette_list: Rect,
    pub find_box: Rect,
    pub find_buttons: Vec<(Rect, u8)>,
    pub search_box: Rect,
    pub search_list: Rect,
    pub search_scrollbar: Rect,
    /// 0 = query, 1 = replace, 2 = root, 3 = directories, 4 = files.
    pub search_fields: Vec<(Rect, u8)>,
    /// 0..=2 options, 3 replace all, 4 replace file, 5 close.
    pub search_buttons: Vec<(Rect, u8)>,
    /// File headers (click to collapse/expand).
    pub search_files: Vec<(Rect, usize)>,
    /// Match rows (click to open).
    pub search_hits: Vec<(Rect, (usize, usize))>,
    /// Per-match replace buttons.
    pub search_replace_hits: Vec<(Rect, (usize, usize))>,
    pub dialog_buttons: Vec<(Rect, usize)>,
    pub click_items: Vec<(Rect, Command)>,
    pub toolbar: Vec<(Rect, Tool)>,
    /// Explorer shown as a slide-over drawer (compact layout).
    pub drawer: Rect,
    pub agent_panel: Rect,
    pub agent_input: Rect,
    pub agent_targets: Vec<(Rect, AgentTarget)>,
    /// Transcript body rect and the absolute transcript row it starts at
    /// (render-time values used for transcript selection).
    pub agent_body: Rect,
    pub agent_rows_start: usize,
    pub agent_rows_total: usize,
    /// UE-279: sticky-scroll rows painted at the top of the TUI editor
    /// this frame (line numbers), so clicks map through the band.
    pub sticky_lines: Vec<usize>,
}

/// Text selected in the AI chat transcript. Rows are absolute transcript
/// rows (0 = top of the transcript); columns are `u16` offsets relative to
/// the start of the drawn text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentSelection {
    pub start: (usize, u16),
    pub end: (usize, u16),
}

impl AgentSelection {
    /// The (lo, hi) endpoints of the selection in reading order, regardless
    /// of drag direction.
    pub(crate) fn ordered(&self) -> ((usize, u16), (usize, u16)) {
        if self.start < self.end {
            (self.start, self.end)
        } else {
            (self.end, self.start)
        }
    }
}

/// Tappable things in the agent panel.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentTarget {
    OpenFile(PathBuf, Option<u32>),
    Permission(usize, String),
    Retry,
    NewChat,
    Close,
    Model,
    PickAgent,
    Settings,
    Stop,
    Send,
    /// Copy the full chat transcript to the clipboard.
    CopyAll,
    /// Copy one fenced code block's text to the clipboard.
    CopyFence(String),
    /// Copy arbitrary short text (a user turn, a URL) to the clipboard.
    CopyText(String),
    /// Toggle the agent panel between docked and full-window.
    Expand,
    /// Collect and show a read-only local-ONNX diagnostic snapshot.
    Diagnostics,
    DiagnosticsModel,
    OpenOnnxLog,
    CopyDiagnostics,
    DismissDiagnostics,
    /// A one-tap starter prompt.
    Suggest(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Text,
    Box,
    Scrollbar,
    Minimap,
    SidebarResize,
    ExplorerScrollbar,
    SearchScrollbar,
    AgentSelection,
}

pub struct Settings {
    pub minimap: bool,
    pub whitespace: bool,
    pub indent_guides: bool,
    pub line_numbers: bool,
    pub nerd_font: bool,
    /// Soft wrap; `None` = automatic (on in the compact/phone layout).
    pub word_wrap: Option<bool>,
    /// Touch toolbar; `None` = automatic (on in the compact/phone layout).
    pub toolbar: Option<bool>,
    /// Always use the compact layout (`--mobile`).
    pub force_compact: bool,
}

pub struct App {
    pub image_cell_pixels: (u16, u16),
    pub graphics: crate::graphics::GraphicsState,
    pub editors: Vec<Editor>,
    pub active: usize,
    pub explorer: Explorer,
    pub show_sidebar: bool,
    pub alt_paste: bool,
    pub sidebar_width: u16,
    pub focus: Focus,
    pub theme: ThemeEntry,
    pub palette: Option<Palette>,
    pub dialog: Option<Dialog>,
    pub find: FindState,
    pub search: SearchState,
    pub toasts: Vec<Toast>,
    pub settings: Settings,
    pub preferences: Preferences,
    pub skills: Vec<Skill>,
    pub management: Management,
    pub lsp: crate::intellisense::IntelliSense,
    pub closed_tabs: Vec<PathBuf>,
    /// Background analysis policy. Off by default; nothing it finds is ever
    /// applied without approval unless the user opts in to high confidence.
    pub autofix: crate::autofix::Policy,
    pub automation: Automation,
    pub git_branch: Option<String>,
    pub layout: Layout,
    pub quit: bool,
    /// Phone-sized screen: single-column layout (set by the renderer each frame).
    pub compact: bool,
    /// Latched modifiers from the touch toolbar.
    pub mods: StickyMods,
    pub agent: Agent,
    /// Latest on-demand local-ONNX diagnostic snapshot, if requested.
    pub local_diagnostics: Option<crate::local_server::LocalOnnxDiagnostics>,
    diagnostics_rx: Option<std::sync::mpsc::Receiver<crate::local_server::LocalOnnxDiagnostics>>,
    pub diagnostics_loading: bool,
    /// Text selected in the AI chat transcript (absolute transcript rows).
    pub agent_selection: Option<AgentSelection>,
    /// Plain text of the current transcript selection, rebuilt each frame.
    pub agent_selection_text: String,
    /// Plain text of the entire transcript, rebuilt each frame (copy-all).
    pub agent_transcript_text: String,
    /// The agent panel fills the main window (editor hidden) instead of docking.
    pub agent_expanded: bool,
    /// External plugin processes (see `plugin.rs`).
    pub plugins: PluginHost,
    pub show_agent: bool,
    pub toolbar_page: usize,
    drawer_init: bool,
    clipboard: Clipboard,
    pub chord: bool,
    drag: Option<Drag>,
    last_click: Option<(Instant, u16, u16, u8)>,
    /// Cached project file list, keyed by the walk limit it was built
    /// with: a list walked with a smaller limit is a different set, not a
    /// prefix of a larger one, so the limit is part of the key.
    project_files: Option<(usize, Vec<String>)>,
    /// Neon lighting animation state.
    pub neon: Neon,
    /// Guardian creature living in the title bar.
    pub neon_guardian: crate::neon::Creature,
    /// Dockable window manager.
    pub dock: Dock,
    /// Open terminal windows.
    pub terminals: Vec<Terminal>,
    next_terminal_id: u64,
    /// Whether a terminal currently owns keyboard input.
    pub terminal_focused: bool,
    /// UE round shared state (both surfaces, via core::session).
    pub bookmarks: Vec<(PathBuf, usize)>,
    pub pinned_tabs: Vec<u64>,
    pub zen_restore: Option<(bool, bool, Option<bool>)>,
    pub reduced_motion: bool,
    pub zoom: f32,
    pub recent_files: Vec<String>,
    pub command_usage: std::collections::HashMap<&'static str, u32>,
    nav_history: Vec<(PathBuf, usize, usize)>,
    nav_index: Option<usize>,
    /// UE round 2 shared state.
    pub cursor_line_highlight: bool,
    pub relative_line_numbers: bool,
    pub bracket_pair_highlight: bool,
    selection_stack: Vec<(u64, usize, usize)>,
    /// UE round 3: theme to restore when high contrast toggles off.
    pre_high_contrast_theme: Option<String>,
    /// UE-226: which invented AI entries get picked, for ranking.
    pub ai_pick_history: crate::core::ai_menu::PickHistory,
    /// UE-238: folded header lines per file path.
    pub folds: Vec<(PathBuf, crate::core::folding::FoldState)>,
    // UE round 14 flagship subsystem state (shared core, both surfaces).
    pub macro_recorder: crate::core::macros::MacroRecorder,
    pub macro_store: crate::core::macros::MacroStore,
    pub macro_last: Vec<String>,
    pub macro_playing: bool,
    pub user_keybindings: Vec<crate::core::keybindings::KeyBinding>,
    pub keybinding_errors: Vec<String>,
    pub workspace_index: Option<crate::core::workspace_index::WorkspaceIndex>,
    /// Advanced multi-line ghost completions (shared core state).
    pub multiline: crate::core::multiline_completion::GhostState,
    pub test_cases: Vec<crate::core::test_explorer::TestCase>,
    pub breakpoints: crate::core::debug::BreakpointStore,
    pub split_layout: crate::core::splits::SplitLayout,
    /// Editor-group id -> editor (tab) index shown in that group.
    pub split_group_editors: Vec<(usize, usize)>,
    pub data_table: Option<crate::core::data_view::Table>,
    pub data_table_source: String,
    pub perf: crate::core::perf::PerfTracker,
    /// Explorer file clipboard: (path, is_cut).
    pub explorer_clipboard: Option<(PathBuf, bool)>,
    pub list_kind: ListKind,
    /// (label, hint, payload) rows for PaletteMode::List.
    pub list_rows: Vec<(String, String, String)>,
    // UE round 15 flagship subsystem state.
    pub dap_session: Option<crate::core::dap_session::DapSession>,
    pub dap_stopped: Option<(String, usize)>,
    pub launch_cache: Vec<crate::core::debug::LaunchConfig>,
    pub test_results: Vec<crate::core::test_explorer::TestResult>,
    pub test_framework: String,
    pub task_cache: Vec<crate::core::tasks::Task>,
    pub last_task_matcher: String,
    pub http_cache: Vec<crate::core::http_client::HttpRequest>,
    pub rename_plan: Option<(
        String,
        String,
        Vec<crate::core::workspace_index::RenameFilePlan>,
    )>,
    pub conflict_target: Option<(String, usize)>,
    pub macro_edit_name: Option<String>,
    pub chord_dispatcher: crate::core::keybindings::ChordDispatcher,
    pub chord_pending_since: Option<Instant>,
    pub keybinding_recording: bool,
    pub profile_store: crate::core::profiles::ProfileStore,
    pub trust_store: crate::core::profiles::TrustStore,
    pub startup_trace: crate::core::perf::StartupTrace,
    /// UE-283: painted split pane rects (group, rect) for click focus.
    pub split_pane_rects: Vec<(usize, Rect)>,
    // UE round 16 subsystem state.
    pub extension_registry: crate::core::extensions::ExtensionRegistry,
    pub collab_presence: crate::core::collab::PresenceStore,
    pub collab_threads: crate::core::collab::ThreadStore,
    pub http_history: crate::core::http_env::HistoryStore,
    pub http_env_name: String,
    pub debug_console: crate::core::debug_console::DebugConsole,
    pub coverage_report: Option<crate::core::coverage::CoverageReport>,
    // UE round 17 state.
    /// UE-328: last SCM status snapshot for the desktop SCM panel
    /// (refreshed by the SCM status command, never per frame).
    pub scm_branch_cache: Option<String>,
    pub scm_rows_cache: Vec<(String, String, bool, bool)>,
    /// UE-338: watch expressions awaiting sequential DAP evaluation.
    pub watch_eval_queue: std::collections::VecDeque<(u64, String)>,
    pub watch_eval_inflight: Option<u64>,
    /// UE-333: persistent notebook kernel for the open .ipynb.
    pub notebook_kernel: Option<crate::core::notebook::KernelSession>,
    /// UE-327: background jobs (remote browse, SCM refresh) off the UI thread.
    pub job_runner: crate::core::jobs::JobRunner,
    /// UE-335: (host alias, remote path) being browsed.
    pub remote_browse: Option<(String, String)>,
    /// UE-340: (task label, watcher) when watch mode is on.
    pub task_watcher: Option<(String, crate::core::tasks::FileWatcher)>,
    /// UE-336: stable peer id for collab transport.
    pub collab_peer_id: String,
    // UE round 18 state.
    /// UE-347: task output channel ring (newest last, capped).
    pub task_output_lines: Vec<String>,
    /// UE round 41: structured test run / task channel / collab socket.
    pub test_run: Option<crate::core::test_explorer::StructuredTestRun>,
    pub task_channel_run: Option<crate::core::tasks::TaskChannelRun>,
    pub collab_socket: Option<crate::core::collab_socket::SocketTransport>,
    /// UE-350: remote-cache file -> (host alias, remote path).
    pub remote_origins: std::collections::HashMap<PathBuf, (String, String)>,
    /// UE-343: cached git changed-file count for AI menus (refreshed
    /// by the async SCM job, never a synchronous subprocess on open).
    pub git_changed_cache: usize,
    /// UE-342: workspace-index build in flight on the job runner.
    pub index_building: bool,
    /// UE-342: test discovery in flight on the job runner.
    pub tests_discovering: bool,
    /// UE-354: A2A roster + delegation graph.
    pub agent_roster: crate::core::agent_roster::Roster,
    pub decipher_preview: Option<crate::core::ai_decipher_views_r41::PreviewApply>,
    /// UE-355: agent contracts under Overwatch enforcement.
    pub agent_contracts: Vec<crate::core::agent_roster::AgentContract>,
    /// UE-360: agent observability trace.
    pub agent_trace: crate::core::agent_trace::TraceLog,
    /// UE-357: MCP hub view model (configured servers + tools).
    pub mcp_hub_view: crate::core::mcp_hub::Hub,
    /// UE-359: MCP sampling budget/approval policy.
    pub mcp_sampling: crate::core::mcp_hub::SamplingPolicy,
    /// MCP Utility page state (None = closed); shared core, both surfaces.
    pub mcp_utility: Option<crate::core::mcp_utility::UtilityState>,
    /// Background thread bridge owning the live MCP hub for the page.
    pub mcp_utility_bridge: Option<crate::app::mcp_utility::McpUtilityBridge>,
    /// UE-351: last AI verification plan (gate state for apply).
    pub ai_verify_plan: Option<crate::core::ai_spine::VerificationPlan>,
    /// UE-362: RepoContext claims compiled from live workspace signals.
    pub repo_context: crate::core::research::RepoContext,
    /// UE-364: trajectory monitor fed by AI spine/agent events.
    pub trajectory: crate::core::research::TrajectoryMonitor,
    /// UE-365: MCP authority lattice + decision log.
    pub authority_lattice: crate::core::research::AuthorityLattice,
    /// UE-366: run economics (cost per accepted result).
    pub run_economics: crate::core::research::RunEconomics,
    /// UE-368: shared agent memory (loaded lazily from workspace).
    pub agent_memory: Option<crate::core::agent_memory::MemoryStore>,
    /// UE-370: multi-agent edit-transaction ledger (lazy-loaded).
    pub edit_ledger: Option<crate::core::edit_transactions::Ledger>,
}

/// UE-316: wall-clock milliseconds for presence/comment timestamps.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// UE-335: run an argv plan and capture stdout (job-thread use).
fn run_argv_capture(argv: &[String]) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or("empty argv")?;
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// UE-315: home directory for ~/.ssh/config (never panics).
fn dirs_home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

mod a2a;
mod agent_methods;
mod ai_authority;
mod ai_context;
mod ai_intent;
mod ai_panels;
mod ai_proof;
mod ai_routing;
mod ai_settings;
mod ai_trajectory;
mod ai_verification;
mod ai_warnings;
mod ai_horizon;
mod core;
mod debug;
mod decipher;
mod dispatch;
mod editing;
mod explorer_methods;
mod input_methods;
mod lifecycle;
mod lsp;
mod mcp;
mod mcp_utility;
mod multiline;
mod palette;
mod scm;
mod search_methods;
mod surfaces;
mod terminal;
mod ui_state;
mod helpers;
#[cfg(test)]
mod tests;

pub use helpers::{human_error, is_free_model};
use helpers::*;
