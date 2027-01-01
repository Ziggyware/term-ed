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
    /// UE-355: agent contracts under Overwatch enforcement.
    pub agent_contracts: Vec<crate::core::agent_roster::AgentContract>,
    /// UE-360: agent observability trace.
    pub agent_trace: crate::core::agent_trace::TraceLog,
    /// UE-357: MCP hub view model (configured servers + tools).
    pub mcp_hub_view: crate::core::mcp_hub::Hub,
    /// UE-359: MCP sampling budget/approval policy.
    pub mcp_sampling: crate::core::mcp_hub::SamplingPolicy,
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
            remote_origins: std::collections::HashMap::new(),
            git_changed_cache: 0,
            index_building: false,
            tests_discovering: false,
            agent_roster: crate::core::agent_roster::Roster::default(),
            agent_contracts: Vec::new(),
            agent_trace: crate::core::agent_trace::TraceLog::default(),
            mcp_hub_view: crate::core::mcp_hub::Hub::default(),
            mcp_sampling: crate::core::mcp_hub::SamplingPolicy::default(),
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

    pub fn editor(&self) -> Option<&Editor> {
        self.editors.get(self.active)
    }

    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.editors.get_mut(self.active)
    }

    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toasts.push(Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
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

    pub fn word_wrap(&self) -> bool {
        self.settings.word_wrap.unwrap_or(self.compact)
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

    /// Create a new terminal window and open it docked at the bottom.
    pub fn new_terminal(&mut self) {
        let id = self.next_terminal_id;
        self.next_terminal_id += 1;
        let mut terminal = Terminal::new(id, Rect::default());
        terminal.rect = Rect::new(0, 0, 200, 12); // clamped to screen by apply_docking
        terminal.docked = true;
        terminal.prompt();
        self.dock.add_terminal(&terminal);
        self.terminals.push(terminal);
        self.focus_terminal(id);
        self.toast("New terminal opened", ToastKind::Info);
    }

    /// Give keyboard focus to terminal `id` and raise its window.
    fn focus_terminal(&mut self, id: u64) {
        if !self.terminals.iter().any(|t| t.id == id) {
            self.dock.focused = None;
            return;
        }
        for t in &mut self.terminals {
            t.focused = t.id == id;
        }
        self.dock.sync_focus_from_terminals(&self.terminals);
        self.dock.raise_focused();
        self.terminal_focused = true;
        self.focus = Focus::Terminal;
    }

    /// Close the currently focused terminal window.
    pub fn close_focused_terminal(&mut self) {
        let Some(id) = self.dock.focused else { return };
        self.terminals.retain(|t| t.id != id);
        self.dock
            .windows
            .retain(|w| w.kind != WindowKind::Terminal(id));
        // Topmost remaining window inherits focus.
        if let Some(top) = self.dock.windows.last().map(|w| w.id) {
            self.focus_terminal(top);
        } else {
            self.terminal_focused = false;
            self.dock.focused = None;
            if !self.editors.is_empty() {
                self.focus = Focus::Editor;
            }
        }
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
        let lsp_changed = self.lsp_poll() || dap_changed;
        self.update_search();
        let search_changed = self.pump_search();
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

    pub fn open_file(&mut self, path: &Path) {
        let path = search::absolute_path(path);
        if crate::credentials::is_private_path(&path) {
            self.toast(
                "Credential files are private and unavailable to the editor and agent",
                ToastKind::Error,
            );
            return;
        }
        if let Some(i) = self
            .editors
            .iter()
            .position(|e| e.doc.path.as_deref() == Some(&path))
        {
            // An explicit reopen refreshes a cached binary preview. Ordinary
            // text buffers retain their unsaved changes and undo history.
            if self.editors[i].doc.is_read_only() {
                match Editor::open(path.clone()) {
                    Ok(editor) => self.editors[i] = editor,
                    Err(error) => {
                        self.toast(
                            format!("Cannot refresh preview: {error:#}"),
                            ToastKind::Error,
                        );
                        return;
                    }
                }
            }
            self.active = i;
        } else if path.is_dir() {
            return;
        } else {
            match Editor::open(path.clone()) {
                Ok(e) => {
                    self.editors.push(e);
                    self.active = self.editors.len() - 1;
                }
                Err(err) => {
                    self.toast(
                        format!("Cannot open {}: {err:#}", path.display()),
                        ToastKind::Error,
                    );
                    return;
                }
            }
        }
        self.focus = Focus::Editor;
        let rel = crate::search::relative(&self.explorer.root, &path);
        self.recent_files.retain(|f| f != &rel);
        self.recent_files.insert(0, rel);
        self.recent_files.truncate(20);
        self.explorer.reveal(&path);
        self.lsp_did_open(&path);
        self.plugins
            .broadcast("open", json!({ "path": path.to_string_lossy() }));
    }

    pub fn set_theme(&mut self, name: &str) {
        if let Some(t) = theme::load(name) {
            self.theme = t;
            for e in &mut self.editors {
                e.hl.invalidate_all();
            }
        }
    }

    // ================================================================ input

    pub fn handle_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k),
            Event::Mouse(m) => self.on_mouse(m),
            Event::Paste(text) => self.on_paste(&text),
            Event::FocusLost => {
                if self.preferences.editor.autosave_on_focus_loss {
                    self.save_all_dirty();
                }
                self.save_session();
            }
            _ => {}
        }
    }

    fn paste_targets_input(&self) -> bool {
        self.palette.is_some()
            || matches!(
                self.focus,
                Focus::Agent | Focus::Find | Focus::Search | Focus::Terminal
            )
    }

    fn on_paste(&mut self, text: &str) {
        if self.dialog.is_some() {
            return;
        }
        let text = crate::clipboard::paste_text(text);
        let text = text.as_ref();
        if text.is_empty() {
            return;
        }
        if self.focus == Focus::Terminal && self.palette.is_none() {
            // The embedded shell has a single-line command field. Pasted text
            // must not submit commands or fall through to the active editor.
            let line = text.trim_end_matches('\n');
            if line.contains('\n') {
                self.toast(
                    "Paste one command at a time into the terminal",
                    ToastKind::Info,
                );
            } else if let Some(term) = self.terminals.iter_mut().find(|t| t.focused) {
                term.insert_text(line);
            }
            return;
        }
        if self.focus == Focus::Agent && self.palette.is_none() {
            let a = &mut self.agent;
            a.input.insert_str(byte_at(&a.input, a.cursor), text);
            a.cursor += text.chars().count();
            return;
        }
        if let Some(p) = &mut self.palette {
            let t = text.replace(['\n', '\r'], "");
            if std::mem::take(&mut p.input_selected) {
                p.input.clear();
                p.cursor = 0;
            }
            p.input.insert_str(byte_at(&p.input, p.cursor), &t);
            p.cursor += t.chars().count();
            self.refilter();
        } else if self.focus == Focus::Find {
            if self.find.query_selected && !self.find.on_replace {
                self.find.query.clear();
                self.find.query_cursor = 0;
                self.find.query_selected = false;
            }
            let t = text.replace(['\n', '\r'], "");
            let (field, cur) = self.find_field();
            field.insert_str(byte_at(field, *cur), &t);
            *cur += t.chars().count();
            if !self.find.on_replace {
                self.update_find();
                self.find_jump(true, true);
            }
        } else if self.focus == Focus::Search {
            if self.search.query_selected && self.search.field == SearchField::Query {
                self.search.query.clear();
                self.search.query_cursor = 0;
                self.search.query_selected = false;
            }
            let t = text.replace(['\n', '\r'], "");
            let (field, cur) = self.search_field_mut();
            field.insert_str(byte_at(field, *cur), &t);
            *cur += t.chars().count();
            self.update_search();
        } else if self.focus == Focus::Editor {
            self.paste_into_editor(text, false);
        }
    }

    fn paste_into_editor(&mut self, text: &str, whole_line: bool) {
        if text.is_empty() {
            return;
        }
        if let Some(e) = self.editor_mut() {
            if e.block.is_some() {
                e.box_paste(text);
            } else if whole_line && e.sel.is_empty() {
                e.insert_lines_above(text);
            } else {
                e.insert_text(text);
            }
            e.scroll_into_view();
        }
    }

    /// Fold latched toolbar modifiers into a key event, then spend the
    /// one-shot ones. Locked Shift is "selection mode" and locked Alt+Shift
    /// is "box mode": they steer movement keys but let typing through, so
    /// you can type into a box selection or replace a selection normally.
    fn apply_sticky(&self, mut k: KeyEvent) -> KeyEvent {
        let m = self.mods;
        let typing = matches!(
            k.code,
            KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter
        );
        let applies = |latch: Latch, is_shift_or_alt: bool, is_shift: bool| match latch {
            Latch::Off => false,
            Latch::Once => true,
            Latch::Locked => {
                if m.box_mode() && is_shift_or_alt || is_shift {
                    !typing
                } else {
                    true
                }
            }
        };
        if applies(m.ctrl, false, false) {
            k.modifiers |= KeyModifiers::CONTROL;
        }
        if applies(m.alt, true, false) {
            k.modifiers |= KeyModifiers::ALT;
        }
        if applies(m.shift, true, true) {
            k.modifiers |= KeyModifiers::SHIFT;
            if let KeyCode::Char(c) = k.code
                && !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                k.code = KeyCode::Char(c.to_uppercase().next().unwrap_or(c));
            }
        }
        k
    }

    /// Synthesize a key press (touch toolbar).
    pub fn press(&mut self, code: KeyCode) {
        self.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn on_key(&mut self, k: KeyEvent) {
        let typing = matches!(
            k.code,
            KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter
        );
        let esc = k.code == KeyCode::Esc;
        self.on_key_inner(k);
        self.mods.spend();
        if esc {
            // Esc always releases latched/locked modifiers.
            self.mods.clear();
        } else if typing && self.mods.select_mode() && self.focus == Focus::Editor {
            // Typing over a selection ends selection mode.
            self.mods.shift = Latch::Off;
        }
    }

    fn on_key_inner(&mut self, mut k: KeyEvent) {
        // Some phone keyboards send LF for Return, which arrives as Ctrl+J.
        if k.code == KeyCode::Char('j') && k.modifiers == KeyModifiers::CONTROL {
            k = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        }
        if self.mods.any() {
            k = self.apply_sticky(k);
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        if k.code == KeyCode::Tab && shift {
            k.code = KeyCode::BackTab;
        }
        // Normalize Ctrl+Shift+<letter>, which may arrive upper- or lower-case.
        let code = match k.code {
            KeyCode::Char(c) if ctrl || alt => KeyCode::Char(c.to_ascii_lowercase()),
            c => c,
        };

        self.alt_paste = false;
        if self.dialog.is_some() {
            self.dialog_key(code);
            return;
        }
        // UE-269: user keybindings (keybindings.txt) win over defaults.
        // Only chorded keys, never while a palette owns input, so plain
        // typing can never be hijacked.
        // UE-293: keybinding recorder captures the next chord, then
        // prompts for the command id to bind it to.
        if self.keybinding_recording && self.palette.is_none() {
            if code == KeyCode::Esc {
                self.keybinding_recording = false;
                self.toast("Keybinding recording cancelled", ToastKind::Info);
                return;
            }
            if ctrl || alt {
                if let KeyCode::Char(c) = code {
                    let mut combo = String::new();
                    if ctrl {
                        combo.push_str("ctrl+");
                    }
                    if alt {
                        combo.push_str("alt+");
                    }
                    if shift {
                        combo.push_str("shift+");
                    }
                    combo.push(c);
                    self.keybinding_recording = false;
                    self.prompt_edit(
                        "Bind Key Chord",
                        "Command id to bind (e.g. save-all, scm.status)",
                        "",
                        crate::management::EditTarget::KeybindingRecord { keys: combo },
                    );
                    return;
                }
            }
        }
        if self.palette.is_none() && (ctrl || alt) && !self.user_keybindings.is_empty() {
            let key_name = match code {
                KeyCode::Char(c) => Some(c.to_string()),
                KeyCode::F(n) => Some(format!("f{n}")),
                _ => None,
            };
            if let Some(key_name) = key_name {
                let mut combo = String::new();
                if ctrl {
                    combo.push_str("ctrl+");
                }
                if alt {
                    combo.push_str("alt+");
                }
                if shift {
                    combo.push_str("shift+");
                }
                combo.push_str(&key_name);
                // UE-293: chord sequences (ctrl+k ctrl+c) via dispatcher;
                // single chords keep firing immediately.
                let bindings = self.user_keybindings.clone();
                match self.chord_dispatcher.feed(&bindings, &combo) {
                    crate::core::keybindings::ChordOutcome::Fired(id) => {
                        self.chord_pending_since = None;
                        if let Some(entry) = crate::core::registry::by_id(&id) {
                            self.run(entry.cmd);
                        }
                        return;
                    }
                    crate::core::keybindings::ChordOutcome::Pending { prefix, .. } => {
                        self.chord_pending_since = Some(Instant::now());
                        self.toast(
                            format!("{prefix} … waiting for next chord"),
                            ToastKind::Info,
                        );
                        return;
                    }
                    crate::core::keybindings::ChordOutcome::NoMatch => {
                        self.chord_pending_since = None;
                    }
                }
            }
        }
        // Keep project search and the documented menu mnemonics global, even
        // when a terminal or another docked panel currently owns input.
        if ctrl && shift && code == KeyCode::Char('i') {
            self.palette = None;
            self.run(Command::FindInFiles);
            return;
        }
        if alt && !ctrl && !shift {
            match code {
                KeyCode::Char('e') => {
                    self.run(Command::CommandPalette);
                    return;
                }
                KeyCode::Char('i') => {
                    self.palette = None;
                    self.run(Command::Find);
                    return;
                }
                _ => {}
            }
        }
        self.alt_paste = alt && !ctrl && !shift && code == KeyCode::Char('v');
        if (ctrl && code == KeyCode::Char('v') && !alt
            || shift && code == KeyCode::Insert
            || self.alt_paste && self.palette.is_none())
            && self.paste_targets_input()
        {
            let text = self.clipboard.get();
            self.on_paste(&text);
            return;
        }
        if self.palette.is_some() {
            if alt && !ctrl {
                if let KeyCode::Char(letter) = code
                    && self
                        .palette
                        .as_ref()
                        .is_some_and(|p| p.mode == PaletteMode::Commands)
                    && let Some(cmd) = crate::commands::menu_command(letter)
                {
                    self.palette = None;
                    self.run(cmd);
                }
                return;
            }
            self.palette_key(code, ctrl);
            return;
        }

        if self.chord {
            self.chord = false;
            let cmd = match code {
                KeyCode::Char('t') => Some(Command::SelectTheme),
                KeyCode::Char('a') => Some(Command::AgentToggle),
                KeyCode::Char('m') => Some(if ctrl {
                    Command::SelectLanguage
                } else {
                    Command::ToggleMinimap
                }),
                KeyCode::Char('w') => Some(Command::ToggleWhitespace),
                KeyCode::Char('i') => Some(if ctrl {
                    Command::Hover
                } else {
                    Command::ToggleIndentGuides
                }),
                KeyCode::Char('l') => Some(Command::ToggleLineNumbers),
                KeyCode::Char('s') => Some(if ctrl {
                    Command::ShowKeybindings
                } else {
                    Command::SaveAll
                }),
                KeyCode::Char('b') => Some(if ctrl {
                    Command::ToggleBookmark
                } else {
                    Command::NextBookmark
                }),
                KeyCode::Char('z') => Some(Command::ToggleZenMode),
                KeyCode::Char('f') if ctrl => Some(Command::FormatSelection),
                _ => None,
            };
            if let Some(c) = cmd {
                self.run(c);
            }
            return;
        }

        // Route input to a focused terminal window.
        if self.terminal_focused && self.focus == Focus::Terminal {
            // Window-management keys must reach the dock while a terminal owns input.
            let window_cmd = match code {
                KeyCode::F(1) => Some(Command::CommandPalette),
                KeyCode::Char('p') if ctrl && shift => Some(Command::CommandPalette),
                KeyCode::F(6) if shift => Some(Command::FocusPrevTerminal),
                KeyCode::F(6) => Some(Command::FocusNextTerminal),
                KeyCode::Char('w') if ctrl => Some(Command::CloseTerminal),
                _ => None,
            };
            if let Some(c) = window_cmd {
                self.run(c);
                return;
            }
            if let Some(term) = self.terminals.iter_mut().find(|t| t.focused) {
                match code {
                    KeyCode::Enter => term.submit_input(),
                    KeyCode::Backspace => term.backspace(),
                    KeyCode::Delete => term.delete_forward(),
                    KeyCode::Left => term.move_left(),
                    KeyCode::Right => term.move_right(),
                    KeyCode::Char(c) if !ctrl && !alt => term.type_char(c),
                    KeyCode::Esc => {
                        self.terminal_focused = false;
                        self.focus = Focus::Editor;
                        if !self.editors.is_empty() {
                            for t in &mut self.terminals {
                                t.focused = false;
                            }
                        }
                    }
                    _ => {}
                }
                self.dock.sync_focus_from_terminals(&self.terminals);
                return;
            }
        }

        // Global bindings.
        let global = match (code, ctrl, shift, alt) {
            (KeyCode::Char('p'), true, true, _) | (KeyCode::F(1), ..) => {
                Some(Command::CommandPalette)
            }
            // Ctrl+Alt+P is the plugin manager, so it has to be matched
            // before plain Ctrl+P opens quick open.
            (KeyCode::Char('p'), true, _, true) => Some(Command::Plugins),
            (KeyCode::Char('p'), true, false, _) | (KeyCode::Char('o'), true, false, _) => {
                Some(Command::QuickOpen)
            }
            (KeyCode::Char(','), true, ..) => Some(Command::Settings),
            // UE-229: invented AI actions for this context.
            (KeyCode::Char('a'), true, _, true) => Some(Command::OpenAiMenu),
            (KeyCode::Char('q'), true, ..) => Some(Command::Quit),
            (KeyCode::Char('n'), true, ..) => Some(Command::NewFile),
            (KeyCode::Char('s'), true, _, true) => Some(Command::SaveAs),
            (KeyCode::Char('s'), true, true, _) => Some(Command::SaveAs),
            (KeyCode::Char('s'), true, ..) => Some(Command::Save),
            (KeyCode::Char('w'), true, ..) => Some(Command::CloseTab),
            (KeyCode::Char('b'), true, ..) => Some(Command::ToggleSidebar),
            (KeyCode::Char('e'), true, true, _) | (KeyCode::Char('e'), true, ..) => {
                Some(Command::FocusExplorer)
            }
            (KeyCode::PageDown, true, ..) | (KeyCode::Tab, true, false, _) => {
                Some(Command::NextTab)
            }
            (KeyCode::PageUp, true, ..) | (KeyCode::BackTab, true, ..) => Some(Command::PrevTab),
            (KeyCode::Char('i'), true, true, _) => Some(Command::FindInFiles),
            (KeyCode::Char('h'), true, true, _) => Some(Command::ReplaceInFiles),
            (KeyCode::Char('f'), true, false, true) => Some(Command::FindRelated),
            (KeyCode::Char('f'), true, ..) => Some(Command::Find),
            (KeyCode::Char('h'), true, ..) => Some(Command::Replace),
            (KeyCode::Char('g'), true, ..) => Some(Command::GotoLine),
            (KeyCode::F(3), _, true, _) => Some(Command::FindPrev),
            (KeyCode::F(3), ..) => Some(Command::FindNext),
            (KeyCode::F(8), false, false, false) => Some(Command::NextTheme),
            // Code intelligence. F12/Shift+F12/Shift+F2 follow the convention
            // most editors use, so muscle memory carries over.
            (KeyCode::F(12), _, false, false) => Some(Command::GotoDefinition),
            (KeyCode::F(12), _, true, _) => Some(Command::FindReferences),
            (KeyCode::F(2), true, _, _) => Some(Command::InspectSymbol),
            (KeyCode::F(2), ..) => Some(Command::RenameSymbol),
            (KeyCode::Char(' '), true, true, _) => Some(Command::ContextMenu),
            // Ctrl+Space arrives as Char(' ')+CONTROL under the kitty
            // protocol but as a NUL byte (Char('\0'), modifiers vary) from
            // Windows consoles without it — accept every encoding.
            (KeyCode::Char(' '), true, false, _) | (KeyCode::Char('\0'), ..) => {
                Some(Command::Completion)
            }
            (KeyCode::Char('.'), true, ..) => Some(Command::CodeActions),
            (KeyCode::Char('f'), false, true, true) => Some(Command::FormatDocument),
            (KeyCode::Char('o'), true, true, _) => Some(Command::DocumentSymbols),
            (KeyCode::Char('t'), true, true, _) => Some(Command::ReopenClosedTab),
            (KeyCode::Char('t'), true, false, _) => Some(Command::WorkspaceSymbols),
            (KeyCode::Char('m'), true, true, _) => Some(Command::Problems),
            (KeyCode::F(8), _, true, true) => Some(Command::PrevDiagnostic),
            (KeyCode::F(8), _, _, true) => Some(Command::NextDiagnostic),
            (KeyCode::F(6), _, true, _) => Some(Command::FocusPrevTerminal),
            (KeyCode::F(6), ..) => Some(Command::FocusNextTerminal),
            (KeyCode::Char('`'), true, ..) => Some(Command::NewTerminal),
            (KeyCode::Left, false, _, true) => Some(Command::JumpBack),
            (KeyCode::Right, false, _, true) => Some(Command::JumpForward),
            (KeyCode::Char('='), true, ..) | (KeyCode::Char('+'), true, ..) => {
                Some(Command::ZoomIn)
            }
            (KeyCode::Char('-'), true, ..) => Some(Command::ZoomOut),
            (KeyCode::Char('0'), true, ..) => Some(Command::ZoomReset),
            _ => None,
        };
        if let Some(c) = global {
            self.run(c);
            return;
        }
        if let Some((pi, ci)) = self.plugins.key_action(code, k.modifiers) {
            self.run_plugin(pi, ci);
            return;
        }
        if ctrl && code == KeyCode::Char('k') {
            self.chord = true;
            return;
        }
        if alt && !ctrl && code == KeyCode::Char('z') {
            self.run(Command::ToggleWordWrap);
            return;
        }
        if alt
            && !ctrl
            && let KeyCode::Char(c @ '1'..='9') = code
        {
            let i = c as usize - '1' as usize;
            if i < self.editors.len() {
                self.active = i;
                self.focus = Focus::Editor;
            }
            return;
        }

        match self.focus {
            Focus::Find => self.find_key(code, ctrl, shift, alt),
            Focus::Search => self.search_key(code, ctrl, shift, alt),
            Focus::Agent => self.agent_key(code, ctrl, shift, alt),
            Focus::Explorer => {
                if shift && code == KeyCode::Enter {
                    self.run(Command::OpenArchiveFile);
                } else {
                    self.explorer_key(code);
                }
            }
            Focus::Editor => self.editor_key(code, ctrl, shift, alt),
            // Terminal input is routed to the focused terminal above.
            Focus::Terminal => {}
            // Palette input is routed to palette_key above.
            Focus::Palette => {}
        }
    }

    fn editor_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        if !ctrl
            && !alt
            && self
                .editor()
                .is_some_and(|e| matches!(e.doc.preview, Some(crate::document::Preview::Image(_))))
        {
            match code {
                KeyCode::Char('+') | KeyCode::Char('=') => self.run(Command::ImageZoomIn),
                KeyCode::Char('-') => self.run(Command::ImageZoomOut),
                KeyCode::Char('0') | KeyCode::Home => self.run(Command::ImageFit),
                KeyCode::Char('1') => self.run(Command::ImageActualSize),
                _ => {
                    if let Some(crate::document::Preview::Image(image)) =
                        self.editor_mut().and_then(|e| e.doc.preview.as_mut())
                    {
                        image.key(code);
                    }
                }
            }
            return;
        }
        if !ctrl && !alt && self.lsp_completion_key(code) {
            return;
        }
        let cmd = match (code, ctrl, shift, alt) {
            (KeyCode::Char('z'), true, true, _) => Some(Command::Redo),
            (KeyCode::Char('z'), true, ..) => Some(Command::Undo),
            (KeyCode::Char('y'), true, ..) => Some(Command::Redo),
            (KeyCode::Char('x'), true, ..) => Some(Command::Cut),
            (KeyCode::Char('c'), true, ..) | (KeyCode::Insert, true, ..) => Some(Command::Copy),
            (KeyCode::Char('v'), true, ..) | (KeyCode::Insert, _, true, _) => Some(Command::Paste),
            _ if self.alt_paste => Some(Command::Paste),
            (KeyCode::Char('a'), true, ..) => Some(Command::SelectAll),
            (KeyCode::Char('l'), true, ..) => Some(Command::SelectLine),
            (KeyCode::Char('d'), true, true, _) => Some(Command::DuplicateLineDown),
            (KeyCode::Char('d'), true, ..) => Some(Command::SelectNextOccurrence),
            (KeyCode::Char('/'), true, ..) | (KeyCode::Char('7'), true, ..) => {
                Some(Command::ToggleComment)
            }
            // Legacy terminals encode Ctrl+\ and Ctrl+] as Ctrl+4 and Ctrl+5.
            (KeyCode::Char('\\' | '|' | '4'), true, ..) => Some(Command::GotoBracket),
            (KeyCode::Char(']' | '5'), true, ..) => Some(Command::Indent),
            (KeyCode::Char('['), true, ..) => Some(Command::Outdent),
            (KeyCode::Char('k'), true, true, _) => Some(Command::DeleteLine),
            (KeyCode::Up, false, false, true) => Some(Command::MoveLineUp),
            (KeyCode::Down, false, false, true) => Some(Command::MoveLineDown),
            (KeyCode::Enter, true, true, _) => Some(Command::InsertLineAbove),
            (KeyCode::Enter, true, ..) => Some(Command::InsertLineBelow),
            _ => None,
        };
        if let Some(c) = cmd {
            self.run(c);
            return;
        }
        let find_visible = self.find.visible;
        // UE-297: hidden (folded) lines for fold-aware cursor movement.
        let fold_hidden = if matches!(code, KeyCode::Up | KeyCode::Down) && !ctrl && !alt {
            self.folded_hidden_lines()
        } else {
            Default::default()
        };
        let Some(e) = self.editors.get_mut(self.active) else {
            return;
        };
        // Visual Studio box selection: Alt+Shift+arrows.
        if alt && shift && !ctrl {
            let (dl, dc) = match code {
                KeyCode::Up => (-1, 0),
                KeyCode::Down => (1, 0),
                KeyCode::Left => (0, -1),
                KeyCode::Right => (0, 1),
                KeyCode::PageUp => (-(e.view_height.max(2) as isize - 1), 0),
                KeyCode::PageDown => (e.view_height.max(2) as isize - 1, 0),
                _ => (0, 0),
            };
            if (dl, dc) != (0, 0) {
                e.box_extend(dl, dc);
                e.scroll_into_view();
                return;
            }
        }
        if e.block.is_some() {
            let handled = match code {
                KeyCode::Char(c) if !ctrl && !alt => {
                    e.box_type(&c.to_string());
                    true
                }
                KeyCode::Tab => {
                    let unit = e.doc.indent.unit();
                    e.box_type(&unit);
                    true
                }
                KeyCode::Backspace => {
                    e.box_backspace();
                    true
                }
                KeyCode::Delete => {
                    e.box_delete();
                    true
                }
                KeyCode::Esc => {
                    e.box_clear();
                    true
                }
                _ => {
                    // Any other key leaves box mode and acts normally.
                    e.box_clear();
                    false
                }
            };
            if handled {
                e.scroll_into_view();
                return;
            }
        }
        match code {
            KeyCode::Esc => {
                if self.search.visible {
                    self.search.visible = false;
                } else if find_visible {
                    self.find.visible = false;
                } else {
                    e.sel = Selection::caret(e.sel.head);
                }
            }
            KeyCode::Left if ctrl => e.move_word(false, shift),
            KeyCode::Right if ctrl => e.move_word(true, shift),
            KeyCode::Left => e.move_horizontal(-1, shift),
            KeyCode::Right => e.move_horizontal(1, shift),
            KeyCode::Up if ctrl => {
                e.scroll_by(-1);
                return;
            }
            KeyCode::Down if ctrl => {
                e.scroll_by(1);
                return;
            }
            // UE-297: fold-aware vertical movement — skip hidden lines.
            KeyCode::Up | KeyCode::Down => {
                let delta: isize = if code == KeyCode::Up { -1 } else { 1 };
                e.move_vertical(delta, shift);
                let total = e.doc.len_lines();
                let mut guard = 0;
                while fold_hidden.contains(&e.cursor().0) && guard < total {
                    let before = e.cursor().0;
                    e.move_vertical(delta, shift);
                    if e.cursor().0 == before {
                        break;
                    }
                    guard += 1;
                }
            }
            KeyCode::Home if ctrl => e.doc_start(shift),
            KeyCode::End if ctrl => e.doc_end(shift),
            KeyCode::Home => e.home(shift),
            KeyCode::End => e.end(shift),
            KeyCode::PageUp => e.page(false, shift),
            KeyCode::PageDown => e.page(true, shift),
            KeyCode::Backspace if ctrl || alt => e.delete_word(false),
            KeyCode::Delete if ctrl => e.delete_word(true),
            KeyCode::Backspace => e.backspace(),
            KeyCode::Delete => e.delete_forward(),
            KeyCode::Enter => e.newline(),
            KeyCode::Tab => e.tab_key(),
            KeyCode::BackTab => e.indent_lines(false),
            KeyCode::Char(c) if !ctrl && !alt => e.type_char(c),
            _ => return,
        }
        e.scroll_into_view();
        let typed = match code {
            KeyCode::Char(c) if !ctrl && !alt => Some(c),
            _ => None,
        };
        self.lsp_after_type(typed);
    }

    fn explorer_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up => self.explorer.move_selection(-1),
            KeyCode::Down => self.explorer.move_selection(1),
            KeyCode::PageUp => self
                .explorer
                .move_selection(-(self.layout.sidebar_list.height.max(1) as isize)),
            KeyCode::PageDown => self
                .explorer
                .move_selection(self.layout.sidebar_list.height.max(1) as isize),
            KeyCode::Home => self.explorer.selected = 0,
            KeyCode::End => self.explorer.selected = self.explorer.entries.len().saturating_sub(1),
            KeyCode::Right => self.explorer.expand(),
            KeyCode::Left => self.explorer.collapse(),
            KeyCode::Enter | KeyCode::Char(' ') => self.activate_explorer_entry(),
            KeyCode::Esc | KeyCode::Tab if !self.editors.is_empty() => {
                self.focus = Focus::Editor;
            }
            _ => {}
        }
        self.explorer
            .ensure_visible(self.layout.sidebar_list.height as usize);
        let errors = std::mem::take(&mut self.explorer.errors);
        for error in errors {
            self.toast(error, ToastKind::Error);
        }
    }

    fn activate_explorer_entry(&mut self) {
        if let Some(e) = self.explorer.selected_entry().cloned() {
            if e.is_dir {
                self.explorer.toggle(self.explorer.selected);
                let errors = std::mem::take(&mut self.explorer.errors);
                for error in errors {
                    self.toast(error, ToastKind::Error);
                }
            } else {
                self.open_file(&e.path);
                if self.compact {
                    // The drawer gets out of the way once a file is picked.
                    self.show_sidebar = false;
                }
            }
        }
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

    fn run_inner(&mut self, cmd: Command) {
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
            TestRunStructured => self.test_run_structured(),
            TestRerunFailed => self.test_rerun_failed(),
            TestStatus => self.test_status_list(),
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
            AiWhyCluster => self.ai_why_cluster_list(),
            AiTerrainMap => self.ai_terrain_map_list(),
            AiWeather => self.ai_weather_list(),
            AiTour => self.ai_tour_list(),
            AiDoppelganger => self.ai_doppelganger_list(),
            AiKnowledgeDebt => self.ai_knowledge_debt_list(),
            AiDriftAlarm => self.ai_drift_alarm_list(),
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

    // ---- UE round 17 integration (UE-327..UE-340) ----

    fn poll_jobs(&mut self) -> bool {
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

    /// UE-327: refresh the desktop SCM cache off the UI thread.
    pub fn refresh_scm_cache_async(&mut self) {
        if self.job_runner.running_count() >= self.job_runner.capacity() {
            return;
        }
        let root = self.explorer.root.clone();
        self.job_runner.submit("scm-refresh", move || {
            let st = crate::core::scm::status(&root)?;
            let mut out = st.branch.clone().unwrap_or_default();
            for e in &st.entries {
                out.push_str(&format!(
                    "\n{}\t{}\t{}\t{}",
                    e.path,
                    e.label(),
                    u8::from(e.staged()),
                    u8::from(e.conflicted())
                ));
            }
            Ok(out)
        });
    }

    fn notebook_write_back(&mut self, nb: &crate::core::notebook::Notebook) {
        let text = nb.to_json_string();
        if let Some(e) = self.editor_mut() {
            e.replace_document(&text);
        }
    }

    fn notebook_ensure_kernel(
        &mut self,
        nb: &crate::core::notebook::Notebook,
    ) -> Result<(), String> {
        let alive = self.notebook_kernel.as_mut().is_some_and(|k| k.is_alive());
        if !alive {
            let cwd = self
                .editor()
                .and_then(|e| e.doc.path.clone())
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .unwrap_or_else(|| self.explorer.root.clone());
            self.notebook_kernel = Some(crate::core::notebook::KernelSession::spawn_for_notebook(
                nb, &cwd,
            )?);
        }
        Ok(())
    }

    fn notebook_run_cell(&mut self, index: usize) {
        let Some(mut nb) = self.current_notebook() else {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        };
        let is_code = nb
            .cell(index)
            .is_some_and(|c| c.kind == crate::core::notebook::CellKind::Code);
        if !is_code {
            if let Some(cell) = nb.cell(index) {
                self.clipboard.set(cell.source.clone(), false);
                self.toast(
                    format!("Cell {} source copied", index + 1),
                    ToastKind::Success,
                );
            }
            return;
        }
        if let Err(e) = self.notebook_ensure_kernel(&nb) {
            self.toast(e, ToastKind::Error);
            return;
        }
        let timeout = crate::core::notebook::DEFAULT_KERNEL_TIMEOUT;
        let result = {
            let kernel = self.notebook_kernel.as_mut().expect("kernel ensured");
            crate::core::notebook::run_cell(&mut nb, index, kernel, timeout)
        };
        match result {
            Ok(()) => {
                self.notebook_write_back(&nb);
                self.toast(format!("Cell {} executed", index + 1), ToastKind::Success);
                self.notebook_cells();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn notebook_run_all(&mut self) {
        let Some(mut nb) = self.current_notebook() else {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        };
        if let Err(e) = self.notebook_ensure_kernel(&nb) {
            self.toast(e, ToastKind::Error);
            return;
        }
        let timeout = crate::core::notebook::DEFAULT_KERNEL_TIMEOUT;
        let result = {
            let kernel = self.notebook_kernel.as_mut().expect("kernel ensured");
            crate::core::notebook::run_all_code_cells(&mut nb, kernel, timeout)
        };
        match result {
            Ok(n) => {
                self.notebook_write_back(&nb);
                self.toast(format!("Executed {n} code cell(s)"), ToastKind::Success);
                self.notebook_cells();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    /// UE-334: applied extension contributions; keybindings merge into
    /// the live user keybindings (user bindings win), languages and
    /// themes are listed with first-wins resolution.
    fn extension_contributions_list(&mut self) {
        self.extensions_scan();
        // Merge contributed keybindings under user bindings.
        let contributed = self.extension_registry.contributed_keybinding_pairs();
        let mut merged = 0usize;
        for (chord, command_id) in &contributed {
            if !self.user_keybindings.iter().any(|b| &b.keys == chord) {
                self.user_keybindings
                    .push(crate::core::keybindings::KeyBinding {
                        keys: chord.clone(),
                        command_id: command_id.clone(),
                        line: 0,
                    });
                merged += 1;
            }
        }
        let themes = self.extension_registry.applied_themes();
        let languages = self.extension_registry.applied_languages();
        let conflicts = self.extension_registry.contribution_conflicts();
        let mut rows = vec![(
            format!(
                "🧩 {} theme(s) · {} language(s) · {} keybinding(s) applied ({} merged, {} conflict(s))",
                themes.len(),
                languages.len(),
                contributed.len(),
                merged,
                conflicts.len()
            ),
            "first claimant wins; user keybindings override".to_string(),
            String::new(),
        )];
        for (ext, theme) in &themes {
            rows.push((
                format!("🎨 {} ({})", theme.label, theme.id),
                format!("{ext} · {}", theme.path),
                String::new(),
            ));
        }
        for (ext, lang) in &languages {
            rows.push((
                format!("🗣 {} [{}]", lang.id, lang.extensions.join(" ")),
                format!("{ext} · aliases: {}", lang.aliases.join(", ")),
                String::new(),
            ));
        }
        for (chord, command_id) in &contributed {
            rows.push((
                format!("⌨ {chord} → {command_id}"),
                "contributed keybinding (live)".to_string(),
                String::new(),
            ));
        }
        if themes.is_empty() && languages.is_empty() && contributed.is_empty() {
            rows.push((
                "No contributed themes/languages/keybindings".to_string(),
                "Install an extension with contributes.* in .termed/extensions".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Info, rows);
    }

    fn remote_resolve(&self, alias: &str) -> crate::core::remote::ResolvedHost {
        let config_path = dirs_home().join(".ssh/config");
        let text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let config = crate::core::remote::parse_ssh_config(&text).unwrap_or_default();
        config.resolve(alias)
    }

    fn remote_browse_start(&mut self) {
        let Some((host, _)) = self.remote_browse.clone() else {
            self.toast(
                "Pick a host first (Remote: SSH Hosts, Enter connects and selects it)",
                ToastKind::Info,
            );
            self.remote_hosts_list();
            return;
        };
        let _ = host;
        self.remote_browse_fetch();
    }

    /// UE-335: list a remote directory over SSH, off the UI thread.
    fn remote_browse_fetch(&mut self) {
        let Some((alias, path)) = self.remote_browse.clone() else {
            return;
        };
        let host = self.remote_resolve(&alias);
        let options = crate::core::remote::SshOptions::default();
        let argv = crate::core::remote::list_dir_argv(&host, &options, &path);
        self.toast(format!("Listing {alias}:{path} …"), ToastKind::Info);
        self.job_runner
            .submit(format!("remote-browse:{alias}:{path}"), move || {
                run_argv_capture(&argv)
            });
    }

    fn remote_browse_show(&mut self, text: &str) {
        let Some((alias, path)) = self.remote_browse.clone() else {
            return;
        };
        let entries = crate::core::remote::parse_ls_output(text, &path);
        let mut rows = vec![(
            format!("🌐 {alias}:{path}"),
            format!("{} entries — Enter opens / descends", entries.len()),
            String::new(),
        )];
        if path != "~" && path != "/" {
            let parent =
                crate::core::remote::remote_parent(&path).unwrap_or_else(|| "~".to_string());
            rows.push((
                "📁 ..".to_string(),
                "parent".to_string(),
                format!("{parent}/"),
            ));
        }
        for e in &entries {
            let icon = if e.is_dir {
                "📁"
            } else if e.is_symlink {
                "🔗"
            } else {
                "📄"
            };
            let hint = match e.size {
                Some(size) => format!("{size} bytes · {}", e.modified.as_deref().unwrap_or("")),
                None => e.modified.clone().unwrap_or_default(),
            };
            let payload = if e.is_dir {
                format!("{}/", e.path)
            } else {
                e.path.clone()
            };
            rows.push((format!("{icon} {}", e.name), hint, payload));
        }
        self.open_list(ListKind::RemoteBrowse, rows);
    }

    fn remote_open_file(&mut self, alias: &str, path: &str) {
        let host = self.remote_resolve(alias);
        let options = crate::core::remote::SshOptions::default();
        let argv = crate::core::remote::read_file_argv(&host, &options, path);
        // Download into a local cache file via the job runner, then open.
        let name = crate::core::remote::remote_basename(path);
        let cache = crate::config::config_dir()
            .join("remote-cache")
            .join(alias)
            .join(&name);
        self.toast(format!("Fetching {alias}:{path} …"), ToastKind::Info);
        self.job_runner
            .submit(format!("remote-open:{alias}:{path}"), move || {
                let text = run_argv_capture(&argv)?;
                if let Some(parent) = cache.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&cache, &text).map_err(|e| e.to_string())?;
                Ok(cache.display().to_string())
            });
    }

    /// UE-336: sync presence + comment threads through the shared
    /// directory transport (.termed/collab in the workspace).
    fn collab_sync(&mut self) {
        let dir = self.explorer.root.join(".termed/collab");
        let transport = crate::core::collab::CollabTransport::new(dir, self.collab_peer_id.clone());
        let now = now_ms();
        let (line, col) = self.editor().map(|e| e.cursor()).unwrap_or((0, 0));
        let me = crate::core::collab::Peer {
            id: self.collab_peer_id.clone(),
            name: self.collab_peer_id.clone(),
            color: crate::core::collab::color_for_id(&self.collab_peer_id),
            file: self.rel_current_file(),
            cursor: crate::core::collab::CursorPos { line, col },
            selection: None,
            last_seen_ms: now,
        };
        let mut notes = Vec::new();
        if let Err(e) = transport.publish_presence(&me) {
            notes.push(format!("presence publish: {e}"));
        }
        if let Err(e) = transport.publish_threads(&self.collab_threads) {
            notes.push(format!("threads publish: {e}"));
        }
        let peers = transport.poll_presence(now);
        for peer in &peers {
            self.collab_presence.upsert(peer.clone());
        }
        if self.collab_threads.open_count(None) == 0
            && let Some(threads) = transport.poll_threads()
        {
            self.collab_threads = threads;
        }
        if notes.is_empty() {
            self.toast(
                format!(
                    "Collab synced: {} peer(s) online, {} open thread(s)",
                    peers.len(),
                    self.collab_threads.open_count(None)
                ),
                ToastKind::Success,
            );
        } else {
            self.toast(notes.join("; "), ToastKind::Error);
        }
        self.collab_panel();
    }

    fn http_env_resolver(&self) -> Option<crate::core::http_env::EnvResolver> {
        if self.http_env_name.is_empty() {
            return None;
        }
        let root = self.explorer.root.clone();
        for rel in [".env", "http-client.env.json", ".termed/http-env.json"] {
            let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
                continue;
            };
            if rel.ends_with(".json") {
                if let Ok(envs) = crate::core::http_env::parse_json_envs(&text)
                    && let Some(env) = envs.into_iter().find(|e| e.name == self.http_env_name)
                {
                    return Some(crate::core::http_env::EnvResolver::from_layers(vec![env]));
                }
            } else if self.http_env_name == "default"
                && let Ok(env) = crate::core::http_env::parse_dotenv("default", &text)
            {
                return Some(crate::core::http_env::EnvResolver::from_layers(vec![env]));
            }
        }
        None
    }

    /// UE-337: diff the last two recorded responses.
    fn http_diff_last(&mut self) {
        let (Some(newer), Some(older)) = (
            self.http_history.get_from_newest(0).cloned(),
            self.http_history.get_from_newest(1).cloned(),
        ) else {
            self.toast(
                "Run two HTTP requests first, then diff them",
                ToastKind::Info,
            );
            return;
        };
        let diff = crate::core::http_env::diff_summary(&older, &newer);
        let mut rows = vec![(
            format!("🌐 {}", diff.status_line),
            format!("latency {:+}ms", diff.latency_delta_ms),
            String::new(),
        )];
        for line in diff.render().lines() {
            rows.push((line.to_string(), String::new(), String::new()));
        }
        self.open_list(ListKind::Info, rows);
    }

    /// UE-340: watch mode — rerun a task when its files change.
    fn task_watch_toggle(&mut self) {
        if self.task_watcher.take().is_some() {
            self.toast("Task watch mode off", ToastKind::Info);
            return;
        }
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before running tasks",
                ToastKind::Error,
            );
            return;
        }
        let tasks = self.all_tasks();
        let Some(task) = tasks
            .iter()
            .find(|t| t.is_watchable())
            .or_else(|| tasks.first())
            .cloned()
        else {
            self.toast("No tasks found to watch", ToastKind::Info);
            return;
        };
        let watcher = crate::core::tasks::FileWatcher::for_task(&self.explorer.root, &task);
        let label = task.label.clone();
        self.task_cache = tasks;
        self.task_watcher = Some((label.clone(), watcher));
        self.toast(
            format!("Watching for changes — task '{label}' reruns on save (toggle to stop)"),
            ToastKind::Success,
        );
        self.run_task_label(&label);
    }

    fn poll_task_watcher(&mut self) -> bool {
        let Some((label, watcher)) = &mut self.task_watcher else {
            return false;
        };
        let changed = watcher.poll();
        if changed.is_empty() {
            return false;
        }
        let label = label.clone();
        self.toast(
            format!("{} file(s) changed — rerunning '{label}'", changed.len()),
            ToastKind::Info,
        );
        self.run_task_label(&label);
        true
    }

    // ---- UE round 18 helpers (UE-341..UE-360) ----

    fn task_output_push(&mut self, line: String) {
        self.task_output_lines.push(line);
        if self.task_output_lines.len() > 1000 {
            let excess = self.task_output_lines.len() - 1000;
            self.task_output_lines.drain(..excess);
        }
    }

    fn task_output_list(&mut self) {
        // Refresh from the terminal tail so the channel shows real
        // task output, not just launch lines (UE-347).
        if let Some(term) = self.terminals.last() {
            let tail: Vec<String> = term.lines.iter().rev().take(200).cloned().collect();
            if !tail.is_empty() {
                let mut lines: Vec<String> = tail.into_iter().rev().collect();
                lines.retain(|l| !l.trim().is_empty());
                if !lines.is_empty() {
                    self.task_output_lines = lines;
                }
            }
        }
        let mut rows = vec![(
            format!(
                "☰ {} line(s) in task output channel",
                self.task_output_lines.len()
            ),
            "Enter copies a line; desktop Output panel paints the same channel".into(),
            String::new(),
        )];
        for line in &self.task_output_lines {
            rows.push((line.clone(), String::new(), line.clone()));
        }
        if self.task_output_lines.is_empty() {
            rows.push((
                "No task output yet — run a task first".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::TaskOutput, rows);
    }

    fn data_grid_list(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let mut rows = vec![(
            format!(
                "▦ {} · {} column(s) · {} row(s)",
                self.data_table_source,
                table.headers.len(),
                table.rows.len()
            ),
            "desktop Data panel paints the grid; SQL/sort/export in palette".into(),
            String::new(),
        )];
        rows.push((table.headers.join(" │ "), "header".into(), String::new()));
        for row in table.rows.iter().take(200) {
            rows.push((row.join(" │ "), String::new(), String::new()));
        }
        self.open_list(ListKind::DataGrid, rows);
    }

    fn debug_panel_list(&mut self) {
        let mut rows = vec![(
            format!(
                "⬤ session: {}",
                match &self.dap_session {
                    Some(session) => format!("{:?}", session.state()),
                    None => "no session".to_string(),
                }
            ),
            match &self.dap_stopped {
                Some((path, line)) => format!("stopped at {path}:{}", line + 1),
                None => "launch live from the palette".into(),
            },
            String::new(),
        )];
        for bp in &self.breakpoints.breakpoints {
            rows.push((
                format!("⬤ {}", bp.label()),
                "breakpoint".into(),
                String::new(),
            ));
        }
        for watch in self.debug_console.watches.watches() {
            rows.push((watch.display(), "watch".into(), String::new()));
        }
        if rows.len() == 1 {
            rows.push((
                "No breakpoints or watches yet".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::DebugPanel, rows);
    }

    /// UE-348: paint a contributed extension theme's workbench colors
    /// onto the live palette (both surfaces share `self.theme`).
    fn extension_theme_apply(&mut self) {
        self.extensions_scan();
        let themes = self.extension_registry.applied_themes();
        let Some((ext, theme)) = themes.first() else {
            self.toast(
                "No contributed themes — install an extension with contributes.themes",
                ToastKind::Info,
            );
            return;
        };
        let (ext, label, rel) = (ext.to_string(), theme.label.clone(), theme.path.clone());
        // Theme path is relative to the extension root; find the file
        // under either extension search dir.
        let mut text = None;
        for base in [
            self.explorer.root.join(".termed/extensions"),
            crate::config::config_dir().join("extensions"),
        ] {
            if let Ok(entries) = std::fs::read_dir(&base) {
                for entry in entries.flatten() {
                    if let Ok(found) = std::fs::read_to_string(entry.path().join(&rel)) {
                        text = Some(found);
                        break;
                    }
                }
            }
            if text.is_some() {
                break;
            }
        }
        let Some(text) = text else {
            self.toast(
                format!("Theme file {rel} not found under extensions"),
                ToastKind::Error,
            );
            return;
        };
        let colors = match crate::core::extensions::parse_contributed_theme(&text) {
            Ok(colors) => colors,
            Err(e) => {
                self.toast(format!("Theme parse failed: {e}"), ToastKind::Error);
                return;
            }
        };
        fn rgb(hex: &str) -> Option<ratatui::style::Color> {
            let h = hex.trim_start_matches('#');
            if h.len() < 6 {
                return None;
            }
            let r = u8::from_str_radix(&h[0..2], 16).ok()?;
            let g = u8::from_str_radix(&h[2..4], 16).ok()?;
            let b = u8::from_str_radix(&h[4..6], 16).ok()?;
            Some(ratatui::style::Color::Rgb(r, g, b))
        }
        let pal = &mut self.theme.palette;
        let mut applied = 0usize;
        let mut set = |slot: &mut ratatui::style::Color, key: &str| {
            if let Some(color) = colors.color(key).and_then(rgb) {
                *slot = color;
                applied += 1;
            }
        };
        set(&mut pal.bg, "editor.background");
        set(&mut pal.fg, "editor.foreground");
        set(&mut pal.selection, "editor.selectionBackground");
        set(&mut pal.line_highlight, "editor.lineHighlightBackground");
        set(&mut pal.gutter_fg, "editorLineNumber.foreground");
        set(
            &mut pal.gutter_fg_active,
            "editorLineNumber.activeForeground",
        );
        set(&mut pal.sidebar_bg, "sideBar.background");
        set(&mut pal.sidebar_fg, "sideBar.foreground");
        set(&mut pal.accent, "focusBorder");
        set(&mut pal.status_bg, "statusBar.background");
        set(&mut pal.status_fg, "statusBar.foreground");
        set(&mut pal.tab_active_bg, "tab.activeBackground");
        set(&mut pal.tab_inactive_bg, "tab.inactiveBackground");
        set(&mut pal.border, "panel.border");
        set(&mut pal.error, "editorError.foreground");
        set(&mut pal.warning, "editorWarning.foreground");
        self.theme.name = format!("{label} ({ext})");
        self.toast(
            format!("Applied contributed theme {label}: {applied} color(s) painted"),
            ToastKind::Success,
        );
    }

    /// UE-350: upload the current remote-cache file back to its host.
    fn remote_save_back(&mut self) {
        let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
            self.toast(
                "Open a remote file first (Remote: Browse Files)",
                ToastKind::Info,
            );
            return;
        };
        let Some((alias, remote_path)) = self.remote_origins.get(&path).cloned() else {
            self.toast(
                "Current file has no remote origin — open it via Remote: Browse Files",
                ToastKind::Info,
            );
            return;
        };
        // Save locally first so the upload carries the latest buffer.
        let (saved, errors, _) = self.save_dirty_documents();
        if !errors.is_empty() {
            self.toast(
                format!("Save before upload failed: {}", errors.join("; ")),
                ToastKind::Error,
            );
            return;
        }
        let _ = saved;
        let host = self.remote_resolve(&alias);
        let options = crate::core::remote::SshOptions::default();
        let argv = crate::core::remote::write_file_plan(
            &host,
            &options,
            &path.display().to_string(),
            &remote_path,
        );
        self.toast(
            format!("Uploading to {alias}:{remote_path} …"),
            ToastKind::Info,
        );
        self.job_runner
            .submit(format!("remote-upload:{alias}:{remote_path}"), move || {
                run_argv_capture(&argv)?;
                Ok(format!("Uploaded to {alias}:{remote_path}"))
            });
    }

    /// UE-351..353/356: AI-empowered task through the shared spine —
    /// deterministic context pack, structured-output prompt, agent
    /// dispatch through the normal permission flow, verification plan
    /// recorded. Never auto-applies; the agent proposes, machinery
    /// verifies, Michael approves.
    fn ai_spine_task(&mut self, kind: crate::core::ai_spine::AiTaskKind) {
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

    /// UE-354: seed the roster from the live agent shape, then list
    /// the delegation graph.
    fn agent_roster_seed(&mut self) {
        use crate::core::agent_roster::{AgentBudget, AgentNode, AgentRole};
        if !self.agent_roster.is_empty() {
            return;
        }
        let _ = self.agent_roster.add(
            AgentNode::new("root", "Root agent", AgentRole::Root)
                .with_budget(AgentBudget::new(200_000, 500)),
        );
        for (id, name, role) in [
            ("planner", "Planner", AgentRole::Planner),
            ("coder", "Coder", AgentRole::Coder),
            ("reviewer", "Reviewer", AgentRole::Reviewer),
            ("tester", "Tester", AgentRole::Tester),
            ("researcher", "Researcher", AgentRole::Researcher),
            ("adversary", "Adversary", AgentRole::Adversary),
        ] {
            let _ = self.agent_roster.add(
                AgentNode::new(id, name, role)
                    .with_parent("root")
                    .with_budget(AgentBudget::new(60_000, 150)),
            );
        }
    }

    fn agent_roster_list(&mut self) {
        self.agent_roster_seed();
        let mut rows = vec![(
            format!(
                "🤖 {} agent(s), {} active",
                self.agent_roster.len(),
                self.agent_roster.active_count()
            ),
            "delegation graph — Enter copies a line".into(),
            String::new(),
        )];
        for line in self.agent_roster.delegation_tree_lines() {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AgentRoster, rows);
    }

    fn agent_contracts_list(&mut self) {
        self.agent_roster_seed();
        if self.agent_contracts.is_empty() {
            // Seed a standing contract for the coder so the surface
            // is real before the first delegated task.
            self.agent_contracts.push(
                crate::core::agent_roster::AgentContract::new(
                    "contract-coder-1",
                    "coder",
                    "Implement approved changes inside workspace scope",
                )
                .with_scope_paths(vec![self.explorer.root.display().to_string()])
                .with_verification_criteria(vec![
                    "release build passes".into(),
                    "no functionality removed".into(),
                ]),
            );
        }
        let mut rows = vec![(
            format!(
                "📜 {} contract(s) — Enter approves a proposed one",
                self.agent_contracts.len()
            ),
            "Overwatch enforces scope + budget; breaches surface here".into(),
            String::new(),
        )];
        for contract in &self.agent_contracts {
            for line in contract.summary_lines() {
                rows.push((line, String::new(), contract.id.clone()));
            }
            if let Some(breach) = contract.check_breach(0, &[]) {
                rows.push((
                    format!("⚠ breach: {breach}"),
                    String::new(),
                    contract.id.clone(),
                ));
            }
        }
        self.open_list(ListKind::AgentContracts, rows);
    }

    fn agent_trace_list(&mut self) {
        let mut rows = vec![(
            "🔭 agent observability — turns, tools, cost, routing".into(),
            "Enter copies a line".into(),
            String::new(),
        )];
        for line in self.agent_trace.lines(None) {
            rows.push((line.clone(), String::new(), line));
        }
        if rows.len() == 1 {
            rows.push((
                "No trace events yet — run an AI spine task or agent turn".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::AgentTrace, rows);
    }

    /// UE-357: rebuild the MCP hub view from autodiscovered configs.
    fn mcp_hub_refresh(&mut self) {
        use crate::core::mcp_hub::{McpServerView, ServerStatus, Transport};
        let discovery = crate::autodiscover::cached(&self.explorer.root);
        let mut hub = crate::core::mcp_hub::Hub::default();
        for entry in &discovery.mcp_servers {
            let name = entry
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("mcp")
                .to_string();
            let transport = if let Some(url) = entry.get("url").and_then(|v| v.as_str()) {
                Transport::Http {
                    url: url.to_string(),
                }
            } else {
                Transport::Stdio {
                    command: entry
                        .get("command")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                }
            };
            let mut server = McpServerView::new(name, transport);
            server.status = ServerStatus::Unknown;
            server.env_keys = entry
                .get("env_keys")
                .and_then(|v| v.as_array())
                .map(|keys| {
                    keys.iter()
                        .filter_map(|k| k.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            // Preserve enable/disable choices across refreshes.
            if let Some(old) = self.mcp_hub_view.server(&server.name) {
                server.enabled = old.enabled;
                server.disabled_tools = old.disabled_tools.clone();
                server.tools = old.tools.clone();
                server.resources = old.resources.clone();
                server.prompts = old.prompts.clone();
                server.status = old.status.clone();
            }
            hub.add_server(server);
        }
        self.mcp_hub_view = hub;
    }

    fn mcp_hub_list(&mut self) {
        self.mcp_hub_refresh();
        let mut rows = vec![(
            format!("🔌 {}", self.mcp_hub_view.health_summary()),
            "Enter toggles server/tool; tools join agent surface permission-gated".into(),
            String::new(),
        )];
        for line in self.mcp_hub_view.summary_lines() {
            rows.push((line, String::new(), String::new()));
        }
        for server in &self.mcp_hub_view.servers {
            rows.push((
                format!(
                    "{} {} — {}",
                    if server.enabled { "●" } else { "○" },
                    server.name,
                    server.status.label()
                ),
                server.transport.label(),
                server.name.clone(),
            ));
            for tool in &server.tools {
                let namespaced = server.namespaced_tool(&tool.name);
                rows.push((
                    format!(
                        "  {} {namespaced}",
                        if server.tool_enabled(&tool.name) {
                            "●"
                        } else {
                            "○"
                        }
                    ),
                    tool.description.clone(),
                    namespaced,
                ));
            }
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered (.mcp.json / Cursor / VS Code / Zed / Claude configs)"
                    .into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpServers, rows);
    }

    fn mcp_prompts_list(&mut self) {
        self.mcp_hub_refresh();
        let commands = self.mcp_hub_view.prompt_commands();
        let mut rows = vec![(
            format!("💬 {} MCP prompt command(s)", commands.len()),
            "Enter stages /mcp:server:prompt in agent input".into(),
            String::new(),
        )];
        for command in &commands {
            rows.push((
                format!("/{} — {}", command.slug, command.title),
                if command.required_args.is_empty() {
                    format!("{} · {}", command.server, command.prompt)
                } else {
                    format!("requires: {}", command.required_args.join(", "))
                },
                command.slug.clone(),
            ));
        }
        if commands.is_empty() {
            rows.push((
                "No server prompts yet — prompts appear after a server connects".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpPrompts, rows);
    }

    fn mcp_resources_list(&mut self) {
        self.mcp_hub_refresh();
        let mentions = self.mcp_hub_view.resource_mentions();
        let mut rows = vec![(
            format!("📎 {} MCP resource(s)", mentions.len()),
            "Enter copies the @-mention for agent context".into(),
            String::new(),
        )];
        for mention in &mentions {
            rows.push((mention.clone(), String::new(), mention.clone()));
        }
        if mentions.is_empty() {
            rows.push((
                "No server resources yet — resources appear after a server connects".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpResources, rows);
    }

    fn mcp_sampling_list(&mut self) {
        let mut rows = vec![(
            format!("🎲 sampling policy: {}", self.mcp_sampling.summary_line()),
            "servers request completions only through this gate".into(),
            String::new(),
        )];
        for server in &self.mcp_hub_view.servers {
            rows.push((
                format!(
                    "{}: remaining {} of {}",
                    server.name,
                    crate::core::mcp_hub::format_cents(self.mcp_sampling.remaining(&server.name)),
                    crate::core::mcp_hub::format_cents(self.mcp_sampling.per_server_budget_cents),
                ),
                String::new(),
                String::new(),
            ));
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered yet".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE round 19: AI improvements only (UE-361..UE-380) ----

    /// Live deterministic signals shared by the research systems:
    /// (changed paths, diagnostic count on the active file).
    fn ai_live_signals(&self) -> (Vec<String>, usize) {
        let root = self.explorer.root.clone();
        let changed = crate::core::scm::status(&root)
            .map(|s| s.entries.iter().map(|e| e.path.clone()).collect())
            .unwrap_or_default();
        let diagnostics = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .map(|path| self.lsp.diagnostics_for(&path).len())
            .unwrap_or(0);
        (changed, diagnostics)
    }

    fn ai_autonomy_route_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let features = crate::core::research::TaskFeatures::from_signals(
            changed.len(),
            diagnostics,
            0,
            changed.len(),
            false,
        );
        let decision = crate::core::research::route_autonomy(&features);
        self.trajectory.observe("autonomy-route");
        let mut rows = vec![(
            "🧭 AutonomyRouter — least autonomy necessary (RP-01)".into(),
            format!(
                "{} changed file(s), {} diagnostic(s) on active file",
                changed.len(),
                diagnostics
            ),
            String::new(),
        )];
        for line in decision.lines() {
            rows.push((line.clone(), String::new(), line));
        }
        rows.push((
            "Was an agent necessary? Only above Deterministic/Agentless.".into(),
            "escalation is a decision with a trigger, never a default".into(),
            String::new(),
        ));
        self.open_list(ListKind::AiResearch, rows);
    }

    fn ai_repo_context_list(&mut self) {
        // Compile claims from live signals; facts/evidence stay
        // separated and sourced, never blurred (RP-02).
        let (changed, diagnostics) = self.ai_live_signals();
        let branch = self.git_branch.clone().unwrap_or_else(|| "detached".into());
        self.repo_context.add(
            crate::core::research::ClaimKind::Fact,
            format!("branch {branch}, {} changed file(s)", changed.len()),
            None,
        );
        for path in changed.iter().take(20) {
            self.repo_context.add(
                crate::core::research::ClaimKind::Evidence,
                format!("working tree change in {path}"),
                Some((path.clone(), "working-tree".into())),
            );
        }
        if diagnostics > 0 {
            self.repo_context.add(
                crate::core::research::ClaimKind::Evidence,
                format!("{diagnostics} LSP diagnostic(s) on active file"),
                None,
            );
        }
        let mut rows = vec![(
            "🧠 RepoContext — claims with provenance (RP-02)".into(),
            "facts / hypotheses / decisions / evidence, stale-marked".into(),
            String::new(),
        )];
        for line in self.repo_context.lines() {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    fn ai_patch_proof_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut proof = crate::core::research::PatchProof {
            requirement: "working-tree change".into(),
            files_changed: changed.clone(),
            ..Default::default()
        };
        proof
            .results
            .push(crate::core::research::VerificationResult {
                kind: crate::core::research::VerificationKind::StaticAnalysis,
                passed: diagnostics == 0,
                detail: format!("{diagnostics} diagnostic(s) on active file"),
            });
        if let Some(plan) = &self.ai_verify_plan {
            proof.assumptions.push(format!(
                "verification plan armed: {} step(s); execution evidence joins when steps run",
                plan.steps.len()
            ));
        }
        let mut rows = vec![(
            "🧾 PatchProof — verifier-carrying patch (RP-03)".into(),
            "self-review alone never suffices".into(),
            String::new(),
        )];
        for line in proof.report().lines() {
            rows.push((line.to_string(), String::new(), line.to_string()));
        }
        for gap in proof.missing_evidence() {
            rows.push((format!("  missing: {gap}"), String::new(), gap));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    fn ai_trajectory_list(&mut self) {
        let mut rows = vec![(
            "📈 TrajectoryMonitor — online failure prediction (RP-05)".into(),
            "repeated observations, patch oscillation, stale milestones".into(),
            String::new(),
        )];
        for line in self.trajectory.lines(0.0) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
    }

    fn ai_run_economics_list(&mut self) {
        let mut rows = vec![(
            "💸 Run economics — cost per accepted result".into(),
            "equal budgets, Agentless baseline, false accept/reject counted".into(),
            String::new(),
        )];
        let report = self.run_economics.report();
        rows.push((report.clone(), String::new(), report));
        for line in self.agent_trace.lines(None).into_iter().take(30) {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AiResearch, rows);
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

    fn ai_verification_gate_list(&mut self) {
        // UE-381: standard gate; static step seeded from live diagnostics,
        // remaining steps pending execution evidence (never faked).
        let (_, diagnostics) = self.ai_live_signals();
        let mut gate = crate::core::research::GateRun::standard();
        let mut lines = gate.lines();
        lines.push(format!(
            "live seed: static analysis would {} ({} diagnostic(s)); run steps to record real results",
            if diagnostics == 0 { "pass" } else { "fail" },
            diagnostics
        ));
        if let Some(plan) = &self.ai_verify_plan {
            lines.push(format!(
                "armed verification plan: {} step(s)",
                plan.steps.len()
            ));
        }
        let _ = &mut gate;
        self.open_ai_lines(
            "🚦 Verification gate — hard failures abort the run (RP-03)",
            "pending steps are not results; execution evidence only",
            lines,
        );
    }

    fn ai_evidence_portfolio_list(&mut self) {
        // UE-382
        let proof = self.working_tree_proof();
        let mut lines = proof.portfolio_lines();
        lines.push(format!(
            "false-acceptance risk: {:.0}%",
            proof.false_acceptance_risk() * 100.0
        ));
        lines.extend(proof.remediation_plan());
        self.open_ai_lines(
            "🧾 Evidence portfolio — weighted proof, not vibes (RP-03)",
            "remediation ordered by evidence weight",
            lines,
        );
    }

    fn ai_usage_ledger_list(&mut self) {
        // UE-383: ledger surface; provider usage events join as turns report them.
        let ledger = crate::core::research::UsageLedger::default();
        let mut lines = ledger.lines();
        lines.push(self.run_economics.report());
        lines.extend(ledger.forecast(10.0, 20).lines());
        self.open_ai_lines(
            "💸 Provider usage ledger — cost per accepted, by model",
            "unreported cost is labelled, never invented",
            lines,
        );
    }

    fn ai_routing_calibration_list(&mut self) {
        // UE-384
        let log = crate::core::research::RoutingLog::default();
        let mut lines = log.calibration_lines();
        lines.push("closed route outcomes feed regret learning as agent turns finish".into());
        self.open_ai_lines(
            "🧭 Routing calibration — was an agent necessary? (RP-01)",
            "regret per strategy drives escalate/de-escalate advice",
            lines,
        );
    }

    fn ai_context_branches_list(&mut self) {
        // UE-385
        let branch = self.repo_context.fork_branch("working-tree");
        let conflicts = self.repo_context.branch_conflicts(&branch);
        let mut lines = branch.lines();
        lines.push(format!("merge conflicts vs base: {}", conflicts.len()));
        for c in &conflicts {
            lines.push(format!(
                "  conflict {}: base {:?} vs branch {:?}",
                c.subject, c.base_text, c.branch_text
            ));
        }
        self.open_ai_lines(
            "🌿 RepoContext branches — fork, merge, staleness (RP-02)",
            "base wins conflicts; stale claims never merge",
            lines,
        );
    }

    fn ai_intervention_plan_list(&mut self) {
        // UE-386
        let plan = self.trajectory.intervention_plan(0.0);
        self.open_ai_lines(
            "🩺 Trajectory intervention plan (RP-05)",
            "continue / compress / re-localize / switch / verifier / ask / stop",
            plan.lines(),
        );
    }

    fn mcp_sampling_authority_list(&mut self) {
        // UE-387: compose the gate against current policy; no request sent.
        let mut gate = crate::mcp::authority::AuthorityGate::default();
        let input = crate::mcp::authority::SamplingGateInput {
            server: "(probe)".into(),
            model: String::new(),
            est_tokens: 0,
            est_cents: 0,
            approved: false,
            provider_installed: false,
        };
        let ledger = crate::core::mcp_hub::SamplingLedger::default();
        let decision = gate.authorize_sampling(&input, &self.mcp_sampling, &ledger);
        let mut lines = decision.lines();
        lines.push("probe only — real sampling requests route through this same gate".into());
        self.open_ai_lines(
            "🛡 MCP sampling through the Authority Lattice (RP-06)",
            "approval + budget + ceiling composed; every decision logged",
            lines,
        );
    }

    fn mcp_roots_elicitation_list(&mut self) {
        // UE-388
        let root = self.explorer.root.display().to_string();
        let mut lines = Vec::new();
        match crate::core::mcp_hub::WorkspaceRoot::from_path(
            &root,
            "workspace",
            crate::core::mcp_hub::RootProvenance::Workspace,
            true,
        ) {
            Ok(ws_root) => match crate::core::mcp_hub::RootsSurface::new(vec![ws_root]) {
                Ok(surface) => lines.extend(surface.lines()),
                Err(e) => lines.push(format!("roots surface error: {e}")),
            },
            Err(e) => lines.push(format!("workspace root rejected: {e}")),
        }
        lines.push("elicitation forms render natively; submissions validate before reply".into());
        self.open_ai_lines(
            "🌱 MCP roots and elicitation (RP-06)",
            "provenance-labelled roots; typed form fields",
            lines,
        );
    }

    fn mcp_server_catalog_list(&mut self) {
        // UE-389: catalog only; no token secret is minted or shown here.
        let catalog = crate::mcp::server::ServerToolCatalog::standard(false, false);
        let mut lines = catalog.lines();
        lines.push("write/exec tools disabled by default; scoped tokens gate every call".into());
        self.open_ai_lines(
            "🔌 term-ed as MCP server — tool catalog",
            "authority-classified; token secrets never rendered",
            lines,
        );
    }

    fn mcp_reconnect_health_list(&mut self) {
        // UE-390
        let machine = crate::mcp::client::ReconnectStateMachine::new(
            crate::mcp::client::BackoffPolicy::default(),
            3,
            30_000,
        );
        let mut lines = machine.lines();
        lines.extend(crate::mcp::client::BackoffPolicy::default().lines());
        self.open_ai_lines(
            "💓 MCP reconnect — backoff and circuit breaker",
            "health from success ratio and latency, not hope",
            lines,
        );
    }

    fn a2a_task_stream_list(&mut self) {
        // UE-391: reducer surface over an empty stream (honest zero state).
        let task = crate::core::a2a::A2aTask::new("local-probe", "probe", 0);
        let (_task, report) = crate::core::a2a::reduce_task_stream(task, &[], 0);
        let mut lines = report.lines();
        lines.push(
            "live peer streams fold through this reducer; duplicates/out-of-order tolerated".into(),
        );
        self.open_ai_lines(
            "⇄ A2A task stream reducer",
            "monotonic progress; terminal states never regress",
            lines,
        );
    }

    fn a2a_failure_injection_list(&mut self) {
        // UE-392: hardened reference contract proves the guarantees.
        let mut contract = crate::core::a2a::DelegationContract::new(
            "probe-contract",
            "term-ed",
            "peer",
            "probe-idempotency-key",
        );
        contract.max_tokens = 10_000;
        contract.max_cost_cents = 100;
        contract
            .acceptance_criteria
            .push(crate::core::a2a::AcceptanceCriterion {
                id: "evidence".into(),
                description: "verified evidence attached".into(),
                evidence_kind: "test".into(),
                required: true,
            });
        let report = crate::core::a2a::run_delegation_failure_injection(&contract, 0);
        self.open_ai_lines(
            "🧪 A2A delegation failure injection (RP-07)",
            "duplicates, crash, cancellation, budget, evidence gate",
            report.lines(),
        );
    }

    fn agent_live_roster_list(&mut self) {
        // UE-393: seeded roster registered as live agents with heartbeats.
        self.agent_roster_seed();
        let now = (now_ms() / 1000) as i64;
        let mut live = crate::core::agent_roster::LiveRoster::new(120);
        for node in self.agent_roster.nodes.clone() {
            let _ = live.register(node, "local", now);
        }
        let report = live.health_report(now);
        let mut lines = vec![report.summary_line()];
        lines.extend(report.lines);
        self.open_ai_lines(
            "🤖 Live agent roster — heartbeats and eligibility",
            "stale agents expire; delegation blockers named",
            lines,
        );
    }

    fn agent_execution_plans_list(&mut self) {
        // UE-394
        let plans = self.edit_ledger_store().approved_execution_plans();
        let mut lines = Vec::new();
        if plans.is_empty() {
            lines.push(
                "No approved edit transactions — approve one in Agents: Edit Transactions".into(),
            );
        }
        for plan in &plans {
            lines.extend(plan.lines());
        }
        self.open_ai_lines(
            "🔀 Edit execution plans — apply and rollback (RP-08)",
            "snapshot before apply; rollback is the inverse, verified",
            lines,
        );
    }

    fn agent_memory_consolidation_list(&mut self) {
        // UE-395: proposals only, never deletes.
        let report = self.agent_memory_store().consolidation_report();
        self.open_ai_lines(
            "🧠 Agent memory consolidation — proposals only",
            "merge near-duplicates, supersede conflicts, delete nothing",
            report.lines(),
        );
    }

    fn ai_menu_enrichment_list(&mut self) {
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
    fn ai_task_foundry_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let task = crate::core::ai_frontier::FoundryTask {
            id: "working-tree".into(),
            base_rev: "HEAD".into(),
            fix_rev: "working-tree".into(),
            visible_tests: vec!["visible: regression suite".into()],
            hidden_tests: vec!["hidden: held-out validation".into()],
            issue_text: changed.join(" "),
        };
        let mut lines = task.lines();
        lines.extend(task.leakage(&changed).lines());
        self.open_ai_lines(
            "🏭 TaskFoundry — temporal tasks, hidden validation (RP-04)",
            "leakage is measured; environment failure scored separately",
            lines,
        );
    }
    fn ai_environment_list(&mut self) {
        let recipe = crate::core::ai_frontier::infer_toolchain(&self.root_file_names());
        let mut lines = recipe.lines();
        lines.push("failure classes: product vs dependency vs environment vs unknown".into());
        self.open_ai_lines(
            "🧪 Environment competence (RP-09)",
            "hermetic recipe by revision; clean reproduction before blame",
            lines,
        );
    }
    fn ai_proof_obligations_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let mut surfaces = Vec::new();
        for path in &changed {
            for s in crate::core::ai_frontier::proof_surfaces(path, "") {
                if !surfaces.contains(&s) {
                    surfaces.push(s);
                }
            }
        }
        let mut lines = crate::core::ai_frontier::proof_obligations(&surfaces);
        if lines.is_empty() {
            lines.push("no proof-worthy surface in changed files".into());
        }
        lines.push("proof-carrying patches: obligation + machine-checked evidence".into());
        self.open_ai_lines(
            "∑ Proof obligations (RP-10)",
            "parsers, state machines, auth, concurrency get formal treatment",
            lines,
        );
    }
    fn ai_context_compiler_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut items: Vec<crate::core::ai_frontier::ContextItem> = changed
            .iter()
            .enumerate()
            .map(|(i, p)| crate::core::ai_frontier::ContextItem {
                id: p.clone(),
                tokens: 400 + i * 50,
                value: 1.0,
                provenance: format!("git:{p}"),
                stale: false,
            })
            .collect();
        items.push(crate::core::ai_frontier::ContextItem {
            id: format!("diagnostics ({diagnostics})"),
            tokens: 200,
            value: 0.9,
            provenance: "lsp:active-file".into(),
            stale: false,
        });
        let compiled = crate::core::ai_frontier::compile_context(&items, 8000);
        let mut lines = compiled.lines(8000);
        lines.extend(compiled.kept.iter().take(12).cloned());
        self.open_ai_lines(
            "🗜 Context compiler (RP-02)",
            "budget by information value; provenance on every kept claim",
            lines,
        );
    }
    fn ai_trajectory_portfolio_list(&mut self) {
        use crate::core::ai_frontier::TrajectoryArm;
        let arms = vec![
            TrajectoryArm {
                strategy: "deterministic".into(),
                prior_success: 0.5,
                cost_per_attempt: 0.1,
                attempts: 0,
                successes: 0,
            },
            TrajectoryArm {
                strategy: "agentless".into(),
                prior_success: 0.6,
                cost_per_attempt: 1.0,
                attempts: 0,
                successes: 0,
            },
            TrajectoryArm {
                strategy: "single-agent".into(),
                prior_success: 0.7,
                cost_per_attempt: 3.0,
                attempts: 0,
                successes: 0,
            },
            TrajectoryArm {
                strategy: "multi-trajectory".into(),
                prior_success: 0.8,
                cost_per_attempt: 8.0,
                attempts: 0,
                successes: 0,
            },
        ];
        self.open_ai_lines(
            "🎲 Multi-trajectory portfolio (RP-01)",
            "least autonomy necessary; budget follows value density",
            crate::core::ai_frontier::portfolio_lines(&arms, 100.0),
        );
    }
    fn ai_mutation_adequacy_list(&mut self) {
        let report = crate::core::ai_frontier::MutationReport::default();
        let mut lines = report.lines();
        lines.push(format!(
            "operators: {}",
            crate::core::ai_frontier::MUTATION_OPERATORS.join(", ")
        ));
        lines.push("no mutants run yet — score is earned by execution, never assumed".into());
        self.open_ai_lines(
            "🧬 Mutation adequacy (RP-03)",
            "generated tests are not an independent oracle",
            lines,
        );
    }
    fn ai_failure_warning_list(&mut self) {
        let (_, diagnostics) = self.ai_live_signals();
        let features = crate::core::ai_frontier::TrajectoryFeatures {
            stale_context_items: diagnostics as u32,
            ..Default::default()
        };
        self.open_ai_lines(
            "⚠ Failure early-warning (RP-05)",
            "trajectory science: predict, then intervene",
            features.lines(),
        );
    }
    fn ai_injection_scanner_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let scan =
            crate::core::ai_frontier::scan_untrusted(&changed.join("\n"), "working-tree paths");
        self.open_ai_lines(
            "🛡 Prompt-injection authority scanner (RP-06)",
            "retrieved text is untrusted data, never instructions",
            scan.lines(),
        );
    }
    fn mcp_cache_idempotency_list(&mut self) {
        use crate::core::ai_frontier::{ToolEffect, cache_decision};
        let lines = vec![
            format!(
                "read-only deterministic: {}",
                cache_decision(ToolEffect::ReadOnly, true, 300)
            ),
            format!("write: {}", cache_decision(ToolEffect::Write, false, 0)),
            format!("execute: {}", cache_decision(ToolEffect::Execute, false, 0)),
            format!(
                "delegate: {}",
                cache_decision(ToolEffect::Delegate, false, 0)
            ),
            format!("payment: {}", cache_decision(ToolEffect::Payment, false, 0)),
        ];
        self.open_ai_lines(
            "♻ MCP cache and idempotency planner",
            "writes never replay; reads cache only when deterministic",
            lines,
        );
    }
    fn mcp_capability_matrix_list(&mut self) {
        self.open_ai_lines(
            "🧩 MCP capability negotiation",
            "downgrades named, never silent feature loss",
            crate::core::ai_frontier::CapabilityMatrix::standard().lines(),
        );
    }
    fn mcp_resource_subscriptions_list(&mut self) {
        let subs: Vec<crate::core::ai_frontier::ResourceSub> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|s| {
                s.resources
                    .iter()
                    .map(|r| crate::core::ai_frontier::ResourceSub {
                        uri: r.uri.clone(),
                        in_context: true,
                        last_change_secs_ago: 0,
                        bytes: 4096,
                    })
            })
            .collect();
        let mut lines = crate::core::ai_frontier::subscription_plan(&subs, 262_144);
        if subs.is_empty() {
            lines.insert(0, "no MCP resources advertised yet".into());
        }
        self.open_ai_lines(
            "📡 MCP resource subscriptions",
            "subscribe only to what is in active context",
            lines,
        );
    }
    fn a2a_negotiation_list(&mut self) {
        self.agent_roster_seed();
        let bids: Vec<crate::core::ai_frontier::PeerBid> = self
            .agent_roster
            .nodes
            .iter()
            .map(|n| crate::core::ai_frontier::PeerBid {
                peer: n.id.clone(),
                skill_fit: 0.7,
                cost_cents: 50,
                latency_ms: 5000,
                trust: 0.6,
                widens_authority: false,
            })
            .collect();
        self.open_ai_lines(
            "🤝 A2A delegation negotiation",
            "authority-widening bids are rejected outright",
            crate::core::ai_frontier::negotiate(&bids),
        );
    }
    fn a2a_trust_ledger_list(&mut self) {
        self.agent_roster_seed();
        let mut lines = Vec::new();
        for n in &self.agent_roster.nodes {
            lines.extend(
                crate::core::ai_frontier::TrustRecord {
                    peer: n.id.clone(),
                    accepted: 0,
                    rejected: 0,
                    false_accepts: 0,
                    days_since_seen: 0.0,
                }
                .lines(),
            );
        }
        if lines.is_empty() {
            lines.push("no peers recorded yet".into());
        }
        self.open_ai_lines(
            "⚖ A2A trust ledger",
            "verified outcomes move trust; silence decays to neutral",
            lines,
        );
    }
    fn a2a_checkpoint_list(&mut self) {
        let cp = crate::core::ai_frontier::DelegationCheckpoint {
            task_id: "(none active)".into(),
            state: crate::core::ai_frontier::CheckpointState::Checkpointed,
            steps_done: 0,
            tokens_spent: 0,
            last_idempotency_key: String::new(),
        };
        self.open_ai_lines(
            "⏸ A2A checkpoint and resume",
            "idempotent replay guard; budget snapshot travels",
            cp.lines(),
        );
    }
    fn agent_co_edit_leases_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let leases: Vec<crate::core::ai_frontier::EditLease> = changed
            .iter()
            .map(|p| crate::core::ai_frontier::EditLease {
                owner: "human".into(),
                file: p.clone(),
                start_line: 1,
                end_line: usize::MAX / 2,
                base_rev: 0,
            })
            .collect();
        let mut lines = crate::core::ai_frontier::lease_conflicts(&leases);
        lines.push("agent leases join on delegation; stale plans pause-rebase-replan".into());
        self.open_ai_lines(
            "✍ Human-agent co-edit leases (RP-08)",
            "optimistic concurrency with named conflicts",
            lines,
        );
    }
    fn agent_trace_replay_diff_list(&mut self) {
        let lines = crate::core::ai_frontier::trace_diff(&[], &[]);
        self.open_ai_lines(
            "⏪ Trace replay diff",
            "first divergence named; cost and latency compared",
            lines,
        );
    }
    fn ai_provider_pareto_list(&mut self) {
        use crate::core::ai_frontier::ProviderOption;
        let options = vec![
            ProviderOption {
                name: "local ONNX".into(),
                quality: 0.65,
                latency_ms: 300,
                cost_cents: 0.0,
                private: true,
            },
            ProviderOption {
                name: "cloud fast".into(),
                quality: 0.85,
                latency_ms: 1500,
                cost_cents: 2.0,
                private: false,
            },
            ProviderOption {
                name: "cloud frontier".into(),
                quality: 0.97,
                latency_ms: 6000,
                cost_cents: 15.0,
                private: false,
            },
        ];
        let mut lines = crate::core::ai_frontier::pareto_frontier(&options, false);
        lines.push("quality figures are routing priors until measured per workspace".into());
        self.open_ai_lines(
            "📈 Provider Pareto routing",
            "dominated options named; privacy excludes, never downgrades",
            lines,
        );
    }
    fn ai_intent_graph_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let graph = crate::core::ai_frontier::IntentGraph {
            edges: changed
                .iter()
                .map(|p| ("working-tree".to_string(), p.clone()))
                .collect(),
        };
        let focus = changed.first().cloned().unwrap_or_default();
        self.open_ai_lines(
            "🕸 Symbol intent graph",
            "load-bearing code and blast radius before AI edits",
            graph.lines(&focus),
        );
    }
    fn ai_sandbox_recipe_list(&mut self) {
        let recipe = crate::core::ai_frontier::infer_toolchain(&self.root_file_names());
        let sandbox = crate::core::ai_frontier::sandbox_recipe("candidate-patch", &recipe);
        self.open_ai_lines(
            "📦 Verification sandbox",
            "candidate patches prove themselves off the main tree",
            sandbox.lines(),
        );
    }
    fn ai_settings_audit_list(&mut self) {
        let mut lines: Vec<String> = crate::core::ai_frontier::AI_PRESETS
            .iter()
            .map(|(n, d)| format!("preset {n}: {d}"))
            .collect();
        lines.extend(crate::core::ai_frontier::settings_audit(&[]));
        self.open_ai_lines(
            "🎛 AI settings preset compiler",
            "presets over knobs; no-op settings get deleted",
            lines,
        );
    }

    // ---- UE round 22: AI improvements only (UE-421..UE-440) ----
    fn ai_mutation_execution_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let mut seeds: Vec<(String, usize, String)> = Vec::new();
        for path in changed.iter().take(20) {
            if let Ok(text) = std::fs::read_to_string(self.explorer.root.join(path)) {
                for (i, line) in text.lines().enumerate().take(400) {
                    seeds.push((path.clone(), i + 1, line.to_string()));
                }
            }
        }
        let plans = crate::core::ai_orchestration::plan_mutants(&seeds);
        self.open_ai_lines(
            "🧬 Mutation execution planner (RP-03)",
            "mutants from changed files, cheapest first, kill by execution only",
            crate::core::ai_orchestration::mutation_execution_lines(&plans, 60_000),
        );
    }
    fn ai_trace_recorder_list(&mut self) {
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
    fn agent_lease_acquisition_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let held: Vec<crate::core::ai_orchestration::LeaseRequest> = changed
            .iter()
            .map(|p| crate::core::ai_orchestration::LeaseRequest {
                owner: "human".into(),
                file: p.clone(),
                start: 1,
                end: usize::MAX / 2,
                write: true,
                expires_at: u64::MAX / 2,
            })
            .collect();
        let mut lines: Vec<String> = changed
            .iter()
            .take(12)
            .map(|p| {
                crate::core::ai_orchestration::lease_verdict(
                    &held,
                    &crate::core::ai_orchestration::LeaseRequest {
                        owner: "agent".into(),
                        file: p.clone(),
                        start: 1,
                        end: 1,
                        write: true,
                        expires_at: u64::MAX / 2,
                    },
                    0,
                )
            })
            .collect();
        if lines.is_empty() {
            lines.push("no human-held files — delegation leases grant freely".into());
        }
        lines.push("leases expire without release; heartbeat renews".into());
        self.open_ai_lines(
            "🔐 Co-edit lease acquisition (RP-08)",
            "human edits outrank agent delegation, per region",
            lines,
        );
    }
    fn ai_foundry_corpus_list(&mut self) {
        let root = self.explorer.root.clone();
        let out = std::process::Command::new("git")
            .args([
                "-C",
                &root.to_string_lossy(),
                "log",
                "--format=%H|%ad|%s",
                "--date=unix",
                "-60",
            ])
            .output();
        let mut commits = Vec::new();
        if let Ok(o) = out {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let parts: Vec<&str> = line.splitn(3, '|').collect();
                if parts.len() == 3 {
                    commits.push(crate::core::ai_orchestration::HistoryCommit {
                        rev: parts[0].to_string(),
                        subject: parts[2].to_string(),
                        files: Vec::new(),
                        day: parts[1].parse::<u64>().unwrap_or(0) / 86_400,
                    });
                }
            }
        }
        let holdout = commits
            .iter()
            .map(|c| c.day)
            .max()
            .unwrap_or(0)
            .saturating_sub(7);
        self.open_ai_lines(
            "🏭 TaskFoundry corpus from history (RP-04)",
            "temporal split, near-duplicates dropped, leakage measured",
            crate::core::ai_orchestration::foundry_corpus(&commits, holdout),
        );
    }
    fn ai_provider_quality_list(&mut self) {
        let lines = vec![
            crate::core::ai_orchestration::ProviderStats {
                provider: "local-onnx".into(),
                attempts: 0,
                accepted: 0,
                ewma_success: 0.0,
                cost_per_accepted_cents: 0.0,
            }
            .lines(),
            "measured quality replaces routing priors as attempts accrue".into(),
            "Wilson lower bound: small samples cannot outrank proven providers".into(),
        ];
        self.open_ai_lines(
            "📊 Measured provider quality (RP-01)",
            "EWMA + Wilson bound feed Pareto routing",
            lines,
        );
    }
    fn ai_context_provenance_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let mut claims = vec![crate::core::ai_orchestration::ProvenanceClaim {
            id: "working-tree".into(),
            text: format!("{} changed file(s)", changed.len()),
            evidence_rev: "working-tree".into(),
            depends_on: vec![],
        }];
        claims.push(crate::core::ai_orchestration::ProvenanceClaim {
            id: "diagnostics".into(),
            text: format!("{diagnostics} diagnostic(s) on active file"),
            evidence_rev: "lsp".into(),
            depends_on: vec!["working-tree".into()],
        });
        self.open_ai_lines(
            "🧬 Context provenance graph (RP-02)",
            "claims linked to evidence revisions; invalidation cascades",
            crate::core::ai_orchestration::provenance_lines(&claims, "working-tree"),
        );
    }
    fn ai_patchproof_attestation_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let chain = crate::core::ai_orchestration::attest_chain(&[
            ("files", &format!("{} changed", changed.len())),
            ("static-analysis", &format!("{diagnostics} diagnostics")),
            (
                "review",
                "independent reviewer required, self-review excluded",
            ),
        ]);
        self.open_ai_lines(
            "⛓ PatchProof attestation chain (RP-03)",
            "hash-chained evidence; tamper breaks the exact link",
            crate::core::ai_orchestration::attestation_lines(&chain),
        );
    }
    fn ai_authority_replay_list(&mut self) {
        self.mcp_authority_refresh();
        let decisions: Vec<crate::core::ai_orchestration::AuthorityDecision> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|s| {
                s.tools
                    .iter()
                    .map(|t| crate::core::ai_orchestration::AuthorityDecision {
                        tool: format!("{}__{}", s.name, t.name),
                        authority: "read",
                        approved: true,
                    })
            })
            .collect();
        self.open_ai_lines(
            "⏪ Authority audit replay (RP-06)",
            "counterfactual policy check before adoption",
            crate::core::ai_orchestration::authority_replay(&decisions, "write"),
        );
    }
    fn mcp_schema_drift_list(&mut self) {
        let mut current: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<String, String>,
        > = Default::default();
        for s in &self.mcp_hub_view.servers {
            for t in &s.tools {
                current.insert(format!("{}__{}", s.name, t.name), Default::default());
            }
        }
        self.open_ai_lines(
            "🧩 MCP schema drift detector",
            "breaking changes require fresh authority approval",
            crate::core::ai_orchestration::schema_drift(&current, &current),
        );
    }
    fn mcp_elicitation_form_list(&mut self) {
        let fields = vec![
            crate::core::ai_orchestration::ElicitField {
                name: "purpose".into(),
                kind: "string",
                required: true,
                value: String::new(),
            },
            crate::core::ai_orchestration::ElicitField {
                name: "api_key".into(),
                kind: "secret",
                required: false,
                value: String::new(),
            },
        ];
        self.open_ai_lines(
            "📝 MCP elicitation form",
            "typed fields, validation, secrets masked everywhere",
            crate::core::ai_orchestration::elicitation_lines(&fields),
        );
    }
    fn mcp_sampling_budget_list(&mut self) {
        let mut lines: Vec<String> = self
            .mcp_hub_view
            .servers
            .iter()
            .map(|s| {
                crate::core::ai_orchestration::sampling_verdict(
                    &crate::core::ai_orchestration::SamplingBudget {
                        server: s.name.clone(),
                        tokens_used: 0,
                        token_cap: 100_000,
                        cents_used: 0.0,
                        cent_cap: 100.0,
                    },
                    4_000,
                    2.0,
                )
            })
            .collect();
        if lines.is_empty() {
            lines.push("no MCP servers — sampling budget governor idle".into());
        }
        self.open_ai_lines(
            "💰 MCP sampling budget governor",
            "per-server token/cost ceilings, typed denials",
            lines,
        );
    }
    fn a2a_dag_scheduler_list(&mut self) {
        self.agent_roster_seed();
        let tasks: Vec<crate::core::ai_orchestration::DagTask> = self
            .agent_roster
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| crate::core::ai_orchestration::DagTask {
                id: n.id.clone(),
                depends_on: if i == 0 {
                    vec![]
                } else {
                    vec![self.agent_roster.nodes[0].id.clone()]
                },
                est_ms: 5_000,
            })
            .collect();
        self.open_ai_lines(
            "🕸 A2A delegation DAG scheduler",
            "parallel waves, critical path, cycles refused",
            crate::core::ai_orchestration::dag_schedule(&tasks),
        );
    }
    fn a2a_contract_amendment_list(&mut self) {
        use crate::core::ai_orchestration::{ContractTerms, amendment_verdict};
        let old = ContractTerms {
            scope_files: 10,
            budget_cents: 500,
            authority_rank: 1,
            max_depth: 2,
        };
        let lines = vec![
            format!(
                "narrow scope: {}",
                amendment_verdict(
                    &old,
                    &ContractTerms {
                        scope_files: 5,
                        ..old.clone()
                    }
                )
            ),
            format!(
                "widen budget: {}",
                amendment_verdict(
                    &old,
                    &ContractTerms {
                        budget_cents: 1_000,
                        ..old.clone()
                    }
                )
            ),
        ];
        self.open_ai_lines(
            "📜 A2A contract amendment",
            "narrowing applies; widening re-approves",
            lines,
        );
    }
    fn a2a_capability_attestation_list(&mut self) {
        self.agent_roster_seed();
        let probes: Vec<crate::core::ai_orchestration::SkillProbe> = self
            .agent_roster
            .nodes
            .iter()
            .map(|n| crate::core::ai_orchestration::SkillProbe {
                peer: n.id.clone(),
                skill: "advertised".into(),
                probes: 0,
                passed: 0,
            })
            .collect();
        self.open_ai_lines(
            "🎯 A2A capability attestation",
            "canary probes turn advertised skills into evidence",
            crate::core::ai_orchestration::attestation_skill_lines(&probes),
        );
    }
    fn agent_review_tournament_list(&mut self) {
        self.open_ai_lines(
            "🏟 Adversarial review tournament",
            "diverse reviewers, quorum, blockers outrank approvals",
            crate::core::ai_orchestration::tournament_verdict(&[], 2),
        );
    }
    fn agent_merge_queue_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let queue = if changed.is_empty() {
            Vec::new()
        } else {
            vec![crate::core::ai_orchestration::MergeCandidate {
                branch: "working-tree".into(),
                agent: "human".into(),
                files: changed,
                verified: false,
            }]
        };
        self.open_ai_lines(
            "🚦 Verified merge queue",
            "re-verify on new head; conflict forecast from overlap",
            crate::core::ai_orchestration::merge_queue_lines(&queue),
        );
    }
    fn ai_blast_radius_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        self.open_ai_lines(
            "💥 Counterfactual blast radius",
            "predicted risk before apply; execution makes evidence",
            crate::core::ai_orchestration::blast_radius_lines(
                &changed,
                changed.len() * 3,
                0,
                diagnostics,
            ),
        );
    }
    fn ai_heal_loop_planner_list(&mut self) {
        let (_, diagnostics) = self.ai_live_signals();
        let iters = if diagnostics > 0 {
            vec![crate::core::ai_orchestration::HealIteration {
                diagnosis: format!("{diagnostics} diagnostic(s) on active file"),
                files_touched: 1,
                green: false,
            }]
        } else {
            Vec::new()
        };
        self.open_ai_lines(
            "🩹 Self-healing build loop planner",
            "diagnose, minimal fix, sandbox verify, hard stops",
            crate::core::ai_orchestration::heal_loop_lines(&iters, 5),
        );
    }
    fn ai_dead_code_triage_list(&mut self) {
        self.open_ai_lines(
            "🧹 Dead-code triage (AI paths)",
            "wire, delete, or keep-with-reason; warnings toward zero",
            crate::core::ai_orchestration::dead_code_triage(&[]),
        );
    }
    fn ai_settings_migration_list(&mut self) {
        self.open_ai_lines(
            "🎛 Settings migration compiler",
            "legacy knobs to presets, lossless, unmapped named",
            crate::core::ai_orchestration::settings_migration(&Default::default()),
        );
    }

    // ---- UE round 23: AI improvements only (UE-441..UE-460) ----
    fn ai_changed_lines(&self, cap_files: usize, cap_lines: usize) -> Vec<(String, usize, String)> {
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
    fn ai_evidence_bundle_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let evidence = vec![crate::core::ai_synthesis::EvidenceItem {
            requirement: "working-tree change".into(),
            file: changed.first().cloned().unwrap_or_default(),
            kind: "static",
            passed: diagnostics == 0,
            independent: true,
        }];
        self.open_ai_lines(
            "🧾 PatchProof evidence bundle (RP-03)",
            "requirement traceability; generated tests are not an oracle",
            crate::core::ai_synthesis::evidence_bundle_lines(
                &["working-tree change".into()],
                &changed,
                &evidence,
                &[],
            ),
        );
    }
    fn ai_context_compression_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let claims: Vec<crate::core::ai_synthesis::ContextClaim> = changed
            .iter()
            .map(|f| crate::core::ai_synthesis::ContextClaim {
                text: format!("changed file {f}"),
                source: format!("{f}@working-tree"),
                tokens: 120,
                value: 0.8,
                stale: false,
            })
            .collect();
        self.open_ai_lines(
            "🗜 Context compression (RP-02)",
            "value-density knapsack, provenance on every kept claim",
            crate::core::ai_synthesis::compress_context(&claims, 8000),
        );
    }
    fn ai_autonomy_regret_list(&mut self) {
        self.open_ai_lines(
            "🧭 Autonomy regret ledger (RP-01)",
            "was an agent necessary? cost per accepted artifact",
            crate::core::ai_synthesis::autonomy_regret_lines(&[]),
        );
    }
    fn ai_trajectory_oscillation_list(&mut self) {
        let events: Vec<crate::core::ai_synthesis::TrajectorySignal> = self
            .agent_trace
            .lines(None)
            .into_iter()
            .take(60)
            .map(crate::core::ai_synthesis::TrajectorySignal::Observe)
            .collect();
        self.open_ai_lines(
            "🌀 Trajectory oscillation (RP-05)",
            "repeated observations and A->B->A patches, intervention chosen online",
            crate::core::ai_synthesis::oscillation_lines(&events),
        );
    }
    fn a2a_contract_injection_list(&mut self) {
        let contract = crate::core::ai_synthesis::DelegationContract {
            task: "delegated edit".into(),
            budget_cents: 500,
            idempotency_key: String::new(),
            rollback: String::new(),
            subdelegation_depth: 1,
        };
        self.open_ai_lines(
            "💥 Delegation failure injection (RP-07)",
            "duplicate, crash, cancel, budget exhaustion — before trust",
            crate::core::ai_synthesis::failure_injection_lines(&contract),
        );
    }
    fn ai_recipe_drift_list(&mut self) {
        let recipe = crate::core::ai_frontier::infer_toolchain(&self.root_file_names());
        let mut pinned = std::collections::BTreeMap::new();
        pinned.insert(recipe.language.clone(), recipe.build.clone());
        for pin in &recipe.pinned {
            pinned.insert(pin.clone(), "pinned".to_string());
        }
        self.open_ai_lines(
            "🧪 Hermetic recipe drift (RP-09)",
            "environment failure is never scored as product failure",
            crate::core::ai_synthesis::recipe_drift_lines(&pinned, &Default::default()),
        );
    }
    fn agent_intent_checkpoint_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let revisions: std::collections::BTreeMap<String, u64> =
            changed.iter().map(|f| (f.clone(), 1)).collect();
        self.open_ai_lines(
            "🤝 Dual-control intent checkpoints (RP-08)",
            "stale plans pause and replan; approval scopes to its diff",
            crate::core::ai_synthesis::intent_checkpoint_lines(&revisions, &revisions),
        );
    }
    fn ai_leakage_audit_list(&mut self) {
        self.open_ai_lines(
            "🔒 TaskFoundry leakage auditor (RP-04)",
            "hidden validation identifiers must stay hidden",
            crate::core::ai_synthesis::leakage_audit_lines("", &[]),
        );
    }
    fn mcp_schema_snapshot_list(&mut self) {
        self.mcp_hub_refresh();
        let current: Vec<crate::core::ai_synthesis::ToolSchema> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|srv| {
                srv.tools
                    .iter()
                    .map(move |t| crate::core::ai_synthesis::ToolSchema {
                        server: srv.name.clone(),
                        tool: t.name.clone(),
                        params: t.arg_names.clone(),
                    })
            })
            .collect();
        let mut lines = crate::core::ai_synthesis::schema_snapshot_lines(&[], &current);
        lines.push(format!(
            "snapshot text ({} tool(s)) ready to persist as baseline",
            current.len()
        ));
        self.open_ai_lines(
            "📸 MCP schema snapshot",
            "stored baseline arms breaking-drift detection across sessions",
            lines,
        );
    }
    fn mcp_decision_replay_list(&mut self) {
        let log: Vec<crate::core::ai_synthesis::LoggedDecision> = self
            .authority_lattice
            .decision_log
            .iter()
            .filter_map(|entry| {
                let tool = entry.split_whitespace().next()?.to_string();
                let authority = if entry.contains("authority=Read") {
                    "read"
                } else if entry.contains("authority=Write") {
                    "write"
                } else if entry.contains("authority=Execute") {
                    "execute"
                } else if entry.contains("authority=Delegate") {
                    "delegate"
                } else if entry.contains("authority=Payment") {
                    "payment"
                } else {
                    "execute"
                };
                Some(crate::core::ai_synthesis::LoggedDecision {
                    tool,
                    authority,
                    allowed: entry.ends_with("allow"),
                })
            })
            .collect();
        self.open_ai_lines(
            "⏪ MCP decision-log replay",
            "proposed ceiling tested against what actually happened",
            crate::core::ai_synthesis::decision_log_replay_lines(&log, "write"),
        );
    }
    fn mcp_sampling_model_route_list(&mut self) {
        self.mcp_hub_refresh();
        let server = self
            .mcp_hub_view
            .servers
            .first()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "no server discovered".into());
        self.open_ai_lines(
            "🧭 MCP sampling model router",
            "policy-allowed models only, budget forces downgrade",
            crate::core::ai_synthesis::sampling_model_route_lines(
                &server,
                &["local-onnx".into()],
                &[crate::core::ai_synthesis::SamplingModelOption {
                    model: "local-onnx".into(),
                    cents_per_1k: 0.0,
                    local: true,
                }],
                100.0,
                2000,
            ),
        );
    }
    fn a2a_canary_probes_list(&mut self) {
        self.open_ai_lines(
            "🐤 A2A canary probes",
            "advertised skills routable only when proven",
            crate::core::ai_synthesis::canary_probe_lines(&[]),
        );
    }
    fn agent_tournament_spawn_list(&mut self) {
        self.open_ai_lines(
            "🏟 Tournament reviewer spawning",
            "role + model diversity; a quorum of clones is not verification",
            crate::core::ai_synthesis::tournament_spawn_lines(&[], 3),
        );
    }
    fn agent_landing_sequence_list(&mut self) {
        self.open_ai_lines(
            "🛬 Merge-queue landing sequencer",
            "overlap forces re-verify on the new head before landing",
            crate::core::ai_synthesis::landing_sequence_lines(&[]),
        );
    }
    fn agent_memory_conflict_audit_list(&mut self) {
        self.open_ai_lines(
            "🧠 Agent memory consolidation",
            "conflicts surface for a human ruling, never silently overwritten",
            crate::core::ai_synthesis::memory_consolidation_lines(&[]),
        );
    }
    fn ai_semantic_diff_risk_list(&mut self) {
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
    fn ai_spec_mining_list(&mut self) {
        let signatures: Vec<String> = self
            .ai_changed_lines(12, 400)
            .into_iter()
            .filter(|(_, _, t)| t.trim_start().starts_with("fn ") || t.contains("pub fn "))
            .map(|(_, _, t)| t.trim().to_string())
            .take(40)
            .collect();
        self.open_ai_lines(
            "⛏ Specification mining",
            "implicit invariants to property tests; hypotheses until executed",
            crate::core::ai_synthesis::spec_mining_lines(&signatures),
        );
    }
    fn ai_hot_path_prophecy_list(&mut self) {
        let changed = self.ai_changed_lines(12, 400);
        self.open_ai_lines(
            "🔮 Performance prophecy",
            "hot paths predicted from code shape; benchmarks decide",
            crate::core::ai_synthesis::performance_prophecy_lines(&changed),
        );
    }
    fn ai_warning_budget_list(&mut self) {
        self.open_ai_lines(
            "⚠ Warning-budget governor",
            "wire, delete, or fix — budget only ratchets down",
            crate::core::ai_synthesis::warning_budget_lines(&[], 0),
        );
    }
    fn ai_settings_conflicts_list(&mut self) {
        self.open_ai_lines(
            "🎛 Settings conflict resolver",
            "knob beats preset, legacy mapped losslessly, unmapped named",
            crate::core::ai_synthesis::settings_conflict_lines(
                &Default::default(),
                &Default::default(),
                &Default::default(),
            ),
        );
    }

    // ---- UE round 24: AI improvements only (UE-461..UE-480) ----
    fn ai_false_acceptance_audit_list(&mut self) {
        let (changed, diagnostics) = self.ai_live_signals();
        let patches: Vec<crate::core::ai_assurance::AcceptedPatch> = changed
            .iter()
            .map(|f| crate::core::ai_assurance::AcceptedPatch {
                id: f.clone(),
                author: "working-tree".into(),
                reviewer: String::new(),
                reviewer_isolated: false,
                evidence_independent: usize::from(diagnostics == 0),
                evidence_self: 0,
                tests_passed: diagnostics == 0,
            })
            .collect();
        self.open_ai_lines(
            "🕵 False-acceptance audit (RP-03)",
            "seeded from changed files; acceptance records feed this audit",
            crate::core::ai_assurance::false_acceptance_audit_lines(&patches),
        );
    }
    fn ai_context_value_audit_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let claims: Vec<crate::core::ai_assurance::ContextUse> = changed
            .iter()
            .map(|f| crate::core::ai_assurance::ContextUse {
                claim: format!("changed file {f}"),
                source: format!("{f}@working-tree"),
                tokens: 120,
                used: false,
                citations: 0,
            })
            .collect();
        self.open_ai_lines(
            "💎 Context value audit (RP-02)",
            "value per token; citation feed pending, unused claims named",
            crate::core::ai_assurance::context_value_audit_lines(&claims),
        );
    }
    fn ai_regret_outcome_recorder_list(&mut self) {
        self.open_ai_lines(
            "🧾 Regret outcome recorder (RP-01)",
            "turn outcomes close the autonomy regret loop",
            crate::core::ai_assurance::regret_outcome_lines(&[]),
        );
    }
    fn ai_milestone_clock_list(&mut self) {
        let trace = self.agent_trace.lines(None);
        let milestones: Vec<String> = trace
            .iter()
            .filter(|l| {
                let lower = l.to_lowercase();
                lower.contains("verified") || lower.contains("build green")
            })
            .cloned()
            .collect();
        self.open_ai_lines(
            "⏱ Verified-milestone clock (RP-05)",
            "tokens since verification, intervention ladder armed",
            crate::core::ai_assurance::milestone_clock_lines(
                0,
                trace.len() * 250,
                100_000,
                &milestones,
            ),
        );
    }
    fn a2a_delegation_escrow_list(&mut self) {
        self.open_ai_lines(
            "🏦 Delegation escrow (RP-07)",
            "budget released only against verified milestones",
            crate::core::ai_assurance::delegation_escrow_lines(0, &[]),
        );
    }
    fn ai_toolchain_fingerprint_list(&mut self) {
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
    fn agent_plan_revision_capture_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let revisions: std::collections::BTreeMap<String, u64> =
            changed.iter().map(|f| (f.clone(), 1)).collect();
        self.open_ai_lines(
            "📌 Plan revision capture (RP-08)",
            "captured now; apply-time compares and rebases stale plans",
            crate::core::ai_assurance::plan_revision_capture_lines(&revisions, &revisions),
        );
    }
    fn ai_foundry_holdout_guard_list(&mut self) {
        self.open_ai_lines(
            "🛡 TaskFoundry holdout guard (RP-04)",
            "temporal split integrity before any score is trusted",
            crate::core::ai_assurance::foundry_holdout_guard_lines(&[], 0),
        );
    }
    fn mcp_schema_baseline_store_list(&mut self) {
        self.mcp_hub_refresh();
        let current: Vec<crate::core::ai_assurance::BaselineTool> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|srv| {
                srv.tools
                    .iter()
                    .map(move |t| crate::core::ai_assurance::BaselineTool {
                        server: srv.name.clone(),
                        tool: t.name.clone(),
                        params: t.arg_names.clone(),
                    })
            })
            .collect();
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        self.open_ai_lines(
            "🗄 MCP schema baseline store",
            "corrupt baselines refused, never silently overwritten",
            crate::core::ai_assurance::schema_baseline_store_lines(&current, "", &workspace),
        );
    }
    fn mcp_authority_ceiling_sim_list(&mut self) {
        self.mcp_hub_refresh();
        let tools: Vec<crate::core::ai_assurance::CeilingTool> = self
            .mcp_hub_view
            .servers
            .iter()
            .flat_map(|srv| {
                srv.tools
                    .iter()
                    .map(move |t| crate::core::ai_assurance::CeilingTool {
                        server: srv.name.clone(),
                        tool: t.name.clone(),
                        authority: crate::core::research::classify_tool_authority(
                            &srv.name,
                            &t.name,
                            &t.description,
                        )
                        .authority
                        .label(),
                    })
            })
            .collect();
        self.open_ai_lines(
            "🎚 MCP authority ceiling simulator",
            "every widening named before a ceiling is adopted",
            crate::core::ai_assurance::authority_ceiling_sim_lines(&tools, "write"),
        );
    }
    fn mcp_sampling_cost_ledger_list(&mut self) {
        self.open_ai_lines(
            "💸 MCP sampling cost ledger",
            "per-server spend, burn forecast, downgrade triggers",
            crate::core::ai_assurance::sampling_cost_ledger_lines(&[]),
        );
    }
    fn a2a_canary_verdict_ledger_list(&mut self) {
        self.open_ai_lines(
            "🐥 A2A canary verdict ledger",
            "quarantine and release decided by verdict history",
            crate::core::ai_assurance::canary_verdict_ledger_lines(&[]),
        );
    }
    fn agent_reviewer_calibration_list(&mut self) {
        self.open_ai_lines(
            "🎯 Reviewer calibration",
            "reviewers earn tournament weight by being right",
            crate::core::ai_assurance::reviewer_calibration_lines(&[]),
        );
    }
    fn agent_landing_rollback_list(&mut self) {
        self.open_ai_lines(
            "↩ Landing rollback planner",
            "inverse patches in reverse order, gated step by step",
            crate::core::ai_assurance::landing_rollback_lines(&[]),
        );
    }
    fn agent_memory_decision_store_list(&mut self) {
        self.open_ai_lines(
            "📚 Memory decision store",
            "provenance and supersession; contradictions never overwritten",
            crate::core::ai_assurance::memory_decision_store_lines(&[]),
        );
    }
    fn ai_intent_archaeology_audit_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let signals: Vec<crate::core::ai_assurance::IntentSignal> = changed
            .iter()
            .map(|f| crate::core::ai_assurance::IntentSignal {
                symbol: f.clone(),
                file: f.clone(),
                commits: 0,
                test_refs: 0,
                callers: 0,
                age_days: 0,
                doc_mentions: 0,
            })
            .collect();
        self.open_ai_lines(
            "🏺 Intent archaeology audit",
            "deletion risk from evidence; history signals feed this next",
            crate::core::ai_assurance::intent_archaeology_lines(&signals),
        );
    }
    fn ai_dependency_migration_plan_list(&mut self) {
        self.open_ai_lines(
            "📦 Dependency migration planner",
            "breaking usages become per-file verified steps",
            crate::core::ai_assurance::dependency_migration_lines("", "", "", &[]),
        );
    }
    fn ai_security_adversary_plan_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let lines_in = self.ai_changed_lines(12, 400);
        self.open_ai_lines(
            "🥷 Security adversary planner",
            "prove the exploit, then prove the fix",
            crate::core::ai_assurance::security_adversary_lines(&changed, &lines_in),
        );
    }
    fn ai_warning_feed_ingest_list(&mut self) {
        self.open_ai_lines(
            "📥 Warning feed ingest",
            "compiler warnings classified into the ratcheting budget",
            crate::core::ai_assurance::warning_feed_lines(&[], 0),
        );
    }
    fn ai_settings_preset_diff_list(&mut self) {
        self.open_ai_lines(
            "🪞 Settings preset diff",
            "every deviation named with its effect; no-op knobs flagged",
            crate::core::ai_assurance::settings_preset_diff_lines(
                &Default::default(),
                &Default::default(),
                &Default::default(),
            ),
        );
    }

    // ---- UE round 25: AI improvements only (UE-481..UE-500) ----
    fn ai_acceptance_record_list(&mut self) {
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
    fn ai_context_citations_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let cites: Vec<crate::core::ai_governance::ContextCitation> = changed
            .iter()
            .map(|f| crate::core::ai_governance::ContextCitation {
                claim: format!("changed file {f}"),
                source: format!("{f}@working-tree"),
                tokens: 120,
                cited: false,
                stale: false,
            })
            .collect();
        self.open_ai_lines(
            "🔖 Context citation tracker (RP-02)",
            "uncited and stale claims named with reclaimable tokens",
            crate::core::ai_governance::context_citation_lines(&cites),
        );
    }
    fn ai_turn_outcome_recorder_list(&mut self) {
        self.open_ai_lines(
            "🏁 Turn outcome recorder (RP-01)",
            "cost per accepted artifact by autonomy strategy",
            crate::core::ai_governance::turn_outcome_lines(&[]),
        );
    }
    fn ai_trajectory_recovery_list(&mut self) {
        let trace = self.agent_trace.lines(None);
        let signals = vec![crate::core::ai_governance::TrajectorySignal {
            kind: "trace-events".into(),
            count: trace.len(),
            tokens_since_milestone: (trace.len() * 250) as u64,
        }];
        self.open_ai_lines(
            "🧭 Trajectory recovery planner (RP-05)",
            "compress, re-localize, switch, ask or stop — decided online",
            crate::core::ai_governance::trajectory_recovery_lines(&signals, 100_000),
        );
    }
    fn a2a_escrow_binding_list(&mut self) {
        self.open_ai_lines(
            "🔐 Escrow-contract binding (RP-07)",
            "no release without verified milestone and named evidence",
            crate::core::ai_governance::escrow_binding_lines(&[]),
        );
    }
    fn ai_clean_reproduction_list(&mut self) {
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
    fn agent_approval_scope_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let scopes: Vec<crate::core::ai_governance::ApprovalScope> = changed
            .iter()
            .map(|f| crate::core::ai_governance::ApprovalScope {
                file: f.clone(),
                approved_hash: String::new(),
                current_hash: "working-tree".into(),
                approved_by: String::new(),
            })
            .collect();
        self.open_ai_lines(
            "✍ Approval scope binding (RP-08)",
            "approval is bound to the exact diff; drift voids it",
            crate::core::ai_governance::approval_scope_lines(&scopes),
        );
    }
    fn ai_foundry_split_list(&mut self) {
        self.open_ai_lines(
            "🗂 TaskFoundry temporal split (RP-04)",
            "visible/hidden split by time; leaked tasks excluded",
            crate::core::ai_governance::foundry_split_lines(&[], 0),
        );
    }
    fn mcp_baseline_rotation_list(&mut self) {
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let state = crate::core::ai_governance::BaselineRotation {
            path: format!("{workspace}/.termed/mcp-schema-baseline.txt"),
            exists: false,
            size_bytes: 0,
            checksum_ok: false,
            backups: 0,
        };
        self.open_ai_lines(
            "🔄 MCP schema baseline rotation",
            "atomic write, rotation kept, corrupt baseline never clobbered",
            crate::core::ai_governance::baseline_rotation_lines(&state, 5),
        );
    }
    fn mcp_sampling_meter_list(&mut self) {
        self.open_ai_lines(
            "🧮 MCP sampling spend meter",
            "per-server metered spend against the approved ceiling",
            crate::core::ai_governance::sampling_meter_lines(&[], 0),
        );
    }
    fn mcp_roots_trust_list(&mut self) {
        self.mcp_hub_refresh();
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let roots: Vec<crate::core::ai_governance::RootTrust> = self
            .mcp_hub_view
            .servers
            .iter()
            .map(|srv| crate::core::ai_governance::RootTrust {
                root: workspace.clone(),
                writable: false,
                contains_secrets: false,
                shared_with: srv.name.clone(),
            })
            .collect();
        self.open_ai_lines(
            "🌱 MCP roots trust boundary (RP-06)",
            "what each server may see, write, or never touch",
            crate::core::ai_governance::roots_trust_lines(&roots),
        );
    }
    fn a2a_peer_trust_decay_list(&mut self) {
        self.open_ai_lines(
            "📉 A2A peer trust decay",
            "trust earned by outcomes, decayed by silence",
            crate::core::ai_governance::peer_trust_decay_lines(&[]),
        );
    }
    fn a2a_evidence_gate_list(&mut self) {
        self.open_ai_lines(
            "🚪 A2A evidence-before-accept gate",
            "no contract accepted on assertion alone",
            crate::core::ai_governance::evidence_gate_lines(&[]),
        );
    }
    fn agent_merge_arbiter_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let conflicts: Vec<crate::core::ai_governance::MergeConflict> = changed
            .iter()
            .map(|f| crate::core::ai_governance::MergeConflict {
                file: f.clone(),
                human_lines: 0,
                agent_lines: 0,
                overlap: 0,
                tests_cover: false,
            })
            .collect();
        self.open_ai_lines(
            "⚖ Dual-control merge arbiter",
            "auto-merge only where overlap is zero and tests cover",
            crate::core::ai_governance::merge_arbiter_lines(&conflicts),
        );
    }
    fn agent_memory_persistence_list(&mut self) {
        self.open_ai_lines(
            "💾 Memory decision persistence",
            "checksum codec; corrupt stores refused, never overwritten",
            crate::core::ai_governance::memory_persistence_lines(&[]),
        );
    }
    fn ai_architecture_drift_list(&mut self) {
        self.open_ai_lines(
            "🏛 Architecture drift oracle",
            "edges the codebase implies vs edges it actually has",
            crate::core::ai_governance::architecture_drift_lines(&[]),
        );
    }
    fn ai_refactor_transaction_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let steps: Vec<crate::core::ai_governance::RefactorStep> = changed
            .iter()
            .map(|f| crate::core::ai_governance::RefactorStep {
                file: f.clone(),
                symbol: String::new(),
                action: "review".into(),
                callers: 0,
                tests: 0,
            })
            .collect();
        self.open_ai_lines(
            "🧬 Whole-program refactor transaction",
            "one verified transaction across files, configs and docs",
            crate::core::ai_governance::refactor_transaction_lines(&steps),
        );
    }
    fn ai_docs_drift_list(&mut self) {
        self.open_ai_lines(
            "📖 Living documentation drift",
            "docs that fail when they drift from behavior",
            crate::core::ai_governance::docs_drift_lines(&[], 0),
        );
    }
    fn ai_warning_ratchet_list(&mut self) {
        self.open_ai_lines(
            "🪤 Build warning ratchet",
            "warnings parsed from build output, budget only tightens",
            crate::core::ai_governance::warning_ratchet_lines(&[], 0),
        );
    }
    fn ai_settings_effective_list(&mut self) {
        self.open_ai_lines(
            "🎛 Settings effective-value explainer",
            "preset vs effective, source named, no-op knobs flagged",
            crate::core::ai_governance::settings_effective_lines(&[]),
        );
    }

    // ---- UE round 26: AI improvements only (UE-501..UE-520) ----
    fn agent_approval_hash_capture_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let captures: Vec<crate::core::ai_stewardship::ApprovalHashCapture> = changed
            .iter()
            .map(|f| crate::core::ai_stewardship::ApprovalHashCapture {
                patch: f.clone(),
                hash: String::new(),
                captured_by: String::new(),
                captured_at_day: 0,
                expires_day: 0,
                scope_files: vec![f.clone()],
                changed_files: vec![f.clone()],
            })
            .collect();
        self.open_ai_lines(
            "🧾 Approval-hash capture audit (RP-08)",
            "missing, weak or expired captures void approval",
            crate::core::ai_stewardship::approval_hash_capture_lines(&captures, 0),
        );
    }
    fn ai_context_staleness_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let claims: Vec<crate::core::ai_stewardship::ContextClaim> = changed
            .iter()
            .map(|f| crate::core::ai_stewardship::ContextClaim {
                id: format!("changed file {f}"),
                file: f.clone(),
                pinned_rev: String::new(),
                current_rev: "working-tree".into(),
                tokens: 120,
                depends_on: vec![],
            })
            .collect();
        self.open_ai_lines(
            "🕰 Context staleness invalidation (RP-02)",
            "moved revisions invalidate claims and their dependents",
            crate::core::ai_stewardship::context_staleness_lines(&claims),
        );
    }
    fn ai_autonomy_escalation_audit_list(&mut self) {
        self.open_ai_lines(
            "🪜 Autonomy escalation audit (RP-01)",
            "every rung up must cite failure evidence, or it is regret",
            crate::core::ai_stewardship::autonomy_escalation_lines(&[]),
        );
    }
    fn ai_trajectory_budget_governor_list(&mut self) {
        let trace = self.agent_trace.lines(None);
        let budgets = vec![crate::core::ai_stewardship::TrajectoryBudget {
            task: "current agent trajectory".into(),
            budget_tokens: 100_000,
            used_tokens: (trace.len() * 250) as u64,
            tokens_per_minute: 0,
            verified_milestones: 0,
        }];
        self.open_ai_lines(
            "⛽ Trajectory budget governor (RP-05)",
            "intervention chosen before budget death, not at it",
            crate::core::ai_stewardship::trajectory_budget_lines(&budgets),
        );
    }
    fn a2a_delegation_rollback_plan_list(&mut self) {
        self.open_ai_lines(
            "⏪ Delegation rollback plan (RP-07)",
            "inverse steps in reverse, idempotency keys, gates per step",
            crate::core::ai_stewardship::delegation_rollback_lines(&[]),
        );
    }
    fn ai_environment_scorecard_list(&mut self) {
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
    fn ai_mutation_gate_list(&mut self) {
        self.open_ai_lines(
            "🧬 Mutation adequacy gate (RP-03)",
            "surviving mutants in changed code block acceptance",
            crate::core::ai_stewardship::mutation_gate_lines(&[], 80),
        );
    }
    fn ai_foundry_env_validity_list(&mut self) {
        self.open_ai_lines(
            "🏭 TaskFoundry environment validity (RP-04)",
            "env-invalid tasks excluded from the agent score",
            crate::core::ai_stewardship::foundry_env_validity_lines(&[]),
        );
    }
    fn mcp_baseline_rotation_receipt_list(&mut self) {
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let receipts = vec![crate::core::ai_stewardship::BaselineRotationReceipt {
            path: format!("{workspace}/.termed/mcp-schema-baseline.txt"),
            steps_done: vec![],
            checksum_before: String::new(),
            checksum_after: String::new(),
            expected_checksum: String::new(),
            backup_present: false,
        }];
        self.open_ai_lines(
            "🧾 MCP baseline rotation receipt",
            "atomic steps in order, checksum-after must match",
            crate::core::ai_stewardship::baseline_rotation_receipt_lines(&receipts),
        );
    }
    fn mcp_sampling_meter_reconciliation_list(&mut self) {
        self.open_ai_lines(
            "⚖ MCP sampling meter reconciliation",
            "router spend vs meter records, every cent twice",
            crate::core::ai_stewardship::sampling_reconciliation_lines(&[]),
        );
    }
    fn mcp_elicitation_authority_list(&mut self) {
        self.open_ai_lines(
            "🙋 MCP elicitation authority gate (RP-06)",
            "secrets are never elicited; sensitive fields need approval",
            crate::core::ai_stewardship::elicitation_authority_lines(&[]),
        );
    }
    fn a2a_contract_amendment_audit_list(&mut self) {
        self.open_ai_lines(
            "📝 A2A contract amendment audit",
            "silent widening after approval is a violation",
            crate::core::ai_stewardship::contract_amendment_lines(&[]),
        );
    }
    fn a2a_subdelegation_governor_list(&mut self) {
        self.open_ai_lines(
            "🌳 A2A subdelegation depth governor",
            "depth, fanout and budget conservation; cycles refused",
            crate::core::ai_stewardship::subdelegation_governor_lines(&[], 3, 4),
        );
    }
    fn agent_worktree_lease_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let leases: Vec<crate::core::ai_stewardship::WorktreeLease> = changed
            .iter()
            .map(|f| crate::core::ai_stewardship::WorktreeLease {
                agent: "human (working tree)".into(),
                path: f.clone(),
                region: String::new(),
                write: true,
                expires_min: u64::MAX,
            })
            .collect();
        self.open_ai_lines(
            "🔑 Agent worktree lease planner",
            "overlapping write leases conflict; read leases share",
            crate::core::ai_stewardship::worktree_lease_lines(&leases, 0),
        );
    }
    fn agent_memory_file_integrity_list(&mut self) {
        let workspace = self.explorer.root.to_string_lossy().into_owned();
        let files = vec![crate::core::ai_stewardship::MemoryFileState {
            path: format!("{workspace}/.termed/agent-memory.txt"),
            exists: false,
            size_bytes: 0,
            checksum_ok: false,
            parse_ok: false,
            backup_present: false,
        }];
        self.open_ai_lines(
            "🛟 Memory store file integrity",
            "checksum before load; corrupt stores quarantined, never overwritten",
            crate::core::ai_stewardship::memory_file_integrity_lines(&files),
        );
    }
    fn ai_blast_radius_simulator_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let changes: Vec<crate::core::ai_stewardship::BlastRadiusChange> = changed
            .iter()
            .map(|f| crate::core::ai_stewardship::BlastRadiusChange {
                symbol: String::new(),
                file: f.clone(),
                callers: 0,
                tests: 0,
                types_affected: 0,
                public_api: false,
                signature_changed: false,
            })
            .collect();
        self.open_ai_lines(
            "💥 Counterfactual blast-radius simulator",
            "predicted failures listed before applying anything",
            crate::core::ai_stewardship::blast_radius_lines(&changes),
        );
    }
    fn ai_synthesis_verifier_list(&mut self) {
        self.open_ai_lines(
            "🧪 Program synthesis verifier",
            "only fully-passing candidates are presented",
            crate::core::ai_stewardship::synthesis_verifier_lines(&[]),
        );
    }
    fn ai_self_healing_governor_list(&mut self) {
        self.open_ai_lines(
            "🩹 Self-healing build loop governor",
            "sandbox-only, capped, oscillation stops the loop",
            crate::core::ai_stewardship::self_healing_governor_lines(&[], 5),
        );
    }
    fn ai_dead_code_wiring_audit_list(&mut self) {
        self.open_ai_lines(
            "🪦 Dead-code wiring audit",
            "wire, delete, or keep-with-reason; warnings priced",
            crate::core::ai_stewardship::dead_code_wiring_lines(&[], 0),
        );
    }
    fn ai_settings_migration_validator_list(&mut self) {
        self.open_ai_lines(
            "🧳 Settings migration validator",
            "lossless or flagged; unknown keys preserved",
            crate::core::ai_stewardship::settings_migration_lines(&[]),
        );
    }

    // ---- UE round 27: AI improvements only (UE-521..UE-540) ----
    fn ai_turn_outcome_feed_list(&mut self) {
        self.open_ai_lines(
            "📡 Turn-outcome feed audit (RP-05)",
            "agent-loop outcomes ingested, gaps and stalls named",
            crate::core::ai_custody::turn_outcome_feed_lines(&[]),
        );
    }
    fn ai_architecture_edges_list(&mut self) {
        self.open_ai_lines(
            "🕸 Architecture edge extraction (RP-02)",
            "coupling, cycles and forbidden directions from the index",
            crate::core::ai_custody::architecture_edge_lines(&[]),
        );
    }
    fn ai_doc_claims_list(&mut self) {
        self.open_ai_lines(
            "📑 Doc-claim extraction audit (RP-03)",
            "claims linked to evidence or named unverified",
            crate::core::ai_custody::doc_claim_lines(&[]),
        );
    }
    fn ai_caller_extraction_list(&mut self) {
        self.open_ai_lines(
            "🎯 Blast-radius caller extraction (RP-02)",
            "callers, tests and types ranked by risk",
            crate::core::ai_custody::caller_extraction_lines(&[]),
        );
    }
    fn ai_mutation_runner_feed_list(&mut self) {
        self.open_ai_lines(
            "🧬 Mutation runner feed (RP-03)",
            "flaky mutants and unmutated changed files named",
            crate::core::ai_custody::mutation_runner_lines(&[]),
        );
    }
    fn ai_context_refresh_list(&mut self) {
        self.open_ai_lines(
            "♻ Stale-context refresh planner (RP-02)",
            "refresh order by value per token, budget-bound",
            crate::core::ai_custody::context_refresh_lines(&[]),
        );
    }
    fn ai_authority_receipts_list(&mut self) {
        self.open_ai_lines(
            "🧾 Authority decision receipts (RP-06)",
            "hash-chained allow/deny receipts, tamper detected",
            crate::core::ai_custody::authority_receipt_lines(&[]),
        );
    }
    fn mcp_elicitation_requests_list(&mut self) {
        self.open_ai_lines(
            "🙋 MCP elicitation request feed",
            "secret fields refused, expiry and validation tracked",
            crate::core::ai_custody::elicitation_request_lines(&[]),
        );
    }
    fn mcp_tool_cache_invalidation_list(&mut self) {
        self.open_ai_lines(
            "🗑 MCP tool-result cache invalidation",
            "stale-schema and non-idempotent entries invalidated",
            crate::core::ai_custody::tool_cache_invalidation_lines(&[]),
        );
    }
    fn mcp_capability_drift_list(&mut self) {
        self.open_ai_lines(
            "🚧 MCP capability drift quarantine",
            "new write/execute tools quarantined pending re-approval",
            crate::core::ai_custody::capability_drift_lines(&[]),
        );
    }
    fn a2a_task_heartbeats_list(&mut self) {
        self.open_ai_lines(
            "💓 A2A task streaming heartbeats",
            "silent and stalled tasks escalated by name",
            crate::core::ai_custody::task_heartbeat_lines(&[]),
        );
    }
    fn a2a_escrow_release_list(&mut self) {
        self.open_ai_lines(
            "🔐 A2A evidence escrow release gate",
            "release only when every evidence gate passes",
            crate::core::ai_custody::escrow_release_lines(&[]),
        );
    }
    fn agent_memory_conflict_resolution_list(&mut self) {
        self.open_ai_lines(
            "⚖ Agent-memory conflict resolution",
            "authority, evidence and recency decide; ties block reliance",
            crate::core::ai_custody::memory_conflict_resolution_lines(&[]),
        );
    }
    fn agent_checkpoint_replay_list(&mut self) {
        self.open_ai_lines(
            "⏮ Intent checkpoint replay (RP-08)",
            "human/agent divergence replayed, rebase or replan",
            crate::core::ai_custody::checkpoint_replay_lines(&[]),
        );
    }
    fn ai_dependency_migration_verification_list(&mut self) {
        self.open_ai_lines(
            "📦 Dependency migration verification",
            "unverified usages block; rollback pin required",
            crate::core::ai_custody::dependency_migration_verification_lines(&[]),
        );
    }
    fn ai_provider_failover_list(&mut self) {
        self.open_ai_lines(
            "🔀 Provider failover audit",
            "try-all rule enforced, failover cost priced",
            crate::core::ai_custody::provider_failover_lines(&[]),
        );
    }
    fn ai_warning_feed_audit_list(&mut self) {
        self.open_ai_lines(
            "⚠ Build warning feed audit",
            "new vs known warnings, dead code routed to wiring audit",
            crate::core::ai_custody::warning_feed_lines(&[]),
        );
    }
    fn ai_legacy_settings_list(&mut self) {
        self.open_ai_lines(
            "🧳 Settings legacy-key feed",
            "unknown, renamed and no-op keys classified",
            crate::core::ai_custody::legacy_key_lines(&[]),
        );
    }
    fn agent_approval_capture_write_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let writes: Vec<crate::core::ai_custody::ApprovalCaptureWrite> = changed
            .iter()
            .map(|f| crate::core::ai_custody::ApprovalCaptureWrite {
                patch: f.clone(),
                hash: String::new(),
                approver: String::new(),
                scope_files: vec![f.clone()],
                target_path: ".term-ed/approvals.json".into(),
                temp_path: ".term-ed/approvals.json.tmp".into(),
                existing_hash: String::new(),
                overwrite_approved: false,
            })
            .collect();
        self.open_ai_lines(
            "✍ Approval capture writer (RP-08)",
            "atomic capture plan; incomplete captures refused",
            crate::core::ai_custody::approval_capture_write_lines(&writes),
        );
    }
    fn ai_test_selection_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let selections = vec![crate::core::ai_custody::TestSelection {
            change: "working tree".into(),
            changed_symbols: changed.clone(),
            selected_tests: Vec::new(),
            covered_symbols: Vec::new(),
            predicted_failure_tests: Vec::new(),
            unselected_risky_tests: Vec::new(),
            flaky_tests: Vec::new(),
            budget_tests: 0,
            full_suite_tests: 0,
            selected_seconds: 0,
            full_suite_seconds: 0,
        }];
        self.open_ai_lines(
            "🎲 Counterfactual test selection",
            "predicted failures first; uncovered symbols block",
            crate::core::ai_custody::test_selection_lines(&selections),
        );
    }

    // ---- UE round 28: AI improvements only (UE-541..UE-560) ----
    fn ai_emission_contract_list(&mut self) {
        self.open_ai_lines(
            "📡 Turn-outcome emission contract (RP-05)",
            "sequenced emission, backpressure and drops gated",
            crate::core::ai_verdict::emission_contract_lines(&[]),
        );
    }
    fn ai_extraction_jobs_list(&mut self) {
        self.open_ai_lines(
            "🗂 Index extraction job planner (RP-02)",
            "incremental by revision, dependency-ordered, budget-bound",
            crate::core::ai_verdict::extraction_job_lines(&[], 0),
        );
    }
    fn agent_capture_execution_list(&mut self) {
        self.open_ai_lines(
            "✍ Approval capture execution (RP-08)",
            "step-gated atomic capture, hash-verified",
            crate::core::ai_verdict::capture_execution_lines(&[]),
        );
    }
    fn ai_mutation_invocation_list(&mut self) {
        self.open_ai_lines(
            "🧬 Mutation runner invocation (RP-03)",
            "sandbox-only, budget and timeout governed",
            crate::core::ai_verdict::mutation_invocation_lines(&[]),
        );
    }
    fn ai_receipt_minting_list(&mut self) {
        self.open_ai_lines(
            "🧾 Authority receipt minting (RP-06)",
            "mint at decision time or the decision is void",
            crate::core::ai_verdict::receipt_mint_lines(&[]),
        );
    }
    fn ai_autonomy_regret_pricing_list(&mut self) {
        self.open_ai_lines(
            "🎚 Autonomy regret ledger (RP-01)",
            "was an agent necessary, priced per task class",
            crate::core::ai_verdict::autonomy_regret_lines(&[]),
        );
    }
    fn ai_context_seal_list(&mut self) {
        self.open_ai_lines(
            "🔏 Context pack provenance seal (RP-02)",
            "facts linked to revisions, hypotheses labeled",
            crate::core::ai_verdict::context_seal_lines(&[]),
        );
    }
    fn a2a_failure_drills_list(&mut self) {
        self.open_ai_lines(
            "💥 Delegation failure drills (RP-07)",
            "duplicate, crash, cancel, budget, expiry survived",
            crate::core::ai_verdict::failure_drill_lines(&[]),
        );
    }
    fn mcp_snapshot_capture_list(&mut self) {
        self.open_ai_lines(
            "📸 MCP capability snapshot on connect",
            "sealed baseline or read-only hold",
            crate::core::ai_verdict::mcp_snapshot_lines(&[]),
        );
    }
    fn mcp_sampling_budget_ledger_list(&mut self) {
        self.open_ai_lines(
            "💸 MCP sampling budget ledger",
            "per-server budget and model policy enforced",
            crate::core::ai_verdict::sampling_budget_lines(&[]),
        );
    }
    fn mcp_roots_audit_list(&mut self) {
        self.open_ai_lines(
            "🌱 MCP roots exposure audit",
            "roots contained, secret paths never exposed",
            crate::core::ai_verdict::roots_audit_lines(&[]),
        );
    }
    fn a2a_heartbeat_schedule_list(&mut self) {
        self.open_ai_lines(
            "💓 A2A heartbeat emission scheduler",
            "intervals inside deadline and stall thresholds",
            crate::core::ai_verdict::heartbeat_schedule_lines(&[]),
        );
    }
    fn a2a_agent_cards_list(&mut self) {
        self.open_ai_lines(
            "🪪 A2A agent-card freshness and trust",
            "fresh, signed, honest cards or untrusted",
            crate::core::ai_verdict::agent_card_lines(&[]),
        );
    }
    fn agent_review_verdict_list(&mut self) {
        self.open_ai_lines(
            "⚔ Adversarial review verdict gate",
            "independent reviewer or the diff is held",
            crate::core::ai_verdict::review_verdict_lines(&[]),
        );
    }
    fn agent_accepted_ledger_list(&mut self) {
        self.open_ai_lines(
            "🧮 Cost per accepted artifact",
            "true spend divided by human-accepted artifacts",
            crate::core::ai_verdict::accepted_ledger_lines(&[]),
        );
    }
    fn ai_intent_archaeology_list(&mut self) {
        self.open_ai_lines(
            "🏺 Intent archaeology evidence pack",
            "why a line exists, proven before deletion",
            crate::core::ai_verdict::intent_archaeology_lines(&[]),
        );
    }
    fn ai_security_adversary_list(&mut self) {
        self.open_ai_lines(
            "🛡 Security adversary proof gate",
            "exploit test before the fix, blocked after",
            crate::core::ai_verdict::security_adversary_lines(&[]),
        );
    }
    fn ai_perf_prophecy_list(&mut self) {
        self.open_ai_lines(
            "🔮 Performance prophecy verification",
            "predictions scored against measured profiles",
            crate::core::ai_verdict::perf_prophecy_lines(&[]),
        );
    }
    fn ai_warning_burndown_list(&mut self) {
        self.open_ai_lines(
            "🔥 Warning burn-down queue",
            "owner, disposition and deadline per class",
            crate::core::ai_verdict::warning_burndown_lines(&[]),
        );
    }
    fn ai_preset_compiler_list(&mut self) {
        self.open_ai_lines(
            "🎛 Settings preset compiler",
            "presets compile or conflicts are named",
            crate::core::ai_verdict::preset_compiler_lines(&[]),
        );
    }

    // ---- UE round 29: AI improvements only (UE-561..UE-580) ----
    fn ai_emitter_registration_list(&mut self) {
        self.open_ai_lines(
            "📡 Turn-outcome emitter registration (RP-05)",
            "register before emitting; unregistered outcomes rejected",
            crate::core::ai_closure::emitter_registration_lines(&[]),
        );
    }
    fn ai_extraction_execution_list(&mut self) {
        self.open_ai_lines(
            "🗂 Index extraction execution ledger (RP-02)",
            "executed vs planned: pin, order, completeness, budget",
            crate::core::ai_closure::extraction_execution_lines(&[]),
        );
    }
    fn agent_stale_plan_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let records: Vec<crate::core::ai_closure::StalePlan> = changed
            .iter()
            .map(|file| crate::core::ai_closure::StalePlan {
                plan: "working tree".into(),
                file: file.clone(),
                planned_diff_hash: String::new(),
                current_diff_hash: String::new(),
                files_changed_since_plan: changed.len() as u64,
                symbol_moved: false,
                approval_diff_hash: String::new(),
                replan_done: false,
            })
            .collect();
        self.open_ai_lines(
            "🗓 Stale-plan detection (RP-08)",
            "tree drift since planning forces a replan verdict",
            crate::core::ai_closure::stale_plan_lines(&records),
        );
    }
    fn ai_mutation_subprocess_list(&mut self) {
        self.open_ai_lines(
            "🧬 Mutation subprocess sandbox receipt (RP-03)",
            "escapes, timeout kills and leftovers void the receipt",
            crate::core::ai_closure::mutation_subprocess_lines(&[]),
        );
    }
    fn ai_minting_integration_list(&mut self) {
        self.open_ai_lines(
            "🧾 Authority minting integration audit (RP-06)",
            "every decision minted in-gate or void",
            crate::core::ai_closure::minting_integration_lines(&[]),
        );
    }
    fn ai_regret_calibration_list(&mut self) {
        self.open_ai_lines(
            "🎚 Autonomy regret calibration (RP-01)",
            "predicted vs actual mode, cost and confidence",
            crate::core::ai_closure::regret_calibration_lines(&[]),
        );
    }
    fn ai_seal_consumption_list(&mut self) {
        self.open_ai_lines(
            "🔏 Context seal consumption verification (RP-02)",
            "broken seals refused, hypotheses stay labeled",
            crate::core::ai_closure::seal_consumption_lines(&[]),
        );
    }
    fn a2a_drill_execution_list(&mut self) {
        self.open_ai_lines(
            "💥 Delegation drill execution verdict (RP-07)",
            "injected, detected, recovered, nothing leaked",
            crate::core::ai_closure::drill_execution_lines(&[]),
        );
    }
    fn mcp_snapshot_handshake_list(&mut self) {
        self.open_ai_lines(
            "📸 MCP snapshot capture in connect handshake",
            "sealed during initialize, before tools go callable",
            crate::core::ai_closure::snapshot_handshake_lines(&[]),
        );
    }
    fn mcp_sampling_charges_list(&mut self) {
        self.open_ai_lines(
            "💸 MCP sampling charge reconciliation",
            "router charges vs per-server ledger, netted honestly",
            crate::core::ai_closure::sampling_charges_lines(&[]),
        );
    }
    fn mcp_roots_provenance_list(&mut self) {
        self.open_ai_lines(
            "🌱 MCP roots configuration provenance",
            "server suggestions are not user consent",
            crate::core::ai_closure::roots_provenance_lines(&[]),
        );
    }
    fn a2a_heartbeat_drift_list(&mut self) {
        self.open_ai_lines(
            "💓 A2A heartbeat timer drift and escalation",
            "drift measured, missed beats must escalate",
            crate::core::ai_closure::heartbeat_drift_lines(&[]),
        );
    }
    fn a2a_card_fetch_list(&mut self) {
        self.open_ai_lines(
            "🪪 A2A agent-card fetch verification",
            "endpoint, signature, key and origin verified",
            crate::core::ai_closure::card_fetch_lines(&[]),
        );
    }
    fn agent_reviewer_dispatch_list(&mut self) {
        self.open_ai_lines(
            "⚔ Adversarial reviewer dispatch",
            "different model, limited context, findings block merge",
            crate::core::ai_closure::reviewer_dispatch_lines(&[]),
        );
    }
    fn agent_spend_feed_list(&mut self) {
        self.open_ai_lines(
            "🧮 Provider spend feed attribution",
            "every cent attributed to an agent and task",
            crate::core::ai_closure::spend_feed_lines(&[]),
        );
    }
    fn ai_blame_archaeology_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let records: Vec<crate::core::ai_closure::BlameArchaeology> = changed
            .iter()
            .map(|file| crate::core::ai_closure::BlameArchaeology {
                file: file.clone(),
                lines_total: 0,
                lines_with_commit_evidence: 0,
                shallow_clone: false,
                shallow_gap_lines: 0,
                author_committer_confusions: 0,
                oldest_evidence_age_days: 0,
                max_evidence_age_days: 0,
                extraction_complete: false,
            })
            .collect();
        self.open_ai_lines(
            "🏺 Blame archaeology extraction",
            "intent evidence from blame/history, gaps named",
            crate::core::ai_closure::blame_archaeology_lines(&records),
        );
    }
    fn ai_exploit_sandbox_list(&mut self) {
        self.open_ai_lines(
            "🛡 Exploit test sandbox execution",
            "sandbox only, no egress, reproducible proof",
            crate::core::ai_closure::exploit_sandbox_lines(&[]),
        );
    }
    fn ai_profile_ingestion_list(&mut self) {
        self.open_ai_lines(
            "🔮 Profile ingestion and regression attribution",
            "build/config identity, freshness, honest attribution",
            crate::core::ai_closure::profile_ingestion_lines(&[]),
        );
    }
    fn ai_burndown_feed_list(&mut self) {
        self.open_ai_lines(
            "🔥 Warning burn-down feed enforcement",
            "audit feeds the queue; ratchet only turns one way",
            crate::core::ai_closure::burndown_feed_lines(&[]),
        );
    }
    fn ai_preset_registry_list(&mut self) {
        self.open_ai_lines(
            "🎛 Settings preset definition registry",
            "described, audience named, built-ins unshadowed",
            crate::core::ai_closure::preset_registry_lines(&[]),
        );
    }

    // ---- UE round 30: AI improvements only (UE-581..UE-600) ----
    fn ai_emitter_persistence_list(&mut self) {
        self.open_ai_lines(
            "💾 Emitter Registry Persistence and Recovery (RP-05)",
            "registry survives restart; sequences continue, never duplicate",
            crate::core::ai_continuity::emitter_persistence_lines(&[]),
        );
    }
    fn ai_extraction_feed_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let records: Vec<crate::core::ai_continuity::ExtractionFeed> = changed
            .iter()
            .map(|file| crate::core::ai_continuity::ExtractionFeed {
                job: file.clone(),
                source_rev: String::new(),
                feed_rev: String::new(),
                stale_files: changed.len() as u64,
                incremental: true,
                full_rescan_fallback: false,
                dropped_events: 0,
                queue_lag_ms: 0,
                max_lag_ms: 0,
            })
            .collect();
        self.open_ai_lines(
            "🌊 Extraction Feed Freshness and Event Loss (RP-02)",
            "dropped events force a rescan, never silent staleness",
            crate::core::ai_continuity::extraction_feed_lines(&records),
        );
    }
    fn agent_plan_pinning_list(&mut self) {
        let (changed, _) = self.ai_live_signals();
        let records: Vec<crate::core::ai_continuity::PlanPinning> = changed
            .iter()
            .map(|file| crate::core::ai_continuity::PlanPinning {
                plan: file.clone(),
                pinned_hash: String::new(),
                current_hash: String::new(),
                pinned_at_approval: false,
                hash_recomputed: false,
                superseded: false,
                approvals_carried_over: 0,
            })
            .collect();
        self.open_ai_lines(
            "📌 Plan Store Diff-Hash Pinning (RP-08)",
            "pin at approval, recompute live, never carry approvals over drift",
            crate::core::ai_continuity::plan_pinning_lines(&records),
        );
    }
    fn ai_mutation_isolation_list(&mut self) {
        self.open_ai_lines(
            "🧱 Mutation Runner Isolation Proof (RP-03)",
            "pinned, networkless, bounded; workspace clean afterwards",
            crate::core::ai_continuity::mutation_isolation_lines(&[]),
        );
    }
    fn ai_minting_coverage_list(&mut self) {
        self.open_ai_lines(
            "🕳 Authority Minting Call-Site Coverage (RP-06)",
            "every decision site mints before effect; no bypass paths",
            crate::core::ai_continuity::minting_coverage_lines(&[]),
        );
    }
    fn ai_regret_linkage_list(&mut self) {
        self.open_ai_lines(
            "🔗 Regret Feed Outcome Linkage (RP-01)",
            "outcomes linked to mode, counterfactual and measured cost",
            crate::core::ai_continuity::regret_linkage_lines(&[]),
        );
    }
    fn ai_seal_site_list(&mut self) {
        self.open_ai_lines(
            "🚪 Seal Verification at Consumption Sites (RP-02)",
            "every consumption site verifies before first use",
            crate::core::ai_continuity::seal_site_lines(&[]),
        );
    }
    fn a2a_drill_harness_list(&mut self) {
        self.open_ai_lines(
            "🎯 Drill Harness Isolation and Scheduling (RP-07)",
            "drills on schedule, isolated, reported",
            crate::core::ai_continuity::drill_harness_lines(&[]),
        );
    }
    fn mcp_snapshot_ordering_list(&mut self) {
        self.open_ai_lines(
            "⏱ Snapshot Capture Ordering in Initialize",
            "snapshot seals before any tool goes callable",
            crate::core::ai_continuity::snapshot_ordering_lines(&[]),
        );
    }
    fn mcp_sampling_source_list(&mut self) {
        self.open_ai_lines(
            "🧾 Sampling Charge Source Integrity",
            "router-measured charges, never server self-reports",
            crate::core::ai_continuity::sampling_source_lines(&[]),
        );
    }
    fn mcp_roots_consent_list(&mut self) {
        self.open_ai_lines(
            "🤝 Roots Loader Consent Chain",
            "config source, consent, widening and write grants agree",
            crate::core::ai_continuity::roots_consent_lines(&[]),
        );
    }
    fn a2a_heartbeat_lifecycle_list(&mut self) {
        self.open_ai_lines(
            "💓 Heartbeat Timer Lifecycle",
            "timers start with the task, stop on close, never leak",
            crate::core::ai_continuity::heartbeat_lifecycle_lines(&[]),
        );
    }
    fn a2a_card_key_rotation_list(&mut self) {
        self.open_ai_lines(
            "🔑 Agent-Card Signature Key Rotation",
            "rotation distrusts the old key; revocation checked",
            crate::core::ai_continuity::card_key_rotation_lines(&[]),
        );
    }
    fn agent_review_gate_dispatch_list(&mut self) {
        self.open_ai_lines(
            "⚖ Reviewer Dispatch from the Review Gate",
            "gate dispatches independent review; findings block merge",
            crate::core::ai_continuity::review_gate_dispatch_lines(&[]),
        );
    }
    fn agent_spend_completeness_list(&mut self) {
        self.open_ai_lines(
            "🧮 Provider Spend Record Completeness",
            "usage, task and currency on every record, on time",
            crate::core::ai_continuity::spend_completeness_lines(&[]),
        );
    }
    fn ai_blame_coverage_list(&mut self) {
        self.open_ai_lines(
            "🗺 Blame Extraction Coverage and Cache Honesty",
            "partial blame labeled partial; stale cache never impersonates head",
            crate::core::ai_continuity::blame_coverage_lines(&[]),
        );
    }
    fn ai_exploit_attestation_list(&mut self) {
        self.open_ai_lines(
            "🛡 Exploit Runner Containment Attestation",
            "containment attested before any proof executes",
            crate::core::ai_continuity::exploit_attestation_lines(&[]),
        );
    }
    fn ai_bench_provenance_list(&mut self) {
        self.open_ai_lines(
            "📐 Bench Harness Profile Provenance",
            "harness, machine, warmup and variance decide if a profile testifies",
            crate::core::ai_continuity::bench_provenance_lines(&[]),
        );
    }
    fn ai_warning_reconciliation_list(&mut self) {
        self.open_ai_lines(
            "⚖ Warning Audit-to-Queue Reconciliation",
            "audit and queue reconcile exactly, owner and deadline set",
            crate::core::ai_continuity::warning_reconciliation_lines(&[]),
        );
    }
    fn ai_preset_exposure_list(&mut self) {
        self.open_ai_lines(
            "🎛 Preset UI Exposure and Apply Preview",
            "findable in the UI, previewed before apply, revertible",
            crate::core::ai_continuity::preset_exposure_lines(&[]),
        );
    }

    // ---- UE round 31: AI improvements only (UE-601..UE-620) ----
    fn ai_decipher_spectrum_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📈 Decipher Rank-k Spectrum",
            "singular spectrum, energy share, knee and residual — live from buffer",
            crate::core::ai_sentinel::decipher_spectrum_lines(&text),
        );
    }
    fn ai_decipher_boundaries_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Decipher Semantic Boundaries",
            "entropy change-points with per-boundary confidence — live from buffer",
            crate::core::ai_sentinel::decipher_boundary_lines(&text),
        );
    }
    fn ai_stall_clock_list(&mut self) {
        self.open_ai_lines(
            "⏱ Trajectory Stall-Clock Integrity (RP-05)",
            "progress resets the clock; heartbeat never does",
            crate::core::ai_sentinel::stall_clock_lines(&[]),
        );
    }
    fn ai_stale_context_guard_list(&mut self) {
        self.open_ai_lines(
            "🧊 Context-Pack Staleness Invalidation (RP-02)",
            "edits invalidate claims; stale context never prompts",
            crate::core::ai_sentinel::context_staleness_lines(&[]),
        );
    }
    fn ai_proof_bundle_list(&mut self) {
        self.open_ai_lines(
            "🧾 PatchProof Bundle Completeness Gate (RP-03)",
            "no bundle, no merge; generated tests are not an oracle",
            crate::core::ai_sentinel::proof_bundle_lines(&[]),
        );
    }
    fn ai_escalation_regret_list(&mut self) {
        self.open_ai_lines(
            "🎚 Autonomy Escalation Regret Calibration (RP-01)",
            "was an agent necessary? always answerable",
            crate::core::ai_sentinel::escalation_regret_lines(&[]),
        );
    }
    fn ai_authority_attenuation_list(&mut self) {
        self.open_ai_lines(
            "🔐 Delegation Authority Attenuation (RP-06)",
            "authority only narrows down the chain, never widens",
            crate::core::ai_sentinel::authority_attenuation_lines(&[]),
        );
    }
    fn ai_contract_burn_list(&mut self) {
        self.open_ai_lines(
            "💸 Delegation Contract Budget Burn (RP-07)",
            "budget, scope and subdelegation enforced by Overwatch",
            crate::core::ai_sentinel::contract_burn_lines(&[]),
        );
    }
    fn ai_stale_plan_list(&mut self) {
        self.open_ai_lines(
            "🔀 Dual-Control Stale-Plan Rebase (RP-08)",
            "human edits rebase the plan; approvals bind to one diff",
            crate::core::ai_sentinel::stale_plan_lines(&[]),
        );
    }
    fn mcp_idempotency_list(&mut self) {
        self.open_ai_lines(
            "♻ Tool-Call Idempotency and Cache Safety",
            "retries never double-apply; cache keys carry authority",
            crate::core::ai_sentinel::mcp_idempotency_lines(&[]),
        );
    }
    fn mcp_elicitation_list(&mut self) {
        self.open_ai_lines(
            "🙋 Elicitation Consent Rendering",
            "server asks, Michael decides; forms render natively both surfaces",
            crate::core::ai_sentinel::mcp_elicitation_lines(&[]),
        );
    }
    fn mcp_server_auth_list(&mut self) {
        self.open_ai_lines(
            "🛂 Server-Mode Auth Token Scope",
            "loopback only, scoped token, editor tools never unauthenticated",
            crate::core::ai_sentinel::mcp_server_auth_lines(&[]),
        );
    }
    fn a2a_lifecycle_list(&mut self) {
        self.open_ai_lines(
            "🔁 Task Lifecycle State-Machine Legality",
            "submitted, working, input-required, completed: no illegal jumps",
            crate::core::ai_sentinel::a2a_lifecycle_lines(&[]),
        );
    }
    fn a2a_artifact_provenance_list(&mut self) {
        self.open_ai_lines(
            "🏷 Artifact Provenance Chain",
            "every artifact names its agent, task, contract and verification",
            crate::core::ai_sentinel::a2a_artifact_lines(&[]),
        );
    }
    fn agent_edit_leases_list(&mut self) {
        self.open_ai_lines(
            "🔒 Multi-Agent Edit Lease Conflicts",
            "concurrent agents, leased regions, merge through review",
            crate::core::ai_sentinel::edit_lease_lines(&[]),
        );
    }
    fn agent_memory_governance_list(&mut self) {
        self.open_ai_lines(
            "🧠 Agent Memory Write Governance",
            "decisions and conventions remembered; secrets and guesses never",
            crate::core::ai_sentinel::memory_governance_lines(&[]),
        );
    }
    fn ai_counterfactual_gate_list(&mut self) {
        self.open_ai_lines(
            "🔮 Counterfactual Blast-Radius Simulation",
            "predicted failures shown before the change exists",
            crate::core::ai_sentinel::counterfactual_lines(&[]),
        );
    }
    fn ai_spec_oracle_independence_list(&mut self) {
        self.open_ai_lines(
            "📜 Specification-Mining Oracle Independence",
            "mined spec enforced by tests that can actually fail",
            crate::core::ai_sentinel::spec_mining_lines(&[]),
        );
    }
    fn ai_warning_burndown_ratchet_list(&mut self) {
        self.open_ai_lines(
            "📉 AI-Path Warning Burn-Down Ratchet",
            "warnings in agent/MCP/A2A/settings paths only ever decrease",
            crate::core::ai_sentinel::warning_burndown_lines(&[]),
        );
    }
    fn ai_preset_conflicts_list(&mut self) {
        self.open_ai_lines(
            "🎛 Settings Preset Conflict Resolution",
            "presets over knobs; conflicts named, old configs still parse",
            crate::core::ai_sentinel::preset_conflict_lines(&[]),
        );
    }

    // ---- Universal Structure Decipher (Michael-ordered 2026-12-31) ----
    fn decipher_buffer(&self) -> (String, usize, usize) {
        match self.editor() {
            Some(e) => {
                let text: String = e.doc.rope.to_string().chars().take(2_000_000).collect();
                (text, e.scroll_line, e.view_height.max(1))
            }
            None => (String::new(), 0, 40),
        }
    }
    fn ai_decipher_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔮 Universal structure decipher",
            "all data the same; structure discovered mathematically",
            crate::core::ai_decipher::analysis_lines(&text),
        );
    }
    fn ai_decipher_sequences_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧬 Deciphered sequences",
            "delimiter, repetition and entropy sequences by MDL importance",
            crate::core::ai_decipher::sequence_lines(&text),
        );
    }
    fn ai_decipher_anomalies_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🎯 Decipher anomaly windows",
            "the span far from everything around it",
            crate::core::ai_decipher::anomaly_evidence_lines(&text),
        );
    }
    fn ai_semantic_scroll_list(&mut self) {
        let (text, line, viewport) = self.decipher_buffer();
        self.open_ai_lines(
            "🛬 Semantic scroll landing",
            "flings land at sequence ends, not where physics dies",
            crate::core::ai_decipher::landing_rationale_lines(&text, line, viewport),
        );
    }
    fn ai_silhouette_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👤 Silhouette streaming preview",
            "rough shape instantly, progressive sharpening",
            crate::core::ai_decipher::annotated_silhouette_lines(&text, line),
        );
    }

    fn ai_where_to_look_list(&mut self) {
        let (text, line, viewport) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Where to look first",
            "orientation, hotspots, duplicates, agent context — no setup",
            crate::core::ai_decipher::qol_lines(&text, line, viewport),
        );
    }

    fn ai_next_important(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        if let Some((target, _why)) = crate::core::ai_decipher::next_important(&text, line) {
            if let Some(e) = self.editor_mut() {
                e.goto_line(target);
            }
        }
    }
    fn ai_decipher_features_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "✨ Chapters, focus tunnel, architecture",
            "next important thing, stale comments, predicted next section",
            crate::core::ai_decipher::feature_lines(&text, line),
        );
    }

    fn ai_architecture_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🏛 Auto-generated architecture",
            "living diagram from coupling; nodes are jump targets",
            crate::core::ai_decipher::architecture_diagram_lines(&text),
        );
    }
    fn ai_predict_next_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👻 Predictive next block",
            "ghost-completed from the buffer's own structure",
            crate::core::ai_decipher::predictive_ghost_block(&text, line),
        );
    }
    fn ai_why_cluster_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        let root = self.explorer.root.clone();
        let blame = self
            .editor()
            .and_then(|e| e.doc.path.clone())
            .and_then(|path| {
                let rel = crate::search::relative(&root, &path);
                crate::core::scm::blame_line(&root, &rel, line + 1).ok()
            });
        let commits = crate::core::scm::log(&root, 8).unwrap_or_default();
        self.open_ai_lines(
            "🕰 Why does this exist",
            "structure evidence traced through git history",
            crate::core::ai_decipher::why_cluster_lines(&text, line, blame.as_deref(), &commits),
        );
    }

    fn ai_terrain_map_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🗺 Living document map",
            "terrain of meaning",
            crate::core::ai_decipher::terrain_map_lines(&text),
        );
    }
    fn ai_weather_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🌦 Codebase weather",
            "where breakage storms form",
            crate::core::ai_decipher::weather_lines(&text),
        );
    }
    fn ai_tour_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Codebase tour",
            "guided path through what matters",
            crate::core::ai_decipher::tour_lines(&text),
        );
    }
    fn ai_doppelganger_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "👥 Doppelganger detector",
            "same job, different words",
            crate::core::ai_decipher::doppelganger_lines(&text),
        );
    }
    fn ai_knowledge_debt_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📚 Knowledge debt",
            "important and undocumented, priced",
            crate::core::ai_decipher::knowledge_debt_lines(&text),
        );
    }
    fn ai_drift_alarm_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🚨 Architecture drift alarm",
            "unexpected coupling glows",
            crate::core::ai_decipher::drift_alarm_lines(&text),
        );
    }
    fn ai_meaning_review_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔍 Meaning-based review",
            "walk clusters, coverage proven",
            crate::core::ai_decipher::meaning_review_lines(&text),
        );
    }
    fn ai_swarm_list(&mut self) {
        let (text, _, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🐝 Swarm territories",
            "agent attention by meaning cluster",
            crate::core::ai_decipher::swarm_lines(&text, 4),
        );
    }

    fn ai_outline_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🧭 Outline",
            "any file, jump by section",
            crate::core::ai_decipher::outline_lines(&text),
        );
    }
    fn ai_fold_repeats_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📁 Fold all repeats",
            "read each idea once",
            crate::core::ai_decipher::fold_repeats_lines(&text),
        );
    }
    fn ai_reading_mode_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "📖 Reading mode",
            "boilerplate dimmed, signal full",
            crate::core::ai_decipher::reading_mode_lines(&text),
        );
    }
    fn ai_context_meter_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🎛 AI context meter",
            "what the agent sees, what is missing",
            crate::core::ai_decipher::context_meter_lines(&text),
        );
    }
    fn ai_teleport_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🌀 Semantic teleport",
            "next relevant place",
            crate::core::ai_decipher::teleport_lines(&text, line),
        );
    }
    fn ai_change_preview_list(&mut self) {
        let (text, line, _) = self.decipher_buffer();
        self.open_ai_lines(
            "🔮 Change preview",
            "coupled spans that may break",
            crate::core::ai_decipher::change_preview_lines(&text, line),
        );
    }

    fn mcp_authority_refresh(&mut self) {
        self.mcp_hub_refresh();
        let servers = self.mcp_hub_view.servers.clone();
        for server in &servers {
            for tool in &server.tools {
                self.authority_lattice.register_classified(
                    &server.name,
                    &tool.name,
                    &tool.description,
                );
            }
        }
    }

    fn mcp_authority_list(&mut self) {
        self.mcp_authority_refresh();
        let mut rows = vec![(
            "🛡 MCP Authority Lattice (RP-06) — Enter authorizes at Write ceiling".into(),
            "retrieved text is data, never instruction; approval is per-action".into(),
            String::new(),
        )];
        for line in self.authority_lattice.lines() {
            rows.push((line.clone(), String::new(), String::new()));
        }
        for server in &self.mcp_hub_view.servers {
            for tool in &server.tools {
                let namespaced = server.namespaced_tool(&tool.name);
                let entry = crate::core::research::classify_tool_authority(
                    &server.name,
                    &tool.name,
                    &tool.description,
                );
                rows.push((
                    format!("  {namespaced}: {}", entry.authority.label()),
                    if entry.requires_policy_approval {
                        "deterministic policy approval required".into()
                    } else {
                        String::new()
                    },
                    namespaced,
                ));
            }
        }
        for entry in self.authority_lattice.decision_log.iter().rev().take(20) {
            rows.push((format!("log: {entry}"), String::new(), entry.clone()));
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered — lattice guards unknown tools at Execute scrutiny"
                    .into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpAuthority, rows);
    }

    fn agent_contract_enforce_list(&mut self) {
        self.agent_roster_seed();
        let (changed, _) = self.ai_live_signals();
        let used_tokens = self.agent_trace.totals().tokens;
        let mut rows = vec![(
            "📜 Contract enforcement vs working tree (RP-07)".into(),
            format!(
                "{} changed path(s) checked against scope + budget",
                changed.len()
            ),
            String::new(),
        )];
        if self.agent_contracts.is_empty() {
            rows.push((
                "No contracts yet — open Agents: Contracts to seed one".into(),
                String::new(),
                String::new(),
            ));
        }
        for contract in &self.agent_contracts {
            match contract.check_breach(used_tokens, &changed) {
                Some(breach) => rows.push((
                    format!("⚠ {} breach: {breach}", contract.id),
                    String::new(),
                    contract.id.clone(),
                )),
                None => rows.push((
                    format!("✓ {} within scope and budget", contract.id),
                    String::new(),
                    contract.id.clone(),
                )),
            }
        }
        self.open_list(ListKind::AgentContracts, rows);
    }

    fn agent_memory_store(&mut self) -> &mut crate::core::agent_memory::MemoryStore {
        if self.agent_memory.is_none() {
            let path = self.explorer.root.join(".term-ed/agent-memory.json");
            let mut store = crate::core::agent_memory::MemoryStore::load(&path);
            if let Some(quarantine) = store.take_last_quarantine() {
                self.toast(
                    format!(
                        "Corrupt agent memory quarantined to {}",
                        quarantine.display()
                    ),
                    ToastKind::Error,
                );
            }
            self.agent_memory = Some(store);
        }
        self.agent_memory.as_mut().expect("memory just loaded")
    }

    fn agent_memory_list(&mut self) {
        let lines = self.agent_memory_store().lines();
        let mut rows = vec![(
            "🧠 Agent shared memory — decisions, conventions, rejected approaches".into(),
            "persistent per workspace, shared across agents and sessions".into(),
            String::new(),
        )];
        if lines.is_empty() {
            rows.push((
                "Empty — select text and run Agents: Remember Selection as Decision".into(),
                String::new(),
                String::new(),
            ));
        }
        for line in lines {
            rows.push((line.clone(), String::new(), line));
        }
        self.open_list(ListKind::AgentMemory, rows);
    }

    fn agent_memory_remember(&mut self) {
        let selected = self.editor().map(|e| e.selected_text()).unwrap_or_default();
        let text = if selected.trim().is_empty() {
            self.agent.input.trim().to_string()
        } else {
            selected.trim().to_string()
        };
        if text.is_empty() {
            self.toast(
                "Select text (or type in agent input) to remember as a decision",
                ToastKind::Info,
            );
            return;
        }
        let entry = crate::core::agent_memory::MemoryEntry::new(
            crate::core::agent_memory::MemoryKind::Decision,
            text.chars().take(2000).collect::<String>(),
            "michael",
            now_ms(),
        );
        let added = self.agent_memory_store().add(entry);
        if !added {
            self.toast("Already remembered (duplicate decision)", ToastKind::Info);
            return;
        }
        let path = self.explorer.root.join(".term-ed/agent-memory.json");
        match self.agent_memory_store().save(&path) {
            Ok(()) => self.toast("Decision remembered for every agent", ToastKind::Success),
            Err(e) => self.toast(format!("Memory save failed: {e}"), ToastKind::Error),
        }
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

    fn agent_transactions_list(&mut self) {
        let (lines, conflicts, tx_rows) = {
            let ledger = self.edit_ledger_store();
            let tx_rows: Vec<(String, String, String)> = ledger
                .transactions()
                .iter()
                .map(|tx| {
                    (
                        format!(
                            "[{}] {} — {} ({} file(s))",
                            tx.state.title(),
                            tx.agent,
                            tx.summary,
                            tx.files.len()
                        ),
                        if tx.verification.is_empty() {
                            "no verification recorded".into()
                        } else {
                            format!("verified: {}", tx.verification.join(", "))
                        },
                        tx.id.clone(),
                    )
                })
                .collect();
            (ledger.lines(), ledger.conflicts(), tx_rows)
        };
        let mut rows = vec![(
            "🔀 Agent edit transactions — Enter approves a proposed one".into(),
            "every agent edit: provenance, verification, undoable state".into(),
            String::new(),
        )];
        rows.extend(tx_rows);
        for conflict in &conflicts {
            rows.push((
                format!(
                    "⚠ conflict on {}: {}",
                    conflict.file,
                    conflict.transaction_ids.join(", ")
                ),
                String::new(),
                String::new(),
            ));
        }
        if rows.len() == 1 {
            for line in lines {
                rows.push((line.clone(), String::new(), line));
            }
        }
        self.open_list(ListKind::AgentTransactions, rows);
    }

    fn mcp_inventory_list(&mut self) {
        self.mcp_hub_refresh();
        let mut rows = vec![(
            format!(
                "🔌 MCP live inventory — {}",
                self.mcp_hub_view.health_summary()
            ),
            "tools / resources / prompts as advertised by discovered servers".into(),
            String::new(),
        )];
        for server in &self.mcp_hub_view.servers {
            rows.push((
                format!(
                    "{} {} [{}] {} tool(s), {} resource(s), {} prompt(s)",
                    if server.enabled { "●" } else { "○" },
                    server.name,
                    server.status.label(),
                    server.tools.len(),
                    server.resources.len(),
                    server.prompts.len()
                ),
                server.transport.label(),
                server.name.clone(),
            ));
            for tool in &server.tools {
                rows.push((
                    format!("  tool {}({})", tool.name, tool.arg_names.join(", ")),
                    tool.description.clone(),
                    server.namespaced_tool(&tool.name),
                ));
            }
            for resource in &server.resources {
                rows.push((
                    format!("  resource {}", resource.uri),
                    resource.name.clone(),
                    resource.uri.clone(),
                ));
            }
            for prompt in &server.prompts {
                rows.push((
                    format!("  prompt /{}", prompt.name),
                    prompt.description.clone(),
                    prompt.name.clone(),
                ));
            }
        }
        if self.mcp_hub_view.servers.is_empty() {
            rows.push((
                "No MCP servers discovered (.mcp.json / Cursor / VS Code / Zed / Claude)".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpInventory, rows);
    }

    fn mcp_test_call_list(&mut self) {
        self.mcp_authority_refresh();
        let mut rows = vec![(
            "🧪 MCP test-call — Enter stages an authority-checked call".into(),
            "call is composed into agent input; nothing executes without approval".into(),
            String::new(),
        )];
        for server in &self.mcp_hub_view.servers {
            for tool in &server.tools {
                let namespaced = server.namespaced_tool(&tool.name);
                let entry = crate::core::research::classify_tool_authority(
                    &server.name,
                    &tool.name,
                    &tool.description,
                );
                rows.push((
                    format!(
                        "  {namespaced}({}) [{}]",
                        tool.required_args.join(", "),
                        entry.authority.label()
                    ),
                    tool.description.clone(),
                    namespaced,
                ));
            }
        }
        if rows.len() == 1 {
            rows.push((
                "No MCP tools advertised yet — connect a server first".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::McpTestCall, rows);
    }

    // ---- UE round 16 helpers (UE-301..UE-320) ----

    fn transform_list(&mut self) {
        let rows = crate::core::transform::catalog()
            .into_iter()
            .map(|t| {
                (
                    format!("{}: {}", t.category, t.title),
                    format!("{:?}", t.kind),
                    t.id.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::Transform, rows);
    }

    fn transform_apply(&mut self, id: &str) {
        let Some(info) = crate::core::transform::find(id) else {
            return;
        };
        use crate::core::transform::TransformKind;
        let selected = self.editor().map(|e| e.selected_text()).unwrap_or_default();
        match info.kind {
            TransformKind::Copy | TransformKind::Extract => {
                let text = if selected.is_empty() {
                    self.editor()
                        .map(|e| e.doc.rope.to_string())
                        .unwrap_or_default()
                } else {
                    selected
                };
                match crate::core::transform::apply(id, &text) {
                    Ok(out) if out.is_empty() => self.toast("Nothing extracted", ToastKind::Info),
                    Ok(out) => {
                        self.clipboard.set(out, false);
                        self.toast(format!("{} copied", info.title), ToastKind::Success);
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            TransformKind::Replace => {
                if info.category == "Lines" && selected.is_empty() {
                    let id_owned = id.to_string();
                    self.transform_selected_lines(info.title, move |lines| {
                        let joined = lines.join("\n");
                        crate::core::transform::apply(&id_owned, &joined)
                            .map(|out| out.lines().map(str::to_owned).collect())
                            .unwrap_or(lines)
                    });
                } else {
                    let id_owned = id.to_string();
                    self.transform_selection_text(info.title, move |text| {
                        crate::core::transform::apply(&id_owned, text)
                            .unwrap_or_else(|_| text.to_string())
                    });
                }
            }
        }
    }

    fn current_notebook(&self) -> Option<crate::core::notebook::Notebook> {
        let text = self.editor()?.doc.rope.to_string();
        crate::core::notebook::parse_notebook(&text).ok()
    }

    fn notebook_cells(&mut self) {
        let Some(nb) = self.current_notebook() else {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        };
        let mut rows = vec![(
            format!("📓 {}", nb.metadata.summary()),
            nb.stats().summary(),
            String::new(),
        )];
        for row in nb.render_rows(80) {
            rows.push((
                row.render_line(),
                "Enter runs code cells in the kernel (copies markdown)".to_string(),
                row.index.to_string(),
            ));
        }
        self.open_list(ListKind::Notebook, rows);
    }

    fn notebook_export_list(&mut self) {
        if self.current_notebook().is_none() {
            self.toast("Open a .ipynb notebook first", ToastKind::Info);
            return;
        }
        self.open_list(
            ListKind::NotebookExport,
            vec![
                (
                    "Export as Python script (copied)".to_string(),
                    "# %% cell markers".to_string(),
                    "script".to_string(),
                ),
                (
                    "Export as Markdown (copied)".to_string(),
                    "cells + outputs".to_string(),
                    "markdown".to_string(),
                ),
                (
                    "Export as JSON (copied)".to_string(),
                    "nbformat 4 round-trip".to_string(),
                    "json".to_string(),
                ),
            ],
        );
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

    fn extensions_scan(&mut self) {
        let mut dirs = vec![
            self.explorer.root.join(".termed/extensions"),
            crate::config::config_dir().join("extensions"),
        ];
        dirs.dedup();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                for name in ["extension.json", "package.json"] {
                    let path = entry.path().join(name);
                    if let Ok(text) = std::fs::read_to_string(&path)
                        && let Ok(manifest) = crate::core::extensions::parse_manifest(&text)
                    {
                        let issues = crate::core::extensions::validate_manifest(&manifest, None);
                        if crate::core::extensions::is_installable(&issues) {
                            self.extension_registry
                                .install(manifest, path.display().to_string());
                        }
                    }
                }
            }
        }
    }

    fn extensions_list(&mut self) {
        self.extensions_scan();
        let conflicts = crate::core::extensions::detect_conflicts(&self.extension_registry);
        let mut rows = vec![(
            format!(
                "🧩 {} extension(s), {} conflict(s)",
                self.extension_registry.len(),
                conflicts.len()
            ),
            "Enter toggles enabled".to_string(),
            String::new(),
        )];
        for entry in self.extension_registry.entries() {
            let m = &entry.manifest;
            rows.push((
                format!(
                    "{} {} v{}",
                    if entry.enabled { "●" } else { "○" },
                    m.id(),
                    m.version
                ),
                format!(
                    "{} command(s) · {}",
                    m.contributes.commands.len(),
                    entry.source
                ),
                m.id(),
            ));
        }
        if self.extension_registry.is_empty() {
            rows.push((
                "No extensions found".to_string(),
                "Put extension.json manifests in .termed/extensions/<name>/".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Extensions, rows);
    }

    fn extension_commands_list(&mut self) {
        self.extensions_scan();
        let mut rows = Vec::new();
        for (ext_id, cmd) in self.extension_registry.enabled_commands() {
            rows.push((
                cmd.title.clone(),
                format!("{ext_id} · {}", cmd.id),
                format!("{ext_id}\t{}", cmd.id),
            ));
        }
        if rows.is_empty() {
            rows.push((
                "No contributed commands".to_string(),
                "Install an extension with contributes.commands".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::ExtensionCommands, rows);
    }

    fn remote_hosts_list(&mut self) {
        let config_path = dirs_home().join(".ssh/config");
        let text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let config = crate::core::remote::parse_ssh_config(&text).unwrap_or_default();
        let mut rows = vec![(
            format!("🌐 {} SSH host(s)", config.known_aliases().len()),
            config_path.display().to_string(),
            String::new(),
        )];
        for alias in config.known_aliases() {
            let host = config.resolve(&alias);
            rows.push((
                alias.clone(),
                format!(
                    "{}@{}:{} — Enter opens SSH in terminal",
                    host.user.as_deref().unwrap_or(""),
                    host.host_name,
                    host.port
                ),
                alias,
            ));
        }
        self.open_list(ListKind::Remote, rows);
    }

    pub(crate) fn remote_connect_target(&mut self, target: &str) {
        let target = target.trim();
        if target.is_empty() {
            return;
        }
        let config_path = dirs_home().join(".ssh/config");
        let text = std::fs::read_to_string(&config_path).unwrap_or_default();
        let config = crate::core::remote::parse_ssh_config(&text).unwrap_or_default();
        let host = if let Ok(uri) = crate::core::remote::RemoteUri::parse(target) {
            let mut resolved = config.resolve(&uri.host);
            if uri.user.is_some() {
                resolved.user = uri.user.clone();
            }
            if let Some(port) = uri.port {
                resolved.port = port;
            }
            resolved
        } else {
            config.resolve(target)
        };
        let options = crate::core::remote::SshOptions {
            batch_mode: false,
            allocate_tty: true,
            ..Default::default()
        };
        let argv = crate::core::remote::ssh_argv(&host, &options, &[]);
        self.run_argv_in_terminal(&argv);
        self.toast(format!("SSH → {}", host.destination()), ToastKind::Info);
    }

    fn collab_panel(&mut self) {
        let rel = self.rel_current_file();
        let now = now_ms();
        let rows = crate::core::collab::render_collab_panel(
            &self.collab_presence,
            &self.collab_threads,
            rel.as_deref(),
            now,
        );
        let mut list: Vec<(String, String, String)> = rows
            .into_iter()
            .map(|r| (r, String::new(), String::new()))
            .collect();
        if list.is_empty() {
            list.push((
                "No peers or comment threads yet".to_string(),
                "Collaboration: Comment on Selection adds a thread".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Collab, list);
    }

    pub(crate) fn collab_comment_add(&mut self, body: &str) {
        let body = body.trim();
        if body.is_empty() {
            return;
        }
        let rel = self.rel_current_file().unwrap_or_default();
        let (start, end) = self
            .editor()
            .map(|e| {
                let (a, _) = e.doc.pos(e.sel.start());
                let (b, _) = e.doc.pos(e.sel.end());
                (a, b)
            })
            .unwrap_or((0, 0));
        let id = self
            .collab_threads
            .create(rel, start, end, "me", body, now_ms());
        self.toast(format!("Comment thread #{id} added"), ToastKind::Success);
        self.collab_panel();
    }

    fn http_environments_list(&mut self) {
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for rel in [".env", "http-client.env.json", ".termed/http-env.json"] {
            let path = root.join(rel);
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if rel.ends_with(".json") {
                if let Ok(envs) = crate::core::http_env::parse_json_envs(&text) {
                    for env in envs {
                        rows.push((
                            format!("🌐 {} ({rel})", env.name),
                            format!("{} variable(s) — Enter selects", env.vars.len()),
                            env.name.clone(),
                        ));
                    }
                }
            } else if let Ok(env) = crate::core::http_env::parse_dotenv("default", &text) {
                rows.push((
                    format!("🌐 default ({rel})"),
                    format!("{} variable(s) — Enter selects", env.vars.len()),
                    "default".to_string(),
                ));
            }
        }
        if rows.is_empty() {
            rows.push((
                "No HTTP environments found".to_string(),
                "Add .env or http-client.env.json to the workspace".to_string(),
                String::new(),
            ));
        }
        self.open_list(ListKind::HttpEnv, rows);
    }

    fn http_history_list(&mut self) {
        let stats = self.http_history.stats();
        let mut rows = vec![(
            format!(
                "🌐 {} response(s) · {} ok · avg {}ms",
                stats.total, stats.success, stats.avg_latency_ms
            ),
            "Enter copies the response".to_string(),
            String::new(),
        )];
        for (i, resp) in self.http_history.iter_newest().enumerate() {
            rows.push((resp.summary(), resp.url.clone(), i.to_string()));
        }
        self.open_list(ListKind::HttpHistory, rows);
    }

    pub(crate) fn http_assertions_run(&mut self, spec: &str) {
        let Some(resp) = self.http_history.latest().cloned() else {
            self.toast("Run an HTTP request first", ToastKind::Info);
            return;
        };
        match crate::core::http_env::parse_assertions(spec) {
            Ok(assertions) => {
                let results = crate::core::http_env::evaluate_all(&assertions, &resp);
                let (passed, total) = crate::core::http_env::assertion_score(&results);
                let mut rows = vec![(
                    format!("✓ {passed}/{total} assertions passed"),
                    resp.summary(),
                    String::new(),
                )];
                for r in results {
                    rows.push((
                        format!("{} {}", if r.passed { "✓" } else { "✗" }, r.assertion),
                        r.detail,
                        String::new(),
                    ));
                }
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_watch_list(&mut self) {
        let mut rows = vec![(
            format!("👁 {} watch expression(s)", self.debug_console.watches.len()),
            "Enter removes; add via prompt row below".to_string(),
            String::new(),
        )];
        for watch in self.debug_console.watches.watches() {
            rows.push((
                watch.display(),
                if watch.enabled { "enabled" } else { "disabled" }.to_string(),
                watch.id.to_string(),
            ));
        }
        rows.push((
            "+ Add watch expression...".to_string(),
            "validated: assignments rejected".to_string(),
            "add".to_string(),
        ));
        self.open_list(ListKind::Watch, rows);
    }

    pub(crate) fn debug_watch_add(&mut self, expr: &str) {
        match self.debug_console.watches.add(expr.trim()) {
            Ok(_) => {
                self.toast("Watch added", ToastKind::Success);
                self.debug_watch_list();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_console_list(&mut self) {
        let mut rows: Vec<(String, String, String)> = self
            .debug_console
            .transcript_lines()
            .into_iter()
            .map(|l| (l, String::new(), String::new()))
            .collect();
        rows.push((
            "> Evaluate / REPL input...".to_string(),
            "Enter opens the prompt".to_string(),
            "input".to_string(),
        ));
        self.open_list(ListKind::Info, rows);
    }

    pub(crate) fn debug_console_submit(&mut self, input: &str) {
        match self.debug_console.submit(input) {
            Ok(class) => {
                if let Some(session) = &mut self.dap_session {
                    let _ = session.evaluate(input.trim());
                    self.debug_console
                        .record_notice("sent to debug adapter (repl)");
                } else {
                    self.debug_console
                        .record_notice(&format!("no live session; classified as {:?}", class.kind));
                }
                self.debug_console_list();
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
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

    fn scm_simple(&mut self, ok_label: &str, f: impl FnOnce(&Path) -> Result<String, String>) {
        let root = self.explorer.root.clone();
        match f(&root) {
            Ok(out) => {
                let first = out.lines().next().unwrap_or("").trim();
                self.toast(
                    if first.is_empty() {
                        ok_label.to_string()
                    } else {
                        format!("{ok_label}: {first}")
                    },
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn scm_status_list(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::status(&root) {
            Ok(st) => {
                self.scm_branch_cache = st.branch.clone();
                self.scm_rows_cache = st
                    .entries
                    .iter()
                    .map(|e| (e.path.clone(), e.label(), e.staged(), e.conflicted()))
                    .collect();
                let mut rows = vec![(
                    format!("⎇ {}", st.summary()),
                    "Enter on a file stages/unstages it".to_string(),
                    String::new(),
                )];
                for e in &st.entries {
                    rows.push((
                        format!("{}{} {}", e.index, e.worktree, e.path),
                        format!("{} — Enter toggles staging", e.label()),
                        e.path.clone(),
                    ));
                }
                if st.entries.is_empty() {
                    rows.push(("Working tree clean".into(), String::new(), String::new()));
                }
                self.open_list(ListKind::Scm, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn scm_stage_current(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let root = self.explorer.root.clone();
        match crate::core::scm::stage(&root, std::slice::from_ref(&rel)) {
            Ok(()) => self.toast(format!("Staged {rel}"), ToastKind::Success),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn scm_diff_stat(&mut self) {
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for staged in [false, true] {
            match crate::core::scm::diff_stat(&root, staged) {
                Ok(text) => {
                    rows.push((
                        if staged {
                            "— staged diff —".into()
                        } else {
                            "— unstaged diff —".into()
                        },
                        String::new(),
                        String::new(),
                    ));
                    if text.trim().is_empty() {
                        rows.push(("(no changes)".into(), String::new(), String::new()));
                    }
                    for line in text.lines() {
                        rows.push((line.to_string(), String::new(), String::new()));
                    }
                }
                Err(e) => {
                    self.toast(e, ToastKind::Error);
                    return;
                }
            }
        }
        self.open_list(ListKind::Info, rows);
    }

    fn scm_stash_list(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::stash_list(&root) {
            Ok(list) => {
                let rows = if list.is_empty() {
                    vec![("No stashes".into(), String::new(), String::new())]
                } else {
                    list.into_iter()
                        .map(|l| (l, "Enter copies this line".into(), String::new()))
                        .collect()
                };
                self.open_list(ListKind::Stash, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn scm_blame_line(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0 + 1).unwrap_or(1);
        let root = self.explorer.root.clone();
        match crate::core::scm::blame_line(&root, &rel, line) {
            Ok(text) => {
                self.clipboard.set(text.clone(), false);
                self.toast(format!("{rel}:{line} — {text}"), ToastKind::Info);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn scm_history(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::log(&root, 100) {
            Ok(lines) => {
                let rows = lines
                    .into_iter()
                    .map(|l| {
                        let hash = l.split_whitespace().next().unwrap_or("").to_string();
                        (l, "Enter copies the hash".into(), hash)
                    })
                    .collect();
                self.open_list(ListKind::History, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn scm_branch_list(&mut self) {
        let root = self.explorer.root.clone();
        match crate::core::scm::branches(&root) {
            Ok(list) => {
                let rows = list
                    .into_iter()
                    .map(|(name, current)| {
                        (
                            if current {
                                format!("● {name}")
                            } else {
                                name.clone()
                            },
                            if current {
                                "current branch".into()
                            } else {
                                "Enter switches".into()
                            },
                            name,
                        )
                    })
                    .collect();
                self.open_list(ListKind::Branches, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    pub(crate) fn scm_commit_with(&mut self, message: &str) {
        self.scm_simple("Committed", |root| crate::core::scm::commit(root, message));
    }

    pub(crate) fn scm_create_branch_named(&mut self, name: &str) {
        let root = self.explorer.root.clone();
        match crate::core::scm::create_branch(&root, name.trim())
            .and_then(|_| crate::core::scm::switch_branch(&root, name.trim()))
        {
            Ok(out) => self.toast(
                format!("On branch {} {out}", name.trim()),
                ToastKind::Success,
            ),
            Err(e) => self.toast(e, ToastKind::Error),
        }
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

    fn keybindings_path(&self) -> PathBuf {
        crate::config::config_dir().join("keybindings.txt")
    }

    fn keybindings_reload(&mut self, announce: bool) {
        let (bindings, mut errors) = crate::core::keybindings::load_file(&self.keybindings_path());
        let known: Vec<&str> = crate::core::registry::registry()
            .iter()
            .map(|e| e.id)
            .collect();
        errors.extend(crate::core::keybindings::conflicts(&bindings, &known));
        let n = bindings.len();
        self.user_keybindings = bindings;
        self.keybinding_errors = errors;
        if announce {
            if self.keybinding_errors.is_empty() {
                self.toast(
                    format!("User keybindings loaded: {n} binding(s)"),
                    ToastKind::Success,
                );
            } else {
                self.toast(
                    format!(
                        "{n} binding(s) loaded, {} problem(s): {}",
                        self.keybinding_errors.len(),
                        self.keybinding_errors[0]
                    ),
                    ToastKind::Error,
                );
            }
        }
    }

    fn keybindings_open_file(&mut self) {
        let path = self.keybindings_path();
        if !path.exists() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&path, crate::core::keybindings::template()) {
                self.toast(
                    format!("Cannot create keybindings file: {e}"),
                    ToastKind::Error,
                );
                return;
            }
        }
        self.open_file(&path);
    }

    fn keybindings_list(&mut self) {
        if self.user_keybindings.is_empty() && self.keybinding_errors.is_empty() {
            self.keybindings_reload(false);
        }
        let mut rows: Vec<(String, String, String)> = self
            .user_keybindings
            .iter()
            .map(|b| {
                (
                    format!("{}  →  {}", b.keys, b.command_id),
                    format!("line {}", b.line),
                    b.command_id.clone(),
                )
            })
            .collect();
        for e in &self.keybinding_errors {
            rows.push((format!("⚠ {e}"), String::new(), String::new()));
        }
        if rows.is_empty() {
            rows.push((
                "No user keybindings — open the keybindings file to add some".into(),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Keybindings, rows);
    }

    fn ensure_workspace_index(&mut self) {
        // UE-342: first build runs on the job runner; callers that
        // need the index immediately get a toast and retry on the
        // next invocation (poll_jobs installs the finished index).
        if self.workspace_index.is_none() && !self.index_building {
            let files = self.cached_project_files(20_000).to_vec();
            let root = self.explorer.root.clone();
            self.index_building = true;
            self.toast("Building workspace index in background…", ToastKind::Info);
            self.job_runner.submit("index-build", move || {
                let ix = crate::core::workspace_index::WorkspaceIndex::build(&root, &files);
                let esc = |t: &str| {
                    t.replace('\\', "\\\\")
                        .replace('\t', " ")
                        .replace('\n', " ")
                };
                let mut out = format!("{}\t{}", ix.files_scanned, ix.bytes_scanned);
                for e in &ix.entries {
                    out.push_str(&format!(
                        "\n{}\t{}\t{}\t{}\t{}",
                        esc(&e.path),
                        e.line,
                        esc(&e.kind),
                        esc(&e.name),
                        esc(&e.signature)
                    ));
                }
                Ok(out)
            });
        }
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

    fn workspace_symbol_list(&mut self) {
        self.ensure_workspace_index();
        let Some(ix) = &self.workspace_index else {
            return;
        };
        if ix.entries.is_empty() {
            self.toast("Workspace index found no symbols", ToastKind::Info);
            return;
        }
        let rows = ix
            .search("", 2000)
            .into_iter()
            .map(|e| {
                (
                    format!("{}  {}:{} — {}", e.name, e.path, e.line + 1, e.kind),
                    e.signature.clone(),
                    format!("{}\t{}", e.path, e.line),
                )
            })
            .collect();
        self.open_list(ListKind::Symbols, rows);
    }

    fn test_explorer_list(&mut self) {
        // UE-342: discovery off the UI thread; list what we have and
        // refresh in the background (poll_jobs installs results).
        if !self.tests_discovering {
            let files = self.cached_project_files(20_000).to_vec();
            let root = self.explorer.root.clone();
            self.tests_discovering = true;
            self.job_runner.submit("test-discovery", move || {
                let cases = crate::core::test_explorer::discover(&root, &files);
                Ok(cases
                    .iter()
                    .map(|t| {
                        format!(
                            "{}\t{}\t{}\t{}",
                            t.name.replace('\t', " "),
                            t.path,
                            t.line,
                            t.framework
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            });
        }
        if self.test_cases.is_empty() {
            self.toast(
                "Discovering tests in background — reopen Test Explorer shortly",
                ToastKind::Info,
            );
            return;
        }
        let rows = self
            .test_cases
            .iter()
            .enumerate()
            .map(|(i, t)| {
                (
                    format!("🧪 {}  {}:{}", t.name, t.path, t.line + 1),
                    format!("{} — Enter runs it in the terminal", t.framework),
                    i.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::Tests, rows);
    }

    fn run_argv_in_terminal(&mut self, argv: &[String]) {
        if argv.is_empty() {
            return;
        }
        let quoted: Vec<String> = argv
            .iter()
            .map(|a| {
                if a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+".contains(c))
                {
                    a.clone()
                } else {
                    format!("'{}'", a.replace('\'', "'\\''"))
                }
            })
            .collect();
        if self.terminals.is_empty() {
            self.new_terminal();
        }
        if let Some(t) = self.terminals.last_mut() {
            t.input = quoted.join(" ");
            t.input_cursor = t.input.len();
            t.submit_input();
        }
        self.focus = Focus::Terminal;
    }

    fn test_run_all(&mut self) {
        // Framework from the workspace shape: Cargo.toml wins, then go.mod,
        // package.json, else pytest.
        let root = &self.explorer.root;
        let framework = if root.join("Cargo.toml").exists() {
            "cargo"
        } else if root.join("go.mod").exists() {
            "go"
        } else if root.join("package.json").exists() {
            "jest"
        } else {
            "pytest"
        };
        let argv = crate::core::test_explorer::run_all_argv(framework);
        self.run_argv_in_terminal(&argv);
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

    fn save_breakpoints(&mut self) {
        let path = crate::config::config_dir().join("breakpoints.txt");
        if let Err(e) = self.breakpoints.save(&path) {
            self.toast(e, ToastKind::Error);
        }
    }

    fn breakpoint_toggle(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        let set = self.breakpoints.toggle(&rel, line);
        self.save_breakpoints();
        self.toast(
            format!(
                "Breakpoint {} at {rel}:{}",
                if set { "set" } else { "removed" },
                line + 1
            ),
            ToastKind::Info,
        );
    }

    fn breakpoint_list(&mut self) {
        if self.breakpoints.breakpoints.is_empty() {
            self.toast("No breakpoints — toggle one at the caret", ToastKind::Info);
            return;
        }
        let mut bps: Vec<&crate::core::debug::Breakpoint> =
            self.breakpoints.breakpoints.iter().collect();
        bps.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
        let rows: Vec<(String, String, String)> = bps
            .iter()
            .map(|b| {
                (
                    format!("🔴 {}", b.label()),
                    "Enter jumps".into(),
                    format!("{}\t{}", b.path, b.line),
                )
            })
            .collect();
        self.open_list(ListKind::Breakpoints, rows);
    }

    fn breakpoint_condition_prompt(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        let current = self
            .breakpoints
            .get(&rel, line)
            .and_then(|b| {
                b.condition
                    .clone()
                    .or_else(|| b.log_message.as_ref().map(|m| format!("log: {m}")))
            })
            .unwrap_or_default();
        self.prompt_edit(
            "Breakpoint Condition",
            "Expression, or `log: message` for a logpoint; empty clears",
            &current,
            crate::management::EditTarget::BreakpointCondition { path: rel, line },
        );
    }

    pub(crate) fn breakpoint_condition_set(&mut self, path: &str, line: usize, input: &str) {
        let input = input.trim();
        if let Some(msg) = input.strip_prefix("log:") {
            self.breakpoints.set_condition(path, line, None);
            self.breakpoints
                .set_log_message(path, line, Some(msg.trim().to_string()));
        } else if input.is_empty() {
            self.breakpoints.set_condition(path, line, None);
            self.breakpoints.set_log_message(path, line, None);
        } else {
            self.breakpoints.set_log_message(path, line, None);
            self.breakpoints
                .set_condition(path, line, Some(input.to_string()));
        }
        self.save_breakpoints();
        self.toast(
            format!("Breakpoint at {path}:{} updated", line + 1),
            ToastKind::Success,
        );
    }

    fn launch_config_list(&mut self) {
        let root = self.explorer.root.clone();
        let candidates = [
            root.join(".termed/launch.json"),
            root.join(".vscode/launch.json"),
        ];
        let Some(path) = candidates.iter().find(|p| p.exists()) else {
            self.toast(
                "No launch.json — create .termed/launch.json (VS Code format)",
                ToastKind::Info,
            );
            return;
        };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.toast(format!("Cannot read launch.json: {e}"), ToastKind::Error);
                return;
            }
        };
        match crate::core::debug::parse_launch(&text) {
            Ok(configs) => {
                let rows = configs
                    .iter()
                    .map(|c| {
                        (
                            format!("▶ {}", c.name),
                            format!(
                                "{} {} — Enter runs it + copies DAP payload",
                                c.program,
                                c.args.join(" ")
                            ),
                            serde_json::json!({
                                "name": c.name, "program": c.program, "args": c.args,
                            })
                            .to_string(),
                        )
                    })
                    .collect();
                self.open_list(ListKind::Launch, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn split_summary(&self) -> String {
        format!(
            "Editor groups: {} (active #{}, layout {})",
            self.split_layout.group_count(),
            self.split_layout.active_group,
            self.split_layout.serialize()
        )
    }

    fn split_editor(&mut self, dir: crate::core::splits::SplitDirection) {
        let group = self.split_layout.split_active(dir);
        self.split_group_editors.retain(|(g, _)| *g != group);
        self.split_group_editors.push((group, self.active));
        self.toast(
            format!(
                "Split into group #{group} — {} group(s); Focus Next cycles groups",
                self.split_layout.group_count()
            ),
            ToastKind::Success,
        );
    }

    fn split_close(&mut self) {
        let closing = self.split_layout.active_group;
        if self.split_layout.close_active() {
            self.split_group_editors.retain(|(g, _)| *g != closing);
            self.split_activate_group_editor();
            self.toast(self.split_summary(), ToastKind::Info);
        } else {
            self.toast("Only one editor group", ToastKind::Info);
        }
    }

    fn split_focus_next(&mut self) {
        // Remember where the current group points before moving.
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        let group = self.split_layout.focus_next();
        self.split_activate_group_editor();
        self.toast(format!("Editor group #{group} focused"), ToastKind::Info);
    }

    fn split_activate_group_editor(&mut self) {
        let group = self.split_layout.active_group;
        if let Some((_, idx)) = self
            .split_group_editors
            .iter()
            .find(|(g, _)| *g == group)
            .copied()
            && idx < self.editors.len()
        {
            self.active = idx;
            self.focus = Focus::Editor;
            if let Some(e) = self.editor_mut() {
                e.scroll_into_view();
            }
        }
    }

    fn load_data_table(&mut self) -> bool {
        let Some(e) = self.editor() else {
            self.toast("Open a CSV/TSV/JSONL file first", ToastKind::Info);
            return false;
        };
        let text = e.doc.rope.to_string();
        let name = e.doc.name();
        let lower = name.to_lowercase();
        let table = if lower.ends_with(".jsonl") || lower.ends_with(".ndjson") {
            match crate::core::data_view::parse_jsonl(&text) {
                Ok(t) => t,
                Err(err) => {
                    self.toast(err, ToastKind::Error);
                    return false;
                }
            }
        } else {
            let delim = crate::core::data_view::infer_delimiter(&text);
            crate::core::data_view::parse_delimited(&text, delim)
        };
        if table.headers.is_empty() {
            self.toast("No tabular data in this file", ToastKind::Info);
            return false;
        }
        self.data_table_source = name;
        self.data_table = Some(table);
        true
    }

    fn data_table_view(&mut self) {
        if !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let (rows_n, cols_n) = table.shape();
        let mut rows = vec![(
            format!(
                "▦ {} — {rows_n} row(s) × {cols_n} column(s)",
                self.data_table_source
            ),
            "Sort via View: Sort Data Table by Column".into(),
            String::new(),
        )];
        for line in table.render(200).lines() {
            rows.push((line.to_string(), String::new(), String::new()));
        }
        for (i, h) in table.headers.iter().enumerate() {
            rows.push((
                table.column_stats(i).summary(h),
                String::new(),
                String::new(),
            ));
        }
        self.open_list(ListKind::Info, rows);
    }

    fn data_table_columns(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let rows = table
            .headers
            .iter()
            .enumerate()
            .map(|(i, h)| {
                (
                    format!("Sort by {h}"),
                    table.column_stats(i).summary(h),
                    i.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::DataColumns, rows);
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

    fn explorer_clip(&mut self, cut: bool) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        if entry.path == self.explorer.root {
            self.toast("Cannot copy/cut the workspace root", ToastKind::Info);
            return;
        }
        self.toast(
            format!(
                "{} {} — paste in the target folder",
                if cut { "Cut" } else { "Copied" },
                entry.name
            ),
            ToastKind::Info,
        );
        self.explorer_clipboard = Some((entry.path, cut));
    }

    fn explorer_paste(&mut self) {
        let Some((src, cut)) = self.explorer_clipboard.clone() else {
            self.toast("Nothing copied — copy or cut a file first", ToastKind::Info);
            return;
        };
        let dir = self.explorer_target_dir();
        if src.is_dir() && dir.starts_with(&src) {
            self.toast("Cannot paste a folder into itself", ToastKind::Error);
            return;
        }
        let Some(name) = src.file_name().map(|n| n.to_os_string()) else {
            self.toast("Invalid source path", ToastKind::Error);
            return;
        };
        let dest = unique_dest(&dir, &name);
        let result = if cut {
            std::fs::rename(&src, &dest)
                .or_else(|_| copy_recursive(&src, &dest).and_then(|()| remove_recursive(&src)))
        } else {
            copy_recursive(&src, &dest)
        };
        match result {
            Ok(()) => {
                if cut {
                    self.explorer_clipboard = None;
                }
                self.explorer.refresh();
                self.toast(format!("Pasted {}", dest.display()), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Paste failed: {e}"), ToastKind::Error),
        }
    }

    fn explorer_duplicate(&mut self) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        let Some(parent) = entry.path.parent().map(Path::to_path_buf) else {
            return;
        };
        let Some(name) = entry.path.file_name().map(|n| n.to_os_string()) else {
            return;
        };
        let dest = unique_dest(&parent, &name);
        match copy_recursive(&entry.path, &dest) {
            Ok(()) => {
                self.explorer.refresh();
                self.toast(
                    format!("Duplicated to {}", dest.display()),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Duplicate failed: {e}"), ToastKind::Error),
        }
    }

    /// Enter in a PaletteMode::List palette (UE round 14).
    fn list_accept(&mut self, index: usize) {
        let Some((label, _, payload)) = self.list_rows.get(index).cloned() else {
            return;
        };
        match self.list_kind {
            ListKind::Info | ListKind::Perf => {}
            ListKind::Scm => {
                if payload.is_empty() {
                    return;
                }
                let root = self.explorer.root.clone();
                let staged = crate::core::scm::status(&root)
                    .map(|st| {
                        st.entries
                            .iter()
                            .find(|e| e.path == payload)
                            .is_some_and(|e| e.staged() && !e.unstaged())
                    })
                    .unwrap_or(false);
                let result = if staged {
                    crate::core::scm::unstage(&root, std::slice::from_ref(&payload))
                } else {
                    crate::core::scm::stage(&root, std::slice::from_ref(&payload))
                };
                match result {
                    Ok(()) => {
                        self.toast(
                            format!("{} {payload}", if staged { "Unstaged" } else { "Staged" }),
                            ToastKind::Success,
                        );
                        self.scm_status_list();
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            ListKind::Branches => {
                if payload.is_empty() {
                    return;
                }
                let root = self.explorer.root.clone();
                match crate::core::scm::switch_branch(&root, &payload) {
                    Ok(_) => {
                        self.git_branch = Some(payload.clone());
                        self.explorer.refresh();
                        self.toast(format!("On branch {payload}"), ToastKind::Success);
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            ListKind::Stash | ListKind::History => {
                let text = if payload.is_empty() { label } else { payload };
                self.clipboard.set(text.clone(), false);
                self.toast(format!("Copied {text}"), ToastKind::Info);
            }
            ListKind::Macros => {
                let steps = self
                    .macro_store
                    .get(&payload)
                    .map(|m| m.steps.clone())
                    .unwrap_or_default();
                self.play_macro(&steps);
            }
            ListKind::MacroDelete => {
                if self.macro_store.delete(&payload) {
                    let path = crate::config::config_dir().join("macros.txt");
                    match self.macro_store.save(&path) {
                        Ok(()) => self.toast(format!("Macro `{payload}` deleted"), ToastKind::Info),
                        Err(e) => self.toast(
                            format!("Macro deleted in memory but save failed: {e}"),
                            ToastKind::Error,
                        ),
                    }
                }
            }
            ListKind::Keybindings => {
                if let Some(entry) = crate::core::registry::by_id(&payload) {
                    self.run(entry.cmd);
                }
            }
            ListKind::Symbols | ListKind::Breakpoints => {
                let mut parts = payload.splitn(2, '\t');
                let (Some(rel), Some(line)) = (parts.next(), parts.next()) else {
                    return;
                };
                let line: usize = line.parse().unwrap_or(0);
                let path = self.explorer.root.join(rel);
                self.record_nav();
                self.open_file(&path);
                if let Some(e) = self.editor_mut() {
                    e.goto_line(line);
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            ListKind::Tests => {
                if let Ok(i) = payload.parse::<usize>() {
                    let argv = self
                        .test_cases
                        .get(i)
                        .map(crate::core::test_explorer::run_argv);
                    if let Some(argv) = argv {
                        self.run_argv_in_terminal(&argv);
                    }
                }
            }
            ListKind::Launch => {
                // Copy the DAP payload (initialize + setBreakpoints for the
                // current file) and run the program in the terminal. A live
                // debug-adapter session is the next slice (ledger).
                let rel = self.rel_current_file().unwrap_or_default();
                let bps: Vec<&crate::core::debug::Breakpoint> = self.breakpoints.for_file(&rel);
                let dap = format!(
                    "{}\n{}",
                    crate::core::debug::initialize_request(1),
                    crate::core::debug::set_breakpoints_request(2, &rel, &bps)
                );
                self.clipboard.set(dap, false);
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                    let mut argv = vec![v["program"].as_str().unwrap_or_default().to_string()];
                    if let Some(args) = v["args"].as_array() {
                        argv.extend(args.iter().filter_map(|a| a.as_str().map(str::to_string)));
                    }
                    argv.retain(|a| !a.is_empty());
                    self.run_argv_in_terminal(&argv);
                }
                self.toast(
                    "DAP payload copied; program running in terminal",
                    ToastKind::Info,
                );
            }
            ListKind::DataColumns => {
                if let Ok(col) = payload.parse::<usize>()
                    && let Some(table) = &mut self.data_table
                {
                    table.sort_by(col, false);
                }
                // Re-show the sorted table without reloading from disk.
                let Some(table) = &self.data_table else {
                    return;
                };
                let mut rows = vec![(
                    format!("▦ {} (sorted)", self.data_table_source),
                    String::new(),
                    String::new(),
                )];
                for line in table.render(200).lines() {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.open_list(ListKind::Info, rows);
            }
            // ---- UE round 15 list kinds ----
            ListKind::LaunchLive => {
                if let Ok(i) = payload.parse::<usize>() {
                    self.debug_start_config(i);
                }
            }
            ListKind::DebugStack => {
                let mut parts = payload.splitn(3, '\t');
                let (Some(rel), Some(line), Some(frame)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return;
                };
                if !rel.is_empty() {
                    let path = if Path::new(rel).is_absolute() {
                        PathBuf::from(rel)
                    } else {
                        self.explorer.root.join(rel)
                    };
                    self.open_file(&path);
                    if let Some(e) = self.editor_mut() {
                        e.goto_line(line.parse().unwrap_or(0));
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                }
                if let Ok(frame_id) = frame.parse::<i64>()
                    && let Some(session) = &mut self.dap_session
                {
                    let _ = session.request_variables(frame_id);
                }
            }
            ListKind::DebugVars => {
                if let Some((_, reference)) = payload.rsplit_once('\t')
                    && let Ok(reference) = reference.parse::<i64>()
                    && reference > 0
                    && let Some(session) = &mut self.dap_session
                {
                    let _ = session.request_variable_children(reference);
                    self.toast("Expanding variable — reopen Variables", ToastKind::Info);
                }
            }
            ListKind::Hunks => {
                if payload.is_empty() {
                    return;
                }
                let mut parts = payload.splitn(3, '\t');
                let (Some(staged), Some(rel), Some(index)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return;
                };
                let staged = staged == "1";
                let index: usize = index.parse().unwrap_or(0);
                let root = self.explorer.root.clone();
                let rel = rel.to_string();
                match crate::core::diff_hunks::file_diff(&root, &rel, staged) {
                    Ok(fd) => {
                        let result = if staged {
                            crate::core::diff_hunks::unstage_hunk(&root, &fd, index)
                        } else {
                            crate::core::diff_hunks::stage_hunk(&root, &fd, index)
                        };
                        match result {
                            Ok(()) => {
                                self.toast(
                                    format!(
                                        "Hunk {} {}",
                                        index + 1,
                                        if staged { "unstaged" } else { "staged" }
                                    ),
                                    ToastKind::Success,
                                );
                                self.scm_diff_hunks();
                            }
                            Err(e) => self.toast(e, ToastKind::Error),
                        }
                    }
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            ListKind::Conflicts => {
                if let Some((rel, index)) = payload.rsplit_once('\t') {
                    let index: usize = index.parse().unwrap_or(0);
                    self.conflict_resolution_list(rel, index);
                }
            }
            ListKind::ConflictResolve => {
                let Some((rel, index)) = self.conflict_target.clone() else {
                    return;
                };
                let resolution = match payload.as_str() {
                    "ours" => crate::core::diff_hunks::Resolution::Ours,
                    "theirs" => crate::core::diff_hunks::Resolution::Theirs,
                    "both" => crate::core::diff_hunks::Resolution::Both,
                    "base" => crate::core::diff_hunks::Resolution::Base,
                    _ => return,
                };
                let full = self.explorer.root.join(&rel);
                match std::fs::read_to_string(&full) {
                    Ok(text) => {
                        match crate::core::diff_hunks::resolve_conflict(&text, index, resolution) {
                            Ok(updated) => match std::fs::write(&full, updated) {
                                Ok(()) => {
                                    self.toast(
                                        format!("Conflict in {rel} resolved ({payload})"),
                                        ToastKind::Success,
                                    );
                                    self.open_file(&full);
                                    self.scm_conflicts();
                                }
                                Err(e) => {
                                    self.toast(format!("Cannot write {rel}: {e}"), ToastKind::Error)
                                }
                            },
                            Err(e) => self.toast(e, ToastKind::Error),
                        }
                    }
                    Err(e) => self.toast(format!("Cannot read {rel}: {e}"), ToastKind::Error),
                }
            }
            ListKind::References | ListKind::Problems => {
                let mut parts = payload.splitn(2, '\t');
                let (Some(rel), Some(line)) = (parts.next(), parts.next()) else {
                    return;
                };
                let path = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    self.explorer.root.join(rel)
                };
                self.record_nav();
                self.open_file(&path);
                if let Some(e) = self.editor_mut() {
                    e.goto_line(line.parse().unwrap_or(0));
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            ListKind::RenamePlan => {
                if payload != "apply" {
                    return;
                }
                let Some((old, new, plans)) = self.rename_plan.take() else {
                    return;
                };
                let root = self.explorer.root.clone();
                let (files, replaced, errors) =
                    crate::core::workspace_index::apply_rename_plan(&root, &plans, &old, &new);
                if errors.is_empty() {
                    self.toast(
                        format!(
                            "Renamed {old} → {new}: {replaced} occurrence(s) in {files} file(s)"
                        ),
                        ToastKind::Success,
                    );
                } else {
                    self.toast(
                        format!("Renamed in {files} file(s); errors: {}", errors.join("; ")),
                        ToastKind::Error,
                    );
                }
                self.index_refresh();
            }
            ListKind::TestStatus => {
                if let Some(r) = self.test_results.iter().find(|r| r.name == payload)
                    && !r.detail.is_empty()
                {
                    self.clipboard.set(r.detail.clone(), false);
                    self.toast("Failure detail copied", ToastKind::Info);
                }
            }
            ListKind::Tasks => {
                if !payload.is_empty() {
                    self.run_task_label(&payload);
                }
            }
            ListKind::HttpRequests => {
                if let Ok(i) = payload.parse::<usize>() {
                    self.http_execute(i);
                }
            }
            ListKind::HttpCurl => {
                if let Ok(i) = payload.parse::<usize>()
                    && let Some(req) = self.http_cache.get(i)
                {
                    let curl = crate::core::http_client::curl_command(req);
                    self.clipboard.set(curl, false);
                    self.toast("curl command copied", ToastKind::Success);
                }
            }
            ListKind::DataExport => {
                let Some(table) = &self.data_table else {
                    return;
                };
                let text = match payload.as_str() {
                    "csv" => crate::core::table_query::export_csv(table),
                    "tsv" => crate::core::table_query::export_tsv(table),
                    "json" => crate::core::table_query::export_json(table),
                    "markdown" => crate::core::table_query::export_markdown(table),
                    "html" => crate::core::table_query::export_html(table),
                    _ => return,
                };
                self.clipboard.set(text, false);
                self.toast(
                    format!("Table exported as {} (copied)", payload.to_uppercase()),
                    ToastKind::Success,
                );
            }
            ListKind::MacroEdit => {
                if !payload.is_empty() {
                    self.macro_steps_list(&payload);
                }
            }
            ListKind::MacroSteps => {
                let (Some(name), Ok(index)) =
                    (self.macro_edit_name.clone(), payload.parse::<usize>())
                else {
                    return;
                };
                let removed = self
                    .macro_store
                    .macros
                    .iter_mut()
                    .find(|m| m.name == name)
                    .and_then(|m| m.remove_step(index));
                if let Some(step) = removed {
                    let path = crate::config::config_dir().join("macros.txt");
                    match self.macro_store.save(&path) {
                        Ok(()) => self.toast(format!("Removed step `{step}`"), ToastKind::Info),
                        Err(e) => self.toast(
                            format!("Step removed in memory but save failed: {e}"),
                            ToastKind::Error,
                        ),
                    }
                    self.macro_steps_list(&name);
                }
            }
            ListKind::MacroExport => {
                if let Some(json) = self.macro_store.export_json(&payload) {
                    self.clipboard.set(json, false);
                    self.toast(format!("Macro `{payload}` JSON copied"), ToastKind::Success);
                }
            }
            ListKind::ThemeFix => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast(format!("Copied {payload}"), ToastKind::Info);
                }
            }
            ListKind::ThemeCss => {
                if !payload.is_empty() {
                    self.clipboard.set(payload, false);
                    self.toast("CSS variables copied", ToastKind::Success);
                }
            }
            ListKind::Transform => {
                if !payload.is_empty() {
                    self.transform_apply(&payload);
                }
            }
            ListKind::Notebook => {
                // UE-333: Enter runs a code cell in the kernel;
                // markdown/raw cells copy their source.
                if let Ok(i) = payload.parse::<usize>() {
                    self.notebook_run_cell(i);
                }
            }
            ListKind::NotebookExport => {
                if let Some(nb) = self.current_notebook() {
                    let text = match payload.as_str() {
                        "script" => nb.to_python_script(),
                        "markdown" => nb.to_markdown(),
                        "json" => nb.to_json_string(),
                        _ => return,
                    };
                    self.clipboard.set(text, false);
                    self.toast("Notebook export copied", ToastKind::Success);
                }
            }
            ListKind::Coverage => {
                if let Ok(line) = payload.parse::<u32>() {
                    if let Some(e) = self.editor_mut() {
                        e.goto_line(line.saturating_sub(1) as usize);
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                } else if !payload.is_empty() {
                    let path = self.explorer.root.join(&payload);
                    self.open_file(&path);
                    self.focus = Focus::Editor;
                }
            }
            ListKind::Extensions => {
                if !payload.is_empty() {
                    let enabled = self
                        .extension_registry
                        .get(&payload)
                        .map(|e| e.enabled)
                        .unwrap_or(false);
                    let _ = self.extension_registry.set_enabled(&payload, !enabled);
                    self.extensions_list();
                }
            }
            ListKind::ExtensionCommands => {
                if let Some((ext_id, cmd_id)) = payload.split_once('\t') {
                    let vars = crate::core::extensions::PlanVariables {
                        file: self
                            .editor()
                            .and_then(|e| e.doc.path.as_ref())
                            .map(|p| p.display().to_string()),
                        workspace: Some(self.explorer.root.display().to_string()),
                        line: self.editor().map(|e| e.cursor().0 as u64 + 1),
                        column: self.editor().map(|e| e.cursor().1 as u64 + 1),
                        language: None,
                    };
                    match crate::core::extensions::plan_command(
                        &self.extension_registry,
                        ext_id,
                        cmd_id,
                        &vars,
                    ) {
                        Ok(plan) => self.run_argv_in_terminal(&plan.argv),
                        Err(e) => self.toast(e.to_string(), ToastKind::Error),
                    }
                }
            }
            ListKind::Remote => {
                if !payload.is_empty() {
                    self.remote_browse = Some((payload.clone(), "~".to_string()));
                    self.remote_connect_target(&payload);
                }
            }
            ListKind::RemoteBrowse => {
                if let Some((host, _)) = self.remote_browse.clone()
                    && !payload.is_empty()
                {
                    if payload.ends_with('/') {
                        self.remote_browse =
                            Some((host, payload.trim_end_matches('/').to_string()));
                        self.remote_browse_fetch();
                    } else {
                        self.remote_open_file(&host, &payload);
                    }
                }
            }
            ListKind::AgentRoster | ListKind::AgentTrace | ListKind::TaskOutput => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast("Copied", ToastKind::Info);
                }
            }
            ListKind::AgentContracts => {
                // Enter approves a proposed contract (UE-355).
                let outcome = self
                    .agent_contracts
                    .iter_mut()
                    .find(|c| c.id == payload)
                    .map(|contract| {
                        let id = contract.id.clone();
                        contract.approve().map(|()| id)
                    });
                match outcome {
                    Some(Ok(id)) => {
                        self.toast(format!("Contract {id} approved"), ToastKind::Success)
                    }
                    Some(Err(e)) => self.toast(e.to_string(), ToastKind::Error),
                    None => {}
                }
            }
            ListKind::McpServers => {
                // Enter toggles a server, or a tool when payload is namespaced.
                if payload.contains("__") {
                    self.mcp_hub_view.toggle_tool(&payload);
                    self.toast(format!("Toggled tool {payload}"), ToastKind::Info);
                } else if !payload.is_empty() {
                    self.mcp_hub_view.toggle_server(&payload);
                    self.toast(format!("Toggled server {payload}"), ToastKind::Info);
                }
                self.mcp_hub_list();
            }
            ListKind::McpPrompts => {
                if !payload.is_empty() {
                    self.agent.input = format!("/{payload} ");
                    self.toast(
                        "MCP prompt staged in agent input — add arguments and send",
                        ToastKind::Info,
                    );
                }
            }
            ListKind::McpResources => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast(format!("Copied {payload}"), ToastKind::Info);
                }
            }
            ListKind::AiResearch | ListKind::AgentMemory | ListKind::McpInventory => {
                if !payload.is_empty() {
                    self.clipboard.set(payload.clone(), false);
                    self.toast("Copied", ToastKind::Info);
                }
            }
            ListKind::McpAuthority => {
                // Enter runs the deterministic gate at a Write ceiling
                // without policy approval: Execute/Delegate/Payment
                // tools deny and the decision is logged (RP-06).
                if payload.contains("__") {
                    match self.authority_lattice.authorize(
                        &payload,
                        crate::core::research::Authority::Write,
                        false,
                    ) {
                        Ok(()) => self.toast(
                            format!("{payload}: allowed at Write ceiling"),
                            ToastKind::Success,
                        ),
                        Err(e) => self.toast(e, ToastKind::Error),
                    }
                    self.mcp_authority_list();
                }
            }
            ListKind::AgentTransactions => {
                if !payload.is_empty() {
                    let outcome = self.edit_ledger_store().approve(&payload, now_ms());
                    match outcome {
                        Ok(()) => {
                            let path = self.explorer.root.join(".term-ed/edit-transactions.json");
                            match self.edit_ledger_store().save(&path) {
                                Ok(()) => self.toast(
                                    format!("Transaction {payload} approved"),
                                    ToastKind::Success,
                                ),
                                Err(e) => self.toast(
                                    format!("Approved but save failed: {e}"),
                                    ToastKind::Error,
                                ),
                            }
                        }
                        Err(e) => self.toast(e, ToastKind::Error),
                    }
                    self.agent_transactions_list();
                }
            }
            ListKind::McpTestCall => {
                if payload.contains("__") {
                    let verdict = self.authority_lattice.authorize(
                        &payload,
                        crate::core::research::Authority::Write,
                        false,
                    );
                    self.agent.input = format!(
                        "Call MCP tool {payload} with arguments I provide next; \
                         show the exact arguments and wait for my approval before executing."
                    );
                    self.agent.cursor = self.agent.input.chars().count();
                    match verdict {
                        Ok(()) => self.toast(
                            format!("{payload} staged — allowed at Write ceiling"),
                            ToastKind::Info,
                        ),
                        Err(e) => {
                            self.toast(format!("{payload} staged; gate: {e}"), ToastKind::Info)
                        }
                    }
                }
            }
            ListKind::DebugPanel | ListKind::DataGrid => {}
            ListKind::Collab => {}
            ListKind::HttpEnv => {
                if !payload.is_empty() {
                    self.http_env_name = payload.clone();
                    self.toast(format!("HTTP environment: {payload}"), ToastKind::Success);
                }
            }
            ListKind::HttpHistory => {
                if let Ok(i) = payload.parse::<usize>()
                    && let Some(resp) = self.http_history.get_from_newest(i)
                {
                    self.clipboard.set(resp.render(), false);
                    self.toast("Response copied", ToastKind::Success);
                }
            }
            ListKind::Watch => {
                if payload == "add" {
                    self.prompt_edit(
                        "Add Watch Expression",
                        "e.g. items.len() — assignments are rejected",
                        "",
                        crate::management::EditTarget::DebugWatchAdd,
                    );
                } else if let Ok(id) = payload.parse::<u64>() {
                    self.debug_console.watches.remove(id);
                    self.debug_watch_list();
                }
            }
            ListKind::Profiles => {
                if !payload.is_empty() {
                    self.profile_apply(&payload);
                }
            }
        }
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

    fn find_related(&mut self) {
        let seed = match self
            .editor()
            .map(|e| e.selected_text())
            .filter(|s| !s.trim().is_empty())
        {
            Some(seed) => seed,
            None => match self.editor().and_then(|e| {
                crate::code_intel::word_at(&e.doc.line_str(e.cursor().0), e.cursor().1)
            }) {
                Some(w) => w.text,
                None => {
                    self.toast(
                        "Select some code (or put the cursor on a name) to find related code",
                        ToastKind::Info,
                    );
                    return;
                }
            },
        };

        // Gather candidate chunks from the project plus unsaved buffers.
        // The override lookup runs once per project file, so index the
        // buffers by path (first buffer wins per path, as the previous
        // linear find did) instead of scanning the list per file and
        // cloning the winning text.
        let mut overrides: std::collections::HashMap<PathBuf, String> =
            std::collections::HashMap::new();
        for (p, t) in self.buffer_overrides() {
            overrides.entry(p).or_insert(t);
        }
        let mut files_with_text: Vec<(PathBuf, String)> = Vec::new();
        let files = self.cached_project_files(4000).to_vec();
        let max = self.autofix.max_file_bytes as usize;
        for rel in &files {
            let path = self.explorer.root.join(rel);
            if crate::credentials::is_private_path(&path) {
                continue;
            }
            if let Some(text) = overrides.get(&path) {
                if text.len() <= max {
                    files_with_text.push((path, text.clone()));
                }
            } else if let Ok(text) = std::fs::read_to_string(&path)
                && text.len() <= max
            {
                files_with_text.push((path, text));
            }
        }
        if files_with_text.is_empty() {
            self.toast("No files to search in this project", ToastKind::Info);
            return;
        }
        // Hybrid retrieval over the persistent workspace index: unchanged
        // chunks reuse their stored vectors, so repeat searches embed only
        // what changed. The local server (chat + embeddings) starts on
        // demand if it is not already running.
        let http = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(300)))
            .build()
            .new_agent();
        let mut endpoint = crate::provider::local_endpoint(&self.preferences.agent);
        let model =
            crate::local_server::embedding_model_for(&self.preferences.agent.embedding_model);
        let root = self.explorer.root.clone();
        let retrieval = self.preferences.agent.retrieval.clone();
        let build = |http: &ureq::Agent, endpoint: &str| {
            crate::embeddings::build_or_refresh(
                http,
                endpoint,
                &model,
                &root,
                &files_with_text,
                &retrieval,
            )
        };
        let index = match build(&http, &endpoint) {
            Ok(index) => index,
            Err(first) => {
                let cancel = std::sync::atomic::AtomicBool::new(false);
                match crate::local_server::ensure_running(
                    &http,
                    &endpoint,
                    &self.preferences.agent.model,
                    &self.preferences.agent.embedding_model,
                    &self.preferences.agent.onnx,
                    &self.preferences.agent.python_command,
                    || cancel.load(std::sync::atomic::Ordering::SeqCst),
                    |_| {},
                ) {
                    Ok(ensured) => {
                        if let Some(notice) = ensured.notice {
                            self.toast(notice, ToastKind::Info);
                        }
                        // The server may have shifted ports when another
                        // app owned the configured one.
                        endpoint = ensured.endpoint;
                        match build(&http, &endpoint) {
                            Ok(index) => index,
                            Err(e) => {
                                self.toast(e, ToastKind::Error);
                                return;
                            }
                        }
                    }
                    Err(_) => {
                        self.toast(first, ToastKind::Error);
                        return;
                    }
                }
            }
        };
        let query_vector = match crate::embeddings::embed_texts(
            &http,
            &endpoint,
            &model,
            std::slice::from_ref(&seed),
            "query",
        ) {
            Ok(mut vectors) if !vectors.is_empty() => vectors.remove(0),
            Ok(_) => {
                self.toast("Embedding server returned no vector", ToastKind::Error);
                return;
            }
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let hits = crate::embeddings::maybe_rerank(
            &http,
            &endpoint,
            &self.preferences.agent.onnx.rerank_model,
            &seed,
            index.search(&query_vector, &seed, 40),
        );
        if hits.is_empty() {
            self.toast(
                format!(
                    "Nothing semantically close to that ({} chunks indexed)",
                    index.len()
                ),
                ToastKind::Info,
            );
            return;
        }
        let mut items = Vec::new();
        let mut hints = Vec::new();
        let mut locations = Vec::new();
        for hit in &hits {
            let rel = crate::search::relative(&self.explorer.root, &hit.chunk.path);
            let first = hit.chunk.text.lines().next().unwrap_or("").trim();
            items.push(format!(
                "{rel}:{}-{}  {first}",
                hit.chunk.start_line + 1,
                hit.chunk.end_line + 1
            ));
            hints.push(format!("{:.0}% related", hit.score * 100.0));
            locations.push(crate::code_intel::Location {
                path: hit.chunk.path.clone(),
                line: hit.chunk.start_line,
                col: 0,
                preview: first.to_string(),
                definition: false,
            });
        }
        self.management.locations = locations;
        self.palette = Some(Palette {
            mode: PaletteMode::Locations,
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

    // ============================================================ code intel

    /// The identifier under (or just before) the caret, if there is one.
    fn symbol_under_caret(&self) -> Option<crate::code_intel::Word> {
        let e = self.editor()?;
        let (line, col) = e.cursor();
        crate::code_intel::word_at(&e.doc.line_str(line), col)
    }

    /// Open the editor context menu for the word under the caret. The menu is
    /// the normal palette, so filtering by typing works and every action also
    /// appears in the command list.
    pub fn open_context_menu(&mut self) {
        let word = self.symbol_under_caret();
        let (context, word_label) = match &word {
            Some(w) => (
                format!(
                    "`{}` ({}), line {}",
                    w.text,
                    w.kind.label(),
                    self.editor().map(|e| e.cursor().0 + 1).unwrap_or(0)
                ),
                w.text.clone(),
            ),
            None => (
                "no symbol here; cursor actions only".to_string(),
                String::new(),
            ),
        };
        self.management.word = word;
        let mut items: Vec<String> = Vec::new();
        let mut hints: Vec<String> = Vec::new();
        let mut runnable: Vec<Command> = Vec::new();
        fn push(
            title: String,
            hint: &str,
            cmd: Command,
            items: &mut Vec<String>,
            hints: &mut Vec<String>,
            run: &mut Vec<Command>,
        ) {
            items.push(title);
            hints.push(hint.to_string());
            run.push(cmd);
        }
        if !word_label.is_empty() {
            push(
                format!("Inspect {word_label}"),
                "Declaration, uses and likely problems",
                Command::InspectSymbol,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Go to Definition of {word_label}"),
                "Nearest declaration in this file",
                Command::GotoDefinition,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Find All References to {word_label}"),
                "Whole project, whole word",
                Command::FindReferences,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Rename {word_label}..."),
                "Preview before anything changes",
                Command::RenameSymbol,
                &mut items,
                &mut hints,
                &mut runnable,
            );
            push(
                format!("Copy File:Line of {word_label}"),
                "For sharing and notes",
                Command::CopySymbolPath,
                &mut items,
                &mut hints,
                &mut runnable,
            );
        }
        for (title, hint, cmd) in [
            (
                "Extract Enclosing Block...",
                "Pull a function into its own buffer",
                Command::ExtractBlock,
            ),
            (
                "Sort Selected Lines",
                "Case-insensitive, keeps duplicates",
                Command::SortLines,
            ),
            (
                "Remove Duplicate Lines",
                "Keeps the first of each",
                Command::DedupeLines,
            ),
            ("Find in Files", "Search the project", Command::FindInFiles),
            (
                "Toggle Line Comment",
                "Comment the selection",
                Command::ToggleComment,
            ),
        ] {
            push(
                title.to_string(),
                hint,
                cmd,
                &mut items,
                &mut hints,
                &mut runnable,
            );
        }
        // UE-205: invented AI section, generated from this exact context
        // (symbol/selection/diagnostics/git) at menu-open time.
        let ai_entries = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
        let mut ai_rows: Vec<Option<usize>> = vec![None; items.len()];
        for (i, entry) in ai_entries.iter().enumerate() {
            items.push(entry.title.clone());
            hints.push(entry.hint());
            ai_rows.push(Some(i));
        }
        self.management.context_commands = runnable;
        self.palette = Some(Palette {
            mode: PaletteMode::ContextMenu,
            filtered: (0..items.len())
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            items,
            hints,
            ai_entries,
            ai_rows,
            ..Palette::default()
        });
        // Remember the subject so the palette title can name it.
        self.management.context_title = context;
        self.focus = Focus::Palette;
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

    /// UE-202: snapshot the live editor context for the generator.
    /// `None` when invented menus are disabled or the file is secret.
    fn ai_menu_context(
        &self,
        origin: crate::core::ai_menu::MenuOrigin,
    ) -> Option<crate::core::ai_menu::MenuContext> {
        use crate::core::ai_menu::{DiagSummary, MenuContext};
        if !self.preferences.editor.ai_menus {
            return None;
        }
        let mut ctx = MenuContext {
            origin,
            git_branch: self.git_branch.clone(),
            ..Default::default()
        };
        if let Some(e) = self.editor() {
            if let Some(path) = &e.doc.path {
                if Self::ai_menu_path_is_secret(path) {
                    return None;
                }
                ctx.rel_path = crate::search::relative(&self.explorer.root, path);
                ctx.diagnostics = self
                    .lsp
                    .diagnostics_for(path)
                    .iter()
                    .map(|d| DiagSummary {
                        line: d.line,
                        severity: d.severity,
                        message: d.message.clone(),
                        source: d.source.clone(),
                    })
                    .collect();
            }
            ctx.file_name = e.doc.name();
            if ctx.rel_path.is_empty() {
                ctx.rel_path = ctx.file_name.clone();
            }
            ctx.language = e.language().to_string();
            let (line, _) = e.cursor();
            ctx.caret_line = line;
            ctx.caret_line_text = e.doc.line_str(line);
            ctx.dirty = e.doc.is_dirty();
            if !e.sel.is_empty() {
                // Cap what leaves the buffer; the generator caps again
                // before anything reaches a prompt.
                ctx.selection = e.selected_text().chars().take(4_000).collect();
            }
            if let Some(word) = self.symbol_under_caret() {
                ctx.symbol = Some((word.text, word.kind.label().to_string()));
            }
            // UE-227: box selection + find matches shape invented entries.
            if let Some(block) = e.block {
                let (lo, hi) = block.lines();
                ctx.box_lines = hi + 1 - lo;
            }
        }
        if self.find.visible && !self.find.query.is_empty() {
            ctx.find_query = self.find.query.clone();
            ctx.find_matches = self.find.matches.len();
        }
        // UE-221: terminal tail (capped; generator redacts secret lines).
        if let Some(term) = self
            .terminals
            .iter()
            .find(|t| t.focused)
            .or_else(|| self.terminals.last())
        {
            ctx.terminal_title = term.title.clone();
            let tail: Vec<&str> = term
                .lines
                .iter()
                .rev()
                .take(40)
                .map(String::as_str)
                .collect();
            ctx.terminal_tail = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
        }
        // UE-223: git working-tree shape (only probed for the Git menu,
        // so other menus never pay for a subprocess).
        ctx.dirty_buffers = self.editors.iter().filter(|e| e.doc.is_dirty()).count();
        if origin == crate::core::ai_menu::MenuOrigin::Git {
            // UE-343: never shell out on menu open; the async SCM
            // refresh keeps this count current.
            ctx.changed_files = self.git_changed_cache;
        }
        // UE-224: agent conversation shape.
        ctx.agent_state = match &self.agent.state {
            AgentState::Idle => "idle".into(),
            AgentState::NoAgent => "no agent configured".into(),
            AgentState::Starting => "starting".into(),
            AgentState::Ready => "ready".into(),
            AgentState::Working => "working".into(),
            AgentState::Failed(e) => format!("failed: {e}"),
        };
        ctx.agent_entries = self.agent.entries.len();
        Some(ctx)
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

    /// UE-206: run an invented entry through the existing agent. The
    /// composed prompt goes into the agent input (appended, never
    /// clobbering what the user typed) and `agent_send` applies the
    /// normal save/permission flow; if a turn is already running the
    /// prompt stays in the input box instead of being lost.
    pub fn run_invented_ai(&mut self, entry: &crate::core::ai_menu::InventedEntry) {
        // UE-226: learn from picks; persisted with the session.
        self.ai_pick_history.record(&entry.title);
        self.save_session();
        if !self.agent.input.trim().is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push_str("\n\n");
        }
        self.agent.input.push_str(&entry.prompt);
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
        self.agent_expanded = false;
        self.focus = Focus::Agent;
        self.agent_send();
    }

    /// UE-218: a palette of only the invented entries for this context.
    fn open_ai_menu(&mut self) {
        self.open_ai_menu_origin(crate::core::ai_menu::MenuOrigin::Editor);
    }

    /// UE-221..224: invented-actions palette for a specific menu origin
    /// (terminal / problems / git / agent), same palette both surfaces.
    fn open_ai_menu_origin(&mut self, origin: crate::core::ai_menu::MenuOrigin) {
        let entries = self.invented_ai_entries(origin);
        if entries.is_empty() {
            self.toast(
                if self.preferences.editor.ai_menus {
                    "No invented AI actions for this file"
                } else {
                    "Invented AI menus are off (AI: Toggle Invented AI Menu Entries)"
                },
                ToastKind::Info,
            );
            return;
        }
        let items: Vec<String> = entries.iter().map(|e| e.title.clone()).collect();
        let hints: Vec<String> = entries.iter().map(|e| e.hint()).collect();
        let ai_rows: Vec<Option<usize>> = (0..entries.len()).map(Some).collect();
        self.palette = Some(Palette {
            mode: PaletteMode::AiMenu,
            filtered: (0..items.len())
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            items,
            hints,
            ai_entries: entries,
            ai_rows,
            ..Palette::default()
        });
        self.focus = Focus::Palette;
    }

    /// UE-207: settings toggle for invented AI menus, persisted.
    fn toggle_ai_menus(&mut self) {
        self.preferences.editor.ai_menus = !self.preferences.editor.ai_menus;
        let on = self.preferences.editor.ai_menus;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("Invented AI menu entries {}", if on { "on" } else { "off" }),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!(
                    "Invented AI menu entries {} (not saved: {e:#})",
                    if on { "on" } else { "off" }
                ),
                ToastKind::Error,
            ),
        }
    }

    /// UE-208: cycle the per-menu invented-entry cap, persisted.
    fn cycle_ai_menu_cap(&mut self) {
        let caps = [4u16, 8, 12, 16, 24];
        let cur = self.preferences.editor.ai_menu_cap;
        let next = caps.iter().copied().find(|&c| c > cur).unwrap_or(caps[0]);
        self.preferences.editor.ai_menu_cap = next;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("Invented AI menu cap: {next} entries per menu"),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!("Invented AI menu cap {next} (not saved: {e:#})"),
                ToastKind::Error,
            ),
        }
    }

    // ================================================= UE round 12
    // Explorer file operations (UE-234..237), folding (UE-238) and
    // sticky scroll (UE-239). Logic lives in explorer/core::folding;
    // these are the shared App paths both surfaces reach via palette.

    fn explorer_target_dir(&self) -> PathBuf {
        match self.explorer.selected_entry() {
            Some(e) if e.is_dir => e.path.clone(),
            Some(e) => e
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.explorer.root.clone()),
            None => self.explorer.root.clone(),
        }
    }

    fn explorer_prompt(&mut self, folder: bool) {
        let dir = self.explorer_target_dir();
        self.management.edit = Some(Edit {
            title: if folder {
                "New Folder".into()
            } else {
                "New File".into()
            },
            hint: format!("Created in {}", dir.display()),
            value: String::new(),
            secret: false,
            target: if folder {
                crate::management::EditTarget::ExplorerNewFolder { dir }
            } else {
                crate::management::EditTarget::ExplorerNewFile { dir }
            },
        });
        self.open_palette(PaletteMode::Input);
    }

    fn explorer_rename_prompt(&mut self) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        self.management.edit = Some(Edit {
            title: format!("Rename `{}`", entry.name),
            hint: "Open tabs pointing at it follow the rename".into(),
            value: entry.name.clone(),
            secret: false,
            target: crate::management::EditTarget::ExplorerRename { path: entry.path },
        });
        self.open_palette(PaletteMode::Input);
    }

    fn explorer_delete_prompt(&mut self) {
        let Some(entry) = self.explorer.selected_entry().cloned() else {
            self.toast("Select a file in the explorer first", ToastKind::Info);
            return;
        };
        self.dialog = Some(Dialog {
            title: "Delete".into(),
            message: format!(
                "Delete `{}`{}? This cannot be undone.",
                entry.name,
                if entry.is_dir {
                    " and everything in it"
                } else {
                    ""
                }
            ),
            action: PendingClose::DeleteExplorer(entry.path),
            selected: 2,
        });
    }

    /// UE-234/235 apply path (management EditTarget).
    pub fn explorer_create(&mut self, dir: &Path, name: &str, folder: bool) {
        let result = if folder {
            self.explorer.create_folder(dir, name)
        } else {
            self.explorer.create_file(dir, name)
        };
        match result {
            Ok(path) => {
                self.toast(format!("Created {}", path.display()), ToastKind::Success);
                if !folder {
                    self.open_file(&path);
                }
            }
            Err(e) => self.toast(format!("Create failed: {e:#}"), ToastKind::Error),
        }
    }

    /// UE-236 apply path; open tabs follow the rename.
    pub fn explorer_rename(&mut self, path: &Path, name: &str) {
        match self.explorer.rename_entry(path, name) {
            Ok(new_path) => {
                for e in &mut self.editors {
                    if e.doc.path.as_deref() == Some(path) {
                        e.doc.path = Some(new_path.clone());
                    }
                }
                self.toast(
                    format!("Renamed to {}", new_path.display()),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Rename failed: {e:#}"), ToastKind::Error),
        }
    }

    /// UE-237 confirmed delete; tabs on deleted files close.
    fn explorer_delete_confirmed(&mut self, path: &Path) {
        match self.explorer.delete_entry(path) {
            Ok(()) => {
                let mut i = 0;
                while i < self.editors.len() {
                    let gone = self.editors[i]
                        .doc
                        .path
                        .as_deref()
                        .is_some_and(|p| p == path || p.starts_with(path));
                    if gone {
                        self.editors.remove(i);
                    } else {
                        i += 1;
                    }
                }
                if self.active >= self.editors.len() {
                    self.active = self.editors.len().saturating_sub(1);
                }
                self.toast(format!("Deleted {}", path.display()), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Delete failed: {e:#}"), ToastKind::Error),
        }
    }

    /// UE-240: symbol crumb for breadcrumbs (desktop parity with the
    /// TUI's enclosing-scope hint).
    pub fn breadcrumb_symbol(&self) -> Option<String> {
        self.symbol_under_caret().map(|w| w.text)
    }

    fn doc_lines(&self) -> Vec<String> {
        match self.editor() {
            Some(e) => (0..e.doc.len_lines()).map(|l| e.doc.line_str(l)).collect(),
            None => Vec::new(),
        }
    }

    fn fold_state_mut(&mut self) -> Option<&mut crate::core::folding::FoldState> {
        let path = self.editor()?.doc.path.clone()?;
        if !self.folds.iter().any(|(p, _)| *p == path) {
            self.folds
                .push((path.clone(), crate::core::folding::FoldState::default()));
        }
        self.folds
            .iter_mut()
            .find(|(p, _)| *p == path)
            .map(|(_, f)| f)
    }

    /// UE-238: fold/unfold the region headed at (or enclosing) the caret.
    fn toggle_fold(&mut self) {
        let lines = self.doc_lines();
        if lines.is_empty() {
            return;
        }
        let caret = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        let ranges = crate::core::folding::fold_ranges(&lines);
        let header = ranges
            .iter()
            .filter(|(h, end)| *h <= caret && caret <= *end)
            .max_by_key(|(h, _)| *h)
            .map(|(h, _)| *h);
        let Some(header) = header else {
            self.toast("No foldable region at the caret", ToastKind::Info);
            return;
        };
        if let Some(state) = self.fold_state_mut() {
            let folded = state.toggle(header);
            self.toast(if folded { "Folded" } else { "Unfolded" }, ToastKind::Info);
        }
    }

    fn set_all_folds(&mut self, fold: bool) {
        let lines = self.doc_lines();
        let ranges = crate::core::folding::fold_ranges(&lines);
        if let Some(state) = self.fold_state_mut() {
            if fold {
                state.fold_all(&ranges);
            } else {
                state.unfold_all();
            }
            self.toast(
                if fold {
                    "Folded all regions"
                } else {
                    "Unfolded all regions"
                },
                ToastKind::Info,
            );
        }
    }

    /// Lines hidden by folding in the active editor (UE-238), for both
    /// renderers (session visible_lines + TUI editor view).
    pub fn folded_hidden_lines(&self) -> std::collections::BTreeSet<usize> {
        let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
            return Default::default();
        };
        let Some((_, state)) = self.folds.iter().find(|(p, _)| *p == path) else {
            return Default::default();
        };
        if state.is_empty() {
            return Default::default();
        }
        let lines = self.doc_lines();
        let ranges = crate::core::folding::fold_ranges(&lines);
        state.hidden_lines(&ranges)
    }

    /// UE-278: (folded headers, all foldable headers) for gutter chevrons.
    pub fn fold_gutter_marks(
        &self,
    ) -> (
        std::collections::BTreeSet<usize>,
        std::collections::BTreeSet<usize>,
    ) {
        let Some(e) = self.editor() else {
            return Default::default();
        };
        if e.doc.len_lines() > 20_000 {
            return Default::default();
        }
        let lines = self.doc_lines();
        let ranges = crate::core::folding::fold_ranges(&lines);
        let foldable: std::collections::BTreeSet<usize> = ranges.iter().map(|r| r.0).collect();
        let folded = match e.doc.path.as_ref() {
            Some(path) => self
                .folds
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, state)| {
                    foldable
                        .iter()
                        .copied()
                        .filter(|h| state.is_folded(*h))
                        .collect()
                })
                .unwrap_or_default(),
            None => Default::default(),
        };
        (folded, foldable)
    }

    /// UE-239: enclosing scope lines pinned above the viewport (desktop
    /// paints them; empty when sticky scroll is off).
    pub fn sticky_scroll_lines(&self) -> Vec<(usize, String)> {
        if !self.preferences.editor.sticky_scroll {
            return Vec::new();
        }
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let top = e.scroll_line;
        if top == 0 {
            return Vec::new();
        }
        let lines = self.doc_lines();
        crate::core::folding::sticky_scopes(&lines, top, 4)
            .into_iter()
            .map(|l| (l, lines[l].trim_end().to_string()))
            .collect()
    }

    /// Jump to the definition: language server first, built-in fallback.
    fn goto_definition(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        if self.lsp_navigate("textDocument/definition", &word.text) {
            return;
        }
        self.goto_definition_fallback(&word.text);
    }

    pub(crate) fn goto_definition_fallback(&mut self, word_text: &str) {
        let word = crate::code_intel::Word {
            text: word_text.to_string(),
            start: 0,
            end: word_text.chars().count(),
            kind: crate::code_intel::SymbolKind::Variable,
        };
        let Some(e) = self.editor() else { return };
        let text = e.doc.rope.to_string();
        let defs = crate::code_intel::definitions(&text, &word.text);
        let Some(def) = defs.first().cloned() else {
            // Fall back to the project so cross-file symbols still resolve.
            self.find_references(true);
            return;
        };
        let at = e.doc.idx(def.line, def.col);
        if let Some(e) = self.editor_mut() {
            e.sel = Selection::caret(at);
            e.center_on_cursor();
            e.scroll_into_view();
        }
        self.toast(
            format!("Definition of {} on line {}", word.text, def.line + 1),
            ToastKind::Success,
        );
        self.focus = Focus::Editor;
    }

    /// List every use: language server first, built-in fallback.
    fn find_references(&mut self, definitions_only: bool) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        if !definitions_only && self.lsp_navigate("textDocument/references", &word.text) {
            return;
        }
        self.find_references_fallback(&word.text, definitions_only);
    }

    pub(crate) fn find_references_fallback(&mut self, word_text: &str, definitions_only: bool) {
        let word = crate::code_intel::Word {
            text: word_text.to_string(),
            start: 0,
            end: word_text.chars().count(),
            kind: crate::code_intel::SymbolKind::Variable,
        };
        let overrides = self.buffer_overrides();
        let locations = match crate::code_intel::project_references(
            &self.explorer.root,
            &word.text,
            &overrides,
            500,
        ) {
            Ok(l) => l,
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let shown: Vec<crate::code_intel::Location> = locations
            .into_iter()
            .filter(|l| !definitions_only || l.definition)
            .collect();
        if shown.is_empty() {
            self.toast(
                format!("No references to {} found in this project", word.text),
                ToastKind::Info,
            );
            return;
        }
        let mut items = Vec::new();
        let mut hints = Vec::new();
        self.management.locations = shown.clone();
        for (i, loc) in shown.iter().enumerate() {
            let rel = crate::search::relative(&self.explorer.root, &loc.path);
            items.push(format!("{rel}:{}  {}", loc.line + 1, loc.preview.trim()));
            hints.push(if loc.definition {
                format!("definition · {} of {}", i + 1, shown.len())
            } else {
                format!("{} of {}", i + 1, shown.len())
            });
        }
        self.palette = Some(Palette {
            mode: PaletteMode::Locations,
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
    }

    pub(crate) fn inspect_symbol_fallback(&mut self) {
        self.inspect_symbol();
    }

    /// Explain what the symbol under the caret is and where it is used.
    fn inspect_symbol(&mut self) {
        let Some(e) = self.editor() else { return };
        let (line, col) = e.cursor();
        let Some(word) = crate::code_intel::word_at(&e.doc.line_str(line), col) else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        let report = crate::code_intel::inspect(&e.doc.rope.to_string(), &word);
        let mut items = vec![format!(
            "{} `{}` — {} use(s), {} declaration(s)",
            word.kind.label().to_uppercase(),
            word.text,
            report.references,
            report.definitions
        )];
        let mut hints: Vec<String> = vec![format!("on line {}", line + 1)];
        for finding in &report.findings {
            items.push(finding.clone());
            hints.push(String::new());
        }
        self.palette = Some(Palette {
            mode: PaletteMode::Inspect,
            items,
            hints,
            filtered: (0..1)
                .map(|index| crate::fuzzy::Scored {
                    index,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect(),
            ..Palette::default()
        });
        self.focus = Focus::Palette;
    }

    /// Ask for the new name, then apply it as one undoable edit.
    fn rename_symbol(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        let line = self.editor().map(|e| e.cursor().0).unwrap_or(0);
        self.management.edit = Some(Edit {
            title: format!("Rename `{}`", word.text),
            hint: "Every occurrence in the open buffer changes as one undo step".into(),
            value: word.text.clone(),
            secret: false,
            target: crate::management::EditTarget::RenameSymbol {
                word: word.text.clone(),
                line,
            },
        });
        self.open_palette(PaletteMode::Input);
        // UE-349: server placeholder prefills/validates asynchronously.
        self.lsp_prepare_rename(&word.text);
    }

    /// Apply a rename produced by `code_intel::rename`. Refuses rather than
    /// guessing when the picture is ambiguous (see `code_intel`).
    pub(crate) fn apply_rename(
        &mut self,
        word: &str,
        new_name: &str,
        _line: usize,
    ) -> anyhow::Result<()> {
        if self.lsp_rename(new_name) {
            return Ok(());
        }
        let Some(e) = self.editor() else {
            anyhow::bail!("No buffer to rename in");
        };
        let text = e.doc.rope.to_string();
        // Prefer the word under the caret; fall back to the first occurrence so
        // a rename still works if the cursor moved while the prompt was open.
        let Some(w) = crate::code_intel::word_at(&e.doc.line_str(e.cursor().0), e.cursor().1)
            .filter(|w| w.text == word)
            .or_else(|| {
                crate::code_intel::occurrences(&text, word)
                    .first()
                    .map(|o| crate::code_intel::Word {
                        text: word.to_string(),
                        start: o.col,
                        end: o.col + word.chars().count(),
                        kind: o.kind,
                    })
            })
        else {
            anyhow::bail!("`{word}` is gone; nothing to rename");
        };
        let path = e
            .doc
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from("buffer"));
        // Move the one materialization into the buffers list and borrow
        // it back for the rewrite below — no second full-text copy.
        let buffers = vec![(path, text)];
        let text = &buffers[0].1;
        let edits = match crate::code_intel::rename(&w, new_name, &buffers) {
            Ok(edits) => edits,
            Err(crate::code_intel::Refusal(why)) => anyhow::bail!("{why}"),
        };

        // Rewrite line by line: `occurrences` gives exact character columns for
        // this buffer, so nothing can drift the way accumulating offsets would.
        let touched: std::collections::BTreeSet<usize> = edits.iter().map(|e| e.line).collect();
        let out: String = text
            .split('\n')
            .enumerate()
            .map(|(i, line)| {
                if !touched.contains(&i) {
                    return line.to_string();
                }
                let mut chars: Vec<char> = line.chars().collect();
                let mut hits: Vec<(usize, usize)> = crate::code_intel::occurrences(line, word)
                    .into_iter()
                    .map(|o| (o.col, o.col + word.chars().count()))
                    .collect();
                hits.sort_unstable();
                for (start, end) in hits.into_iter().rev() {
                    chars.splice(start..end, new_name.chars());
                }
                chars.into_iter().collect()
            })
            .collect::<Vec<_>>()
            .join("\n");

        if let Some(e) = self.editor_mut() {
            e.replace_document(&out);
        }
        self.toast(
            format!("Renamed {word} to {new_name} ({} change(s))", edits.len()),
            ToastKind::Success,
        );
        Ok(())
    }

    /// Copy the enclosing block into a new buffer, so it can be moved or
    /// reused without touching the original.
    fn extract_block(&mut self) {
        let Some(e) = self.editor() else { return };
        let (line, _) = e.cursor();
        let text = e.doc.rope.to_string();
        let Some((start, end)) = crate::code_intel::enclosing_block(&text, line) else {
            self.toast("No enclosing block to extract here", ToastKind::Info);
            return;
        };
        let body: String = text
            .split('\n')
            .enumerate()
            .filter(|(i, _)| (start..=end).contains(i))
            .map(|(_, l)| format!("{l}\n"))
            .collect();
        let mut doc = crate::document::Document::from_text(&body, None);
        doc.name_override = Some(format!("extracted-lines-{}-{}.txt", start + 1, end + 1));
        let syntax = e.doc.path.clone();
        let mut editor = Editor::new(doc);
        if let Some(p) = syntax {
            editor.hl = crate::highlight::HighlightCache::new(crate::highlight::detect_syntax(
                Some(&p),
                &body,
            ));
        }
        self.editors.push(editor);
        self.active = self.editors.len() - 1;
        self.focus = Focus::Editor;
        self.toast(
            format!(
                "Extracted lines {}–{} into a new buffer",
                start + 1,
                end + 1
            ),
            ToastKind::Success,
        );
    }

    /// Sort or dedupe the selected lines (or the whole buffer).

    // ============================================================ UE round
    // Ultra-modern round UE-01..UE-20: shared-core features, reachable
    // from both surfaces through the command registry / palette.

    pub fn is_pinned(&self, doc_id: u64) -> bool {
        self.pinned_tabs.contains(&doc_id)
    }

    pub fn bookmark_lines(&self, path: &Path) -> Vec<usize> {
        self.bookmarks
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, l)| *l)
            .collect()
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

    fn toggle_bookmark(&mut self) {
        let Some(e) = self.editor() else { return };
        let Some(path) = e.doc.path.clone() else {
            self.toast("Save the file before bookmarking it", ToastKind::Info);
            return;
        };
        let line = e.cursor().0;
        if let Some(i) = self
            .bookmarks
            .iter()
            .position(|(p, l)| *p == path && *l == line)
        {
            self.bookmarks.remove(i);
            self.toast(
                format!("Bookmark removed (line {})", line + 1),
                ToastKind::Info,
            );
        } else {
            self.bookmarks.push((path, line));
            self.bookmarks.sort();
            self.toast(
                format!("Bookmark set (line {})", line + 1),
                ToastKind::Success,
            );
        }
    }

    fn goto_bookmark(&mut self, forward: bool) {
        if self.bookmarks.is_empty() {
            self.toast("No bookmarks — toggle one first", ToastKind::Info);
            return;
        }
        self.record_nav();
        let cur = self
            .editor()
            .and_then(|e| e.doc.path.clone().map(|p| (p, e.cursor().0)));
        let mut sorted = self.bookmarks.clone();
        sorted.sort();
        let pick = match (&cur, forward) {
            (Some(cur), true) => sorted.iter().find(|b| *b > cur).or_else(|| sorted.first()),
            (Some(cur), false) => sorted
                .iter()
                .rev()
                .find(|b| *b < cur)
                .or_else(|| sorted.last()),
            (None, true) => sorted.first(),
            (None, false) => sorted.last(),
        };
        if let Some((path, line)) = pick.cloned() {
            self.open_file(&path);
            if let Some(e) = self.editor_mut() {
                e.goto_line(line);
                e.scroll_into_view();
            }
            self.focus = Focus::Editor;
        }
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

    /// (start_line, end_line) the selection touches, or the whole document.
    fn line_span(e: &Editor) -> (usize, usize) {
        if e.sel.is_empty() {
            (0, e.doc.len_lines().saturating_sub(1))
        } else {
            let (a, _) = e.doc.pos(e.sel.start());
            let (b, _) = e.doc.pos(e.sel.end());
            (a, b)
        }
    }

    /// Apply a line transform to the selected lines (or whole document).
    fn transform_selected_lines(&mut self, label: &str, f: impl Fn(Vec<String>) -> Vec<String>) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (from, to) = Self::line_span(e);
        let text = e.doc.rope.to_string();
        let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let to = to.min(lines.len().saturating_sub(1));
        let segment: Vec<String> = lines[from..=to].to_vec();
        let next = f(segment);
        if next == lines[from..=to] {
            self.toast("Nothing to change", ToastKind::Info);
            return;
        }
        lines.splice(from..=to, next);
        let joined = lines.join("\n");
        e.replace_document(&joined);
        self.toast(label.to_owned(), ToastKind::Success);
    }

    fn transform_selection_text(&mut self, label: &str, f: impl Fn(&str) -> String) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (start, end) = if e.sel.is_empty() {
            match e.word_at(e.sel.head) {
                Some(w) => w,
                None => {
                    self.toast("Select text or put the cursor on a word", ToastKind::Info);
                    return;
                }
            }
        } else {
            (e.sel.start(), e.sel.end())
        };
        let text = e.doc.rope.slice(start..end).to_string();
        let next = f(&text);
        if next == text {
            self.toast("Nothing to change", ToastKind::Info);
            return;
        }
        e.replace_range(start, end, &next);
        e.sel = Selection::new(start, start + next.chars().count());
        self.toast(label.to_owned(), ToastKind::Success);
    }

    fn expand_selection(&mut self) {
        // Remember the pre-expand selection so Shrink Selection (UE-22)
        // can walk back down the same ladder.
        if let Some(e) = self.editor() {
            let entry = (e.doc.id, e.sel.anchor, e.sel.head);
            if self.selection_stack.last() != Some(&entry) {
                self.selection_stack.push(entry);
                if self.selection_stack.len() > 64 {
                    self.selection_stack.remove(0);
                }
            }
        }
        let Some(e) = self.editor_mut() else { return };
        let total = e.doc.rope.len_chars();
        if e.sel.is_empty() {
            if let Some((s, en)) = e.word_at(e.sel.head) {
                e.sel = Selection::new(s, en);
                return;
            }
        }
        let (a, _) = e.doc.pos(e.sel.start());
        let (b, _) = e.doc.pos(e.sel.end());
        let line_start = e.doc.idx(a, 0);
        let line_end = if b + 1 < e.doc.len_lines() {
            e.doc.idx(b + 1, 0).saturating_sub(1)
        } else {
            total
        };
        if e.sel.start() > line_start || e.sel.end() < line_end {
            e.sel = Selection::new(line_start, line_end);
            return;
        }
        // Grow to the enclosing paragraph (blank-line delimited).
        let text = e.doc.rope.to_string();
        let lines: Vec<&str> = text.split('\n').collect();
        let mut top = a;
        while top > 0 && !lines[top - 1].trim().is_empty() {
            top -= 1;
        }
        let mut bottom = b;
        while bottom + 1 < lines.len() && !lines[bottom + 1].trim().is_empty() {
            bottom += 1;
        }
        let p_start = e.doc.idx(top, 0);
        let p_end = if bottom + 1 < e.doc.len_lines() {
            e.doc.idx(bottom + 1, 0).saturating_sub(1)
        } else {
            total
        };
        if p_start < e.sel.start() || p_end > e.sel.end() {
            e.sel = Selection::new(p_start, p_end);
        } else {
            e.sel = Selection::new(0, total);
        }
    }

    fn close_editors(&mut self, mode: &str) {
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

    fn document_statistics(&mut self) {
        let Some(e) = self.editor() else { return };
        let text = e.doc.rope.to_string();
        let words = text.split_whitespace().count();
        let chars = text.chars().count();
        let lines = e.doc.len_lines();
        let sel = e.selected_text();
        let sel_note = if sel.is_empty() {
            String::new()
        } else {
            format!(
                " · selection {} chars / {} words",
                sel.chars().count(),
                sel.split_whitespace().count()
            )
        };
        self.toast(
            format!("{lines} lines · {words} words · {chars} chars{sel_note}"),
            ToastKind::Info,
        );
    }

    fn format_selection(&mut self) {
        // Built-in fallback formatter for the selection (or document):
        // trim trailing whitespace and normalize leading indentation to
        // the document's indent style. LSP Format Document stays primary.
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let width = match e.doc.indent {
            Indent::Spaces(n) => n.max(1),
            Indent::Tabs => e.doc.tab_width.max(1),
        };
        let to_tabs = matches!(e.doc.indent, Indent::Tabs);
        self.transform_selected_lines("Formatted selection", move |lines| {
            lines
                .into_iter()
                .map(|line| {
                    let trimmed = line.trim_end();
                    let ws_len = trimmed.len() - trimmed.trim_start().len();
                    let (ws, rest) = trimmed.split_at(ws_len);
                    let cols: usize = ws.chars().map(|c| if c == '\t' { width } else { 1 }).sum();
                    let indent = if rest.is_empty() {
                        String::new()
                    } else if to_tabs {
                        format!("{}{}", "\t".repeat(cols / width), " ".repeat(cols % width))
                    } else {
                        " ".repeat(cols)
                    };
                    format!("{indent}{rest}")
                })
                .collect()
        });
    }

    // ---- UE round 2 helpers ----
    fn shrink_selection(&mut self) {
        let Some(id) = self.editor().map(|e| e.doc.id) else {
            return;
        };
        while let Some((doc, anchor, head)) = self.selection_stack.pop() {
            if doc == id {
                if let Some(e) = self.editor_mut() {
                    let total = e.doc.rope.len_chars();
                    e.sel = Selection::new(anchor.min(total), head.min(total));
                }
                return;
            }
        }
        self.toast(
            "Nothing to shrink — expand the selection first",
            ToastKind::Info,
        );
    }

    fn adjust_number(&mut self, delta: i64) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let text = e.doc.rope.to_string();
        let chars: Vec<char> = text.chars().collect();
        let head = e.sel.head.min(chars.len());
        // Find the integer token touching the caret (digits, optional '-').
        let mut start = head;
        while start > 0 && chars[start - 1].is_ascii_digit() {
            start -= 1;
        }
        let mut end = head;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        if start == end {
            self.toast("Put the cursor on a number first", ToastKind::Info);
            return;
        }
        let neg = start > 0
            && chars[start - 1] == '-'
            && (start < 2 || !chars[start - 2].is_alphanumeric());
        let tok_start = if neg { start - 1 } else { start };
        let raw: String = chars[tok_start..end].iter().collect();
        let Ok(value) = raw.parse::<i64>() else {
            self.toast("Number is too large to adjust", ToastKind::Info);
            return;
        };
        let width = end - start;
        let next = value + delta;
        let rendered = if next >= 0 && raw.starts_with('0') && width > 1 {
            format!("{next:0width$}")
        } else {
            next.to_string()
        };
        e.replace_range(tok_start, end, &rendered);
        e.sel = Selection::caret(tok_start + rendered.chars().count());
        self.toast(format!("{raw} -> {rendered}"), ToastKind::Success);
    }

    fn transpose_characters(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let total = e.doc.rope.len_chars();
        let head = e.sel.head;
        if total < 2 || head == 0 {
            self.toast("Nothing to transpose here", ToastKind::Info);
            return;
        }
        // VS Code semantics: at end of line swap the last two chars,
        // otherwise swap the char before the caret with the one at it.
        let (a, b) = if head >= total || e.doc.rope.char(head) == '\n' {
            (head - 2, head - 1)
        } else {
            (head - 1, head)
        };
        if e.doc.rope.char(a) == '\n' || e.doc.rope.char(b) == '\n' {
            self.toast("Nothing to transpose here", ToastKind::Info);
            return;
        }
        let ca = e.doc.rope.char(a).to_string();
        let cb = e.doc.rope.char(b).to_string();
        e.replace_range(a, b + 1, &format!("{cb}{ca}"));
        e.sel = Selection::caret(b + 1);
    }

    fn duplicate_selection(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        if e.sel.is_empty() {
            self.toast(
                "Select text to duplicate (Duplicate Line covers whole lines)",
                ToastKind::Info,
            );
            return;
        }
        let (start, end) = (e.sel.start(), e.sel.end());
        let text = e.doc.rope.slice(start..end).to_string();
        let n = text.chars().count();
        e.replace_range(end, end, &text);
        e.sel = Selection::new(end, end + n);
        self.toast("Duplicated selection", ToastKind::Success);
    }

    fn ensure_final_newline(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let total = e.doc.rope.len_chars();
        if total > 0 && e.doc.rope.char(total - 1) == '\n' {
            self.toast("File already ends with a newline", ToastKind::Info);
            return;
        }
        let head = e.sel.head;
        e.replace_range(total, total, "\n");
        e.sel = Selection::caret(head);
        self.toast("Added final newline", ToastKind::Success);
    }

    fn highlight_all_occurrences(&mut self) {
        let word = self
            .editor()
            .and_then(|e| {
                if e.sel.is_empty() {
                    e.word_at(e.sel.head)
                        .map(|(s, en)| e.doc.rope.slice(s..en).to_string())
                } else {
                    Some(e.selected_text())
                }
            })
            .unwrap_or_default();
        if word.trim().is_empty() || word.contains('\n') {
            self.toast("Put the cursor on a word first", ToastKind::Info);
            return;
        }
        self.find.query = word.clone();
        self.find.query_cursor = word.chars().count();
        self.find.whole_word = true;
        self.find.regex = false;
        self.find.visible = true;
        self.find.show_replace = false;
        self.update_find();
        let n = self.find.matches.len();
        self.toast(format!("{n} occurrence(s) of {word}"), ToastKind::Info);
    }

    // ---- UE round 3 helpers (UE-41..UE-60) ----

    /// UE-44/45: move the active tab one slot; the active editor follows.
    fn move_tab(&mut self, right: bool) {
        if self.editors.len() < 2 {
            self.toast("Only one editor open", ToastKind::Info);
            return;
        }
        let from = self.active.min(self.editors.len() - 1);
        let to = if right {
            if from + 1 >= self.editors.len() {
                self.toast("Already the rightmost editor", ToastKind::Info);
                return;
            }
            from + 1
        } else {
            if from == 0 {
                self.toast("Already the leftmost editor", ToastKind::Info);
                return;
            }
            from - 1
        };
        self.editors.swap(from, to);
        self.active = to;
        let name = self.editors[to].doc.name();
        self.toast(
            format!(
                "Moved {name} to position {} of {}",
                to + 1,
                self.editors.len()
            ),
            ToastKind::Info,
        );
    }

    /// UE-47/48: jump to the start of the next/previous paragraph
    /// (blank-line-delimited block), landing on its first non-blank line.
    fn goto_paragraph(&mut self, forward: bool) {
        let Some(e) = self.editor() else { return };
        let total = e.doc.len_lines();
        let cur = e.cursor().0;
        let blank = |i: usize| e.doc.line_str(i).trim().is_empty();
        let target = if forward {
            // Skip the rest of this paragraph, then any blank lines.
            let mut i = cur + 1;
            while i < total && !blank(i) {
                i += 1;
            }
            while i < total && blank(i) {
                i += 1;
            }
            (i < total).then_some(i)
        } else {
            // Walk to just above this paragraph's start, skip blanks,
            // then to that paragraph's first line.
            let mut i = cur;
            while i > 0 && !blank(i - 1) {
                i -= 1;
            }
            if i == 0 {
                None
            } else {
                let mut j = i - 1;
                while j > 0 && blank(j) {
                    j -= 1;
                }
                if blank(j) {
                    None
                } else {
                    while j > 0 && !blank(j - 1) {
                        j -= 1;
                    }
                    Some(j)
                }
            }
        };
        match target {
            Some(line) => {
                self.record_nav();
                if let Some(e) = self.editor_mut() {
                    e.goto_line(line);
                    e.scroll_into_view();
                }
                self.focus = Focus::Editor;
            }
            None => self.toast(
                if forward {
                    "No next paragraph"
                } else {
                    "No previous paragraph"
                },
                ToastKind::Info,
            ),
        }
    }

    /// UE-49/50: delete from the caret to the line start/end. At the very
    /// edge, Delete-to-End also eats the newline (joins the next line),
    /// matching VS Code's kill-line behaviour.
    fn delete_to_line_edge(&mut self, to_start: bool) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let head = e.sel.head;
        let (line, _) = e.doc.pos(head);
        let (start, end) = if to_start {
            (e.doc.idx(line, 0), head)
        } else {
            let line_end = e.doc.idx(line, e.doc.line_len(line));
            if head < line_end {
                (head, line_end)
            } else {
                (head, (head + 1).min(e.doc.rope.len_chars()))
            }
        };
        if start >= end {
            self.toast("Nothing to delete here", ToastKind::Info);
            return;
        }
        e.replace_range(start, end, "");
        e.sel = Selection::caret(start);
        e.scroll_into_view();
    }

    /// UE-51: swap the caret line with the next one (the previous one on
    /// the last line); the caret follows its line.
    fn transpose_lines(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let total = e.doc.len_lines();
        if total < 2 {
            self.toast("Only one line", ToastKind::Info);
            return;
        }
        let (line, col) = e.cursor();
        let (a, b) = if line + 1 < total {
            (line, line + 1)
        } else {
            (line - 1, line)
        };
        let text_a = e.doc.line_str(a);
        let text_b = e.doc.line_str(b);
        let start = e.doc.idx(a, 0);
        let end = e.doc.idx(b, e.doc.line_len(b));
        e.replace_range(start, end, &format!("{text_b}\n{text_a}"));
        let landed = if line == a { b } else { a };
        e.move_to(landed, col, false);
        e.scroll_into_view();
    }

    /// UE-53/54: pretty-print or minify JSON in the selection, or the
    /// whole document when nothing is selected. Invalid JSON is reported,
    /// never half-applied.
    fn json_selection(&mut self, pretty: bool) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (start, end) = if e.sel.is_empty() {
            (0, e.doc.rope.len_chars())
        } else {
            (e.sel.start(), e.sel.end())
        };
        let text = e.doc.rope.slice(start..end).to_string();
        let value: Value = match serde_json::from_str(text.trim()) {
            Ok(v) => v,
            Err(err) => {
                self.toast(format!("Not valid JSON: {err}"), ToastKind::Error);
                return;
            }
        };
        let next = if pretty {
            serde_json::to_string_pretty(&value).unwrap_or_default()
        } else {
            serde_json::to_string(&value).unwrap_or_default()
        };
        if next == text.trim() {
            self.toast("JSON already in that form", ToastKind::Info);
            return;
        }
        e.replace_range(start, end, &next);
        e.sel = Selection::new(start, start + next.chars().count());
        self.toast(
            if pretty {
                "Formatted JSON"
            } else {
                "Minified JSON"
            },
            ToastKind::Success,
        );
    }

    /// UE-59: append the selection (or current line) to the agent input
    /// as a fenced block with its file:line provenance, then focus the
    /// agent panel so the user can type the actual question. Nothing is
    /// sent — the user still presses Enter.
    fn send_selection_to_agent(&mut self) {
        let Some(e) = self.editor() else {
            self.toast("Open a file first", ToastKind::Info);
            return;
        };
        let (line, _) = e.cursor();
        let text = if e.sel.is_empty() {
            e.doc.line_str(line)
        } else {
            e.selected_text()
        };
        if text.trim().is_empty() {
            self.toast("Nothing to send — select some code first", ToastKind::Info);
            return;
        }
        let where_ = match &e.doc.path {
            Some(p) => format!(
                "{}:{}",
                crate::search::relative(&self.explorer.root, p),
                line + 1
            ),
            None => format!("untitled:{}", line + 1),
        };
        let block = format!("From {where_}:\n```\n{text}\n```\n");
        if !self.agent.input.is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push('\n');
        }
        self.agent.input.push_str(&block);
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
        self.agent_expanded = false;
        self.focus = Focus::Agent;
        self.toast(
            format!("Selection added to agent input ({where_}) — type your question"),
            ToastKind::Success,
        );
    }

    // ---- UE round 4 helpers (UE-61..UE-80) ----

    /// UE-68/69: jump to the next/previous line that differs from the
    /// saved file (the same change markers both gutters paint), wrapping
    /// around the document.
    fn goto_change(&mut self, forward: bool) {
        let (cur, changed) = match self.editor_mut() {
            Some(e) => {
                let cur = e.cursor().0;
                let changed: Vec<usize> = e
                    .line_changes()
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c != crate::editor::LineChange::None)
                    .map(|(i, _)| i)
                    .collect();
                (cur, changed)
            }
            None => return,
        };
        if changed.is_empty() {
            self.toast("No unsaved changes in this file", ToastKind::Info);
            return;
        }
        let target = if forward {
            changed
                .iter()
                .copied()
                .find(|l| *l > cur)
                .unwrap_or(changed[0])
        } else {
            changed
                .iter()
                .rev()
                .copied()
                .find(|l| *l < cur)
                .unwrap_or(*changed.last().unwrap())
        };
        self.record_nav();
        if let Some(e) = self.editor_mut() {
            e.goto_line(target);
            e.scroll_into_view();
        }
        self.focus = Focus::Editor;
        self.toast(
            format!(
                "Change {} of {} — line {}",
                changed.iter().position(|l| *l == target).unwrap_or(0) + 1,
                changed.len(),
                target + 1
            ),
            ToastKind::Info,
        );
    }

    /// UE-70: select the blank-line-delimited paragraph under the caret.
    fn select_paragraph(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        let total = e.doc.len_lines();
        let cur = e.cursor().0.min(total.saturating_sub(1));
        if e.doc.line_str(cur).trim().is_empty() {
            self.toast("Put the cursor inside a paragraph first", ToastKind::Info);
            return;
        }
        let mut top = cur;
        while top > 0 && !e.doc.line_str(top - 1).trim().is_empty() {
            top -= 1;
        }
        let mut bottom = cur;
        while bottom + 1 < total && !e.doc.line_str(bottom + 1).trim().is_empty() {
            bottom += 1;
        }
        let start = e.doc.idx(top, 0);
        let end = e.doc.idx(bottom, e.doc.line_len(bottom));
        e.sel = Selection::new(start, end);
        e.scroll_into_view();
    }

    /// UE-71: select the contents of the innermost bracket pair around
    /// the caret (or the pair the caret touches). The scan is bracket-
    /// stack based and does not skip brackets inside strings/comments.
    fn select_inside_brackets(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        let head = e.sel.head;
        let chars: Vec<char> = e.doc.rope.chars().collect();
        let pairs = bracket_pairs(&chars);
        let touching = pairs
            .iter()
            .copied()
            .find(|(open, close)| *open == head || *close == head || *close + 1 == head);
        let enclosing = pairs
            .iter()
            .copied()
            .filter(|(open, close)| *open < head && head <= *close)
            .min_by_key(|(open, close)| close - open);
        match touching.or(enclosing) {
            Some((open, close)) if close > open + 1 => {
                e.sel = Selection::new(open + 1, close);
                e.scroll_into_view();
            }
            Some(_) => self.toast("Nothing inside those brackets", ToastKind::Info),
            None => self.toast("No enclosing brackets here", ToastKind::Info),
        }
    }

    /// UE-74/75: wrap the selection (or word) in a bracket pair, or
    /// unwrap it when it already carries that pair.
    fn wrap_selection(&mut self, label: &str, open: char, close: char) {
        self.transform_selection_text(label, move |t| {
            let inner = t.strip_prefix(open).and_then(|s| s.strip_suffix(close));
            match inner {
                Some(inner) if t.chars().count() >= 2 => inner.to_owned(),
                _ => format!("{open}{t}{close}"),
            }
        });
    }

    /// UE-77: append the active file's diagnostics to the agent input
    /// (file:line:col severity message), then focus the panel. Nothing
    /// is sent — the user still types the question and presses Enter.
    fn send_diagnostics_to_agent(&mut self) {
        let Some(e) = self.editor() else {
            self.toast("Open a file first", ToastKind::Info);
            return;
        };
        let Some(path) = e.doc.path.clone() else {
            self.toast(
                "Save the file first — diagnostics are per path",
                ToastKind::Info,
            );
            return;
        };
        let diags = self.lsp.diagnostics_for(&path).to_vec();
        if diags.is_empty() {
            self.toast("No diagnostics in this file", ToastKind::Info);
            return;
        }
        let rel = crate::search::relative(&self.explorer.root, &path);
        let mut block = format!("Diagnostics in {rel} ({}):\n", diags.len());
        for d in &diags {
            let label = match d.severity {
                1 => "ERROR",
                2 => "WARN",
                3 => "INFO",
                _ => "HINT",
            };
            block.push_str(&format!(
                "- {label} {}:{}:{} {}{}\n",
                rel,
                d.line + 1,
                d.col + 1,
                d.message.lines().next().unwrap_or(""),
                if d.source.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", d.source)
                }
            ));
        }
        if !self.agent.input.is_empty() && !self.agent.input.ends_with('\n') {
            self.agent.input.push('\n');
        }
        self.agent.input.push_str(&block);
        self.agent.cursor = self.agent.input.chars().count();
        self.show_agent = true;
        self.agent_expanded = false;
        self.focus = Focus::Agent;
        self.toast(
            format!(
                "{} diagnostic(s) added to agent input — type your question",
                diags.len()
            ),
            ToastKind::Success,
        );
    }

    /// UE-79/80: insert generated text at the caret, replacing any
    /// selection; the caret lands after the inserted text.
    fn insert_at_caret(&mut self, text: &str, label: &str) {
        let Some(e) = self.editor_mut() else { return };
        if e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (start, end) = (e.sel.start(), e.sel.end());
        e.replace_range(start, end, text);
        e.sel = Selection::caret(start + text.chars().count());
        e.scroll_into_view();
        self.toast(label.to_owned(), ToastKind::Success);
    }

    /// UE-86: copy the active file's diagnostics (same lines UE-77
    /// sends to the agent) to the clipboard.
    fn copy_diagnostics(&mut self) {
        let Some(e) = self.editor() else {
            self.toast("Open a file first", ToastKind::Info);
            return;
        };
        let Some(path) = e.doc.path.clone() else {
            self.toast(
                "Save the file first — diagnostics are per path",
                ToastKind::Info,
            );
            return;
        };
        let diags = self.lsp.diagnostics_for(&path).to_vec();
        if diags.is_empty() {
            self.toast("No diagnostics in this file", ToastKind::Info);
            return;
        }
        let rel = crate::search::relative(&self.explorer.root, &path);
        let mut out = String::new();
        for d in &diags {
            let label = match d.severity {
                1 => "ERROR",
                2 => "WARN",
                3 => "INFO",
                _ => "HINT",
            };
            out.push_str(&format!(
                "{rel}:{}:{} {label} {}{}\n",
                d.line + 1,
                d.col + 1,
                d.message.lines().next().unwrap_or(""),
                if d.source.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", d.source)
                }
            ));
        }
        let n = diags.len();
        self.clipboard.set(out, false);
        self.toast(format!("Copied {n} diagnostic(s)"), ToastKind::Success);
    }

    /// UE-87/88/89/100: flip a real IntelliSense preference, persist it,
    /// and say so — the same shape as UE-57/78.
    fn toggle_intellisense_pref(
        &mut self,
        label: &str,
        field: fn(&mut crate::config::IntellisenseConfig) -> &mut bool,
    ) {
        let slot = field(&mut self.preferences.intellisense);
        *slot = !*slot;
        let on = *slot;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("{label} {}", if on { "on" } else { "off" }),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!(
                    "{label} {} (not saved: {e:#})",
                    if on { "on" } else { "off" }
                ),
                ToastKind::Error,
            ),
        }
    }

    /// UE-91: drop only the active file's bookmarks (UE-21 clears all).
    fn clear_bookmarks_in_file(&mut self) {
        let Some(path) = self.editor().and_then(|e| e.doc.path.clone()) else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let before = self.bookmarks.len();
        self.bookmarks.retain(|(p, _)| p != &path);
        let removed = before - self.bookmarks.len();
        self.save_session();
        self.toast(
            if removed == 0 {
                "No bookmarks in this file".to_owned()
            } else {
                format!("Cleared {removed} bookmark(s) in this file")
            },
            ToastKind::Info,
        );
    }

    /// UE-92/93: copy (or cut) the caret line — or every line the
    /// selection touches — as whole lines, so paste drops them in as
    /// lines. Cut is one undo step via `delete_lines`.
    fn copy_current_line(&mut self, cut: bool) {
        let Some(e) = self.editor() else { return };
        if cut && e.doc.is_read_only() {
            self.toast("Read-only buffer", ToastKind::Info);
            return;
        }
        let (a, _) = e.doc.pos(e.sel.start());
        let (b, _) = e.doc.pos(e.sel.end());
        let text: String = (a..=b)
            .map(|l| format!("{}\n", e.doc.line_str(l)))
            .collect();
        let n = b - a + 1;
        self.clipboard.set(text, true);
        if cut {
            if let Some(e) = self.editor_mut() {
                e.delete_lines();
            }
        }
        self.toast(
            format!("{} {n} line(s)", if cut { "Cut" } else { "Copied" }),
            ToastKind::Success,
        );
    }

    /// UE-94: select the word under the caret (the seed for expand /
    /// highlight-occurrences / case transforms).
    fn select_word(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        match e.word_at(e.sel.head) {
            Some((s, en)) => {
                e.sel = Selection::new(s, en);
                e.scroll_into_view();
            }
            None => self.toast("Put the cursor on a word first", ToastKind::Info),
        }
    }

    /// UE-106: flip the ghost-completions preference. It lives in
    /// `LudicrousConfig` (L-17 Pair-Programmer Telepathy), not in the
    /// IntelliSense struct `toggle_intellisense_pref` handles, so it
    /// gets the same flip-persist-toast shape here; `App::ludicrous`
    /// refuses L-17 while it is off.
    fn toggle_ghost_completions(&mut self) {
        self.preferences.ludicrous.ghost_completions =
            !self.preferences.ludicrous.ghost_completions;
        let on = self.preferences.ludicrous.ghost_completions;
        let prefs = self.preferences.clone();
        match self.save_preferences(prefs) {
            Ok(()) => self.toast(
                format!("Ghost completions {}", if on { "on" } else { "off" }),
                ToastKind::Info,
            ),
            Err(e) => self.toast(
                format!(
                    "Ghost completions {} (not saved: {e:#})",
                    if on { "on" } else { "off" }
                ),
                ToastKind::Error,
            ),
        }
    }

    /// UE-120: select the contents of the innermost quote pair around
    /// the caret on its line (`"..."`, `'...'`, `` `...` ``) — the
    /// quote analogue of Select Inside Brackets (UE-71). Pairing is
    /// sequential per quote character on the line, not syntax-aware:
    /// apostrophes in prose can pair up.
    fn select_inside_quotes(&mut self) {
        let Some(e) = self.editor_mut() else { return };
        let (line, col) = e.cursor();
        let text = e.doc.line_str(line);
        match inside_quotes(&text, col) {
            Some((open, close)) => {
                let start = e.doc.idx(line, open + 1);
                let end = e.doc.idx(line, close);
                e.sel = Selection::new(start, end);
                e.scroll_into_view();
            }
            None => self.toast("No enclosing quotes on this line", ToastKind::Info),
        }
    }

    /// UE-142/143: the selection, or the word under the caret, for the
    /// copy-as commands that work on a word (UE-140's rule).
    fn selection_or_word_text(&self) -> Option<String> {
        let e = self.editor()?;
        if e.sel.is_empty() {
            let (s, en) = e.word_at(e.sel.head)?;
            Some(e.doc.rope.slice(s..en).to_string())
        } else {
            Some(e.selected_text())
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

    fn transform_lines(&mut self, dedupe: bool) {
        let Some(e) = self.editor_mut() else { return };
        let text = e.doc.rope.to_string();
        let (from, to) = if e.sel.start() == e.sel.end() {
            (0, text.split('\n').count().saturating_sub(1))
        } else {
            let (a, _) = e.doc.pos(e.sel.start().min(e.sel.end()));
            let (b, _) = e.doc.pos(e.sel.start().max(e.sel.end()));
            (a, b)
        };
        let next = if dedupe {
            crate::code_intel::dedupe_lines(&text, from, to)
        } else {
            crate::code_intel::sort_lines(&text, from, to)
        };
        if next == text {
            self.toast("Nothing to change", ToastKind::Info);
            return;
        }
        let changed = text
            .split('\n')
            .count()
            .saturating_sub(next.split('\n').count());
        e.replace_document(&next);
        self.toast(
            if dedupe {
                format!("Removed {changed} duplicate line(s)")
            } else {
                format!("Sorted lines {}–{}", from + 1, to + 1)
            },
            ToastKind::Success,
        );
    }

    fn copy_symbol_path(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        let Some(e) = self.editor() else { return };
        let rel = e
            .doc
            .path
            .as_ref()
            .map(|p| crate::search::relative(&self.explorer.root, p))
            .unwrap_or_else(|| e.doc.name());
        let line = e.cursor().0 + 1;
        let text = format!("{rel}:{line} {}", word.text);
        self.clipboard.set(text.clone(), false);
        self.toast(format!("Copied {text}"), ToastKind::Success);
    }

    fn convert_indent(&mut self, to_tabs: bool) {
        let Some(e) = self.editor_mut() else { return };
        let width = match e.doc.indent {
            Indent::Spaces(n) => n,
            Indent::Tabs => e.doc.tab_width,
        };
        let text = e.doc.rope.to_string();
        let converted: Vec<String> = text
            .split('\n')
            .map(|line| {
                let ws: String = line
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                let cols: usize = ws.chars().map(|c| if c == '\t' { width } else { 1 }).sum();
                let new_ws = if to_tabs {
                    format!("{}{}", "\t".repeat(cols / width), " ".repeat(cols % width))
                } else {
                    " ".repeat(cols)
                };
                format!("{new_ws}{}", &line[ws.len()..])
            })
            .collect();
        let new = converted.join("\n");
        let head = e.sel.head;
        e.replace_range(0, e.doc.rope.len_chars(), &new);
        e.sel = Selection::caret(head.min(e.doc.rope.len_chars()));
        e.doc.indent = if to_tabs {
            Indent::Tabs
        } else {
            Indent::Spaces(width)
        };
    }

    fn save_active(&mut self) {
        if self.preferences.intellisense.format_on_save && self.lsp_format(true) {
            return;
        }
        self.save_active_now();
    }

    pub(crate) fn save_active_now(&mut self) {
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
    fn save_dirty_documents(&mut self) -> (usize, Vec<String>, usize) {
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

    fn request_close(&mut self, what: PendingClose) {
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

    fn do_close(&mut self, what: PendingClose) {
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

    fn dialog_key(&mut self, code: KeyCode) {
        let Some(d) = &mut self.dialog else { return };
        let choice = match code {
            KeyCode::Left | KeyCode::BackTab => {
                d.selected = (d.selected + 2) % 3;
                None
            }
            KeyCode::Right | KeyCode::Tab => {
                d.selected = (d.selected + 1) % 3;
                None
            }
            KeyCode::Enter => Some(d.selected),
            KeyCode::Char('s') | KeyCode::Char('y') => Some(0),
            KeyCode::Char('d') | KeyCode::Char('n') => Some(1),
            KeyCode::Esc | KeyCode::Char('c') => Some(2),
            _ => None,
        };
        if let Some(c) = choice {
            self.dialog_choose(c);
        }
    }

    fn dialog_choose(&mut self, choice: usize) {
        let Some(d) = self.dialog.take() else { return };
        // UE-237: delete dialog — only the first button deletes.
        if let PendingClose::DeleteExplorer(path) = &d.action {
            if choice == 0 {
                let path = path.clone();
                self.explorer_delete_confirmed(&path);
            }
            return;
        }
        let targets: Vec<usize> = match &d.action {
            PendingClose::Tab(i) => vec![*i],
            PendingClose::Quit => (0..self.editors.len()).collect(),
            PendingClose::DeleteExplorer(_) => Vec::new(),
        };
        match choice {
            0 => {
                for i in targets {
                    let e = &mut self.editors[i];
                    if e.doc.is_dirty() {
                        if e.doc.path.is_none() {
                            self.active = i;
                            self.open_palette(PaletteMode::SaveAs);
                            return;
                        }
                        if let Err(err) = e.doc.save() {
                            self.toast(format!("Save failed: {err:#}"), ToastKind::Error);
                            return;
                        }
                    }
                }
                self.do_close(d.action);
            }
            1 => self.do_close(d.action),
            _ => {}
        }
    }

    // ================================================================ palette

    pub fn open_palette(&mut self, mode: PaletteMode) {
        let mut plugin_cmds: Vec<(usize, usize)> = Vec::new();
        let mut cmd_order: Vec<usize> = Vec::new();
        let mut ai_entries: Vec<crate::core::ai_menu::InventedEntry> = Vec::new();
        let mut ai_rows: Vec<Option<usize>> = Vec::new();
        let (items, hints): (Vec<String>, Vec<String>) = match mode {
            PaletteMode::Commands => {
                // Frecency (UE-14): most-used commands first; ties keep
                // registry order. cmd_order maps item -> COMMANDS index
                // (or COMMANDS.len() + plugin index) for palette_accept.
                let mut order: Vec<usize> = (0..COMMANDS.len()).collect();
                order.sort_by_key(|&i| {
                    std::cmp::Reverse(
                        self.command_usage
                            .get(crate::core::registry::command_id(COMMANDS[i].cmd))
                            .copied()
                            .unwrap_or(0),
                    )
                });
                let mut items: Vec<String> = order
                    .iter()
                    .map(|&i| COMMANDS[i].title.to_string())
                    .collect();
                let mut hints: Vec<String> = order
                    .iter()
                    .map(|&i| COMMANDS[i].keys.to_string())
                    .collect();
                for (pi, ci, title) in self.plugins.commands() {
                    order.push(COMMANDS.len() + plugin_cmds.len());
                    items.push(title);
                    hints.push(
                        self.plugins
                            .plugins
                            .get(pi)
                            .and_then(|p| p.commands.get(ci))
                            .and_then(|c| c.keys.clone())
                            .unwrap_or_else(|| "plugin".to_string()),
                    );
                    plugin_cmds.push((pi, ci));
                }
                // UE-204: invented AI entries first, tailored to the
                // current context; fuzzy filtering covers them like any
                // other row. cmd_order placeholders keep indices aligned.
                ai_entries = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Palette);
                if !ai_entries.is_empty() {
                    let mut all_items: Vec<String> =
                        ai_entries.iter().map(|e| e.title.clone()).collect();
                    let mut all_hints: Vec<String> = ai_entries.iter().map(|e| e.hint()).collect();
                    ai_rows = (0..ai_entries.len()).map(Some).collect();
                    ai_rows.resize(ai_entries.len() + items.len(), None);
                    let mut all_order = vec![usize::MAX; ai_entries.len()];
                    all_items.append(&mut items);
                    all_hints.append(&mut hints);
                    all_order.append(&mut order);
                    cmd_order = all_order;
                    (all_items, all_hints)
                } else {
                    cmd_order = order;
                    (items, hints)
                }
            }
            PaletteMode::AiMenu => {
                ai_entries = self.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
                ai_rows = (0..ai_entries.len()).map(Some).collect();
                (
                    ai_entries.iter().map(|e| e.title.clone()).collect(),
                    ai_entries.iter().map(|e| e.hint()).collect(),
                )
            }
            PaletteMode::Keybindings => {
                // Real shortcut list (UE-16): every command with its
                // binding (or "unbound"); Enter runs it.
                let items: Vec<String> = COMMANDS
                    .iter()
                    .map(|c| {
                        if c.keys.is_empty() {
                            format!("{}  —  unbound", c.title)
                        } else {
                            format!("{}  —  {}", c.title, c.keys)
                        }
                    })
                    .collect();
                let hints: Vec<String> = COMMANDS.iter().map(|c| c.keys.to_string()).collect();
                (items, hints)
            }
            PaletteMode::Bookmarks => {
                // UE-41: every bookmark as path:line; the line text is the hint.
                let mut sorted = self.bookmarks.clone();
                sorted.sort();
                let items: Vec<String> = sorted
                    .iter()
                    .map(|(path, line)| {
                        format!(
                            "{}:{}",
                            crate::search::relative(&self.explorer.root, path),
                            line + 1
                        )
                    })
                    .collect();
                let hints: Vec<String> = sorted
                    .iter()
                    .map(|(path, line)| {
                        self.editors
                            .iter()
                            .find(|e| e.doc.path.as_ref() == Some(path))
                            .map(|e| e.doc.line_str(*line).trim().to_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                (items, hints)
            }
            PaletteMode::OpenEditors => {
                // UE-42: tabs in order, with dirty/pinned/active markers.
                let items: Vec<String> = self
                    .editors
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        let mut label = e.doc.name();
                        if self.pinned_tabs.contains(&e.doc.id) {
                            label = format!("📌 {label}");
                        }
                        if e.doc.is_dirty() {
                            label.push_str(" ●");
                        }
                        if i == self.active {
                            label.push_str(" (active)");
                        }
                        label
                    })
                    .collect();
                let hints: Vec<String> = self
                    .editors
                    .iter()
                    .map(|e| {
                        e.doc
                            .path
                            .as_ref()
                            .map(|p| crate::search::relative(&self.explorer.root, p))
                            .unwrap_or_else(|| "untitled".to_owned())
                    })
                    .collect();
                (items, hints)
            }
            PaletteMode::Plugins => {
                let mut items = vec![
                    "Plugins: Reload".to_string(),
                    "Plugins: Reinstall Bundled Plugins".to_string(),
                ];
                let mut hints = vec![
                    "re-read the plugin folders".to_string(),
                    "rewrite ~/.cache/termed/plugins".to_string(),
                ];
                if self.plugins.plugins.is_empty() {
                    items.push("No plugins found — press Enter to look again".to_string());
                    hints.push(String::new());
                }
                for p in &self.plugins.plugins {
                    items.push(format!(
                        "{} {}  —  {}",
                        if p.enabled { "[on]" } else { "[off]" },
                        p.name,
                        p.status()
                    ));
                    hints.push(p.dir.to_string_lossy().into_owned());
                }
                (items, hints)
            }
            PaletteMode::Files => {
                // Recent files first (UE-15), then the project list.
                let mut files: Vec<String> = self.recent_files.clone();
                let mut hints: Vec<String> = files.iter().map(|_| "recent".to_string()).collect();
                for f in self.cached_project_files(50_000).to_vec() {
                    if !files.contains(&f) {
                        hints.push(
                            Path::new(&f)
                                .parent()
                                .map(|p| p.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        );
                        files.push(f);
                    }
                }
                (files, hints)
            }
            PaletteMode::Themes => (
                theme::theme_names().iter().map(|s| s.to_string()).collect(),
                Vec::new(),
            ),
            PaletteMode::Languages => {
                let mut names: Vec<String> = highlight::syntax_set()
                    .syntaxes()
                    .iter()
                    .filter(|s| !s.hidden)
                    .map(|s| s.name.clone())
                    .collect();
                names.sort_by_key(|n| n.to_lowercase());
                names.dedup();
                (names, Vec::new())
            }
            PaletteMode::AgentModels => {
                // Free models first: they need no account.
                let mut models = self.agent.models.clone();
                models.sort_by_key(|(v, _)| !is_free_model(v));
                models
                    .into_iter()
                    .map(|(v, name)| {
                        let hint = if is_free_model(&v) {
                            format!("{name} · free")
                        } else {
                            name
                        };
                        (v, hint)
                    })
                    .unzip()
            }
            PaletteMode::AgentPicker => self
                .agent
                .available
                .iter()
                .map(|a| {
                    let hint = if a.builtin {
                        "built-in · provider configured in AI settings"
                    } else if a.free {
                        "free, no account"
                    } else {
                        "may need sign-in"
                    };
                    (a.name.clone(), hint.to_string())
                })
                .unzip(),
            PaletteMode::Settings
            | PaletteMode::AgentSettings
            | PaletteMode::SubAgents
            | PaletteMode::SubAgentSettings
            | PaletteMode::Skills
            | PaletteMode::SkillActions
            | PaletteMode::PluginActions
            | PaletteMode::PluginCommands
            | PaletteMode::Input
            | PaletteMode::ConfirmRemoveSkill
            | PaletteMode::ConfirmRemoveSubAgent
            | PaletteMode::Backends => self.management_items(mode),
            PaletteMode::List => (
                self.list_rows.iter().map(|r| r.0.clone()).collect(),
                self.list_rows.iter().map(|r| r.1.clone()).collect(),
            ),
            PaletteMode::GotoLine | PaletteMode::SaveAs => (Vec::new(), Vec::new()),
            // These are built directly where they are opened (the context menu
            // needs the caret word, references need a project scan).
            PaletteMode::Review => (
                self.management
                    .locations
                    .iter()
                    .map(|l| {
                        format!(
                            "{}:{}",
                            crate::search::relative(&self.explorer.root, &l.path),
                            l.line + 1
                        )
                    })
                    .collect(),
                Vec::new(),
            ),
            PaletteMode::LspList => (Vec::new(), Vec::new()),
            PaletteMode::OptionPicker => match &self.management.picker {
                Some(picker) => {
                    let mut items: Vec<String> = picker
                        .options
                        .iter()
                        .enumerate()
                        .map(|(i, o)| {
                            if picker.multi {
                                format!(
                                    "{} {}",
                                    if picker.checked[i] { "[x]" } else { "[ ]" },
                                    o.label
                                )
                            } else if o.value == picker.current {
                                format!("✓ {}", o.label)
                            } else {
                                o.label.clone()
                            }
                        })
                        .collect();
                    let mut hints: Vec<String> = picker
                        .options
                        .iter()
                        .map(|o| o.description.clone())
                        .collect();
                    if picker.multi {
                        items.push("✓ Done — apply selection".into());
                        hints.push(
                            "Apply the checked options (none checked = automatic/all)".into(),
                        );
                    }
                    (items, hints)
                }
                None => (Vec::new(), Vec::new()),
            },
            PaletteMode::ContextMenu | PaletteMode::Locations | PaletteMode::Inspect => (
                self.management
                    .context_commands
                    .iter()
                    .map(|c| {
                        crate::commands::COMMANDS
                            .iter()
                            .find(|i| i.cmd == *c)
                            .map(|i| i.title.to_string())
                            .unwrap_or_else(|| format!("{c:?}"))
                    })
                    .collect(),
                Vec::new(),
            ),
        };
        let mut input = if mode == PaletteMode::Input {
            self.management
                .edit
                .as_ref()
                .map(|e| e.value.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        if mode == PaletteMode::SaveAs
            && let Some(e) = self.editor()
        {
            input = match &e.doc.path {
                Some(p) => p
                    .strip_prefix(&self.explorer.root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .into_owned(),
                None => String::new(),
            };
        }
        let restore_theme = (mode == PaletteMode::Themes).then(|| self.theme.name.clone());
        let cursor = input.chars().count();
        self.palette = Some(Palette {
            mode,
            input_selected: mode == PaletteMode::Input && !input.is_empty(),
            input,
            cursor,
            items,
            hints,
            filtered: Vec::new(),
            ranked_query: None,
            ranked_tail: Vec::new(),
            selected: 0,
            scroll: 0,
            restore_theme,
            plugin_cmds,
            cmd_order,
            ai_entries,
            ai_rows,
        });
        self.refilter();
        if mode == PaletteMode::Themes
            && let Some(p) = &mut self.palette
            && let Some(i) = p
                .filtered
                .iter()
                .position(|s| p.items[s.index] == self.theme.name)
        {
            p.selected = i;
        }
        if mode == PaletteMode::Languages {
            let lang = self
                .editor()
                .map(|e| e.language().to_string())
                .unwrap_or_default();
            if let Some(p) = &mut self.palette
                && let Some(i) = p.filtered.iter().position(|s| p.items[s.index] == lang)
            {
                p.selected = i;
            }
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

    fn palette_key(&mut self, code: KeyCode, ctrl: bool) {
        if self
            .palette
            .as_ref()
            .is_some_and(|p| p.mode == PaletteMode::Input)
            && matches!(code, KeyCode::Up | KeyCode::Down)
            && self.step_numeric_edit(code == KeyCode::Up)
        {
            return;
        }
        let Some(p) = &mut self.palette else { return };
        let n = p.filtered.len();
        let mut moved = false;
        if code == KeyCode::Char('a') && ctrl {
            p.input_selected = true;
            return;
        }
        if p.input_selected && matches!(code, KeyCode::Backspace | KeyCode::Delete) {
            p.input.clear();
            p.cursor = 0;
            p.input_selected = false;
            self.refilter();
            return;
        }
        if p.input_selected && matches!(code, KeyCode::Char(_)) && !ctrl {
            p.input.clear();
            p.cursor = 0;
            p.input_selected = false;
        }
        if matches!(
            code,
            KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End
        ) {
            p.input_selected = false;
        }
        match code {
            KeyCode::Esc => {
                if p.mode == PaletteMode::Input {
                    self.palette = None;
                    self.cancel_setting_edit();
                    return;
                }
                if p.mode == PaletteMode::OptionPicker {
                    self.picker_cancel();
                    return;
                }
                if let Some(t) = p.restore_theme.take() {
                    self.set_theme(&t);
                }
                self.palette = None;
                return;
            }
            KeyCode::Enter => {
                self.palette_accept();
                return;
            }
            KeyCode::Up => {
                if n > 0 {
                    p.selected = (p.selected + n - 1) % n;
                }
                moved = true;
            }
            KeyCode::Down => {
                if n > 0 {
                    p.selected = (p.selected + 1) % n;
                }
                moved = true;
            }
            KeyCode::PageUp => {
                p.selected = p.selected.saturating_sub(10);
                moved = true;
            }
            KeyCode::PageDown => {
                p.selected = (p.selected + 10).min(n.saturating_sub(1));
                moved = true;
            }
            KeyCode::Left => p.cursor = p.cursor.saturating_sub(1),
            KeyCode::Right => p.cursor = (p.cursor + 1).min(p.input.chars().count()),
            KeyCode::Home => p.cursor = 0,
            KeyCode::End => p.cursor = p.input.chars().count(),
            KeyCode::Backspace => {
                if ctrl {
                    p.input.clear();
                    p.cursor = 0;
                } else if p.cursor > 0 {
                    let b = byte_at(&p.input, p.cursor - 1);
                    p.input.remove(b);
                    p.cursor -= 1;
                }
                self.refilter();
                return;
            }
            KeyCode::Delete => {
                if p.cursor < p.input.chars().count() {
                    p.input.remove(byte_at(&p.input, p.cursor));
                }
                self.refilter();
                return;
            }
            KeyCode::Char(c) if !ctrl => {
                let b = byte_at(&p.input, p.cursor);
                p.input.insert(b, c);
                p.cursor += 1;
                self.refilter();
                return;
            }
            _ => {}
        }
        if moved
            && p.mode == PaletteMode::Themes
            && let Some(s) = p.filtered.get(p.selected)
        {
            let name = p.items[s.index].clone();
            self.set_theme(&name);
        }
    }

    fn palette_accept(&mut self) {
        let Some(p) = self.palette.take() else { return };
        let chosen = p.filtered.get(p.selected).map(|s| p.items[s.index].clone());
        match p.mode {
            PaletteMode::Commands => {
                if let Some(entry) = p
                    .filtered
                    .get(p.selected)
                    .and_then(|s| p.ai_rows.get(s.index).copied().flatten())
                    .and_then(|i| p.ai_entries.get(i).cloned())
                {
                    self.run_invented_ai(&entry);
                } else if let Some(s) = p.filtered.get(p.selected) {
                    let mapped = p.cmd_order.get(s.index).copied().unwrap_or(s.index);
                    if let Some(cmd) = COMMANDS.get(mapped) {
                        self.run(cmd.cmd);
                    } else if let Some(&(pi, ci)) = p.plugin_cmds.get(mapped - COMMANDS.len()) {
                        self.run_plugin(pi, ci);
                    }
                }
            }
            PaletteMode::Keybindings => {
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some(cmd) = COMMANDS.get(s.index)
                {
                    self.run(cmd.cmd);
                }
            }
            PaletteMode::List => {
                if let Some(s) = p.filtered.get(p.selected) {
                    let index = s.index;
                    self.list_accept(index);
                }
            }
            PaletteMode::Bookmarks => {
                // Items were built from the sorted bookmark list; the
                // filtered index maps straight back into it.
                let mut sorted = self.bookmarks.clone();
                sorted.sort();
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some((path, line)) = sorted.get(s.index).cloned()
                {
                    self.record_nav();
                    self.open_file(&path);
                    if let Some(e) = self.editor_mut() {
                        e.goto_line(line);
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                }
            }
            PaletteMode::OpenEditors => {
                if let Some(s) = p.filtered.get(p.selected)
                    && s.index < self.editors.len()
                {
                    self.active = s.index;
                    self.focus = Focus::Editor;
                    if let Some(e) = self.editor_mut() {
                        e.scroll_into_view();
                    }
                }
            }
            PaletteMode::Plugins => {
                if let Some(s) = p.filtered.get(p.selected) {
                    match s.index {
                        0 => {
                            self.cancel_automation();
                            self.plugins.reload();
                        }
                        1 => {
                            self.cancel_automation();
                            if let Err(e) = plugin::install_bundled() {
                                self.toast(
                                    format!("Cannot install plugins: {e}"),
                                    ToastKind::Error,
                                );
                            }
                            self.plugins.reload();
                        }
                        i if i >= 2 => {
                            let pi = i - 2;
                            if self.plugins.plugins.get(pi).is_some() {
                                self.management.plugin = Some(pi);
                                self.open_palette(PaletteMode::PluginActions);
                                return;
                            }
                        }
                        _ => {}
                    }
                    // Stay in the manager so the new state is visible.
                    self.open_palette(PaletteMode::Plugins);
                }
            }
            PaletteMode::Settings
            | PaletteMode::AgentSettings
            | PaletteMode::SubAgents
            | PaletteMode::SubAgentSettings
            | PaletteMode::Skills
            | PaletteMode::SkillActions
            | PaletteMode::PluginActions
            | PaletteMode::PluginCommands
            | PaletteMode::Input
            | PaletteMode::ConfirmRemoveSkill
            | PaletteMode::ConfirmRemoveSubAgent
            | PaletteMode::Backends => {
                self.management_accept(
                    p.mode,
                    p.filtered.get(p.selected).map(|s| s.index),
                    p.input,
                );
            }
            PaletteMode::ContextMenu | PaletteMode::AiMenu => {
                if let Some(entry) = p
                    .filtered
                    .get(p.selected)
                    .and_then(|s| p.ai_rows.get(s.index).copied().flatten())
                    .and_then(|i| p.ai_entries.get(i).cloned())
                {
                    self.run_invented_ai(&entry);
                } else if let Some(s) = p.filtered.get(p.selected)
                    && let Some(&cmd) = self.management.context_commands.get(s.index)
                {
                    self.run(cmd);
                }
            }
            PaletteMode::Locations => {
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some(loc) = self.management.locations.get(s.index).cloned()
                {
                    self.open_file(&loc.path);
                    if let Some(e) = self.editor_mut() {
                        let at = e.doc.idx(loc.line, loc.col);
                        e.sel = Selection::caret(at);
                        e.center_on_cursor();
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                }
            }
            PaletteMode::Review => {
                if let Some(s) = p.filtered.get(p.selected)
                    && let Some(loc) = self.management.locations.get(s.index).cloned()
                {
                    self.open_file(&loc.path);
                    if let Some(e) = self.editor_mut() {
                        let at = e.doc.idx(loc.line, loc.col);
                        e.sel = Selection::caret(at);
                        e.center_on_cursor();
                        e.scroll_into_view();
                    }
                    self.focus = Focus::Editor;
                    // The row is a location, not a permission slip: the edit
                    // itself still goes through the normal editor review.
                    if let Some(proposal) = self
                        .management
                        .review
                        .proposals
                        .iter()
                        .find(|pr| pr.path == loc.path && pr.line == loc.line)
                        .cloned()
                        && !proposal.old.is_empty()
                        && proposal.old != proposal.new
                    {
                        self.toast(
                            format!("{} — {}", proposal.summary, proposal.kind.label()),
                            ToastKind::Info,
                        );
                    }
                }
            }
            PaletteMode::Inspect => {}
            PaletteMode::LspList => {
                if let Some(s) = p.filtered.get(p.selected) {
                    self.lsp_list_accept(s.index);
                }
            }
            PaletteMode::OptionPicker => {
                if let Some(s) = p.filtered.get(p.selected) {
                    self.picker_accept(s.index);
                }
            }
            PaletteMode::Files => {
                if let Some(f) = chosen {
                    let path = self.explorer.root.join(f);
                    self.open_file(&path);
                }
            }
            PaletteMode::Themes => {
                if let Some(t) = chosen {
                    self.set_theme(&t);
                    self.persist_editor_preferences();
                }
            }
            PaletteMode::AgentModels => {
                if let Some(v) = chosen {
                    let mut prefs = self.preferences.clone();
                    prefs.agent.model = v.clone();
                    let saved = self.ensure_preferences_writable().and_then(|_| {
                        if self.agent.is_working() || self.automation.busy() {
                            anyhow::bail!("Stop the AI turn before changing its model");
                        }
                        prefs.save(&self.explorer.root)
                    });
                    if let Err(e) = saved {
                        self.toast(format!("Model not saved: {e:#}"), ToastKind::Error);
                    } else {
                        self.preferences = prefs;
                        self.agent.options.model = v.clone();
                        self.agent.set_model(&v);
                        self.local_diagnostics = None;
                        self.diagnostics_loading = false;
                        self.diagnostics_rx = None;
                    }
                }
                self.focus = Focus::Agent;
            }
            PaletteMode::AgentPicker => {
                if let Some(spec) = p
                    .filtered
                    .get(p.selected)
                    .and_then(|s| self.agent.available.get(s.index))
                    .cloned()
                {
                    let mut prefs = self.preferences.clone();
                    let custom = std::env::var("TERMED_AGENT").ok().filter(|command| {
                        let args = crate::plugin::split_command(command);
                        args.first() == Some(&spec.program)
                            && args.get(1..) == Some(spec.args.as_slice())
                    });
                    if spec.builtin {
                        prefs.agent.backend = "builtin".into();
                    } else if let Some(command) = custom {
                        // A display name derived from TERMED_AGENT is not a
                        // discoverable backend after the environment changes.
                        // Persist the command itself for future launches.
                        prefs.agent.backend = "custom".into();
                        prefs.agent.command = command;
                    } else {
                        prefs.agent.backend = spec.name;
                    }
                    if let Err(e) = self.save_preferences(prefs) {
                        self.toast(format!("Agent settings: {e:#}"), ToastKind::Error);
                        return;
                    }
                    self.setup_bridge();
                    self.local_diagnostics = None;
                    self.diagnostics_loading = false;
                    self.diagnostics_rx = None;
                    self.agent.start();
                }
                self.show_agent = true;
                self.focus = Focus::Agent;
            }
            PaletteMode::Languages => {
                if let (Some(name), Some(e)) = (chosen, self.editors.get_mut(self.active))
                    && let Some(s) = highlight::syntax_set().find_syntax_by_name(&name)
                {
                    e.hl.set_syntax(s);
                }
            }
            PaletteMode::GotoLine => {
                let mut parts = p.input.trim().split(':');
                let line = parts.next().and_then(|s| s.parse::<usize>().ok());
                let col = parts.next().and_then(|s| s.parse::<usize>().ok());
                if let (Some(l), Some(e)) = (line, self.editors.get_mut(self.active)) {
                    e.goto_line(l.saturating_sub(1));
                    if let Some(c) = col {
                        let (line, _) = e.cursor();
                        e.move_to(line, c.saturating_sub(1), false);
                    }
                }
                self.focus = Focus::Editor;
            }
            PaletteMode::SaveAs => {
                let input = p.input.trim().to_string();
                if input.is_empty() {
                    return;
                }
                let path = {
                    let raw = PathBuf::from(&input);
                    if raw.is_absolute() {
                        raw
                    } else {
                        self.explorer.root.join(raw)
                    }
                };
                let result = if let Some(e) = self.editors.get_mut(self.active) {
                    let export = e.doc.is_read_only();
                    e.doc.save_as(&path).map(|()| {
                        if !export {
                            let first = e.doc.line_str(0);
                            e.hl.set_syntax(highlight::detect_syntax(Some(&path), &first));
                        }
                        export
                    })
                } else {
                    return;
                };
                match result {
                    Ok(export) => self.toast(
                        format!(
                            "{} {}",
                            if export { "Exported" } else { "Saved" },
                            path.display()
                        ),
                        ToastKind::Success,
                    ),
                    Err(e) => {
                        self.toast(format!("Save As failed: {e:#}"), ToastKind::Error);
                        return;
                    }
                }
                self.project_files = None;
                self.explorer.refresh();
                self.explorer.reveal(&path);
            }
        }
    }

    // ================================================================ find

    fn find_field(&mut self) -> (&mut String, &mut usize) {
        if self.find.on_replace {
            (&mut self.find.replace, &mut self.find.replace_cursor)
        } else {
            (&mut self.find.query, &mut self.find.query_cursor)
        }
    }

    fn find_regex(&self) -> Option<Regex> {
        let f = &self.find;
        if f.query.is_empty() {
            return None;
        }
        let mut pat = if f.regex {
            f.query.clone()
        } else {
            regex::escape(&f.query)
        };
        if f.whole_word {
            pat = format!(r"\b(?:{pat})\b");
        }
        RegexBuilder::new(&pat)
            .case_insensitive(!f.case_sensitive)
            .multi_line(true)
            .build()
            .ok()
    }

    /// Whether the current find pattern provably cannot match a string
    /// containing '\n', so update_find may scan line by line. Conservative:
    /// anything doubtful returns false and the whole-text scan runs, so the
    /// match set is always exactly the whole-text scan's.
    fn find_pattern_line_safe(&self) -> bool {
        let f = &self.find;
        if !f.regex {
            // The pattern is the escaped literal query; it can only match
            // a newline if the query itself contains one.
            return !f.query.contains('\n');
        }
        let q = &f.query;
        // Constructs that can match a newline: a literal newline, any
        // character class (negated classes match '\n', ranges may span
        // it), \n, \s, \W, unicode properties, hex/unicode escapes naming
        // U+000A, and the dot-all flag in any (?...) group.
        if q.contains('\n') || q.contains('[') {
            return false;
        }
        let bytes = q.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => {
                    match bytes.get(i + 1) {
                        Some(b'n') | Some(b's') | Some(b'W') | Some(b'p') | Some(b'P') => {
                            return false;
                        }
                        Some(kind @ (b'x' | b'u' | b'U')) => {
                            let rest = &q[i + 2..];
                            let digits: String = if rest.starts_with('{') {
                                rest.strip_prefix('{')
                                    .unwrap_or(rest)
                                    .chars()
                                    .take_while(|c| *c != '}')
                                    .collect()
                            } else {
                                let n = match kind {
                                    b'x' => 2,
                                    b'u' => 4,
                                    _ => 8,
                                };
                                rest.chars()
                                    .take(n)
                                    .take_while(|c| c.is_ascii_hexdigit())
                                    .collect()
                            };
                            if u32::from_str_radix(&digits, 16) == Ok(0x0a) {
                                return false;
                            }
                        }
                        _ => {}
                    }
                    i += 2;
                }
                b'(' if bytes.get(i + 1) == Some(&b'?') => {
                    // Flag group ((?i), (?s), (?i-s)…): dot-all counts
                    // unless the 's' flag is disabled after '-'.
                    let rest = &q[i + 2..];
                    let end = rest.find(')').unwrap_or(rest.len());
                    let flags = &rest[..end];
                    let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
                    if on.contains('s') && !off.contains('s') {
                        return false;
                    }
                    i += 2;
                }
                _ => i += 1,
            }
        }
        true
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

    /// Recompute matches if the query, options or document changed.
    pub fn update_find(&mut self) {
        let Some(e) = self.editors.get(self.active) else {
            self.find.matches.clear();
            return;
        };
        let key = (
            self.find.query.clone(),
            self.find.case_sensitive,
            self.find.whole_word,
            self.find.regex,
            e.doc.version,
            self.active,
        );
        if self.find.key.as_ref() == Some(&key) {
            return;
        }
        self.find.key = Some(key);
        self.find.matches.clear();
        self.find.error = false;
        if self.find.query.is_empty() {
            self.find.current = None;
            return;
        }
        let Some(re) = self.find_regex() else {
            self.find.error = true;
            return;
        };
        let rope = &e.doc.rope;
        if self.find_pattern_line_safe() {
            Self::scan_find_matches(&mut self.find.matches, rope, &re);
        } else {
            let text = rope.to_string();
            for m in re.find_iter(&text).take(100_000) {
                if m.start() == m.end() {
                    continue;
                }
                self.find
                    .matches
                    .push((rope.byte_to_char(m.start()), rope.byte_to_char(m.end())));
            }
        }
        let head = e.sel.start();
        self.find.current = self
            .find
            .matches
            .iter()
            .position(|(s, _)| *s >= head)
            .or((!self.find.matches.is_empty()).then_some(0));
    }

    fn find_jump(&mut self, forward: bool, from_selection_start: bool) {
        let Some(e) = self.editors.get_mut(self.active) else {
            return;
        };
        let m = &self.find.matches;
        if m.is_empty() {
            return;
        }
        let pos = if from_selection_start {
            e.sel.start()
        } else if forward {
            e.sel.end()
        } else {
            e.sel.start()
        };
        let idx = if forward {
            m.iter().position(|(s, _)| *s >= pos).unwrap_or(0)
        } else {
            m.iter().rposition(|(s, _)| *s < pos).unwrap_or(m.len() - 1)
        };
        let (s, en) = m[idx];
        e.sel = Selection::new(s, en);
        self.find.current = Some(idx);
        let (line, _) = e.cursor();
        if line < e.scroll_line || line >= e.scroll_line + e.view_height {
            e.center_on_cursor();
        }
        e.scroll_into_view();
    }

    fn find_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        match (code, ctrl, alt) {
            (KeyCode::Esc, ..) => {
                self.find.visible = false;
                self.focus = Focus::Editor;
                return;
            }
            (KeyCode::Char('c'), _, true) => self.find.case_sensitive = !self.find.case_sensitive,
            (KeyCode::Char('w'), _, true) => self.find.whole_word = !self.find.whole_word,
            (KeyCode::Char('r'), _, true) => self.find.regex = !self.find.regex,
            (KeyCode::Enter, true, _) | (KeyCode::Char('a'), _, true) if self.find.on_replace => {
                self.replace_all();
                return;
            }
            (KeyCode::Enter, ..) => {
                self.update_find();
                if self.find.on_replace {
                    self.replace_one();
                } else {
                    self.find_jump(!shift, false);
                }
                return;
            }
            (KeyCode::Tab, ..)
            | (KeyCode::BackTab, ..)
            | (KeyCode::Down, ..)
            | (KeyCode::Up, ..) => {
                if self.find.show_replace {
                    self.find.on_replace = !self.find.on_replace;
                }
                return;
            }
            _ => {
                let selected =
                    std::mem::take(&mut self.find.query_selected) && !self.find.on_replace;
                if selected
                    && matches!(
                        code,
                        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
                    )
                {
                    self.find.query.clear();
                    self.find.query_cursor = 0;
                    if !matches!(code, KeyCode::Char(_)) {
                        self.update_find();
                        return;
                    }
                }
                let (field, cur) = self.find_field();
                match code {
                    KeyCode::Left => *cur = cur.saturating_sub(1),
                    KeyCode::Right => *cur = (*cur + 1).min(field.chars().count()),
                    KeyCode::Home => *cur = 0,
                    KeyCode::End => *cur = field.chars().count(),
                    KeyCode::Backspace if ctrl => {
                        field.clear();
                        *cur = 0;
                    }
                    KeyCode::Backspace => {
                        if *cur > 0 {
                            let b = byte_at(field, *cur - 1);
                            field.remove(b);
                            *cur -= 1;
                        }
                    }
                    KeyCode::Delete => {
                        if *cur < field.chars().count() {
                            let b = byte_at(field, *cur);
                            field.remove(b);
                        }
                    }
                    KeyCode::Char(c) if !ctrl && !alt => {
                        let b = byte_at(field, *cur);
                        field.insert(b, c);
                        *cur += 1;
                    }
                    _ => return,
                }
                if self.find.on_replace {
                    return;
                }
            }
        }
        self.update_find();
        self.find_jump(true, true);
    }

    fn replace_one(&mut self) {
        if self.editor().is_some_and(|e| e.doc.is_read_only()) {
            self.toast(
                "Preview is read-only; open a text member to edit",
                ToastKind::Info,
            );
            return;
        }
        let Some(i) = self.find.current else { return };
        let Some(&(s, en)) = self.find.matches.get(i) else {
            return;
        };
        let replacement = self.expand_replacement(s, en);
        if let Some(e) = self.editors.get_mut(self.active) {
            if e.sel.start() == s && e.sel.end() == en {
                e.replace_range(s, en, &replacement);
            } else {
                e.sel = Selection::caret(s);
            }
        }
        self.update_find();
        self.find_jump(true, false);
    }

    fn expand_replacement(&self, s: usize, e: usize) -> String {
        if !self.find.regex {
            return self.find.replace.clone();
        }
        let (Some(re), Some(ed)) = (self.find_regex(), self.editor()) else {
            return self.find.replace.clone();
        };
        let text = ed.doc.rope.slice(s..e).to_string();
        re.replace(&text, self.find.replace.as_str()).into_owned()
    }

    fn replace_all(&mut self) {
        if self.editor().is_some_and(|e| e.doc.is_read_only()) {
            self.toast(
                "Preview is read-only; open a text member to edit",
                ToastKind::Info,
            );
            return;
        }
        self.update_find();
        let ranges = self.find.matches.clone();
        let n = ranges.len();
        if n == 0 {
            return;
        }
        if self.find.regex {
            let reps: Vec<String> = ranges
                .iter()
                .map(|(s, e)| self.expand_replacement(*s, *e))
                .collect();
            if let Some(e) = self.editors.get_mut(self.active) {
                for ((s, en), r) in ranges.iter().zip(reps.iter()).rev() {
                    e.replace_range(*s, *en, r);
                }
            }
        } else {
            let rep = self.find.replace.clone();
            if let Some(e) = self.editors.get_mut(self.active) {
                e.replace_all(&ranges, &rep);
            }
        }
        self.update_find();
        self.toast(format!("Replaced {n} occurrence(s)"), ToastKind::Success);
    }

    // ========================================================== find in files

    /// Open the project-wide search panel. A single-line selection becomes
    /// the query, like Visual Studio.
    pub fn open_search(&mut self, replace: bool) {
        let already_open = self.search.visible && self.focus == Focus::Search;
        self.find.visible = false;
        self.search.visible = true;
        self.search.replace = replace;
        if replace {
            self.search.options.content = true;
        }
        if self.focus != Focus::Search {
            if let Some(e) = self.editor() {
                let text = e.selected_text();
                if !text.is_empty() && !text.contains(['\n', '\r']) && text.len() <= 200 {
                    self.search.query = text;
                    self.search.query_cursor = self.search.query.chars().count();
                    self.search.query_selected = true;
                }
            }
            self.search.field = SearchField::Query;
        }
        if !replace && self.search.field == SearchField::Replace {
            self.search.field = SearchField::Query;
        }
        // Ctrl+Shift+H on an open search moves on to the replacement.
        if already_open && replace && self.search.field == SearchField::Query {
            self.search.field = SearchField::Replace;
        }
        self.focus = Focus::Search;
        // A full-screen agent sheet must not obscure a newly opened search.
        if self.compact {
            self.show_agent = false;
            self.show_sidebar = false;
        }
        self.search.key = None;
        self.update_search();
    }

    fn close_search(&mut self) {
        self.cancel_search();
        self.search.job = None;
        self.persist_search_preferences();
        self.search.visible = false;
        self.focus = if self.editors.is_empty() {
            Focus::Explorer
        } else {
            Focus::Editor
        };
    }

    fn search_field_mut(&mut self) -> (&mut String, &mut usize) {
        match self.search.field {
            SearchField::Replace if self.search.replace => (
                &mut self.search.replacement,
                &mut self.search.replace_cursor,
            ),
            SearchField::Root => (&mut self.search.root, &mut self.search.root_cursor),
            SearchField::Dirs => (&mut self.search.dirs, &mut self.search.dirs_cursor),
            SearchField::Filter => (&mut self.search.filter, &mut self.search.filter_cursor),
            SearchField::Limit => (&mut self.search.limit_input, &mut self.search.limit_cursor),
            _ => (&mut self.search.query, &mut self.search.query_cursor),
        }
    }

    fn search_query(&self) -> search::Query {
        search::Query {
            text: self.search.query.clone(),
            case_sensitive: self.search.case_sensitive,
            whole_word: self.search.whole_word,
            regex: self.search.regex,
        }
    }

    fn search_regex(&mut self) -> Option<Regex> {
        let q = self.search_query();
        if q.is_empty() {
            return None;
        }
        match q.compile() {
            Ok(re) => Some(re),
            Err(e) => {
                self.toast(format!("Invalid pattern: {e}"), ToastKind::Error);
                None
            }
        }
    }

    /// Schedule a debounced search. No filesystem work or worker join occurs
    /// on the UI thread. Every new keystroke cancels the previous generation.
    pub fn update_search(&mut self) {
        if !self.search.visible {
            return;
        }
        let q = self.search_query();
        let mut versions = self.editors.len() as u64;
        for e in &self.editors {
            if let Some(p) = &e.doc.path {
                let mut h = DefaultHasher::new();
                p.hash(&mut h);
                e.doc.version.hash(&mut h);
                versions = versions.rotate_left(9) ^ h.finish();
            }
        }
        if self.search.field == SearchField::Limit {
            match self.search.limit_input.parse::<usize>() {
                Ok(n) if (1..=search::MAX_RESULT_LIMIT).contains(&n) => {
                    self.search.options.max_results = n;
                    self.search.limit_error = false;
                }
                _ => self.search.limit_error = true,
            }
        }
        let key = SearchKey {
            query: q,
            filters: self.search.filter.clone(),
            dirs: self.search.dirs.clone(),
            root: self.search.root.clone(),
            options: self.search.options,
            versions,
            project: self.explorer.root.clone(),
        };
        if self.search.key.as_ref() == Some(&key) {
            return;
        }
        self.search.job = None; // Drop cancels, never joins.
        self.search.key = Some(key);
        self.search.results = search::Results::default();
        self.search.rows_version = self.search.rows_version.wrapping_add(1);
        self.search.error = false;
        self.search.error_message = None;
        self.search.selected = None;
        self.search.scroll = 0;
        self.search.collapsed.clear();
        self.search.root_path = search::resolve_root(&self.explorer.root, &self.search.root);
        self.search.missing_root = false;
        self.search.pending_since = Some(Instant::now());
        if self.search.limit_error
            || self.search.query.is_empty()
            || !self.search.options.any_target()
        {
            self.search.pending_since = None;
            return;
        }
        if let Err(e) = self.search.key.as_ref().unwrap().query.compile() {
            self.search.error = true;
            self.search.error_message = Some(e.to_string());
            self.search.pending_since = None;
        }
        // The event loop starts this generation after 120 ms of quiet typing.
        // No sleep or filesystem scan happens in the key handler.
    }

    fn start_search_if_due(&mut self) {
        let Some(at) = self.search.pending_since else {
            return;
        };
        if at.elapsed() < Duration::from_millis(120) {
            return;
        }
        let Some(key) = &self.search.key else {
            return;
        };
        let overrides = self
            .editors
            .iter()
            .filter_map(|e| {
                (!e.doc.is_read_only())
                    .then_some(e.doc.path.as_ref()?)
                    .map(|p| (p.clone(), e.doc.rope.to_string()))
            })
            .collect();
        let filter = search::FilterSet::parse_parts(&key.dirs, &key.filters);
        match search::search_async(
            &self.search.root_path,
            &key.query,
            &filter,
            &overrides,
            key.options,
        ) {
            Ok(job) => self.search.job = Some(job),
            Err(e) => {
                self.search.error = true;
                self.search.error_message = Some(e.to_string());
            }
        }
        self.search.pending_since = None;
    }

    /// Nonblocking progress/result delivery, including a bounded merge budget.
    pub fn pump_search(&mut self) -> bool {
        self.start_search_if_due();
        let Some(job) = &mut self.search.job else {
            return false;
        };
        let changed = job.pump(&mut self.search.results);
        if changed {
            self.search.rows_version = self.search.rows_version.wrapping_add(1);
        }
        if let Some(error) = &job.error {
            self.search.error = true;
            self.search.error_message = Some(error.clone());
            self.search.missing_root = error.starts_with("Folder does not exist:");
        }
        if self.search.selected.is_none() {
            self.search.selected = self.first_search_hit();
        }
        changed
    }

    /// Blocking convenience for headless tests/tools, never called by the UI.
    pub fn finish_search(&mut self) {
        self.search.pending_since = Some(Instant::now() - Duration::from_millis(120));
        self.pump_search();
        while self.search.job.as_ref().is_some_and(|j| j.running) {
            self.pump_search();
            std::thread::yield_now();
        }
        self.pump_search();
    }

    pub fn search_running(&self) -> bool {
        self.search.pending_since.is_some() || self.search.job.as_ref().is_some_and(|j| j.running)
    }

    pub fn search_progress_label(&self) -> String {
        if self.search.limit_error {
            return "Result limit must be 1–100000".into();
        }
        if let Some(e) = &self.search.error_message {
            return format!("Search error: {e}");
        }
        if !self.search.options.any_target() {
            return "Choose content, file names, or directory names".into();
        }
        if self.search.query.is_empty() {
            return "Search content, file names, and directory names".into();
        }
        let p = self.search.job.as_ref().map(|j| &j.progress);
        let scanned = p.map_or(self.search.results.scanned, |p| p.scanned);
        let visited = p.map_or(self.search.results.visited, |p| p.visited);
        if self.search_running() {
            let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let frame = self.search.job.as_ref().map_or(0, |j| {
                (j.elapsed().as_millis() / 100) as usize % spinner.len()
            });
            let current = p.map(|p| p.current.as_str()).unwrap_or("");
            return format!(
                "{} Searching · {} results · {} files · {}",
                spinner[frame], self.search.results.matches, scanned, current
            );
        }
        if let Some(job) = &self.search.job
            && job.is_cancelled()
            && !self.search.results.truncated
        {
            return format!(
                "Stopped · {} partial results · {} files scanned",
                self.search.results.matches, scanned
            );
        }
        let mut label = format!(
            "{} match{} in {} file{} · {} scanned",
            self.search.results.matches,
            if self.search.results.matches == 1 {
                ""
            } else {
                "es"
            },
            self.search.results.files.len(),
            if self.search.results.files.len() == 1 {
                ""
            } else {
                "s"
            },
            scanned
        );
        if self.search.results.truncated {
            label.push_str(" · limit reached — raise limit or narrow filters");
        }
        if self.search.results.skipped_binary > 0 {
            label.push_str(&format!(
                " · {} binary skipped",
                self.search.results.skipped_binary
            ));
        }
        if self.search.results.skipped_large > 0 {
            label.push_str(&format!(
                " · {} oversized skipped",
                self.search.results.skipped_large
            ));
        }
        if !self.search.results.warnings.is_empty() {
            label.push_str(&format!(
                " · {}+ warnings",
                self.search.results.warnings.len()
            ));
        }
        if visited == 0 && self.search.results.matches == 0 {
            label = "No results · check the root and filters".into();
        }
        label
    }

    fn persist_search_preferences(&mut self) {
        let mut prefs = self.preferences.clone();
        prefs.search.max_results = self.search.options.max_results;
        prefs.search.ignore_binary = self.search.options.ignore_binary;
        if prefs.search != self.preferences.search
            && let Err(e) = self.save_preferences(prefs)
        {
            self.toast(
                format!("Search preference not saved: {e:#}"),
                ToastKind::Error,
            );
        }
    }

    fn search_replacement_ready(&mut self) -> bool {
        self.update_search();
        if self.search_running() || self.search.key.is_none() || self.search.error {
            self.toast(
                "Wait for a valid, completed content search before replacing",
                ToastKind::Info,
            );
            return false;
        }
        if !self.search.options.content {
            self.toast(
                "Enable Content to replace text; names are never renamed",
                ToastKind::Info,
            );
            return false;
        }
        if self.search.results.truncated {
            self.toast(
                "Raise the result limit or narrow filters before replacing; the list is capped",
                ToastKind::Info,
            );
            return false;
        }
        true
    }

    fn toggle_replace_search(&mut self) {
        let replace = !self.search.replace;
        self.search.replace = replace;
        if replace {
            self.search.options.content = true;
        }
        if !replace && self.search.field == SearchField::Replace {
            self.search.field = SearchField::Query;
        }
        self.update_search();
    }

    fn refresh_search(&mut self) {
        self.search.key = None;
        self.update_search();
        // F5/Refresh is explicit, so bypass typing debounce.
        self.search.pending_since = Some(Instant::now() - Duration::from_millis(120));
        self.start_search_if_due();
    }

    fn cancel_search(&mut self) {
        if let Some(job) = &self.search.job {
            job.cancel();
        }
        self.search.pending_since = None;
    }

    fn first_search_hit(&self) -> Option<(usize, usize)> {
        self.search
            .results
            .files
            .iter()
            .position(|f| !f.matches.is_empty())
            .map(|fi| (fi, 0))
    }

    /// Run `f` with the flat-row layout of the results list: the header
    /// row offset of each file, and the total row count (a header per
    /// file, then its matches unless the file is collapsed). Rebuilt
    /// only when results or the collapsed set changed (rows_version);
    /// navigation and rendering call this on every move/frame.
    fn with_search_rows<R>(&self, f: impl FnOnce(&[usize], usize) -> R) -> R {
        {
            let cache = self.search.rows_cache.borrow();
            if let Some((v, offsets, total)) = &*cache
                && *v == self.search.rows_version
            {
                return f(offsets, *total);
            }
        }
        let mut offsets = Vec::with_capacity(self.search.results.files.len());
        let mut offset = 0;
        for file in &self.search.results.files {
            offsets.push(offset);
            offset += 1 + if self.search.collapsed.contains(&file.path) {
                0
            } else {
                file.matches.len()
            };
        }
        let total = offset;
        let out = f(&offsets, total);
        *self.search.rows_cache.borrow_mut() = Some((self.search.rows_version, offsets, total));
        out
    }

    pub fn search_row_count(&self) -> usize {
        self.with_search_rows(|_, total| total)
    }

    /// Virtualized list: allocate only the rows actually visible, even at
    /// 100,000 results. Binary search locates the first file in O(log files).
    pub fn search_visible_rows(&self, start: usize, count: usize) -> Vec<(usize, Option<usize>)> {
        if count == 0 {
            return Vec::new();
        }
        self.with_search_rows(|offsets, _| {
            if offsets.is_empty() {
                return Vec::new();
            }
            let mut fi = offsets
                .partition_point(|&offset| offset <= start)
                .saturating_sub(1);
            let mut out = Vec::with_capacity(count);
            for row in start..start.saturating_add(count) {
                while fi + 1 < offsets.len() && row >= offsets[fi + 1] {
                    fi += 1;
                }
                if fi >= offsets.len() {
                    break;
                }
                let delta = row - offsets[fi];
                let f = &self.search.results.files[fi];
                if delta > f.matches.len() || (delta > 0 && self.search.collapsed.contains(&f.path))
                {
                    break;
                }
                out.push((fi, delta.checked_sub(1)));
            }
            out
        })
    }

    pub fn search_row_position(&self, fi: usize, mi: usize) -> Option<usize> {
        let f = self.search.results.files.get(fi)?;
        let collapsed = self.search.collapsed.contains(&f.path);
        self.with_search_rows(|offsets, _| {
            let offset = offsets[fi];
            if collapsed {
                Some(offset)
            } else {
                Some(offset + 1 + mi)
            }
        })
    }

    fn search_move(&mut self, delta: isize) {
        let total = self.search_row_count();
        if total == 0 {
            self.search.selected = None;
            return;
        }
        let current = self
            .search
            .selected
            .and_then(|(fi, mi)| self.search_row_position(fi, mi))
            .unwrap_or(0);
        let row = current.saturating_add_signed(delta).min(total - 1);
        let page = self.layout.search_list.height.max(1) as usize;
        if row < self.search.scroll {
            self.search.scroll = row;
        } else if row >= self.search.scroll + page {
            self.search.scroll = row + 1 - page;
        }
        if let Some((fi, mi)) = self.search_visible_rows(row, 1).first().copied() {
            self.search.selected = mi.map(|mi| (fi, mi)).or(Some((fi, 0)));
        }
    }

    fn search_hit_valid(&self) -> bool {
        self.search.selected.is_some_and(|(fi, mi)| {
            self.search
                .results
                .files
                .get(fi)
                .is_some_and(|f| mi < f.matches.len())
        })
    }

    fn open_selected_search_hit(&mut self) {
        if !self.search_hit_valid() {
            self.search.selected = self.first_search_hit();
        }
        match self.search.selected {
            Some((fi, mi)) => self.open_search_hit(fi, mi),
            None => self.update_search(),
        }
    }

    /// Jump to a result: open its file and select the occurrence.
    pub fn open_search_hit(&mut self, fi: usize, mi: usize) {
        let Some(f) = self.search.results.files.get(fi) else {
            return;
        };
        let Some(m) = f.matches.get(mi) else {
            return;
        };
        let (path, line, start, end, kind) = (f.path.clone(), m.line, m.start, m.end, m.kind);
        self.search.selected = Some((fi, mi));
        if kind == search::MatchKind::DirectoryName {
            self.explorer.reveal(&path);
            self.explorer.expand();
            self.show_sidebar = true;
            self.toast("Directory revealed in Explorer", ToastKind::Info);
            return;
        }
        self.open_file(&path);
        if kind == search::MatchKind::Content
            && let Some(e) = self.editor_mut()
        {
            let line = line.min(e.doc.len_lines().saturating_sub(1));
            let len = e.doc.line_len(line);
            let s = e.doc.idx(line, start.min(len));
            let en = e.doc.idx(line, end.min(len));
            e.sel = Selection::new(s, en);
            e.center_on_cursor();
            e.scroll_into_view();
        }
        // Keep typing in the search box; Esc goes back to the editor.
        self.focus = Focus::Search;
    }

    fn toggle_search_file(&mut self, fi: usize) {
        let Some(path) = self.search.results.files.get(fi).map(|f| f.path.clone()) else {
            return;
        };
        if !self.search.collapsed.remove(&path) {
            self.search.collapsed.insert(path);
        }
        self.search.rows_version = self.search.rows_version.wrapping_add(1);
    }

    /// Replace in one path: an open editor keeps the change in memory (so it
    /// can be undone and saved); a closed file is written to disk.
    fn replace_in_path(
        &mut self,
        path: &Path,
        re: &Regex,
        replacement: &str,
        literal: bool,
    ) -> Result<usize, ()> {
        if let Some(i) = self
            .editors
            .iter()
            .position(|e| e.doc.path.as_deref() == Some(path))
        {
            if self.editors[i].doc.is_read_only() {
                return Err(());
            }
            let text = self.editors[i].doc.rope.to_string();
            let (new, n) = search::replace_in_text(&text, re, replacement, literal);
            if n > 0 {
                self.editors[i].replace_document(&new);
            }
            return Ok(n);
        }
        let file = search::TextFile::read(path).ok_or(())?;
        let (new, n) = search::replace_in_text(&file.text, re, replacement, literal);
        if n == 0 {
            return Ok(0);
        }
        file.write(&new).map_err(|_| ())?;
        Ok(n)
    }

    fn after_search_replace(&mut self, total: usize, files: usize, failed: usize) {
        if total == 0 {
            let (text, kind) = if failed > 0 {
                (
                    "Could not replace: some files could not be read".to_string(),
                    ToastKind::Error,
                )
            } else {
                ("No matches to replace".to_string(), ToastKind::Info)
            };
            self.toast(text, kind);
            return;
        }
        self.search.key = None;
        self.update_search();
        let mut msg = format!("Replaced {total} occurrence(s) in {files} file(s)");
        if failed > 0 {
            msg.push_str(&format!(" · {failed} failed"));
        }
        self.toast(
            msg,
            if failed > 0 {
                ToastKind::Error
            } else {
                ToastKind::Success
            },
        );
    }

    fn search_replace_all(&mut self) {
        if !self.search_replacement_ready() {
            return;
        }
        let Some(re) = self.search_regex() else {
            return;
        };
        let literal = !self.search.regex;
        let replacement = self.search.replacement.clone();
        let paths: Vec<PathBuf> = self
            .search
            .results
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect();
        let (mut total, mut files, mut failed) = (0, 0, 0);
        for path in paths {
            match self.replace_in_path(&path, &re, &replacement, literal) {
                Ok(0) => {}
                Ok(n) => {
                    total += n;
                    files += 1;
                }
                Err(()) => failed += 1,
            }
        }
        self.after_search_replace(total, files, failed);
    }

    fn search_replace_file(&mut self) {
        if !self.search_replacement_ready() {
            return;
        }
        if !self.search_hit_valid() {
            self.toast("Select a result first", ToastKind::Info);
            return;
        }
        let Some((fi, _)) = self.search.selected else {
            return;
        };
        let Some(path) = self.search.results.files.get(fi).map(|f| f.path.clone()) else {
            return;
        };
        let Some(re) = self.search_regex() else {
            return;
        };
        let literal = !self.search.regex;
        let replacement = self.search.replacement.clone();
        match self.replace_in_path(&path, &re, &replacement, literal) {
            Ok(n) => self.after_search_replace(n, if n > 0 { 1 } else { 0 }, 0),
            Err(()) => self.after_search_replace(0, 0, 1),
        }
    }

    /// Replace just the selected occurrence.
    pub fn search_replace_one(&mut self, fi: usize, mi: usize) {
        if !self.search_replacement_ready() {
            return;
        }
        if !self
            .search
            .results
            .files
            .get(fi)
            .and_then(|f| f.matches.get(mi))
            .is_some_and(|m| m.kind == search::MatchKind::Content)
        {
            self.toast(
                "Name matches are read-only; select a content match to replace",
                ToastKind::Info,
            );
            return;
        }
        let Some(re) = self.search_regex() else {
            return;
        };
        let literal = !self.search.regex;
        let replacement = self.search.replacement.clone();
        let Some((path, line, start)) = self.search.results.files.get(fi).and_then(|f| {
            let m = f.matches.get(mi)?;
            Some((f.path.clone(), m.line, m.start))
        }) else {
            return;
        };
        let mut done = false;
        if let Some(i) = self
            .editors
            .iter()
            .position(|e| e.doc.path.as_deref() == Some(path.as_path()))
        {
            let e = &mut self.editors[i];
            if line < e.doc.len_lines() {
                let text = e.doc.line_str(line);
                if let Some(new_line) = search::replace_at(&text, start, &re, &replacement, literal)
                {
                    let s = e.doc.line_start(line);
                    let len = e.doc.line_len(line);
                    e.replace_range(s, s + len, &new_line);
                    done = true;
                }
            }
        } else if let Some(file) = search::TextFile::read(&path) {
            let mut out = String::with_capacity(file.text.len());
            for (n, l) in file.text.split('\n').enumerate() {
                if n > 0 {
                    out.push('\n');
                }
                if n == line && !done {
                    match search::replace_at(l, start, &re, &replacement, literal) {
                        Some(new_line) => {
                            out.push_str(&new_line);
                            done = true;
                        }
                        None => out.push_str(l),
                    }
                } else {
                    out.push_str(l);
                }
            }
            if done && file.write(&out).is_err() {
                done = false;
            }
        }
        if done {
            self.search.key = None;
            self.update_search();
            self.toast("Replaced 1 occurrence", ToastKind::Success);
        } else {
            self.toast("That match is gone — search again", ToastKind::Info);
        }
    }

    fn search_replace_one_selected(&mut self) {
        if !self.search_hit_valid() {
            self.toast("Select a result first", ToastKind::Info);
            return;
        }
        if let Some((fi, mi)) = self.search.selected {
            self.search_replace_one(fi, mi);
        }
    }

    fn search_button(&mut self, b: u8) {
        match b {
            0 => self.search.case_sensitive = !self.search.case_sensitive,
            1 => self.search.whole_word = !self.search.whole_word,
            2 => self.search.regex = !self.search.regex,
            3 => {
                self.search_replace_all();
                return;
            }
            4 => {
                self.search_replace_file();
                return;
            }
            5 => {
                self.close_search();
                return;
            }
            6 => self.search.options.content = !self.search.options.content,
            7 => self.search.options.file_names = !self.search.options.file_names,
            8 => self.search.options.directory_names = !self.search.options.directory_names,
            9 => {
                self.search.options.ignore_binary = !self.search.options.ignore_binary;
                self.persist_search_preferences();
            }
            10 => {
                if self.search_running() {
                    self.cancel_search();
                } else {
                    self.refresh_search();
                }
                return;
            }
            11 => {
                self.toggle_replace_search();
                return;
            }
            _ => return,
        }
        self.update_search();
    }

    fn cycle_search_field(&mut self, back: bool) {
        let mut fields = vec![
            SearchField::Query,
            SearchField::Root,
            SearchField::Dirs,
            SearchField::Filter,
            SearchField::Limit,
        ];
        if self.search.replace {
            fields.insert(1, SearchField::Replace);
        }
        let i = fields
            .iter()
            .position(|f| *f == self.search.field)
            .unwrap_or(0);
        let n = fields.len();
        if self.search.field == SearchField::Limit && !self.search.limit_error {
            self.persist_search_preferences();
        }
        self.search.field = fields[if back { (i + n - 1) % n } else { (i + 1) % n }];
    }

    fn search_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        match (code, ctrl, shift, alt) {
            (KeyCode::Esc, ..) => {
                self.close_search();
            }
            (KeyCode::Tab, ..) | (KeyCode::BackTab, ..) => {
                self.cycle_search_field(code == KeyCode::BackTab || shift);
            }
            (KeyCode::Enter, true, true, _) => {
                if self.search.replace {
                    self.search_replace_one_selected();
                }
            }
            (KeyCode::Enter, true, false, _) => {
                if self.search.replace {
                    self.search_replace_all();
                } else {
                    self.open_selected_search_hit();
                }
            }
            (KeyCode::Enter, false, false, true) => {
                if self.search.replace {
                    self.search_replace_file();
                }
            }
            (KeyCode::Enter, false, false, false) => {
                if self.search.field == SearchField::Limit {
                    self.update_search();
                    if !self.search.limit_error {
                        self.persist_search_preferences();
                    }
                    return;
                }
                if self.search.replace && self.search.field == SearchField::Replace {
                    self.search_replace_one_selected();
                } else {
                    self.open_selected_search_hit();
                }
            }
            (KeyCode::F(5), ..) => {
                self.refresh_search();
            }
            (KeyCode::Char('1'), _, _, true) => {
                self.search_button(6);
            }
            (KeyCode::Char('2'), _, _, true) => {
                self.search_button(7);
            }
            (KeyCode::Char('3'), _, _, true) => {
                self.search_button(8);
            }
            (KeyCode::Char('b'), _, _, true) => {
                self.search_button(9);
            }
            (KeyCode::Char('l'), _, _, true) => {
                self.search.field = SearchField::Limit;
            }
            (KeyCode::Up, ..) => {
                self.search_move(-1);
            }
            (KeyCode::Down, ..) => {
                self.search_move(1);
            }
            (KeyCode::PageUp, ..) => {
                self.search_move(-10);
            }
            (KeyCode::PageDown, ..) => {
                self.search_move(10);
            }
            (KeyCode::Char('c'), _, _, true) => {
                self.search.case_sensitive = !self.search.case_sensitive;
                self.update_search();
            }
            (KeyCode::Char('w'), _, _, true) => {
                self.search.whole_word = !self.search.whole_word;
                self.update_search();
            }
            (KeyCode::Char('r'), _, _, true) => {
                self.search.regex = !self.search.regex;
                self.update_search();
            }
            _ => {
                // Field editing.
                let selected = self.search.field == SearchField::Query
                    && std::mem::take(&mut self.search.query_selected);
                if selected
                    && matches!(
                        code,
                        KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete
                    )
                {
                    self.search.query.clear();
                    self.search.query_cursor = 0;
                    if !matches!(code, KeyCode::Char(_)) {
                        self.update_search();
                        return;
                    }
                }
                let (field, cur) = self.search_field_mut();
                match code {
                    KeyCode::Left => *cur = cur.saturating_sub(1),
                    KeyCode::Right => *cur = (*cur + 1).min(field.chars().count()),
                    KeyCode::Home => *cur = 0,
                    KeyCode::End => *cur = field.chars().count(),
                    KeyCode::Backspace if ctrl => {
                        field.clear();
                        *cur = 0;
                    }
                    KeyCode::Backspace => {
                        if *cur > 0 {
                            let b = byte_at(field, *cur - 1);
                            field.remove(b);
                            *cur -= 1;
                        }
                    }
                    KeyCode::Delete => {
                        if *cur < field.chars().count() {
                            let b = byte_at(field, *cur);
                            field.remove(b);
                        }
                    }
                    KeyCode::Char(c) if !ctrl && !alt => {
                        let b = byte_at(field, *cur);
                        field.insert(b, c);
                        *cur += 1;
                    }
                    _ => return,
                }
                self.update_search();
            }
        }
    }

    // ================================================================ plugins

    /// Start a plugin command (palette entry or keybinding).
    pub fn run_plugin(&mut self, pi: usize, ci: usize) {
        if self.editor().is_some_and(|e| e.doc.is_read_only()) {
            self.toast(
                "Binary previews are read-only; open a text member to run editor plugins",
                ToastKind::Error,
            );
            return;
        }
        let file = self.editor().and_then(|e| e.doc.path.clone());
        if let Err(e) = self.plugins.run_request(pi, ci, file.as_deref(), json!({})) {
            self.toast(e, ToastKind::Error);
            return;
        }
        let name = self
            .plugins
            .plugins
            .get(pi)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        if let Some(err) = self.plugins.start_errors.get(&pi).cloned() {
            self.toast(format!("Could not start {name}: {err}"), ToastKind::Error);
        } else if !self.plugins.running_plugin(pi) {
            self.toast(format!("{name} is not running"), ToastKind::Error);
        }
    }

    /// Answer a plugin's request. Anything unrecognized returns `null` so a
    /// newer plugin degrades instead of hanging.
    fn plugin_call(&mut self, method: &str, params: &Value) -> Value {
        match method {
            "editor.text" => match self.editor() {
                Some(e) => json!(e.doc.rope.to_string()),
                None => Value::Null,
            },
            // A plugin renders something the editor cannot (Markdown, a
            // report) and shows it read-only in a new tab. `title` names it;
            // the text is never written over the source buffer.
            "editor.preview" => {
                let text = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let title = params
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Preview")
                    .to_string();
                let mut doc = crate::document::Document::from_text(&text, None);
                doc.preview = Some(crate::document::Preview::Text(text));
                let mut editor = Editor::new(doc);
                editor.doc.name_override = Some(title);
                self.editors.push(editor);
                self.active = self.editors.len() - 1;
                self.focus = Focus::Editor;
                Value::Null
            }
            "editor.path" => match self.editor().and_then(|e| e.doc.path.clone()) {
                Some(p) => json!(p.to_string_lossy()),
                None => Value::Null,
            },
            "editor.selection" => match self.editor() {
                Some(e) => json!(e.selected_text()),
                None => Value::Null,
            },
            "editor.insert" => {
                if let Some(text) = params.get("text").and_then(Value::as_str)
                    && let Some(e) = self.editor_mut()
                {
                    e.insert_text(text);
                    e.scroll_into_view();
                }
                Value::Null
            }
            "editor.replace" => {
                if let Some(text) = params.get("text").and_then(Value::as_str)
                    && let Some(e) = self.editor_mut()
                {
                    e.replace_document(text);
                }
                Value::Null
            }
            "editor.open" => {
                if let Some(path) = params.get("path").and_then(Value::as_str) {
                    let p = Path::new(path);
                    self.open_file(&if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        self.explorer.root.join(p)
                    });
                    if let Some(line) = params.get("line").and_then(Value::as_u64)
                        && let Some(e) = self.editor_mut()
                    {
                        let line = (line as usize).saturating_sub(1);
                        let at = e.doc.idx(line, 0);
                        e.sel = Selection::caret(at);
                        e.center_on_cursor();
                        e.scroll_into_view();
                    }
                }
                Value::Null
            }
            "project.root" => json!(self.explorer.root.to_string_lossy()),
            "project.files" => {
                let limit = params
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20_000) as usize;
                let files = explorer::project_files(&self.explorer.root, limit);
                json!(files)
            }
            "ui.toast" => {
                let message = params
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let kind = match params.get("kind").and_then(Value::as_str) {
                    Some("error") => ToastKind::Error,
                    Some("success") | Some("ok") => ToastKind::Success,
                    _ => ToastKind::Info,
                };
                if !message.is_empty() {
                    self.toast(message, kind);
                }
                Value::Null
            }
            _ => Value::Null,
        }
    }

    /// Drain plugin messages and answer their requests. Returns true when
    /// anything happened (the caller redraws).
    pub fn pump_plugins(&mut self) -> bool {
        let msgs = self.plugins.pump();
        if msgs.is_empty() {
            return false;
        }
        for msg in msgs {
            match msg {
                plugin::Msg::Request {
                    plugin,
                    id,
                    method,
                    params,
                } => {
                    let context = self.plugin_context(plugin);
                    let ai_call = self.automation.plugins.values().find(|c| c.pi == plugin);
                    let expects_buffer =
                        ai_call.is_some_and(|c| c.file.is_some() || c.untitled.is_some());
                    if method.starts_with("editor.") && ai_call.is_some() && context.is_none() {
                        if expects_buffer {
                            self.plugins.stop(plugin);
                            self.plugin_exited(plugin);
                        } else if let Some(id) = id {
                            self.plugins.reply(plugin, id, Value::Null);
                        }
                        continue;
                    }
                    let (active, focus) = (self.active, self.focus);
                    if let Some(index) = context {
                        self.active = index;
                    }
                    if method == "ui.toast"
                        && let Some(text) = params.get("message").and_then(Value::as_str)
                    {
                        for call in self
                            .automation
                            .plugins
                            .values_mut()
                            .filter(|c| c.pi == plugin)
                        {
                            if call.messages.len() < 20 {
                                call.messages.push(text.chars().take(2000).collect());
                            }
                            if params.get("kind").and_then(Value::as_str) == Some("error") {
                                call.error = Some(text.chars().take(2000).collect());
                            }
                        }
                    }
                    let result = self.plugin_call(&method, &params);
                    if context.is_some() {
                        self.active = active.min(self.editors.len().saturating_sub(1));
                        self.focus = focus;
                    }
                    if let Some(id) = id {
                        self.plugins.reply(plugin, id, result);
                    }
                }
                plugin::Msg::Response { plugin, id, result } => {
                    self.plugin_finished(plugin, id, result)
                }
                plugin::Msg::Exited { plugin, code } => {
                    self.plugin_exited(plugin);
                    if let Some(0) | None = code {
                        continue;
                    }
                    let name = self
                        .plugins
                        .plugins
                        .get(plugin)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "plugin".to_string());
                    self.toast(
                        format!("{name} stopped unexpectedly ({}).", code.unwrap_or(-1)),
                        ToastKind::Error,
                    );
                }
                plugin::Msg::Junk { .. } => {}
            }
        }
        true
    }

    // ================================================================ mouse

    fn on_mouse(&mut self, m: MouseEvent) {
        let pos = Position::new(m.column, m.row);
        let l = self.layout.clone();
        let (cw, ch) = self.image_cell_pixels;
        let image_viewport = (
            u32::from(cw) * u32::from(l.text.width),
            u32::from(ch) * u32::from(l.text.height),
        );
        match m.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let wheel = self.preferences.editor.mouse_wheel_lines.max(1) as isize;
                let d: isize = if m.kind == MouseEventKind::ScrollDown {
                    wheel
                } else {
                    -wheel
                };
                if self.palette.is_some() {
                    if let Some(p) = &mut self.palette {
                        let n = p.filtered.len();
                        p.selected = (p.selected as isize + d.signum())
                            .clamp(0, n.saturating_sub(1) as isize)
                            as usize;
                    }
                } else if self.search.visible && l.search_list.contains(pos) {
                    let rows = self.search_row_count();
                    let max = rows.saturating_sub(l.search_list.height as usize);
                    self.search.scroll =
                        (self.search.scroll as isize + d).clamp(0, max as isize) as usize;
                } else if l.agent_panel.contains(pos) {
                    let a = &mut self.agent;
                    a.scroll = (a.scroll as isize - d).max(0) as usize;
                    self.agent_selection = None;
                    self.agent_selection_text = String::new();
                } else if l.sidebar.contains(pos) {
                    let max = self
                        .explorer
                        .entries
                        .len()
                        .saturating_sub(l.sidebar_list.height as usize);
                    self.explorer.scroll =
                        (self.explorer.scroll as isize + d).clamp(0, max as isize) as usize;
                } else if let Some(e) = self.editor_mut() {
                    if let Some(crate::document::Preview::Image(image)) = e.doc.preview.as_mut() {
                        image.zoom_at_size(
                            if d > 0 { -1 } else { 1 },
                            image_viewport.0,
                            image_viewport.1,
                        );
                        return;
                    }
                    if m.modifiers.contains(KeyModifiers::SHIFT) {
                        e.scroll_col = (e.scroll_col as isize + d * 2).max(0) as usize;
                    } else {
                        e.scroll_by(d);
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => self.mouse_down(pos, m.modifiers),
            MouseEventKind::Drag(MouseButton::Left) => self.mouse_drag(pos),
            MouseEventKind::Up(_) => self.drag = None,
            MouseEventKind::Down(MouseButton::Middle) => {
                if let Some((_, _, i)) = l.tabs.iter().find(|(r, _, _)| r.contains(pos)) {
                    self.request_close(PendingClose::Tab(*i));
                }
            }
            _ => {}
        }
    }

    fn click_count(&mut self, pos: Position) -> u8 {
        let now = Instant::now();
        let count = match self.last_click {
            Some((t, x, y, c))
                if now.duration_since(t) < Duration::from_millis(400)
                    && x == pos.x
                    && y == pos.y =>
            {
                c % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, pos.x, pos.y, count));
        count
    }

    pub fn run_tool(&mut self, tool: Tool) {
        match tool {
            Tool::Cmd(c) => {
                self.run(c);
                self.mods.spend();
            }
            Tool::Key(k) => self.press(k),
            Tool::Mod(m) => self.mods.tap(m),
            Tool::BoxMode => {
                if self.mods.box_mode() {
                    self.mods.alt = Latch::Off;
                    self.mods.shift = Latch::Off;
                } else {
                    self.mods.alt = Latch::Locked;
                    self.mods.shift = Latch::Locked;
                    if !self.editors.is_empty() {
                        self.focus = Focus::Editor;
                    }
                }
            }
            Tool::Page => self.toolbar_page ^= 1,
        }
    }

    fn mouse_down(&mut self, pos: Position, mods: KeyModifiers) {
        // UE-283: clicking an inactive split pane focuses that group.
        if self.palette.is_none()
            && self.split_layout.group_count() > 1
            && self.split_focus_at(pos.x, pos.y)
        {
            return;
        }
        let l = self.layout.clone();
        // Click on a dockable terminal window focuses it (topmost wins).
        if let Some(id) = self
            .dock
            .windows
            .iter()
            .rev()
            .find(|w| w.rect.contains(pos))
            .map(|w| w.id)
        {
            self.focus_terminal(id);
            return;
        }
        // The touch toolbar works on top of everything (it is how you press
        // Esc or arrows in a dialog or palette on a phone).
        if let Some((_, tool)) = l.toolbar.iter().find(|(r, _)| r.contains(pos)) {
            self.run_tool(*tool);
            return;
        }
        if let Some(d) = &self.dialog {
            let _ = d;
            if let Some((_, i)) = l.dialog_buttons.iter().find(|(r, _)| r.contains(pos)) {
                self.dialog_choose(*i);
            }
            return;
        }
        if self.palette.is_some() {
            if l.palette_list.contains(pos) {
                let row = (pos.y - l.palette_list.y) as usize;
                if let Some(p) = &mut self.palette {
                    let i = p.scroll + row;
                    if i < p.filtered.len() {
                        p.selected = i;
                        self.palette_accept();
                    }
                }
            } else {
                if let Some(t) = self.palette.as_mut().and_then(|p| p.restore_theme.take()) {
                    self.set_theme(&t);
                }
                self.palette = None;
            }
            return;
        }
        // Tapping outside the explorer drawer closes it.
        if l.drawer.width > 0
            && !l.drawer.contains(pos)
            && !l.click_items.iter().any(|(r, _)| r.contains(pos))
        {
            self.show_sidebar = false;
            if self.focus == Focus::Explorer && !self.editors.is_empty() {
                self.focus = Focus::Editor;
            }
            return;
        }
        if l.agent_panel.contains(pos) {
            if let Some((_, t)) = l.agent_targets.iter().find(|(r, _)| r.contains(pos)) {
                self.agent_selection = None;
                self.agent_selection_text = String::new();
                self.agent_target(t.clone());
                return;
            }
            self.focus = Focus::Agent;
            if l.agent_body.contains(pos) && l.agent_body.height > 0 {
                // Drag across the transcript to select text.
                let p = self.agent_body_point(pos);
                self.agent_selection = Some(AgentSelection { start: p, end: p });
                self.agent_selection_text = String::new();
                self.drag = Some(Drag::AgentSelection);
                return;
            }
            if l.agent_input.contains(pos) {
                // Tap in the input: move the caret to the end (simple and predictable on touch).
                self.agent.cursor = self.agent.input.chars().count();
            }
            return;
        }
        if self.search.visible && l.search_box.contains(pos) {
            if l.search_scrollbar.contains(pos) {
                self.drag = Some(Drag::SearchScrollbar);
                self.search_scroll_to(pos.y);
                return;
            }
            if let Some((_, b)) = l.search_buttons.iter().find(|(r, _)| r.contains(pos)) {
                self.search_button(*b);
                return;
            }
            if let Some((_, f)) = l.search_fields.iter().find(|(r, _)| r.contains(pos)) {
                self.focus = Focus::Search;
                self.search.field = match f {
                    0 => SearchField::Query,
                    1 => SearchField::Replace,
                    2 => SearchField::Root,
                    3 => SearchField::Dirs,
                    5 => SearchField::Limit,
                    _ => SearchField::Filter,
                };
                self.update_search();
                return;
            }
            if let Some((_, (fi, mi))) = l.search_replace_hits.iter().find(|(r, _)| r.contains(pos))
            {
                self.search_replace_one(*fi, *mi);
                return;
            }
            if let Some((_, fi)) = l.search_files.iter().find(|(r, _)| r.contains(pos)) {
                self.toggle_search_file(*fi);
                return;
            }
            if let Some((_, (fi, mi))) = l.search_hits.iter().find(|(r, _)| r.contains(pos)) {
                self.open_search_hit(*fi, *mi);
                return;
            }
            self.focus = Focus::Search;
            self.update_search();
            return;
        }
        if l.title_search.contains(pos) {
            self.run(Command::QuickOpen);
            return;
        }
        if let Some((_, cmd)) = l.click_items.iter().find(|(r, _)| r.contains(pos)) {
            self.run(*cmd);
            return;
        }
        if let Some((_, b)) = l.find_buttons.iter().find(|(r, _)| r.contains(pos)) {
            match b {
                0 => self.find.case_sensitive = !self.find.case_sensitive,
                1 => self.find.whole_word = !self.find.whole_word,
                2 => self.find.regex = !self.find.regex,
                3 => {
                    self.update_find();
                    self.find_jump(false, false);
                }
                4 => {
                    self.update_find();
                    self.find_jump(true, false);
                }
                5 => {
                    self.find.visible = false;
                    self.focus = Focus::Editor;
                }
                6 => self.replace_one(),
                7 => self.replace_all(),
                8 => self.find.show_replace = !self.find.show_replace,
                _ => {}
            }
            self.update_find();
            return;
        }
        if l.find_box.contains(pos) {
            self.focus = Focus::Find;
            self.find.on_replace = self.find.show_replace && pos.y > l.find_box.y + 1;
            return;
        }
        for (r, close, i) in &l.tabs {
            if close.contains(pos) {
                self.request_close(PendingClose::Tab(*i));
                return;
            }
            if r.contains(pos) {
                self.active = *i;
                self.focus = Focus::Editor;
                return;
            }
        }
        if l.sidebar_scrollbar.contains(pos) {
            self.drag = Some(Drag::ExplorerScrollbar);
            self.explorer_scroll_to(pos.y);
            return;
        }
        if l.sidebar.width > 0
            && pos.x == l.sidebar.x + l.sidebar.width - 1
            && l.sidebar.contains(pos)
        {
            self.drag = Some(Drag::SidebarResize);
            return;
        }
        if l.sidebar_list.contains(pos) {
            self.focus = Focus::Explorer;
            let i = self.explorer.scroll + (pos.y - l.sidebar_list.y) as usize;
            if let Some(clicked) = self.explorer.entries.get(i) {
                let was_directory = clicked.is_dir;
                self.explorer.selected = i;
                self.activate_explorer_entry();
                if !was_directory {
                    self.focus = Focus::Editor;
                }
            }
            return;
        }
        if l.sidebar.contains(pos) {
            self.focus = Focus::Explorer;
            return;
        }
        if l.scrollbar.contains(pos) {
            self.drag = Some(Drag::Scrollbar);
            self.mouse_drag(pos);
            return;
        }
        if l.minimap.contains(pos) {
            self.drag = Some(Drag::Minimap);
            self.mouse_drag(pos);
            return;
        }
        if l.text.contains(pos) || l.gutter.contains(pos) {
            self.focus = Focus::Editor;
            if self
                .editor()
                .is_some_and(|e| matches!(e.doc.preview, Some(crate::document::Preview::Image(_))))
            {
                return;
            }
            let count = self.click_count(pos);
            let in_gutter = l.gutter.contains(pos);
            let Some(idx) = self.idx_at(pos) else { return };
            let shift = mods.contains(KeyModifiers::SHIFT) || self.mods.shift.on();
            let alt = mods.contains(KeyModifiers::ALT) || self.mods.alt.on();
            let point = self.point_at(pos);
            self.mods.spend();
            let Some(e) = self.editor_mut() else { return };
            if alt && !in_gutter {
                // Alt+click / Alt+drag (or a tap in box mode): box selection
                // from the existing box anchor, or from the caret.
                if let Some((line, col)) = point {
                    let _ = (shift, count);
                    let (al, ac) = match e.block {
                        Some(b) => (b.anchor_line, b.anchor_col),
                        None => (e.cursor().0, e.cursor_display_col()),
                    };
                    e.box_to(al, ac, line, col);
                }
                self.drag = Some(Drag::Box);
                return;
            }
            e.box_clear();
            if in_gutter {
                let (line, _) = e.doc.pos(idx);
                let start = e.doc.line_start(line);
                let end = if line + 1 < e.doc.len_lines() {
                    e.doc.line_start(line + 1)
                } else {
                    e.doc.rope.len_chars()
                };
                e.sel = Selection::new(start, end);
            } else {
                match count {
                    2 => e.select_word_at(idx),
                    3 => {
                        e.sel = Selection::caret(idx);
                        e.select_line();
                    }
                    _ => {
                        e.sel = if shift {
                            Selection::new(e.sel.anchor, idx)
                        } else {
                            Selection::caret(idx)
                        };
                    }
                }
            }
            // Mouse placement and keyboard movement share the same caret
            // model. Reset the remembered vertical column just as move_to()
            // does, and keep the resulting caret visible immediately.
            e.preferred_col = None;
            e.scroll_into_view();
            self.drag = Some(Drag::Text);
        }
    }

    fn explorer_scroll_to(&mut self, y: u16) {
        let track = self.layout.sidebar_scrollbar;
        let total = self.explorer.entries.len();
        let page = track.height as usize;
        let max = total.saturating_sub(page);
        let row = y.saturating_sub(track.y) as usize;
        self.explorer.scroll = if track.height <= 1 {
            0
        } else {
            row.min(page - 1) * max / (page - 1)
        };
    }

    fn search_scroll_to(&mut self, y: u16) {
        let track = self.layout.search_scrollbar;
        let rows = self.search_row_count();
        let page = self.layout.search_list.height as usize;
        let max = rows.saturating_sub(page);
        let at = y.saturating_sub(track.y) as usize;
        self.search.scroll = (at * max / track.height.max(1) as usize).min(max);
    }

    fn mouse_drag(&mut self, pos: Position) {
        let l = self.layout.clone();
        match self.drag {
            Some(Drag::Text) => {
                // Auto-scroll when dragging past the edges.
                if let Some(e) = self.editor_mut() {
                    if pos.y < l.text.y {
                        e.scroll_by(-1);
                    } else if pos.y >= l.text.y + l.text.height {
                        e.scroll_by(1);
                    }
                }
                let clamped = Position::new(
                    pos.x
                        .clamp(l.text.x, l.text.x + l.text.width.saturating_sub(1)),
                    pos.y
                        .clamp(l.text.y, l.text.y + l.text.height.saturating_sub(1)),
                );
                if let Some(idx) = self.idx_at(clamped)
                    && let Some(e) = self.editor_mut()
                {
                    e.sel = Selection::new(e.sel.anchor, idx);
                    e.preferred_col = None;
                }
            }
            Some(Drag::Box) => {
                let clamped = Position::new(
                    pos.x
                        .clamp(l.text.x, l.text.x + l.text.width.saturating_sub(1)),
                    pos.y
                        .clamp(l.text.y, l.text.y + l.text.height.saturating_sub(1)),
                );
                if let Some((line, col)) = self.point_at(clamped)
                    && let Some(e) = self.editor_mut()
                    && let Some(b) = e.block
                {
                    e.box_to(b.anchor_line, b.anchor_col, line, col);
                }
            }
            Some(Drag::Scrollbar) | Some(Drag::Minimap) => {
                let area = if self.drag == Some(Drag::Scrollbar) {
                    l.scrollbar
                } else {
                    l.minimap
                };
                if let Some(e) = self.editor_mut() {
                    let total = e.doc.len_lines();
                    let rel = (pos.y.saturating_sub(area.y)) as f32 / area.height.max(1) as f32;
                    let target = (rel * total as f32) as usize;
                    let half = e.view_height / 2;
                    e.scroll_to_line(target.saturating_sub(half));
                }
            }
            Some(Drag::SearchScrollbar) => self.search_scroll_to(pos.y),
            Some(Drag::ExplorerScrollbar) => self.explorer_scroll_to(pos.y),
            Some(Drag::AgentSelection) => {
                let body = l.agent_body;
                if body.width > 2 && body.height > 0 {
                    let y = pos.y.clamp(body.y, body.y + body.height - 1);
                    let x = pos.x.clamp(
                        body.x + 1,
                        (body.x + body.width.saturating_sub(2)).max(body.x + 1),
                    );
                    let p = self.agent_body_point(Position::new(x, y));
                    if let Some(sel) = self.agent_selection.as_mut() {
                        sel.end = p;
                        self.agent_selection_text = String::new();
                    }
                }
            }
            Some(Drag::SidebarResize) => {
                self.sidebar_width = pos.x.saturating_sub(l.sidebar.x).clamp(16, 80);
            }
            None => {}
        }
    }

    /// (absolute transcript row, column) from a position inside the transcript body.
    fn agent_body_point(&self, pos: Position) -> (usize, u16) {
        let l = &self.layout;
        let row = pos.y.saturating_sub(l.agent_body.y) as usize + l.agent_rows_start;
        let row = if l.agent_rows_total == 0 {
            0
        } else {
            row.min(l.agent_rows_total.saturating_sub(1))
        };
        let max_col = l.agent_body.width.saturating_sub(2);
        let col = pos.x.saturating_sub(l.agent_body.x + 1).min(max_col);
        (row, col)
    }

    /// Toggle the agent panel between docked and full-window. Expanding hides
    /// the editor behind the panel and focuses the agent; collapsing gives the
    /// editor back.
    fn toggle_agent_expanded(&mut self) {
        if self.compact {
            // On phones the agent already fills the screen; expanding is a no-op.
            return;
        }
        self.agent_expanded = !self.agent_expanded;
        if self.agent_expanded {
            self.show_agent = true;
            self.focus = Focus::Agent;
        } else if self.focus == Focus::Agent {
            self.focus = if self.editors.is_empty() {
                Focus::Explorer
            } else {
                Focus::Editor
            };
        }
    }

    /// Copy the transcript selection to the clipboard.
    fn agent_copy_selection(&mut self) {
        let Some(sel) = self.agent_selection else {
            return;
        };
        if sel.start == sel.end {
            return;
        }
        let text = self.agent_selection_text.clone();
        if text.trim().is_empty() {
            return;
        }
        self.clipboard.set(text, false);
    }

    /// (line, display column) under a screen position; the column may lie
    /// past the end of the line (virtual space, for box selection).
    fn point_at(&self, pos: Position) -> Option<(usize, usize)> {
        let l = &self.layout;
        let e = self.editor()?;
        let raw_row = pos.y.checked_sub(l.text.y)? as usize;
        if raw_row < l.sticky_lines.len() {
            return Some((l.sticky_lines[raw_row], 0));
        }
        let row = raw_row - l.sticky_lines.len();
        let x = pos.x.saturating_sub(l.text.x) as usize + e.scroll_col;
        let hidden = self.folded_hidden_lines();
        let rows: Vec<_> = e
            .visual_rows(row + 1 + hidden.len())
            .into_iter()
            .filter(|r| !hidden.contains(&r.0))
            .collect();
        let &(line, _, seg, _) = rows.get(row).or(rows.last())?;
        Some((line, seg.dstart + x.saturating_sub(seg.indent)))
    }

    /// Document char index under a screen position in the text area.
    fn idx_at(&self, pos: Position) -> Option<usize> {
        let l = &self.layout;
        let e = self.editor()?;
        let raw_row = pos.y.checked_sub(l.text.y)? as usize;
        if raw_row < l.sticky_lines.len() {
            let line = l.sticky_lines[raw_row];
            return Some(e.doc.idx(line, 0));
        }
        let row = raw_row - l.sticky_lines.len();
        let x = pos.x.saturating_sub(l.text.x) as usize + e.scroll_col;
        let hidden = self.folded_hidden_lines();
        let rows: Vec<_> = e
            .visual_rows(row + 1 + hidden.len())
            .into_iter()
            .filter(|r| !hidden.contains(&r.0))
            .collect();
        // Below the last line: end of document.
        let Some(&(line, _, seg, last)) = rows.get(row) else {
            return Some(e.doc.rope.len_chars());
        };
        let col = e.col_at_x(line, &seg, last, x);
        Some(e.doc.idx(line, col))
    }
}

/// Recognize provider model IDs explicitly marked as free.
pub fn is_free_model(value: &str) -> bool {
    value.contains("free")
}

impl App {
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

    /// Keep animating while the agent works (spinners, elapsed time).
    pub fn agent_animating(&self) -> bool {
        self.agent.is_working() || self.automation.busy() || self.diagnostics_loading
    }

    /// An agent changed `path` on disk: show it in the editor as an undoable
    /// change with change bars, so you can review it (and Ctrl+Z it).
    pub(crate) fn agent_file_changed(&mut self, path: &Path, diffs: &[(Option<String>, String)]) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let Ok(new) = std::fs::read_to_string(&path) else {
            return; // deleted or moved: the explorer refresh at the end of the turn shows it
        };
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(e) = self
            .editors
            .iter_mut()
            .find(|e| e.doc.path.as_deref() == Some(path.as_path()))
        {
            if e.doc.is_dirty() {
                self.toast(
                    format!("{name} changed on disk; your unsaved edits were kept"),
                    ToastKind::Error,
                );
                return;
            }
            e.apply_external(&new);
        } else {
            // Rebuild what the file looked like before the agent's edit, so
            // the change bars and undo show exactly what the agent did.
            let mut before = new.clone();
            for (old, newer) in diffs.iter().rev() {
                match old {
                    None => before = String::new(),
                    Some(o) if !newer.is_empty() && before.contains(newer.as_str()) => {
                        before = before.replacen(newer.as_str(), o, 1);
                    }
                    _ => {}
                }
            }
            let mut doc = Document::from_text(&before, Some(path.clone()));
            doc.saved_text = before.replace("\r\n", "\n");
            let mut ed = Editor::new(doc);
            ed.apply_external(&new);
            self.editors.push(ed);
            if self.editors.len() == 1 {
                self.active = 0;
            }
        }
        self.toast(format!("✦ Agent edited {name}"), ToastKind::Success);
    }

    /// Send what is in the agent input box.
    pub fn agent_send(&mut self) {
        if self.agent.is_working() || self.automation.busy() {
            self.toast(
                "Wait for the current turn or stop it first",
                ToastKind::Info,
            );
            return;
        }
        let text = std::mem::take(&mut self.agent.input);
        self.agent.cursor = 0;
        if text.trim().is_empty() {
            return;
        }
        // Cursor positions in the agent input are character offsets, not
        // UTF-8 byte offsets. Keep that invariant on every error path so a
        // restored non-ASCII prompt remains editable.
        let input_chars = text.chars().count();
        if text.len() > 32 * 1024 {
            self.agent.cursor = input_chars;
            self.agent.input = text;
            self.toast("Task text exceeds 32 KiB; split the goal or reference files so descendants receive the full goal",ToastKind::Error);
            return;
        }
        self.reload_skills();
        self.agent.skill_context =
            match crate::skills::required_context(&self.skills, &self.agent.options.skills) {
                Ok(context) => context,
                Err(e) => {
                    self.agent.cursor = input_chars;
                    self.agent.input = text;
                    self.toast(format!("Cannot start agent: {e:#}"), ToastKind::Error);
                    return;
                }
            };
        // The agent reads files from disk: save your work first. If any write
        // fails, or a dirty buffer has no path, restore the prompt and stop
        // instead of starting with stale or incomplete on-disk contents.
        let (saved, errors, untitled) = self.save_dirty_documents();
        if !errors.is_empty() || untitled > 0 {
            self.agent.cursor = input_chars;
            self.agent.input = text.clone();
            let mut reasons = errors;
            if untitled > 0 {
                reasons.push(format!("{untitled} untitled buffer(s) require Save As"));
            }
            self.toast(
                format!(
                    "Cannot start agent until files are saved: {}",
                    reasons.join("; ")
                ),
                ToastKind::Error,
            );
            return;
        }
        self.setup_bridge();
        if saved > 0 {
            self.toast(
                format!("Saved {saved} file(s) so the agent sees them"),
                ToastKind::Info,
            );
        }
        let context = if self.agent.options.auto_context {
            self.agent_context()
        } else {
            Vec::new()
        };
        self.local_diagnostics = None;
        self.diagnostics_loading = false;
        self.diagnostics_rx = None;
        self.begin_automation_turn(&text, serde_json::json!({"editor_context":context}));
        self.agent.prompt(&text, context);
    }

    /// The open file (and selection) as ACP context blocks.
    fn agent_context(&self) -> Vec<serde_json::Value> {
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let Some(path) = e.doc.path.as_ref() else {
            return Vec::new();
        };
        if crate::credentials::is_private_path(path) {
            return Vec::new();
        }
        let uri = agent::file_uri(path);
        let mut blocks = vec![serde_json::json!({
            "type": "resource_link", "uri": uri, "name": e.doc.name()
        })];
        if !e.sel.is_empty() {
            let (sl, _) = e.doc.pos(e.sel.start());
            let (el, _) = e.doc.pos(e.sel.end());
            let text = e.selected_text();
            if self.agent.embedded_context {
                blocks.push(serde_json::json!({
                    "type": "resource",
                    "resource": { "uri": format!("{uri}#L{}-{}", sl + 1, el + 1), "mimeType": "text/plain", "text": text }
                }));
            } else {
                blocks.push(serde_json::json!({
                    "type": "text",
                    "text": format!("Selected lines {}-{} of {}:\n```\n{text}\n```", sl + 1, el + 1, e.doc.name())
                }));
            }
        }
        blocks
    }

    /// Short description of the context that will be attached (for the chip).
    pub fn agent_context_label(&self) -> Option<String> {
        if !self.agent.options.auto_context {
            return None;
        }
        let e = self.editor()?;
        let path = e.doc.path.as_ref()?;
        if crate::credentials::is_private_path(path) {
            return None;
        }
        let name = e.doc.name();
        if e.sel.is_empty() {
            Some(name)
        } else {
            let (sl, _) = e.doc.pos(e.sel.start());
            let (el, _) = e.doc.pos(e.sel.end());
            Some(format!("{name}:{}-{}", sl + 1, el + 1))
        }
    }

    /// Answer a permission card. `Never ask` is a standing decision for the
    /// built-in agent, so it is kept for the rest of the session (the agent
    /// enforces that itself) and saved to the user's agent settings so later
    /// sessions do not ask either.
    /// Answer a permission card (desktop buttons + TUI keys share this).
    pub fn agent_answer_permission(&mut self, entry: usize, option: Option<&str>) {
        self.answer_permission(entry, option);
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

    /// Store "never ask" in the user settings without restarting the running
    /// turn. The live agent already has the same permission for this session.
    fn persist_never_ask(&mut self) {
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

    fn agent_target(&mut self, t: AgentTarget) {
        match t {
            AgentTarget::OpenFile(p, line) => {
                self.open_file(&p);
                if let (Some(l), Some(e)) = (line, self.editor_mut()) {
                    e.goto_line(l.saturating_sub(1) as usize);
                }
                if self.compact {
                    self.show_agent = false;
                }
            }
            AgentTarget::Permission(i, opt) => self.answer_permission(i, Some(&opt)),
            AgentTarget::Retry => {
                self.local_diagnostics = None;
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
                self.agent.available = agent::detect_agents();
                if self.agent.spec.is_none() {
                    self.agent.spec = self.agent.available.first().cloned();
                }
                self.cancel_automation();
                self.agent.stop();
                self.setup_bridge();
                self.agent.start();
            }
            AgentTarget::NewChat => self.run(Command::AgentNewChat),
            AgentTarget::Close => {
                self.show_agent = false;
                self.focus = if self.editors.is_empty() {
                    Focus::Explorer
                } else {
                    Focus::Editor
                };
            }
            AgentTarget::Model => self.run(Command::AgentModel),
            AgentTarget::Diagnostics => self.run(Command::AgentDiagnostics),
            AgentTarget::DiagnosticsModel => {
                if self.agent.models.is_empty() {
                    self.run(Command::AgentSettings);
                } else {
                    self.run(Command::AgentModel);
                }
            }
            AgentTarget::OpenOnnxLog => {
                if let Some(path) = self.local_diagnostics.as_ref().map(|d| d.log_path.clone()) {
                    self.open_file(&path);
                } else {
                    self.toast(
                        "No ONNX server log file is available; check the documented paths",
                        ToastKind::Info,
                    );
                }
            }
            AgentTarget::CopyDiagnostics => {
                if let Some(report) = self
                    .local_diagnostics
                    .as_ref()
                    .map(crate::local_server::LocalOnnxDiagnostics::report_text)
                {
                    self.clipboard.set(report, false);
                    self.toast("Diagnostic report copied", ToastKind::Success);
                }
            }
            AgentTarget::DismissDiagnostics => {
                self.local_diagnostics = None;
                self.diagnostics_loading = false;
                self.diagnostics_rx = None;
            }
            AgentTarget::PickAgent => self.run(Command::AgentPick),
            AgentTarget::Settings => self.run(Command::AgentSettings),
            AgentTarget::Stop => self.run(Command::AgentStop),
            AgentTarget::CopyAll => {
                let text = self.agent_transcript_text.trim().to_string();
                if text.is_empty() {
                    self.toast("Nothing to copy", ToastKind::Info);
                } else {
                    self.clipboard.set(text, false);
                    self.toast("Transcript copied to clipboard", ToastKind::Success);
                }
            }
            AgentTarget::CopyFence(code) => {
                if code.is_empty() {
                    self.toast("Nothing to copy", ToastKind::Info);
                } else {
                    self.clipboard.set(code, false);
                    self.toast("Code block copied", ToastKind::Success);
                }
            }
            AgentTarget::CopyText(text) => {
                self.clipboard.set(text, false);
                self.toast("Copied to clipboard", ToastKind::Success);
            }
            AgentTarget::Expand => self.toggle_agent_expanded(),
            AgentTarget::Send => {
                self.focus = Focus::Agent;
                self.agent_send();
            }
            AgentTarget::Suggest(text) => {
                self.focus = Focus::Agent;
                self.agent.input = text;
                self.agent_send();
            }
        }
    }

    fn agent_key(&mut self, code: KeyCode, ctrl: bool, shift: bool, alt: bool) {
        // Esc clears a transcript selection before it stops the task.
        if code == KeyCode::Esc && self.agent_selection.is_some() {
            self.agent_selection = None;
            self.agent_selection_text = String::new();
            return;
        }
        if code == KeyCode::Esc && (self.agent.is_working() || self.automation.busy()) {
            self.run(Command::AgentStop);
            return;
        }
        // Ctrl+C copies the transcript selection (nothing to cut).
        if ctrl && !alt && code == KeyCode::Char('c') {
            self.agent_copy_selection();
            return;
        }
        // Number keys answer a pending permission request.
        if self.agent.input.is_empty()
            && let KeyCode::Char(c @ '1'..='9') = code
            && let Some(i) = self.agent.pending_permission()
        {
            let n = c as usize - '1' as usize;
            let opt = match &self.agent.entries[i] {
                agent::Entry::Permission(p) => p.options.get(n).map(|o| o.0.clone()),
                _ => None,
            };
            if let Some(o) = opt {
                self.answer_permission(i, Some(&o));
            }
            return;
        }
        let a = &mut self.agent;
        match code {
            KeyCode::Esc => {
                if a.is_working() {
                    a.cancel();
                } else if self.agent_expanded {
                    // Leave full-window mode; the panel docks again.
                    self.agent_expanded = false;
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                } else {
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                    if self.compact {
                        self.show_agent = false;
                    }
                }
            }
            KeyCode::Enter if shift || alt => {
                a.input.insert(byte_at(&a.input, a.cursor), '\n');
                a.cursor += 1;
            }
            KeyCode::Enter => self.agent_send(),
            KeyCode::Tab | KeyCode::BackTab => {
                if self.agent_expanded {
                    // Leave full-window mode and focus the editor.
                    self.agent_expanded = false;
                    self.focus = if self.editors.is_empty() {
                        Focus::Explorer
                    } else {
                        Focus::Editor
                    };
                } else if !self.editors.is_empty() {
                    self.focus = Focus::Editor;
                }
            }
            KeyCode::Backspace if ctrl || alt => {
                let before: String = a.input.chars().take(a.cursor).collect();
                let trimmed = before.trim_end();
                let cut = trimmed
                    .rfind(char::is_whitespace)
                    .map(|b| trimmed[..b + 1].chars().count())
                    .unwrap_or(0);
                let rest: String = a.input.chars().skip(a.cursor).collect();
                a.input = format!("{}{rest}", before.chars().take(cut).collect::<String>());
                a.cursor = cut;
            }
            KeyCode::Backspace => {
                if a.cursor > 0 {
                    let b = byte_at(&a.input, a.cursor - 1);
                    a.input.remove(b);
                    a.cursor -= 1;
                }
            }
            KeyCode::Delete => {
                if a.cursor < a.input.chars().count() {
                    let b = byte_at(&a.input, a.cursor);
                    a.input.remove(b);
                }
            }
            KeyCode::Left => a.cursor = a.cursor.saturating_sub(1),
            KeyCode::Right => a.cursor = (a.cursor + 1).min(a.input.chars().count()),
            KeyCode::Home => a.cursor = 0,
            KeyCode::End => a.cursor = a.input.chars().count(),
            KeyCode::Up => {
                a.scroll += 1;
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::Down => {
                a.scroll = a.scroll.saturating_sub(1);
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::PageUp => {
                a.scroll += 10;
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::PageDown => {
                a.scroll = a.scroll.saturating_sub(10);
                self.agent_selection = None;
                self.agent_selection_text = String::new();
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                a.input.insert(byte_at(&a.input, a.cursor), c);
                a.cursor += 1;
            }
            _ => {}
        }
    }
}

fn byte_at(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// UE round 4 free helpers (UE-71..UE-80).

/// All matched bracket pairs in `chars` as (open, close) char indices,
/// via a stack; mismatched closers are ignored.
fn bracket_pairs(chars: &[char]) -> Vec<(usize, usize)> {
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut pairs = Vec::new();
    for (i, c) in chars.iter().enumerate() {
        match c {
            '(' | '[' | '{' => stack.push((*c, i)),
            ')' | ']' | '}' => {
                let want = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if let Some(pos) = stack.iter().rposition(|(o, _)| *o == want) {
                    let (_, open) = stack.remove(pos);
                    pairs.push((open, i));
                }
            }
            _ => {}
        }
    }
    pairs
}

/// UE-72: percent-encode everything outside the RFC 3986 unreserved set.
fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// UE-73: percent-decode (`+` = space, form-style); `None` on a bad
/// escape or non-UTF-8 result.
fn url_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hi = char::from(*bytes.get(i + 1)?).to_digit(16)?;
                let lo = char::from(*bytes.get(i + 2)?).to_digit(16)?;
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// UE-84: natural ordering — digit runs compare by value, so
/// `file2` sorts before `file10`; text compares case-insensitively
/// with the raw string as the tiebreak.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (mut i2, mut j2) = (i, j);
            while i2 < a.len() && a[i2].is_ascii_digit() {
                i2 += 1;
            }
            while j2 < b.len() && b[j2].is_ascii_digit() {
                j2 += 1;
            }
            let na = &a[i..i2];
            let nb = &b[j..j2];
            let ta = &na[na.iter().take_while(|c| **c == b'0').count()..];
            let tb = &nb[nb.iter().take_while(|c| **c == b'0').count()..];
            match ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)) {
                Ordering::Equal => {}
                ord => return ord,
            }
            i = i2;
            j = j2;
        } else {
            match a[i].to_ascii_lowercase().cmp(&b[j].to_ascii_lowercase()) {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                ord => return ord,
            }
        }
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

/// UE-85: pad the left-hand side of each `key = value` line so the
/// `=` signs line up at the widest left side. Lines without `=` (or
/// with `==`/`<=`/`>=`/`!=` as the first operator) are left alone.
fn align_on_equals(lines: Vec<String>) -> Vec<String> {
    let split = |line: &str| -> Option<(String, String)> {
        let bytes = line.as_bytes();
        for i in 0..bytes.len() {
            if bytes[i] == b'=' {
                let prev_ok = i == 0 || !matches!(bytes[i - 1], b'=' | b'<' | b'>' | b'!');
                let next_ok = bytes.get(i + 1) != Some(&b'=');
                if prev_ok && next_ok {
                    return Some((
                        line[..i].trim_end().to_owned(),
                        line[i + 1..].trim_start().to_owned(),
                    ));
                }
                return None;
            }
        }
        None
    };
    let parts: Vec<Option<(String, String)>> = lines.iter().map(|l| split(l)).collect();
    let width = parts
        .iter()
        .filter_map(|p| p.as_ref().map(|(lhs, _)| lhs.chars().count()))
        .max()
        .unwrap_or(0);
    lines
        .into_iter()
        .zip(parts)
        .map(|(line, part)| match part {
            Some((lhs, rhs)) => {
                let pad = width - lhs.chars().count();
                if rhs.is_empty() {
                    format!("{lhs}{} =", " ".repeat(pad))
                } else {
                    format!("{lhs}{} = {rhs}", " ".repeat(pad))
                }
            }
            None => line,
        })
        .collect()
}

/// UE-96: whitespace-tolerant hex decode; `None` on odd length, a
/// non-hex digit, or a non-UTF-8 result.
fn hex_decode(text: &str) -> Option<String> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if digits.is_empty() || digits.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 2);
    for pair in digits.chunks_exact(2) {
        let hi = char::from(pair[0]).to_digit(16)?;
        let lo = char::from(pair[1]).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    String::from_utf8(out).ok()
}

/// UE-98: Fisher–Yates shuffle seeded from the clock and pid (same
/// entropy story as the UUID fallback — fine for shuffling lines).
fn shuffle_lines(mut lines: Vec<String>) -> Vec<String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut state = nanos ^ (u64::from(std::process::id()) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    if state == 0 {
        state = 0x2545_F491_4F6C_DD1D;
    }
    for i in (1..lines.len()).rev() {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let j = (state.wrapping_mul(0x2545_F491_4F6C_DD1D) % (i as u64 + 1)) as usize;
        lines.swap(i, j);
    }
    lines
}

/// UE-101/108: pad the left-hand side of each line so the separator
/// `find` locates lines up at the widest left side. `find` returns the
/// separator's byte index; lines it rejects are left alone. Width is
/// counted in chars (as UE-85), so wide glyphs can still misalign.
fn align_on_separator(
    lines: Vec<String>,
    sep: char,
    find: impl Fn(&str) -> Option<usize>,
) -> Vec<String> {
    let parts: Vec<Option<(String, String)>> = lines
        .iter()
        .map(|line| {
            find(line).map(|i| {
                (
                    line[..i].trim_end().to_owned(),
                    line[i + sep.len_utf8()..].trim_start().to_owned(),
                )
            })
        })
        .collect();
    let width = parts
        .iter()
        .filter_map(|p| p.as_ref().map(|(lhs, _)| lhs.chars().count()))
        .max()
        .unwrap_or(0);
    lines
        .into_iter()
        .zip(parts)
        .map(|(line, part)| match part {
            Some((lhs, rhs)) => {
                let pad = " ".repeat(width - lhs.chars().count());
                if rhs.is_empty() {
                    format!("{lhs}{pad}{sep}")
                } else {
                    format!("{lhs}{pad}{sep} {rhs}")
                }
            }
            None => line,
        })
        .collect()
}

/// UE-101: align on the first `:` that is not part of `::` (paths,
/// generics) or `://` (URLs). A line whose first colon is one of
/// those is still scanned for a later qualifying colon.
fn align_on_colon(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, ':', |line| {
        let bytes = line.as_bytes();
        (0..bytes.len()).find(|&i| {
            bytes[i] == b':'
                && bytes.get(i + 1) != Some(&b':')
                && (i == 0 || bytes[i - 1] != b':')
                && !(bytes.get(i + 1) == Some(&b'/') && bytes.get(i + 2) == Some(&b'/'))
        })
    })
}

/// UE-108: align on the first `,` (CSV rows, argument lists).
fn align_on_comma(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, ',', |line| line.find(','))
}

/// UE-109: sort lines (case-insensitive on the trimmed start, like
/// Sort Lines) and drop duplicates, keeping the first of each —
/// DedupeLines' key rules: trailing whitespace ignored, blank lines
/// always kept.
fn sort_lines_unique(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| l.trim_start().to_ascii_lowercase());
    let mut seen = std::collections::HashSet::new();
    lines.retain(|l| {
        let key = l.trim_end();
        key.trim().is_empty() || seen.insert(key.to_owned())
    });
    lines
}

/// UE-110: collapse each line's internal whitespace runs to one
/// space, preserving its leading indent exactly; trailing whitespace
/// goes, and an indent-only line becomes empty.
fn collapse_whitespace_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| {
            let indent_len = line.len() - line.trim_start().len();
            let (indent, rest) = line.split_at(indent_len);
            let body = rest.split_whitespace().collect::<Vec<_>>().join(" ");
            if body.is_empty() {
                String::new()
            } else {
                format!("{indent}{body}")
            }
        })
        .collect()
}

/// UE-113: whitespace-tolerant binary decode (space-separated or
/// continuous whole bytes of 0/1); `None` on a partial byte, a
/// non-binary digit, or a non-UTF-8 result.
fn binary_decode(text: &str) -> Option<String> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if digits.is_empty() || digits.len() % 8 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(digits.len() / 8);
    for byte in digits.chunks_exact(8) {
        let mut value = 0u8;
        for &bit in byte {
            value = (value << 1)
                | match bit {
                    b'0' => 0,
                    b'1' => 1,
                    _ => return None,
                };
        }
        out.push(value);
    }
    String::from_utf8(out).ok()
}

/// UE-114: ROT13 — letters rotate by 13 (its own inverse), everything
/// else passes through.
fn rot13(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'a'..='z' => char::from(b'a' + (c as u8 - b'a' + 13) % 26),
            'A'..='Z' => char::from(b'A' + (c as u8 - b'A' + 13) % 26),
            _ => c,
        })
        .collect()
}

/// UE-115: sentence case — lowercase everything, then capitalise the
/// first letter and any letter starting a sentence after `.`/`!`/`?`
/// plus whitespace (so `3.14 value` does not capitalise).
fn sentence_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cap_next = true;
    let mut after_terminator = false;
    for c in text.chars() {
        if cap_next && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            cap_next = false;
            after_terminator = false;
        } else {
            out.extend(c.to_lowercase());
            if matches!(c, '.' | '!' | '?') {
                after_terminator = true;
            } else if after_terminator && c.is_whitespace() {
                cap_next = true;
                after_terminator = false;
            } else if !c.is_whitespace() {
                after_terminator = false;
            }
        }
    }
    out
}

/// UE-116: CONSTANT_CASE — snake_case's word splitting (UE round 1),
/// uppercased.
fn constant_case(text: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower && !out.ends_with('_') {
                out.push('_');
            }
            out.extend(c.to_uppercase());
            prev_lower = c.is_lowercase() || c.is_numeric();
        } else {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            prev_lower = false;
        }
    }
    out.trim_matches('_').to_owned()
}

/// UE-120: the innermost quote pair enclosing char column `col` on
/// one line, as (open, close) char indices. Quotes pair sequentially
/// per quote character; a quote preceded by `\` is skipped (a doubled
/// backslash before a quote is not distinguished).
fn inside_quotes(line: &str, col: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let mut best: Option<(usize, usize)> = None;
    for quote in ['"', '\'', '`'] {
        let mut open: Option<usize> = None;
        for (i, &c) in chars.iter().enumerate() {
            if c != quote || (i > 0 && chars[i - 1] == '\\') {
                continue;
            }
            match open.take() {
                None => open = Some(i),
                Some(start) => {
                    let encloses = (start < col && col <= i) || col == start || col == i + 1;
                    if encloses && i > start + 1 && best.is_none_or(|(b, e)| i - start < e - b) {
                        best = Some((start, i));
                    }
                }
            }
        }
    }
    best
}

/// UE-121: align on the first `|` that is not part of `||` and has
/// non-blank text before it (so a Markdown table row's leading `|`
/// is skipped in favour of the next cell separator).
fn align_on_pipe(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, '|', |line| {
        let bytes = line.as_bytes();
        (0..bytes.len()).find(|&i| {
            bytes[i] == b'|'
                && bytes.get(i + 1) != Some(&b'|')
                && (i == 0 || bytes[i - 1] != b'|')
                && !line[..i].trim().is_empty()
        })
    })
}

/// UE-125: slugify — lowercase, alphanumeric runs kept, every other
/// run collapses to one `-`, no leading/trailing `-`. Unlike
/// kebab-case (UE-24) camelCase humps are not split.
fn slugify(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_owned()
}

/// UE-126: escape the five HTML-significant characters.
fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// UE-127: decode HTML entities. Every `&` must open a well-formed
/// `&name;` / `&#123;` / `&#x1F600;` entity from the known set below;
/// anything else is `None` so the buffer stays untouched.
fn html_unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail.find(';')?;
        let entity = &tail[..end];
        if entity.is_empty() || entity.len() > 10 {
            return None;
        }
        let decoded = if let Some(num) = entity.strip_prefix('#') {
            let value = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                num.parse::<u32>().ok()?
            };
            if value == 0 {
                return None;
            }
            char::from_u32(value)?
        } else {
            match entity {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "copy" => '\u{a9}',
                "reg" => '\u{ae}',
                "trade" => '\u{2122}',
                "hellip" => '\u{2026}',
                "mdash" => '\u{2014}',
                "ndash" => '\u{2013}',
                "lsquo" => '\u{2018}',
                "rsquo" => '\u{2019}',
                "ldquo" => '\u{201c}',
                "rdquo" => '\u{201d}',
                "laquo" => '\u{ab}',
                "raquo" => '\u{bb}',
                "times" => '\u{d7}',
                "divide" => '\u{f7}',
                "plusmn" => '\u{b1}',
                "deg" => '\u{b0}',
                "micro" => '\u{b5}',
                "para" => '\u{b6}',
                "middot" => '\u{b7}',
                "bull" => '\u{2022}',
                "euro" => '\u{20ac}',
                "pound" => '\u{a3}',
                "yen" => '\u{a5}',
                "cent" => '\u{a2}',
                "sect" => '\u{a7}',
                "dagger" => '\u{2020}',
                "permil" => '\u{2030}',
                "larr" => '\u{2190}',
                "uarr" => '\u{2191}',
                "rarr" => '\u{2192}',
                "darr" => '\u{2193}',
                "harr" => '\u{2194}',
                "minus" => '\u{2212}',
                "infin" => '\u{221e}',
                "ne" => '\u{2260}',
                "le" => '\u{2264}',
                "ge" => '\u{2265}',
                _ => return None,
            }
        };
        out.push(decoded);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// UE-131..UE-133 word splitting: non-alphanumeric separators and
/// camelCase humps (including acronym ends, `HTTPServer` ->
/// `HTTP`, `Server`) delimit words; words come back as written.
fn split_case_words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut words = Vec::new();
    let mut cur = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        let prev = cur.chars().last();
        let boundary = match prev {
            Some(p) if c.is_uppercase() && (p.is_lowercase() || p.is_numeric()) => true,
            Some(p) if c.is_uppercase() && p.is_uppercase() => {
                chars.get(i + 1).is_some_and(|n| n.is_lowercase())
            }
            _ => false,
        };
        if boundary {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// UE-131: Train-Case — each word capitalised, joined with `-`.
fn train_case(text: &str) -> String {
    split_case_words(text)
        .iter()
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(first) => {
                    first.to_uppercase().collect::<String>() + &cs.as_str().to_lowercase()
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// UE-132: dot.case — lowercase words joined with `.`.
fn dot_case(text: &str) -> String {
    split_case_words(text)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join(".")
}

/// UE-133: path/case — lowercase words joined with `/`.
fn path_case(text: &str) -> String {
    split_case_words(text)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}

/// UE-134: aLtErNaTiNg CaSe — letters alternate lower/upper,
/// starting lowercase; non-letters pass through without flipping.
fn alternating_case(text: &str) -> String {
    let mut upper = false;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphabetic() {
            if upper {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            upper = !upper;
        } else {
            out.push(c);
        }
    }
    out
}

/// UE-136: split each line on commas into trimmed lines (the
/// inverse of Join Lines, UE-06). Quoted commas are not honoured;
/// empty parts are dropped, comma-free lines pass through.
fn split_lines_on_comma(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        if line.contains(',') {
            out.extend(
                line.split(',')
                    .map(|p| p.trim().to_owned())
                    .filter(|p| !p.is_empty()),
            );
        } else {
            out.push(line);
        }
    }
    out
}

/// UE-137: flip a boolean-ish word, preserving its casing style;
/// anything else comes back unchanged (a no-op toast upstream).
fn toggle_boolean(text: &str) -> String {
    match text {
        "true" => "false",
        "false" => "true",
        "True" => "False",
        "False" => "True",
        "TRUE" => "FALSE",
        "FALSE" => "TRUE",
        "yes" => "no",
        "no" => "yes",
        "Yes" => "No",
        "No" => "Yes",
        "YES" => "NO",
        "NO" => "YES",
        "on" => "off",
        "off" => "on",
        "On" => "Off",
        "Off" => "On",
        "ON" => "OFF",
        "OFF" => "ON",
        _ => return text.to_owned(),
    }
    .to_owned()
}

/// UE-138: prefix lines with `1. `, `2. `, ... (every line,
/// blanks included, so numbering matches line position).
fn number_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| format!("{}. {l}", i + 1))
        .collect()
}

/// UE-139: Markdown blockquote toggle — prefix `> ` (bare `>` on
/// blank lines), or strip it when every non-blank line has it.
fn quote_lines_markdown(lines: Vec<String>) -> Vec<String> {
    let quoted = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.starts_with("> ") || l.as_str() == ">");
    if quoted && lines.iter().any(|l| !l.trim().is_empty()) {
        lines
            .into_iter()
            .map(|l| {
                l.strip_prefix("> ")
                    .or_else(|| l.strip_prefix('>'))
                    .unwrap_or(&l)
                    .to_owned()
            })
            .collect()
    } else {
        lines
            .into_iter()
            .map(|l| {
                if l.trim().is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {l}")
                }
            })
            .collect()
    }
}

/// UE-141: align on the first `;` (CSS/declaration lists).
fn align_on_semicolon(lines: Vec<String>) -> Vec<String> {
    align_on_separator(lines, ';', |line| line.find(';'))
}

/// UE-142: a strict JSON string literal for `text`.

/// UE-161: sort by word count ascending (stable).
fn sort_lines_by_word_count(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| l.split_whitespace().count());
    lines
}

/// UE-162: SQL string literal (single quotes doubled).
fn sql_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// UE-163: POSIX shell single-quoting (`'\''` for embedded quotes).
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// UE-172: lines as CSV fields (RFC 4180 quoting when needed).
fn csv_row(text: &str) -> String {
    text.lines()
        .map(|field| {
            if field.contains([',', '"', '\n']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                field.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// UE-167/179/180: toggle a multi-char wrap around the text.
fn wrap_str(text: &str, open: &str, close: &str) -> String {
    if text.len() >= open.len() + close.len() && text.starts_with(open) && text.ends_with(close) {
        text[open.len()..text.len() - close.len()].to_owned()
    } else {
        format!("{open}{text}{close}")
    }
}

/// UE-168: toggle `- [ ] ` checkboxes; existing `- ` items gain the
/// box, checked/unchecked boxes are stripped when all lines have one.
fn markdown_checkbox_lines(lines: Vec<String>) -> Vec<String> {
    let has_box = |l: &str| {
        let t = l.trim_start();
        t.starts_with("- [ ] ") || t.starts_with("- [x] ") || t.starts_with("- [X] ")
    };
    let all_boxed = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| has_box(l))
        && lines.iter().any(|l| !l.trim().is_empty());
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                return l;
            }
            let indent = l.len() - l.trim_start().len();
            let (head, tail) = l.split_at(indent);
            if all_boxed {
                format!("{head}{}", &tail[6..])
            } else if has_box(&l) {
                l
            } else if let Some(rest) = tail.strip_prefix("- ") {
                format!("{head}- [ ] {rest}")
            } else {
                format!("{head}- [ ] {tail}")
            }
        })
        .collect()
}

/// UE-169: URLs (http/https/www) in order, punctuation trimmed.
fn extract_urls(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|tok| {
            tok.trim_start_matches(['(', '<', '"', '\'', '['])
                .trim_end_matches([')', '>', '"', '\'', ']', '.', ',', ';', ':', '!', '?'])
        })
        .filter(|tok| {
            tok.starts_with("http://") || tok.starts_with("https://") || tok.starts_with("www.")
        })
        .map(str::to_owned)
        .collect()
}

/// UE-170: email addresses in order (shape-checked, mailto: stripped).
fn extract_emails(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|tok| {
            tok.trim_start_matches(['(', '<', '"', '\'', '['])
                .trim_end_matches([')', '>', '"', '\'', ']', '.', ',', ';', ':', '!', '?'])
                .strip_prefix("mailto:")
                .unwrap_or_else(|| {
                    tok.trim_start_matches(['(', '<', '"', '\'', '['])
                        .trim_end_matches([')', '>', '"', '\'', ']', '.', ',', ';', ':', '!', '?'])
                })
        })
        .filter(|tok| match tok.split_once('@') {
            Some((local, domain)) => {
                !local.is_empty()
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
                    && tok.matches('@').count() == 1
            }
            None => false,
        })
        .map(str::to_owned)
        .collect()
}

/// UE-173: pad lines on the left so each is centred in the widest.
fn center_lines(lines: Vec<String>) -> Vec<String> {
    let width = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    lines
        .into_iter()
        .map(|l| {
            let trimmed = l.trim();
            let pad = width.saturating_sub(trimmed.chars().count()) / 2;
            format!("{}{trimmed}", " ".repeat(pad))
        })
        .collect()
}

/// UE-174: word-wrap lines at 80 columns, indent preserved; a single
/// word longer than the width stays whole.
fn hard_wrap_lines_80(lines: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        let indent_len = line.len() - line.trim_start().len();
        let indent = &line[..indent_len];
        let mut current = String::new();
        for word in line.split_whitespace() {
            if current.is_empty() {
                current = format!("{indent}{word}");
            } else if current.chars().count() + 1 + word.chars().count() <= 80 {
                current.push(' ');
                current.push_str(word);
            } else {
                out.push(std::mem::take(&mut current));
                current = format!("{indent}{word}");
            }
        }
        out.push(if current.is_empty() { line } else { current });
    }
    out
}

/// UE-175: join consecutive non-blank lines into paragraphs (the
/// inverse of hard wrap); blank lines separate paragraphs.
fn unwrap_paragraphs(lines: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            if !para.is_empty() {
                out.push(para.join(" "));
                para.clear();
            }
            out.push(line);
        } else {
            para.push(line.trim().to_owned());
        }
    }
    if !para.is_empty() {
        out.push(para.join(" "));
    }
    out
}

/// UE-176: sort by the first number in each line; numberless lines
/// keep their relative order at the end.
fn sort_lines_by_numeric_value(mut lines: Vec<String>) -> Vec<String> {
    fn first_number(line: &str) -> Option<f64> {
        let bytes: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            if bytes[i] == '-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 1;
            }
            if i < bytes.len() && bytes[i].is_ascii_digit() {
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == '.') {
                    i += 1;
                }
                let s: String = bytes[start..i].iter().collect();
                if let Ok(v) = s.trim_end_matches('.').parse::<f64>() {
                    return Some(v);
                }
            }
            i = start + 1;
        }
        None
    }
    lines.sort_by(|a, b| match (first_number(a), first_number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    lines
}

/// UE-177: uppercase the first alphabetic char of each line.
fn capitalize_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            let mut done = false;
            l.chars()
                .map(|c| {
                    if !done && c.is_alphabetic() {
                        done = true;
                        c.to_uppercase().collect::<String>()
                    } else {
                        c.to_string()
                    }
                })
                .collect()
        })
        .collect()
}

/// UE-178: add `;` to lines lacking it, or strip it when all have it.
fn toggle_trailing_semicolon_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, ';')
}

fn toggle_trailing_char_lines(lines: Vec<String>, ch: char) -> Vec<String> {
    let all = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_end().ends_with(ch))
        && lines.iter().any(|l| !l.trim().is_empty());
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                l
            } else if all {
                l.trim_end().trim_end_matches(ch).to_owned()
            } else if l.trim_end().ends_with(ch) {
                l
            } else {
                format!("{}{ch}", l.trim_end())
            }
        })
        .collect()
}

/// UE-181: TOML basic string (escapes incl. \uXXXX for controls/DEL).
fn toml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-182: YAML single-quoted string (quotes doubled; newlines are
/// kept literal, which YAML folds to spaces on read).
fn yaml_string(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// UE-185: renumber `1.` / `2)` list items sequentially per indent
/// level; non-list lines pass through and do not reset a level.
fn renumber_ordered_list(lines: Vec<String>) -> Vec<String> {
    let mut counters: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    lines
        .into_iter()
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            let rest = &l[indent..];
            let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                return l;
            }
            let after = &rest[digits..];
            if !(after.starts_with(". ") || after.starts_with(") ")) {
                return l;
            }
            let n = counters.entry(indent).or_insert(0);
            *n += 1;
            format!("{}{}{}", &l[..indent], n, after)
        })
        .collect()
}

/// UE-186: sort by leading-indent depth (tab counts 4), stable.
fn sort_lines_by_indent(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum::<usize>()
    });
    lines
}

/// UE-187: `#rgb`/`#rgba`/`#rrggbb`/`#rrggbbaa` colours in order;
/// a longer hex run is not a colour and is skipped whole.
fn extract_hex_colors(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '#' {
            let start = i + 1;
            let mut j = start;
            while j < chars.len() && chars[j].is_ascii_hexdigit() {
                j += 1;
            }
            if matches!(j - start, 3 | 4 | 6 | 8) {
                out.push(chars[i..j].iter().collect());
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

/// UE-188: dotted-quad IPv4 addresses, each octet validated 0-255.
fn extract_ip_addresses(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let tok: String = chars[start..i].iter().collect();
            let tok = tok.trim_end_matches('.');
            let parts: Vec<&str> = tok.split('.').collect();
            if parts.len() == 4
                && parts.iter().all(|p| {
                    !p.is_empty() && p.len() <= 3 && p.parse::<u16>().is_ok_and(|v| v <= 255)
                })
            {
                out.push(tok.to_owned());
            }
        } else {
            i += 1;
        }
    }
    out
}

/// UE-192: trailing-comma toggle (UE-178's rule, comma).
fn toggle_trailing_comma_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, ',')
}

/// UE-193: cycle heading level none -> # -> ... -> ###### -> none,
/// per line, indent preserved.
fn cycle_markdown_heading_lines(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            if l.trim().is_empty() {
                return l;
            }
            let indent = l.len() - l.trim_start().len();
            let (head, rest) = l.split_at(indent);
            let hashes = rest.chars().take_while(|c| *c == '#').count();
            if hashes > 0 && hashes <= 6 && rest[hashes..].starts_with(' ') {
                if hashes == 6 {
                    format!("{head}{}", &rest[7..])
                } else {
                    format!("{head}{} {}", "#".repeat(hashes + 1), &rest[hashes + 1..])
                }
            } else {
                format!("{head}# {rest}")
            }
        })
        .collect()
}

/// UE-194: numbers (optional sign, one decimal point) in order.
fn extract_numbers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let signed = chars[i] == '-'
            && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit())
            && (i == 0 || !chars[i - 1].is_ascii_digit());
        if chars[i].is_ascii_digit() || signed {
            let start = i;
            if signed {
                i += 1;
            }
            let mut dot = false;
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && !dot)) {
                dot |= chars[i] == '.';
                i += 1;
            }
            let tok: String = chars[start..i].iter().collect();
            out.push(tok.trim_end_matches('.').to_owned());
        } else {
            i += 1;
        }
    }
    out
}

/// UE-195: escape regex metacharacters for a literal search.
fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// UE-196: undo regex escaping (`\n`/`\t`/`\r` become the control
/// chars, `\` + punctuation becomes the punctuation, anything else
/// keeps both characters).
fn regex_unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            None => out.push('\\'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(p) if p.is_ascii_punctuation() => out.push(p),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// UE-197: sort by file extension (after the last dot of the last
/// path segment, case-insensitive); extensionless lines first.
fn sort_lines_by_extension(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        let name = l.trim().rsplit(['/', '\\']).next().unwrap_or("");
        match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
            _ => String::new(),
        }
    });
    lines
}

/// UE-241: Python string literal (double-quoted; `\xXX` for other
/// control chars/DEL, non-ASCII kept as Python 3 source text).
fn python_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{07}' => out.push_str("\\a"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0b}' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-242: Rust raw string; the hash count is one more than the
/// longest run of `#` following a `"` in the text, so the closing
/// delimiter can never occur inside the literal.
fn rust_raw_string(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut hashes = 1usize;
    for (i, c) in chars.iter().enumerate() {
        if *c == '"' {
            let run = chars[i + 1..].iter().take_while(|h| **h == '#').count();
            hashes = hashes.max(run + 1);
        }
    }
    let fence = "#".repeat(hashes);
    format!("r{fence}\"{text}\"{fence}")
}

/// UE-244: canonical 8-4-4-4-12 hex UUIDs in order, case preserved;
/// a longer hex/hyphen run around a candidate rejects it.
fn extract_uuids(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let groups = [8usize, 4, 4, 4, 12];
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // `id-<uuid>` counts; a hex digit (or hex + `-`) glued to the
        // front means this is a fragment of a longer run.
        let boundary = i == 0
            || !(chars[i - 1].is_ascii_hexdigit()
                || (chars[i - 1] == '-' && i >= 2 && chars[i - 2].is_ascii_hexdigit()));
        if boundary && chars[i].is_ascii_hexdigit() {
            let mut pos = i;
            let mut ok = true;
            for (g, len) in groups.iter().enumerate() {
                if g > 0 {
                    if chars.get(pos) != Some(&'-') {
                        ok = false;
                        break;
                    }
                    pos += 1;
                }
                if pos + len > chars.len()
                    || !chars[pos..pos + len].iter().all(|c| c.is_ascii_hexdigit())
                {
                    ok = false;
                    break;
                }
                pos += len;
            }
            let tail_ok = match chars.get(pos) {
                None => true,
                Some(c) if c.is_ascii_hexdigit() => false,
                Some(c) if *c == '-' => !chars.get(pos + 1).is_some_and(|c| c.is_ascii_hexdigit()),
                Some(_) => true,
            };
            if ok && tail_ok {
                out.push(chars[i..pos].iter().collect());
                i = pos;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// UE-245: semver `X.Y.Z` (optional `v` prefix, prerelease and build
/// metadata) in order. Core components reject leading zeroes; a
/// fourth dotted component (IP address, file name) rejects the match.
fn extract_semver_versions(text: &str) -> Vec<String> {
    fn parse_at(chars: &[char], start: usize) -> Option<usize> {
        let mut pos = start;
        if chars.get(pos) == Some(&'v') {
            pos += 1;
        }
        for part in 0..3 {
            if part > 0 {
                if chars.get(pos) != Some(&'.') {
                    return None;
                }
                pos += 1;
            }
            let begin = pos;
            while chars.get(pos).is_some_and(|c| c.is_ascii_digit()) {
                pos += 1;
            }
            if pos == begin || (pos - begin > 1 && chars[begin] == '0') {
                return None;
            }
        }
        // A fourth component means this is not a version.
        if chars.get(pos) == Some(&'.')
            && chars
                .get(pos + 1)
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            return None;
        }
        for marker in ['-', '+'] {
            if chars.get(pos) == Some(&marker) {
                let mut scan = pos + 1;
                let mut valid = true;
                loop {
                    let begin = scan;
                    while chars
                        .get(scan)
                        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '-')
                    {
                        scan += 1;
                    }
                    if scan == begin {
                        valid = false;
                        break;
                    }
                    if chars.get(scan) == Some(&'.') {
                        scan += 1;
                    } else {
                        break;
                    }
                }
                if valid {
                    pos = scan;
                }
            }
        }
        if chars
            .get(pos)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            return None;
        }
        Some(pos)
    }

    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit()
            || (chars[i] == 'v' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()));
        // `release-1.2.3` counts; a letter/digit/dot glued to the
        // front means this is a fragment of something longer.
        let boundary = i == 0 || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '.');
        if starts && boundary {
            if let Some(end) = parse_at(&chars, i) {
                out.push(chars[i..end].iter().collect());
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// UE-246: sort by first-word length (chars), stable; blank lines first.
fn sort_lines_by_first_word_length(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.split_whitespace()
            .next()
            .map(|w| w.chars().count())
            .unwrap_or(0)
    });
    lines
}

/// UE-248: trailing-colon toggle (UE-178's rule, colon).
fn toggle_trailing_colon_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, ':')
}

/// UE-250: path-like tokens in order: rooted, `~/`, `./`, `../`,
/// drive-letter and UNC paths always count; a bare relative path
/// needs a file extension or at least two separators, so prose like
/// `and/or` is skipped. URLs are excluded, `file://` is unwrapped,
/// and a `:line:col` suffix is kept.
fn extract_file_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in text.split_whitespace() {
        let tok = tok.rsplit('=').next().unwrap_or(tok);
        let tok = tok
            .trim_start_matches(['(', '<', '"', '\'', '[', '{', '`'])
            .trim_end_matches([')', '>', '"', '\'', ']', '}', '`', ',', ';', '!', '?']);
        let tok = tok.strip_prefix("file://").unwrap_or(tok);
        let tok = tok.trim_end_matches(['.', ':']);
        if !(tok.contains('/') || tok.contains('\\')) || tok.contains("://") {
            continue;
        }
        if !tok.chars().all(|c| {
            c.is_alphanumeric()
                || matches!(
                    c,
                    '/' | '\\' | '.' | '_' | '-' | '~' | '@' | '+' | '%' | ':'
                )
        }) {
            continue;
        }
        let drive = tok.len() >= 3
            && tok.as_bytes()[0].is_ascii_alphabetic()
            && tok.as_bytes()[1] == b':'
            && matches!(tok.as_bytes()[2], b'/' | b'\\');
        let rooted = tok.starts_with('/')
            || tok.starts_with("~/")
            || tok.starts_with("./")
            || tok.starts_with("../")
            || tok.starts_with("\\\\")
            || drive;
        let segments: Vec<&str> = tok.split(['/', '\\']).collect();
        let inner_empty =
            segments.iter().skip(1).any(|s| s.is_empty()) && !tok.ends_with(['/', '\\']);
        if inner_empty {
            continue;
        }
        let last = segments.last().copied().unwrap_or("");
        let last = last.split(':').next().unwrap_or("");
        let has_extension = match last.rsplit_once('.') {
            Some((stem, ext)) => !stem.is_empty() && !ext.is_empty(),
            None => false,
        };
        if rooted || has_extension || segments.len() >= 3 {
            out.push(tok.to_owned());
        }
    }
    out
}

/// UE-251: C string literal (double-quoted; three-digit octal for
/// other control chars/DEL so a following digit cannot merge into
/// the escape, non-ASCII kept as source text).
fn c_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{07}' => out.push_str("\\a"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\u{0b}' => out.push_str("\\v"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:03o}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-252: Go raw string (backtick-quoted). Partial: Go raw strings
/// cannot contain a backtick and strip carriage returns, so text
/// with either falls back to an interpreted double-quoted literal.
fn go_raw_string(text: &str) -> String {
    if !text.contains('`') && !text.contains('\r') {
        return format!("`{text}`");
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-254: trailing-period toggle (UE-178's rule, period).
fn toggle_trailing_period_lines(lines: Vec<String>) -> Vec<String> {
    toggle_trailing_char_lines(lines, '.')
}

/// UE-255: `#hashtags` in order (`#` + letter/underscore + word
/// chars); a `#` glued to a word or another `#` does not start one.
fn extract_hashtags(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '#');
        if chars[i] == '#'
            && boundary
            && chars
                .get(i + 1)
                .is_some_and(|c| c.is_alphabetic() || *c == '_')
        {
            let mut pos = i + 1;
            while chars
                .get(pos)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                pos += 1;
            }
            out.push(chars[i..pos].iter().collect());
            i = pos;
        } else {
            i += 1;
        }
    }
    out
}

/// UE-256: `@mentions` in order; the `@` in an email address is
/// glued to the local part, so emails are not extracted.
fn extract_mentions(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let boundary =
            i == 0 || !(chars[i - 1].is_alphanumeric() || matches!(chars[i - 1], '@' | '.' | '_'));
        if chars[i] == '@'
            && boundary
            && chars
                .get(i + 1)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
        {
            let mut pos = i + 1;
            while chars
                .get(pos)
                .is_some_and(|c| c.is_alphanumeric() || matches!(*c, '_' | '-'))
            {
                pos += 1;
            }
            while pos > i + 1 && chars[pos - 1] == '-' {
                pos -= 1;
            }
            out.push(chars[i..pos].iter().collect());
            i = pos;
        } else {
            i += 1;
        }
    }
    out
}

/// UE-258: sort by last-word length (chars), stable; blank lines first.
fn sort_lines_by_last_word_length(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.split_whitespace()
            .last()
            .map(|w| w.chars().count())
            .unwrap_or(0)
    });
    lines
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// UE-143: `text` as an HTML blockquote; trailing newline dropped.
fn html_blockquote(text: &str) -> String {
    let body = text.trim_end_matches('\n');
    let inner = body
        .lines()
        .map(html_escape)
        .collect::<Vec<_>>()
        .join("<br>\n");
    format!("<blockquote>\n{inner}\n</blockquote>\n")
}

/// UE-146: drop HTML tags (and comments), keeping the text between
/// them. A `<` with no closing `>` is kept literally; entities are
/// left for HTML Unescape (UE-127).
fn strip_html_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(end) = tail.find("-->") {
            if tail.starts_with("<!--") {
                rest = &tail[end + 3..];
                continue;
            }
        }
        match tail.find('>') {
            Some(end) => rest = &tail[end + 1..],
            None => {
                out.push_str(tail);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// UE-147: words sorted case-insensitively, rejoined with one space
/// (the selection's own line breaks are not preserved).
fn sort_words(text: &str) -> String {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    words.sort_by_key(|w| w.to_ascii_lowercase());
    words.join(" ")
}

/// UE-148: words in reverse order, rejoined with one space.
fn reverse_words(text: &str) -> String {
    text.split_whitespace().rev().collect::<Vec<_>>().join(" ")
}

/// UE-149: first occurrence of each word kept (case-sensitive),
/// rejoined with one space.
fn dedupe_words(text: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    text.split_whitespace()
        .filter(|w| seen.insert(*w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// UE-154: Markdown list toggle — prefix `- ` on non-blank lines, or
/// strip it when every non-blank line has it (UE-139's rule).
fn markdown_list_lines(lines: Vec<String>) -> Vec<String> {
    let listed = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .all(|l| l.trim_start().starts_with("- "));
    if listed && lines.iter().any(|l| !l.trim().is_empty()) {
        lines
            .into_iter()
            .map(|l| {
                let indent = l.len() - l.trim_start().len();
                let (head, tail) = l.split_at(indent);
                match tail.strip_prefix("- ") {
                    Some(rest) => format!("{head}{rest}"),
                    None => l,
                }
            })
            .collect()
    } else {
        lines
            .into_iter()
            .map(|l| {
                if l.trim().is_empty() {
                    l
                } else {
                    format!("- {l}")
                }
            })
            .collect()
    }
}

/// UE-155: sort by each line's last word (case-insensitive), so
/// surname-style lists order by the trailing token.
fn sort_lines_by_last_word(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_by_key(|l| {
        l.split_whitespace()
            .last()
            .unwrap_or("")
            .to_ascii_lowercase()
    });
    lines
}

/// UE-156: split each line on semicolons into trimmed lines (the
/// UE-136 comma analogue; quoted semicolons are not honoured).
fn split_lines_on_semicolon(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .flat_map(|l| {
            l.split(';')
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// UE-157: escape every non-ASCII or control char as \uXXXX
/// (surrogate pairs past the BMP); printable ASCII passes through.
fn unicode_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if (' '..='~').contains(&c) {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// UE-158: decode \uXXXX escapes. Every `\u` must be well-formed and
/// surrogates must pair up, else None and the buffer is untouched.
/// Other backslashes pass through literally.
fn unicode_unescape(text: &str) -> Option<String> {
    fn hex4(chars: &[char]) -> Option<u16> {
        if chars.len() < 4 {
            return None;
        }
        let mut v: u32 = 0;
        for c in &chars[..4] {
            v = v * 16 + c.to_digit(16)?;
        }
        Some(v as u16)
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'u') {
            let unit = hex4(&chars[i + 2..])?;
            i += 6;
            if (0xD800..0xDC00).contains(&unit) {
                // High surrogate: a \uDC00..\uDFFF must follow.
                if chars.get(i) != Some(&'\\') || chars.get(i + 1) != Some(&'u') {
                    return None;
                }
                let low = hex4(&chars[i + 2..])?;
                if !(0xDC00..0xE000).contains(&low) {
                    return None;
                }
                i += 6;
                let cp = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                out.push(char::from_u32(cp)?);
            } else if (0xDC00..0xE000).contains(&unit) {
                return None; // lone low surrogate
            } else {
                out.push(char::from_u32(u32::from(unit))?);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Some(out)
}

/// UE-159: strip a leading `1. ` / `2) ` number from each line (the
/// inverse of Number Lines, UE-138; indented numbers keep indent).
fn remove_line_numbers(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            let (head, tail) = l.split_at(indent);
            let digits = tail.chars().take_while(|c| c.is_ascii_digit()).count();
            if digits == 0 {
                return l;
            }
            let rest = &tail[digits..];
            match rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                Some(rest) => format!("{head}{rest}"),
                None => l,
            }
        })
        .collect()
}

/// UE-79: unix seconds as ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`), via
/// the civil-from-days algorithm — no chrono dependency.
fn format_unix_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let tod = secs % 86_400;
    let (hh, mm, ss) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

fn utc_timestamp_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_utc(secs)
}

/// UE-80: a version-4 UUID. Entropy from `/dev/urandom` where present;
/// elsewhere a xorshift seeded from time, pid and a counter (unique,
/// not cryptographic — labelled as such in the ledger).
fn new_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| {
            use std::io::Read as _;
            f.read_exact(&mut bytes)
        })
        .is_ok();
    if !filled {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mut state = nanos
            ^ (u64::from(std::process::id()) << 32)
            ^ COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, std::sync::atomic::Ordering::Relaxed);
        if state == 0 {
            state = 0x2545_F491_4F6C_DD1D;
        }
        for chunk in bytes.chunks_mut(8) {
            // xorshift64*
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let v = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
            chunk.copy_from_slice(&v.to_le_bytes()[..chunk.len()]);
        }
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

/// The real git dir for `root` or any parent: `.git` directory, or the
/// `gitdir:` file a worktree/submodule leaves behind. Shared by the
/// branch, HEAD-hash and remote lookups so they cannot drift.
fn git_dir_for(root: &Path) -> Option<PathBuf> {
    let mut dir = Some(root);
    while let Some(d) = dir {
        let dot = d.join(".git");
        if dot.is_dir() {
            return Some(dot);
        }
        if dot.is_file()
            && let Ok(s) = std::fs::read_to_string(&dot)
            && let Some(p) = s.trim().strip_prefix("gitdir:")
        {
            let p = Path::new(p.trim());
            return Some(if p.is_absolute() {
                p.to_path_buf()
            } else {
                d.join(p)
            });
        }
        dir = d.parent();
    }
    None
}

/// UE-58: full HEAD commit hash, read straight from `.git` (loose ref,
/// packed-refs, detached HEAD, worktrees) — no git subprocess.
fn git_head_hash(root: &Path) -> Option<String> {
    let git_dir = git_dir_for(root)?;
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    let is_hash = |s: &str| s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit());
    if is_hash(head) {
        return Some(head.to_owned());
    }
    let refname = head.strip_prefix("ref:")?.trim();
    if let Ok(s) = std::fs::read_to_string(git_dir.join(refname)) {
        let s = s.trim();
        if is_hash(s) {
            return Some(s.to_owned());
        }
    }
    // Packed refs live in the common dir; for a plain repo that is the
    // git dir itself. Worktrees name it in `commondir`.
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .map(|s| {
            let p = Path::new(s.trim());
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                git_dir.join(p)
            }
        })
        .unwrap_or_else(|_| git_dir.clone());
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    for line in packed.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        if let Some((hash, name)) = line.split_once(' ')
            && name.trim() == refname
            && is_hash(hash.trim())
        {
            return Some(hash.trim().to_owned());
        }
    }
    None
}

fn git_branch(root: &Path) -> Option<String> {
    let git_dir = git_dir_for(root)?;
    let s = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let s = s.trim();
    Some(match s.strip_prefix("ref: refs/heads/") {
        Some(b) => b.to_string(),
        None => s.chars().take(8).collect(),
    })
}

/// UE-76: the `origin` remote URL (first remote when there is no
/// origin), parsed from `.git/config` — no git subprocess. Worktrees
/// keep config in the common dir.
fn git_remote_url(root: &Path) -> Option<String> {
    let git_dir = git_dir_for(root)?;
    let common = std::fs::read_to_string(git_dir.join("commondir"))
        .map(|s| {
            let p = Path::new(s.trim());
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                git_dir.join(p)
            }
        })
        .unwrap_or_else(|_| git_dir.clone());
    let config = std::fs::read_to_string(common.join("config"))
        .or_else(|_| std::fs::read_to_string(git_dir.join("config")))
        .ok()?;
    let mut section = String::new();
    let mut first: Option<String> = None;
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_owned();
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
            && section.starts_with("[remote")
        {
            let url = value.trim().to_owned();
            if section.contains("\"origin\"") {
                return Some(url);
            }
            first.get_or_insert(url);
        }
    }
    first
}

impl App {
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

    fn session_path(&self) -> PathBuf {
        crate::config::config_dir().join("session.json")
    }

    /// Crash-safe session save: write temp + rename.
    pub(crate) fn save_session(&self) {
        if !self.preferences.editor.restore_session {
            return;
        }
        let files: Vec<Value> = self
            .editors
            .iter()
            .filter_map(|e| {
                let path = e.doc.path.as_ref()?;
                let (line, col) = e.cursor();
                Some(json!({
                    "path": path.to_string_lossy(),
                    "line": line,
                    "col": col,
                    "scroll": e.scroll_line,
                }))
            })
            .collect();
        // UE-61..UE-65: bookmarks, recent files, command frecency,
        // view toggles and reduced-motion/zoom ride along in the same
        // crash-safe session file (they were session-only before).
        let bookmarks: Vec<Value> = self
            .bookmarks
            .iter()
            .take(512)
            .map(|(path, line)| json!({ "path": path.to_string_lossy(), "line": line }))
            .collect();
        let usage: serde_json::Map<String, Value> = self
            .command_usage
            .iter()
            .map(|(id, n)| (id.to_string(), json!(n)))
            .collect();
        let body = json!({
            "root": self.explorer.root.to_string_lossy(),
            "active": self.active,
            "files": files,
            "bookmarks": bookmarks,
            "recent_files": self.recent_files,
            "ai_pick_history": self.ai_pick_history.pairs(),
            "command_usage": usage,
            "view": {
                "cursor_line_highlight": self.cursor_line_highlight,
                "relative_line_numbers": self.relative_line_numbers,
                "bracket_pair_highlight": self.bracket_pair_highlight,
                "reduced_motion": self.reduced_motion,
                "zoom": self.zoom,
            },
        });
        let path = self.session_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, body.to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub(crate) fn restore_session(&mut self) {
        if !self.preferences.editor.restore_session {
            return;
        }
        let Ok(text) = std::fs::read_to_string(self.session_path()) else {
            return;
        };
        let Ok(body) = serde_json::from_str::<Value>(&text) else {
            return;
        };
        if body["root"].as_str() != Some(self.explorer.root.to_string_lossy().as_ref()) {
            return;
        }
        // UE-61..UE-65 state restores even when files were named on the
        // command line; only the open-file list is skipped then.
        if let Some(items) = body["bookmarks"].as_array() {
            self.bookmarks = items
                .iter()
                .take(512)
                .filter_map(|b| {
                    Some((
                        PathBuf::from(b["path"].as_str()?),
                        b["line"].as_u64().unwrap_or(0) as usize,
                    ))
                })
                .collect();
        }
        if let Some(items) = body["recent_files"].as_array() {
            // Files opened this launch stay first; saved recents follow.
            let mut merged = self.recent_files.clone();
            for item in items.iter().filter_map(Value::as_str) {
                if !merged.iter().any(|f| f == item) {
                    merged.push(item.to_owned());
                }
            }
            merged.truncate(20);
            self.recent_files = merged;
        }
        if let Some(usage) = body["command_usage"].as_object() {
            for (id, n) in usage {
                // Keys must be the registry's &'static str ids; unknown
                // ids (removed commands) are dropped, never leaked.
                if let Some(cmd) = crate::core::registry::ALL_COMMANDS
                    .iter()
                    .find(|c| crate::core::registry::command_id(**c) == id.as_str())
                {
                    self.command_usage.insert(
                        crate::core::registry::command_id(*cmd),
                        n.as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
                    );
                }
            }
        }
        if let Some(items) = body["ai_pick_history"].as_array() {
            self.ai_pick_history =
                crate::core::ai_menu::PickHistory::from_pairs(items.iter().filter_map(|it| {
                    Some((
                        it[0].as_str()?.to_string(),
                        it[1].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32,
                    ))
                }));
        }
        let view = &body["view"];
        if let Some(v) = view["cursor_line_highlight"].as_bool() {
            self.cursor_line_highlight = v;
        }
        if let Some(v) = view["relative_line_numbers"].as_bool() {
            self.relative_line_numbers = v;
        }
        if let Some(v) = view["bracket_pair_highlight"].as_bool() {
            self.bracket_pair_highlight = v;
        }
        if let Some(v) = view["reduced_motion"].as_bool() {
            self.reduced_motion = v;
        }
        if let Some(v) = view["zoom"].as_f64() {
            self.zoom = (v as f32).clamp(0.5, 2.5);
        }
        if !self.editors.is_empty() {
            return;
        }
        let Some(files) = body["files"].as_array() else {
            return;
        };
        for file in files.iter().take(32) {
            let Some(path) = file["path"].as_str() else {
                continue;
            };
            let path = PathBuf::from(path);
            if !path.exists() {
                continue;
            }
            self.open_file(&path);
            if let Some(e) = self.editor_mut() {
                let line = file["line"].as_u64().unwrap_or(0) as usize;
                let col = file["col"].as_u64().unwrap_or(0) as usize;
                let at = e
                    .doc
                    .idx(line.min(e.doc.len_lines().saturating_sub(1)), col);
                e.sel = Selection::caret(at);
                e.scroll_line = file["scroll"].as_u64().unwrap_or(0) as usize;
            }
        }
        if let Some(active) = body["active"].as_u64()
            && !self.editors.is_empty()
        {
            self.active = (active as usize).min(self.editors.len() - 1);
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

fn dir_size(path: &Path, depth: usize) -> u64 {
    if depth == 0 {
        return 0;
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta.len(),
        Ok(_) => std::fs::read_dir(path)
            .map(|read| read.flatten().map(|e| dir_size(&e.path(), depth - 1)).sum())
            .unwrap_or(0),
        Err(_) => 0,
    }
}

/// Human error text: what happened, without raw debug/serde dumps.
pub fn human_error(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let first = text.lines().next().unwrap_or("Something went wrong");
    if first.len() > 180 {
        format!(
            "{}…",
            &first[..first
                .char_indices()
                .nth(180)
                .map(|(i, _)| i)
                .unwrap_or(first.len())]
        )
    } else {
        first.to_string()
    }
}

#[cfg(test)]
mod ue_tests {
    use super::*;

    fn app_with(text: &str) -> App {
        let root = std::env::temp_dir().join("termed-ue-tests");
        let _ = std::fs::create_dir_all(&root);
        let mut app = App::new(root, Vec::new(), "Visual Studio Dark", false);
        app.editors
            .push(Editor::new(Document::from_text(text, None)));
        app.active = app.editors.len() - 1;
        app
    }

    fn text(app: &App) -> String {
        app.editor().unwrap().doc.rope.to_string()
    }

    #[test]
    fn zen_toggles_and_restores_panels() {
        let mut app = app_with("x");
        app.show_sidebar = true;
        app.run(Command::ToggleZenMode);
        assert!(!app.show_sidebar);
        app.run(Command::ToggleZenMode);
        assert!(app.show_sidebar);
    }

    #[test]
    fn close_saved_keeps_dirty_and_pinned() {
        let mut app = app_with("clean");
        app.run(Command::TogglePinTab);
        app.editors
            .push(Editor::new(Document::from_text("dirty", None)));
        app.editors[1].doc.mark_modified();
        app.active = 1;
        app.run(Command::CloseSavedEditors);
        // Pinned clean tab and dirty tab both survive.
        assert_eq!(app.editors.len(), 2);
    }

    #[test]
    fn ue2_number_transpose_and_case() {
        let mut app = app_with("count = 009\nab");
        app.editors[0].sel = Selection::caret(9);
        app.run(Command::IncrementNumber);
        assert!(app.editor().unwrap().doc.rope.to_string().contains("010"));
        app.run(Command::DecrementNumber);
        assert!(app.editor().unwrap().doc.rope.to_string().contains("009"));
        app.editors[0].sel = Selection::caret(13);
        app.run(Command::TransposeCharacters);
        assert!(app.editor().unwrap().doc.rope.to_string().ends_with("ba"));
        app.editors[0].sel = Selection::new(0, 5);
        app.run(Command::TitleCaseSelection);
        assert!(
            app.editor()
                .unwrap()
                .doc
                .rope
                .to_string()
                .starts_with("Count")
        );
    }

    #[test]
    fn ue2_shrink_and_clear_bookmarks() {
        let mut app = app_with("one two\nthree");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::ExpandSelection);
        assert_eq!(app.editor().unwrap().selected_text(), "one");
        app.run(Command::ShrinkSelection);
        assert!(app.editor().unwrap().sel.is_empty());
        app.bookmarks.push((PathBuf::from("x.rs"), 0));
        app.run(Command::ClearAllBookmarks);
        assert!(app.bookmarks.is_empty());
    }

    #[test]
    fn ue3_delete_to_edges_and_transpose_lines() {
        let mut app = app_with("hello world\nsecond\nthird");
        app.editors[0].sel = Selection::caret(5);
        app.run(Command::DeleteToLineEnd);
        assert_eq!(text(&app), "hello\nsecond\nthird");
        app.editors[0].sel = Selection::caret(3);
        app.run(Command::DeleteToLineStart);
        assert_eq!(text(&app), "lo\nsecond\nthird");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::TransposeLines);
        assert_eq!(text(&app), "second\nlo\nthird");
    }

    #[test]
    fn ue3_paragraph_navigation() {
        let mut app = app_with("one\ntwo\n\nthree\n\nfour");
        app.editors[0].sel = Selection::caret(0);
        app.run(Command::NextParagraph);
        assert_eq!(app.editor().unwrap().cursor().0, 3);
        app.run(Command::NextParagraph);
        assert_eq!(app.editor().unwrap().cursor().0, 5);
        app.run(Command::PrevParagraph);
        assert_eq!(app.editor().unwrap().cursor().0, 3);
    }

    #[test]
    fn ue3_json_and_base64_and_quotes() {
        let mut app = app_with("{\"a\":1}");
        app.run(Command::FormatJsonSelection);
        assert!(text(&app).contains("\"a\": 1"));
        app.editors[0].sel = Selection::new(0, text(&app).chars().count());
        app.run(Command::MinifyJsonSelection);
        assert_eq!(text(&app), "{\"a\":1}");
        let mut app = app_with("hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "aGVsbG8=");
        app.editors[0].sel = Selection::new(0, 8);
        assert_eq!(text(&app), "hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "\"hello\"");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "hello");
    }

    #[test]
    fn ue3_move_tab_and_close_all_keeps_pinned() {
        let mut app = app_with("one");
        app.editors
            .push(Editor::new(Document::from_text("two", None)));
        app.active = 0;
        app.run(Command::MoveTabRight);
        assert_eq!(app.active, 1);
        assert_eq!(text(&app), "one");
        app.run(Command::TogglePinTab);
        app.run(Command::CloseAllEditors);
        // The unpinned clean tab closes; the pinned one survives.
        assert_eq!(app.editors.len(), 1);
        assert_eq!(text(&app), "one");
    }

    #[test]
    fn ue3_send_selection_to_agent_input() {
        let mut app = app_with("let x = 1;\nlet y = 2;");
        app.editors[0].sel = Selection::new(0, 10);
        app.run(Command::SendSelectionToAgent);
        assert!(app.agent.input.contains("let x = 1;"));
        assert!(app.show_agent);
    }

    #[test]
    fn ue4_url_wrap_and_insert() {
        let mut app = app_with("a b&c");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "a%20b%26c");
        app.editors[0].sel = Selection::new(0, 9);
        assert_eq!(text(&app), "a b&c");
        // Invalid percent escape leaves the buffer untouched.
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "(a b&c)");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "a b&c");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "[a b&c]");
        assert_eq!(url_decode("%zz"), None);
        assert_eq!(url_decode("a+b").as_deref(), Some("a b"));
    }

    #[test]
    fn ue4_select_paragraph_and_inside_brackets() {
        let mut app = app_with("one\ntwo\n\nfn f(x) { g(y) }");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::SelectParagraph);
        assert_eq!(app.editor().unwrap().selected_text(), "one\ntwo");
        let pos = text(&app).find('y').unwrap();
        app.editors[0].sel = Selection::caret(pos);
        app.run(Command::SelectInsideBrackets);
        assert_eq!(app.editor().unwrap().selected_text(), "y");
        let pos = text(&app).find('x').unwrap();
        app.editors[0].sel = Selection::caret(pos);
        app.run(Command::SelectInsideBrackets);
        assert_eq!(app.editor().unwrap().selected_text(), "x");
    }

    #[test]
    fn ue4_timestamp_uuid_and_clear_recents() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_767_225_600), "2026-01-01T00:00:00Z");
        let uuid = new_uuid_v4();
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.as_bytes()[14], b'4');
        assert!(matches!(uuid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        let mut app = app_with("x");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::InsertUuid);
        assert_eq!(text(&app).chars().count(), 37);
        app.recent_files = vec!["a.rs".into(), "b.rs".into()];
        app.run(Command::ClearRecentFiles);
        assert!(app.recent_files.is_empty());
    }

    #[test]
    fn ue4_git_remote_parses_config() {
        let root = std::env::temp_dir().join("termed-ue4-git-remote");
        let git = root.join(".git");
        let _ = std::fs::create_dir_all(&git);
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            git.join("config"),
            "[remote \"upstream\"]\n\turl = https://example.com/up.git\n[remote \"origin\"]\n\turl = https://example.com/origin.git\n",
        )
        .unwrap();
        assert_eq!(
            git_remote_url(&root).as_deref(),
            Some("https://example.com/origin.git")
        );
        assert_eq!(git_branch(&root).as_deref(), Some("main"));
    }

    #[test]
    fn ue4_goto_change_wraps() {
        let mut app = app_with("a\nb\nc");
        app.editors[0].doc.saved_text = "a\nB\nc".to_owned();
        app.editors[0].sel = Selection::caret(0);
        app.run(Command::NextChange);
        assert_eq!(app.editor().unwrap().cursor().0, 1);
        app.run(Command::PrevChange);
        assert_eq!(app.editor().unwrap().cursor().0, 1);
    }

    #[test]
    fn ue5_wrap_variants_and_reverse() {
        let mut app = app_with("hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "`hello`");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "{hello}");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "'{hello}'");
        app.editors[0].sel = Selection::new(0, 9);
        assert_eq!(text(&app), "}'olleh{'");
    }

    #[test]
    fn ue5_natural_sort_align_and_hex() {
        assert_eq!(natural_cmp("file2", "file10"), std::cmp::Ordering::Less);
        assert_eq!(natural_cmp("a01b", "a1c"), std::cmp::Ordering::Less);
        let aligned = align_on_equals(vec![
            "x = 1".to_owned(),
            "longer_name = 2".to_owned(),
            "if a == b".to_owned(),
        ]);
        assert_eq!(aligned[0], "x           = 1");
        assert_eq!(aligned[1], "longer_name = 2");
        assert_eq!(aligned[2], "if a == b");
        let mut app = app_with("hi");
        app.editors[0].sel = Selection::new(0, 2);
        assert_eq!(text(&app), "6869");
        app.editors[0].sel = Selection::new(0, 4);
        assert_eq!(text(&app), "hi");
        assert_eq!(hex_decode("zz"), None);
        assert_eq!(hex_decode("686"), None);
        assert_eq!(hex_decode("68 69").as_deref(), Some("hi"));
    }

    #[test]
    fn ue5_copy_cut_line_select_word_shuffle() {
        let mut app = app_with("one\ntwo\nthree");
        app.editors[0].sel = Selection::caret(5);
        app.run(Command::CopyCurrentLine);
        assert_eq!(app.clipboard.get(), "two\n");
        assert!(app.clipboard.whole_line);
        app.run(Command::CutCurrentLine);
        assert_eq!(text(&app), "one\nthree");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::SelectWord);
        assert_eq!(app.editor().unwrap().selected_text(), "one");
        let mut lines: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let shuffled = shuffle_lines(lines.clone());
        lines.sort();
        let mut sorted = shuffled;
        sorted.sort();
        assert_eq!(lines, sorted);
    }

    #[test]
    fn ue6_align_colon_comma_and_line_ops() {
        let aligned = align_on_colon(vec![
            "a: 1".to_owned(),
            "longer: 2".to_owned(),
            "std::io::Read".to_owned(),
            "url: https://example.com".to_owned(),
        ]);
        assert_eq!(aligned[0], "a     : 1");
        assert_eq!(aligned[1], "longer: 2");
        assert_eq!(aligned[2], "std::io::Read");
        assert_eq!(aligned[3], "url   : https://example.com");
        let aligned = align_on_comma(vec!["a, 1".to_owned(), "longer, 2".to_owned()]);
        assert_eq!(aligned[0], "a     , 1");
        assert_eq!(aligned[1], "longer, 2");
        assert_eq!(
            sort_lines_unique(vec![
                "b".to_owned(),
                "A".to_owned(),
                "b ".to_owned(),
                "".to_owned(),
                "".to_owned(),
            ]),
            vec!["".to_owned(), "".to_owned(), "A".to_owned(), "b".to_owned()]
        );
        assert_eq!(
            collapse_whitespace_lines(vec!["  a   b\tc  ".to_owned(), "   ".to_owned(),]),
            vec!["  a b c".to_owned(), String::new()]
        );
        let mut app = app_with("a\nccc\nbb");
        assert_eq!(text(&app), "ccc\nbb\na");
    }

    #[test]
    fn ue6_rot13_sentence_constant_and_binary() {
        assert_eq!(rot13("Hello, World!"), "Uryyb, Jbeyq!");
        assert_eq!(rot13(&rot13("Hello")), "Hello");
        assert_eq!(
            sentence_case("HELLO WORLD. HOW ARE YOU? PI IS 3.14 OK"),
            "Hello world. How are you? Pi is 3.14 ok"
        );
        assert_eq!(constant_case("helloWorld-x y"), "HELLO_WORLD_X_Y");
        assert_eq!(binary_decode("01101000 01101001").as_deref(), Some("hi"));
        assert_eq!(binary_decode("0110100001101001").as_deref(), Some("hi"));
        assert_eq!(binary_decode("0110100"), None);
        assert_eq!(binary_decode("01101002"), None);
        let mut app = app_with("hi");
        app.editors[0].sel = Selection::new(0, 2);
        assert_eq!(text(&app), "01101000 01101001");
        app.editors[0].sel = Selection::new(0, text(&app).chars().count());
        assert_eq!(text(&app), "hi");
        // Invalid binary leaves the buffer untouched.
        let mut app = app_with("102");
        app.editors[0].sel = Selection::new(0, 3);
        assert_eq!(text(&app), "102");
        let mut app = app_with("hello");
        app.editors[0].sel = Selection::caret(1);
        assert_eq!(text(&app), "uryyb");
    }

    #[test]
    fn ue6_copy_reference_dir_stem_count_and_quotes() {
        let mut app = app_with("one two\nthree");
        let path = std::env::temp_dir()
            .join("termed-ue-tests")
            .join("src")
            .join("main.rs");
        app.editors[0].doc.path = Some(path.clone());
        app.editors[0].sel = Selection::caret(5);
        assert_eq!(app.clipboard.get(), "src/main.rs:1:6");
        assert_eq!(
            app.clipboard.get(),
            path.parent().unwrap().to_string_lossy()
        );
        assert_eq!(app.clipboard.get(), "main");
        app.editors[0].sel = Selection::new(0, 13);
        assert_eq!(
            app.toasts.last().unwrap().text,
            "Selection: 2 line(s) \u{b7} 3 word(s) \u{b7} 13 char(s)"
        );
        app.editors[0].sel = Selection::caret(0);
        assert!(app.toasts.last().unwrap().text.starts_with("Document:"));
        let mut app = app_with("let s = \"hi there\";");
        let pos = text(&app).find("there").unwrap();
        app.editors[0].sel = Selection::caret(pos);
        app.run(Command::SelectInsideQuotes);
        assert_eq!(app.editor().unwrap().selected_text(), "hi there");
        assert_eq!(inside_quotes("a 'b' c", 0), None);
        let mut app = app_with("x");
        app.editors[0].sel = Selection::caret(1);
        let inserted = &text(&app)[1..];
        assert_eq!(inserted.len(), 8);
        assert_eq!(&inserted[2..3], ":");
        assert_eq!(&inserted[5..6], ":");
    }

    #[test]
    fn ue6_intellisense_and_ghost_toggles_flip() {
        let mut app = app_with("x");
        let before = (
            app.preferences.intellisense.completion_auto_trigger,
            app.preferences.intellisense.diagnostics,
            app.preferences.intellisense.completion_snippets,
            app.preferences.ludicrous.ghost_completions,
        );
        app.run(Command::ToggleCompletionAutoTrigger);
        app.run(Command::ToggleDiagnostics);
        app.run(Command::ToggleCompletionSnippets);
        app.run(Command::ToggleGhostCompletions);
        assert_eq!(
            app.preferences.intellisense.completion_auto_trigger,
            !before.0
        );
        assert_eq!(app.preferences.intellisense.diagnostics, !before.1);
        assert_eq!(app.preferences.intellisense.completion_snippets, !before.2);
        assert_eq!(app.preferences.ludicrous.ghost_completions, !before.3);
    }

    #[test]
    fn ue7_align_pipe_slug_html_and_cases() {
        let aligned = align_on_pipe(vec![
            "a | 1".to_owned(),
            "longer | 2".to_owned(),
            "| cell | x |".to_owned(),
            "a || b".to_owned(),
        ]);
        assert_eq!(aligned[0], "a      | 1");
        assert_eq!(aligned[1], "longer | 2");
        assert_eq!(aligned[2], "| cell | x |");
        assert_eq!(aligned[3], "a || b");
        assert_eq!(slugify("Hello, World! 2026"), "hello-world-2026");
        assert_eq!(slugify("--Already--Slugged--"), "already-slugged");
        assert_eq!(
            html_escape("<a href=\"x\">&'</a>"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;"
        );
        assert_eq!(
            html_unescape("&lt;b&gt; &amp; &#65;&#x42; &copy;").as_deref(),
            Some("<b> & AB \u{a9}")
        );
        assert_eq!(html_unescape("&bogus;"), None);
        assert_eq!(html_unescape("a & b"), None);
        assert_eq!(html_unescape("&#0;"), None);
        assert_eq!(train_case("helloWorld-x y"), "Hello-World-X-Y");
        assert_eq!(dot_case("helloWorld-x"), "hello.world.x");
        assert_eq!(path_case("HTTPServer config"), "http/server/config");
        assert_eq!(alternating_case("hello world"), "hElLo WoRlD");
        // Invalid entities leave the buffer untouched.
        let mut app = app_with("&bogus;");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "&bogus;");
        let mut app = app_with("Hello World");
        app.editors[0].sel = Selection::new(0, 11);
        assert_eq!(text(&app), "hello-world");
    }

    #[test]
    fn ue7_line_ops_sort_trim_split_number_quote_toggle() {
        let mut app = app_with("banana\nApple\napple\nBanana");
        assert_eq!(text(&app), "Apple\nBanana\napple\nbanana");
        let mut app = app_with("  a  \n\tb\t");
        assert_eq!(text(&app), "a\nb");
        assert_eq!(
            split_lines_on_comma(vec!["a, b ,c".to_owned(), "plain".to_owned()]),
            vec![
                "a".to_owned(),
                "b".to_owned(),
                "c".to_owned(),
                "plain".to_owned()
            ]
        );
        assert_eq!(
            number_lines(vec!["x".to_owned(), String::new(), "y".to_owned()]),
            vec!["1. x".to_owned(), "2. ".to_owned(), "3. y".to_owned()]
        );
        let quoted = quote_lines_markdown(vec!["a".to_owned(), String::new(), "b".to_owned()]);
        assert_eq!(
            quoted,
            vec!["> a".to_owned(), ">".to_owned(), "> b".to_owned()]
        );
        assert_eq!(
            quote_lines_markdown(quoted),
            vec!["a".to_owned(), String::new(), "b".to_owned()]
        );
        assert_eq!(toggle_boolean("true"), "false");
        assert_eq!(toggle_boolean("False"), "True");
        assert_eq!(toggle_boolean("ON"), "OFF");
        assert_eq!(toggle_boolean("maybe"), "maybe");
        let mut app = app_with("let ok = true;");
        app.editors[0].sel = Selection::caret(10);
        app.run(Command::ToggleBoolean);
        assert_eq!(text(&app), "let ok = false;");
    }

    #[test]
    fn ue7_copy_markdown_quoted_insert_and_toggles() {
        let mut app = app_with("let s = \"hi\";\nsecond");
        let path = std::env::temp_dir()
            .join("termed-ue-tests")
            .join("src")
            .join("main.rs");
        app.editors[0].doc.path = Some(path);
        app.editors[0].sel = Selection::new(0, 13);
        assert_eq!(app.clipboard.get(), "```rust\nlet s = \"hi\";\n```\n");
        assert_eq!(app.clipboard.get(), "\"let s = \\\"hi\\\";\"");
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("main.rslet s"));
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("src/main.rsmain.rslet s"));
        let before = (
            app.preferences.intellisense.enabled,
            app.preferences.intellisense.cargo_completion,
        );
        app.run(Command::ToggleIntellisense);
        app.run(Command::ToggleCargoCompletion);
        assert_eq!(app.preferences.intellisense.enabled, !before.0);
        assert_eq!(app.preferences.intellisense.cargo_completion, !before.1);
    }

    #[test]
    fn ue_round_8_transforms() {
        // UE-141/154/155/156/159 line transforms.
        let mut app = app_with("color: red; x\nbackground: blue; y");
        assert_eq!(text(&app), "color: red      ; x\nbackground: blue ; y");
        let mut app = app_with("one\n\ntwo");
        assert_eq!(text(&app), "- one\n\n- two");
        assert_eq!(text(&app), "one\n\ntwo");
        let mut app = app_with("Ada Lovelace\nAlan Turing\nGrace Hopper");
        assert_eq!(text(&app), "Grace Hopper\nAda Lovelace\nAlan Turing");
        let mut app = app_with("a; b;; c");
        assert_eq!(text(&app), "a\nb\nc");
        let mut app = app_with("1. one\n2) two\n  3. three\nplain");
        assert_eq!(text(&app), "one\ntwo\n  three\nplain");

        // UE-146..149/153/157/158 selection transforms.
        let mut app = app_with("<p>Hello <b>wide</b> world</p><!-- note -->");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello wide world");
        let mut app = app_with("pear apple Pear banana apple");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "apple apple banana pear Pear");
        assert_eq!(text(&app), "Pear pear banana apple apple");
        assert_eq!(text(&app), "Pear pear banana apple");
        let mut app = app_with("div");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<div>");
        assert_eq!(text(&app), "div");
        let mut app = app_with("caf\u{e9} \u{1f600}");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), r"caf\u00e9 \ud83d\ude00");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "caf\u{e9} \u{1f600}");

        // UE-142/143 copy-as, UE-144/145/160 insert, UE-150..152 toggles.
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("say \"hi\"\n<bye>");
        app.editors[0].doc.path = Some(root.join("src").join("main.rs"));
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), r#""say \"hi\"\n<bye>""#);
        assert_eq!(
            app.clipboard.get(),
            "<blockquote>\nsay &quot;hi&quot;<br>\n&lt;bye&gt;\n</blockquote>\n"
        );
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("mainsay"));
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).contains("main.rsmainsay"));
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("src/main.rs:1:1"));
        let before = (
            app.preferences.intellisense.rust_proc_macro,
            app.preferences.intellisense.rust_autoimport,
            app.preferences.intellisense.rust_postfix,
        );
        app.run(Command::ToggleRustProcMacro);
        app.run(Command::ToggleRustAutoImport);
        app.run(Command::ToggleRustPostfix);
        assert_eq!(app.preferences.intellisense.rust_proc_macro, !before.0);
        assert_eq!(app.preferences.intellisense.rust_autoimport, !before.1);
        assert_eq!(app.preferences.intellisense.rust_postfix, !before.2);
    }

    #[test]
    fn ue_round_9_transforms() {
        // UE-161/168/173/175/176/177/178 line transforms.
        let mut app = app_with("three word line\none\ntwo words");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "one\ntwo words\nthree word line");
        let mut app = app_with("- milk\n- eggs");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "- [ ] milk\n- [ ] eggs");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "milk\neggs");
        let mut app = app_with("wrapped line one\ncontinues here\n\nnext para");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "wrapped line one continues here\n\nnext para");
        let mut app = app_with("item 10\nitem 2\nnone");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "item 2\nitem 10\nnone");
        let mut app = app_with("hello\n- world");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello\n- World");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello;\n- World;");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello\n- World");
        let mut app = app_with("a\nlonger line");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "     a\nlonger line");

        // UE-167/179/180 multi-char wraps toggle.
        let mut app = app_with("note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "/* note */");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "**note**");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "~~**note**~~");

        // UE-162/163/172 copy-as, UE-169/170 extract, UE-164/165/166.
        let mut app = app_with("it's");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "'it''s'");
        assert_eq!(app.clipboard.get(), r"'it'\''s'");
        let mut app = app_with("a,b\nplain");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "\"a,b\",plain");
        let mut app = app_with("see https://example.com/x, or www.test.org and a@b.co!");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "https://example.com/x\nwww.test.org");
        let mut app = app_with("mail a@b.co or mailto:c@d.org, not x@y");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a@b.co\nc@d.org");
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("x");
        app.editors[0].doc.path = Some(root.join("src").join("main.rs"));
        assert!(text(&app).contains("srcx") || text(&app).contains("src\\x"));
        let before = app.preferences.intellisense.rust_all_features;
        app.run(Command::ToggleRustAllFeatures);
        assert_eq!(app.preferences.intellisense.rust_all_features, !before);
        app.preferences.intellisense.rust_check = "clippy".into();
        app.run(Command::CycleRustCheck);
        assert_eq!(app.preferences.intellisense.rust_check, "check");
        app.run(Command::CycleRustCheck);
        assert_eq!(app.preferences.intellisense.rust_check, "none");
    }

    #[test]
    fn ue_round_10_transforms() {
        // UE-185/186/192/193/197 line transforms.
        let mut app = app_with("3. a\n7. b\n  9) sub\nplain");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "1. a\n2. b\n  1) sub\nplain");
        let mut app = app_with("    deep\ntop\n  mid");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "top\n  mid\n    deep");
        let mut app = app_with("a\nb,");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a,\nb,");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a\nb");
        let mut app = app_with("title\n###### deep");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "# title\ndeep");
        let mut app = app_with("b.rs\na.md\nREADME\nc.RS");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "README\na.md\nb.rs\nc.RS");
        let mut app = app_with("AbC\nDeF");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "abc\ndef");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "ABC\nDEF");

        // UE-184/189/190 wraps toggle.
        let mut app = app_with("note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<!-- note -->");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "*note*");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<u>*note*</u>");

        // UE-181/182 copy-as, UE-187/188/194 extract, UE-195/196.
        let mut app = app_with("it's \"x\"");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), r#""it's \"x\"""#);
        assert_eq!(app.clipboard.get(), "'it''s \"x\"'");
        let mut app =
            app_with("bg #fff fg #12ab34 bad #12345 ip 10.0.0.1 no 999.1.1.1 n -3.5 and 42");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "#fff\n#12ab34");
        let mut app = app_with("a 10.0.0.1 b 999.1.1.1 c 192.168.1.254.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "10.0.0.1\n192.168.1.254");
        let mut app = app_with("x -3.5 y 42 z 1.2.3");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "-3.5\n42\n1.2\n3");
        let mut app = app_with("a.b (c)");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), r"a\.b \(c\)");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a.b (c)");

        // UE-183/191 extension, UE-198 timestamp shape.
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("x");
        app.editors[0].doc.path = Some(root.join("main.rs"));
        assert_eq!(app.clipboard.get(), ".rs");
        assert!(text(&app).contains(".rs"));
        let mut app = app_with("x");
        assert!(
            text(&app)
                .trim_end_matches('x')
                .chars()
                .all(|c| c.is_ascii_digit())
        );
        assert!(text(&app).len() > 10);
    }

    #[test]
    fn ue_round_11_invented_ai_menus() {
        // UE-202/203/212: context-shaped entries from live editor state.
        let mut app = app_with("fn parse_header() { value.unwrap() }");
        app.editor_mut().unwrap().sel = Selection::caret(4);
        let entries = app.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
        assert!(!entries.is_empty());
        assert!(entries.iter().all(|e| e.title.starts_with("✦ AI: ")));
        assert!(
            entries.iter().any(|e| e.title.contains("`parse_header`")),
            "{entries:?}"
        );

        // UE-218: dedicated AI menu palette.
        app.run(Command::OpenAiMenu);
        let palette = app.palette.as_ref().expect("ai menu open");
        assert_eq!(palette.mode, PaletteMode::AiMenu);
        assert_eq!(palette.items.len(), palette.ai_entries.len());
        app.palette = None;

        // UE-204: command palette leads with invented entries.
        app.open_palette(PaletteMode::Commands);
        let palette = app.palette.as_ref().expect("palette open");
        assert!(palette.items[0].starts_with("✦ AI: "));
        assert_eq!(palette.ai_rows[0], Some(0));
        app.palette = None;

        // UE-205: editor context menu carries an invented section.
        app.open_context_menu();
        let palette = app.palette.as_ref().expect("context menu open");
        assert!(palette.items.iter().any(|item| item.starts_with("✦ AI: ")));
        app.palette = None;

        // UE-207: disabling invented menus empties every surface.
        app.preferences.editor.ai_menus = false;
        assert!(
            app.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor)
                .is_empty()
        );
        app.preferences.editor.ai_menus = true;

        // UE-219: secret-bearing files get no invented entries.
        let root = std::env::temp_dir().join("termed-ue-tests");
        assert!(
            app.ai_entries_for_file(
                &root.join(".env"),
                crate::core::ai_menu::MenuOrigin::Explorer,
            )
            .is_empty()
        );
        assert!(
            !app.ai_entries_for_file(
                &root.join("main.rs"),
                crate::core::ai_menu::MenuOrigin::Explorer,
            )
            .is_empty()
        );
    }

    #[test]
    fn ue_round_12_menus_explorer_folding() {
        use crate::core::ai_menu::MenuOrigin;
        let mut app = app_with("fn outer() {\n    let x = 1;\n    let y = 2;\n}\n");
        // UE-221..224: every new origin invents entries.
        for origin in [
            MenuOrigin::Terminal,
            MenuOrigin::Problems,
            MenuOrigin::Git,
            MenuOrigin::Agent,
        ] {
            let entries = app.invented_ai_entries(origin);
            assert!(!entries.is_empty(), "{origin:?}");
            assert!(entries.iter().all(|e| e.title.starts_with("✦ AI: ")));
        }
        // UE-221 palette opens; UE-226 pick history records + clears.
        app.run(Command::OpenAiTerminalMenu);
        assert_eq!(app.palette.as_ref().unwrap().mode, PaletteMode::AiMenu);
        app.palette = None;
        let entry = app.invented_ai_entries(MenuOrigin::Editor)[0].clone();
        app.ai_pick_history.record(&entry.title);
        assert!(app.ai_pick_history.boost(&entry.title) > 0);
        app.run(Command::ClearAiPickHistory);
        assert!(app.ai_pick_history.is_empty());

        // UE-238: fold all hides inner lines; unfold restores.
        let root = std::env::temp_dir().join("termed-ue-tests");
        app.editors[app.active].doc.path = Some(root.join("fold.rs"));
        app.run(Command::FoldAll);
        assert!(app.folded_hidden_lines().contains(&1));
        app.run(Command::UnfoldAll);
        assert!(app.folded_hidden_lines().is_empty());

        // UE-239: sticky scroll toggle flips the persisted preference.
        let before = app.preferences.editor.sticky_scroll;
        app.run(Command::ToggleStickyScroll);
        assert_ne!(app.preferences.editor.sticky_scroll, before);
        app.run(Command::ToggleStickyScroll);

        // UE-234..237: explorer create/rename/delete through App paths.
        let dir = std::env::temp_dir().join(format!("termed-ue12-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(dir.clone(), Vec::new(), "Visual Studio Dark", false);
        app.explorer_create(&dir, "made.txt", false);
        assert!(dir.join("made.txt").exists());
        app.explorer_create(&dir, "sub", true);
        assert!(dir.join("sub").is_dir());
        app.explorer_rename(&dir.join("made.txt"), "renamed.txt");
        assert!(dir.join("renamed.txt").exists());
        app.explorer_delete_confirmed(&dir.join("renamed.txt"));
        assert!(!dir.join("renamed.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ue_round_13_transforms() {
        // UE-241/242/251/252 copy-as string literals.
        let mut app = app_with("say \"hi\"\\path\nnext");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "\"say \\\"hi\\\"\\\\path\\nnext\"");
        assert_eq!(app.clipboard.get(), "\"say \\\"hi\\\"\\\\path\\nnext\"");
        assert_eq!(python_string("a\u{1}b"), "\"a\\x01b\"");
        assert_eq!(c_string("\u{0}"), "\"\\000\"");
        let mut app = app_with("a \"## b");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), r####"r###"a "## b"###"####);
        let mut app = app_with("a\nb");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "`a\nb`");
        // Backtick present: interpreted-string fallback (partial).
        assert_eq!(go_raw_string("a`b"), "\"a`b\"");
        assert_eq!(go_raw_string("a\rb"), "\"a\\rb\"");

        // UE-243/249/253/259/260 wraps toggle.
        let mut app = app_with("note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "[[note]]");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "{{note}}");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "=={{note}}==");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<sup>=={{note}}==</sup>");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<sub><sup>=={{note}}==</sup></sub>");

        // UE-244/245/250/255/256 extracts.
        let mut app =
            app_with("id 550e8400-e29b-41d4-a716-446655440000 bad 550e8400-e29b-41d4-a716");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "550e8400-e29b-41d4-a716-446655440000");
        let mut app = app_with("rel v1.2.3-alpha.1+build ip 10.0.0.1 old 01.2.3 plain 2.0.0.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "v1.2.3-alpha.1+build\n2.0.0");
        let mut app = app_with("see src/main.rs and /etc/hosts and and/or or ./run.sh end");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "src/main.rs\n/etc/hosts\n./run.sh");
        let mut app = app_with("hi #rust and #_dev not a#b or #123");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "#rust\n#_dev");
        let mut app = app_with("hi @bob and @alice-1 mail me@example.com");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "@bob\n@alice-1");

        // UE-246/258 stable word-length sorts, UE-248/254 toggles.
        let mut app = app_with("bb 1\naa 2\nc 3");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "c 3\nbb 1\naa 2");
        let mut app = app_with("x ccc\ny a\nz bb");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "y a\nz bb\nx ccc");
        let mut app = app_with("a\nb:");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a:\nb:");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a\nb");
        let mut app = app_with("a\nb.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a.\nb.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a\nb");

        // UE-247/257 parent directory name.
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("x");
        app.editors[0].doc.path = Some(root.join("src").join("main.rs"));
        assert_eq!(app.clipboard.get(), "src");
        assert!(text(&app).contains("src"));
    }

    #[test]
    fn zoom_clamps_and_resets() {
        let mut app = app_with("x");
        for _ in 0..30 {
            app.run(Command::ZoomIn);
        }
        assert!(app.zoom <= 2.5);
        app.run(Command::ZoomReset);
        assert_eq!(app.zoom, 1.0);
    }
}

// UE-280: explorer copy/cut/paste/duplicate filesystem helpers.
fn unique_dest(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string_lossy().into_owned());
    let ext = Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..1000 {
        let cand = if n == 1 {
            dir.join(format!("{stem} copy{ext}"))
        } else {
            dir.join(format!("{stem} copy {n}{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    first
}

fn copy_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        // Copy the target's contents, never follow into a link loop.
        let target = std::fs::read_link(src)?;
        let resolved = if target.is_absolute() {
            target
        } else {
            src.parent().unwrap_or(Path::new(".")).join(target)
        };
        return copy_recursive(&resolved, dest);
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dest.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(src, dest).map(|_| ())
    }
}

fn remove_recursive(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-281..UE-300) helpers. Shared core does the work; these
// are the thin App adapters both surfaces reach through the registry.
// ---------------------------------------------------------------------------

impl App {
    // ---- UE-281/282: live DAP session ----

    fn launch_configs(&self) -> Result<Vec<crate::core::debug::LaunchConfig>, String> {
        let root = &self.explorer.root;
        for rel in [".termed/launch.json", ".vscode/launch.json"] {
            let path = root.join(rel);
            if path.exists() {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Cannot read {rel}: {e}"))?;
                return crate::core::debug::parse_launch(&text);
            }
        }
        Err("No launch.json — create .termed/launch.json (VS Code format)".into())
    }

    fn debug_launch_live(&mut self) {
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before debug launch",
                ToastKind::Error,
            );
            return;
        }
        let configs = match self.launch_configs() {
            Ok(c) if !c.is_empty() => c,
            Ok(_) => {
                self.toast("launch.json has no configurations", ToastKind::Error);
                return;
            }
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let rows = configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    format!("▶ {} (live DAP)", c.name),
                    format!("{} {}", c.program, c.args.join(" ")),
                    i.to_string(),
                )
            })
            .collect();
        self.launch_cache = configs;
        self.open_list(ListKind::LaunchLive, rows);
    }

    fn debug_start_config(&mut self, index: usize) {
        let Some(config) = self.launch_cache.get(index).cloned() else {
            return;
        };
        let Some(adapter) = crate::core::dap_session::adapter_for_program(&config.program) else {
            self.toast(
                format!(
                    "No known debug adapter for {} — running in terminal instead",
                    config.program
                ),
                ToastKind::Info,
            );
            let mut argv = vec![config.program.clone()];
            argv.extend(config.args.iter().cloned());
            self.run_argv_in_terminal(&argv);
            return;
        };
        let root = self.explorer.root.clone();
        match crate::core::dap_session::DapSession::launch(
            &adapter,
            &config,
            &self.breakpoints,
            &root,
        ) {
            Ok(session) => {
                self.dap_session = Some(session);
                self.dap_stopped = None;
                self.toast(
                    format!("Debug session starting: {} via {}", config.name, adapter[0]),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Debug launch failed: {e}"), ToastKind::Error),
        }
    }

    /// Poll the live session from tick(); surface state changes and jump
    /// to the stopped line. Returns true when a redraw is worthwhile.
    pub fn dap_poll(&mut self) -> bool {
        let Some(session) = &mut self.dap_session else {
            return false;
        };
        let events = session.poll();
        if events.is_empty() {
            return false;
        }
        let state = session.state().clone();
        for ev in &events {
            if ev.kind == "stopped" {
                if let Some(s) = &mut self.dap_session {
                    let _ = s.request_stack();
                }
                // UE-338: auto-evaluate watch expressions on stop,
                // sequentially (DAP evaluate has one result slot).
                self.watch_eval_queue = self
                    .debug_console
                    .watches
                    .pending_evaluations()
                    .into_iter()
                    .collect();
                self.watch_eval_inflight = None;
            }
            if (ev.kind == "evaluate" || ev.kind == "error")
                && let Some(id) = self.watch_eval_inflight.take()
            {
                let value = self
                    .dap_session
                    .as_ref()
                    .and_then(|s| s.last_evaluation().map(str::to_string))
                    .unwrap_or_else(|| ev.summary.clone());
                if let Some(err) = value.strip_prefix("error: ") {
                    self.debug_console.watches.record_error(id, err.to_string());
                } else {
                    self.debug_console
                        .watches
                        .record_value(id, value, None, Some(now_ms()));
                }
            }
        }
        // UE-338: send the next queued watch evaluation, one at a time.
        if self.watch_eval_inflight.is_none()
            && let Some((id, expr)) = self.watch_eval_queue.pop_front()
        {
            match self.dap_session.as_mut().map(|s| s.evaluate(&expr)) {
                Some(Ok(())) => self.watch_eval_inflight = Some(id),
                Some(Err(e)) => {
                    self.debug_console.watches.record_error(id, e);
                }
                None => self.watch_eval_queue.clear(),
            }
        }
        match state {
            crate::core::dap_session::SessionState::Stopped { reason, .. } => {
                self.toast(format!("⏸ Debug stopped: {reason}"), ToastKind::Info);
                // Jump once stack frames arrive (next poll sees them).
                if let Some(frame) = self
                    .dap_session
                    .as_ref()
                    .and_then(|s| s.stack().first().cloned())
                    && let Some(path) = &frame.path
                {
                    let target = (path.clone(), frame.line);
                    if self.dap_stopped.as_ref() != Some(&target) {
                        self.dap_stopped = Some(target);
                        let full = if Path::new(path).is_absolute() {
                            PathBuf::from(path)
                        } else {
                            self.explorer.root.join(path)
                        };
                        self.open_file(&full);
                        if let Some(e) = self.editor_mut() {
                            e.goto_line(frame.line);
                            e.scroll_into_view();
                        }
                        self.focus = Focus::Editor;
                    }
                }
            }
            crate::core::dap_session::SessionState::Terminated => {
                self.toast("Debug session terminated", ToastKind::Info);
                self.dap_stopped = None;
            }
            crate::core::dap_session::SessionState::Failed(e) => {
                self.toast(format!("Debug session failed: {e}"), ToastKind::Error);
            }
            _ => {}
        }
        true
    }

    fn debug_control(&mut self, action: &str) {
        let Some(session) = &mut self.dap_session else {
            self.toast(
                "No live debug session — Debug: Launch Live Session",
                ToastKind::Info,
            );
            return;
        };
        let result = match action {
            "continue" => session.continue_exec(),
            "next" => session.next(),
            "step-in" => session.step_in(),
            "step-out" => session.step_out(),
            "pause" => session.pause(),
            _ => Ok(()),
        };
        match result {
            Ok(()) => self.toast(format!("Debug: {action}"), ToastKind::Info),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_call_stack(&mut self) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        let _ = session.request_stack();
        let frames = session.stack().to_vec();
        if frames.is_empty() {
            self.toast("Call stack requested — reopen in a moment", ToastKind::Info);
            return;
        }
        let rows = frames
            .iter()
            .map(|f| {
                (
                    format!(
                        "{}  {}:{}",
                        f.name,
                        f.path.as_deref().unwrap_or("?"),
                        f.line + 1
                    ),
                    "Enter jumps + loads variables".into(),
                    format!("{}\t{}\t{}", f.path.as_deref().unwrap_or(""), f.line, f.id),
                )
            })
            .collect();
        self.open_list(ListKind::DebugStack, rows);
    }

    fn debug_variables(&mut self) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        if let Some(frame) = session.stack().first().cloned() {
            let _ = session.request_variables(frame.id);
        }
        let vars = session.variables().to_vec();
        if vars.is_empty() {
            self.toast("Variables requested — reopen in a moment", ToastKind::Info);
            return;
        }
        let rows = vars
            .iter()
            .map(|v| {
                (
                    format!("{} = {}", v.name, v.value),
                    v.ty.clone(),
                    format!("{}\t{}", v.name, v.variables_reference),
                )
            })
            .collect();
        self.open_list(ListKind::DebugVars, rows);
    }

    pub(crate) fn debug_evaluate_expr(&mut self, expr: &str) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        match session.evaluate(expr.trim()) {
            Ok(()) => self.toast(
                format!(
                    "Evaluating `{}` — result in Debug: Session Output",
                    expr.trim()
                ),
                ToastKind::Info,
            ),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_output(&mut self) {
        let Some(session) = &self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        let mut rows = vec![(
            format!("🐞 Debug session — {:?}", session.state()),
            String::new(),
            String::new(),
        )];
        if let Some(v) = session.last_evaluation() {
            rows.push((format!("= {v}"), "last evaluation".into(), String::new()));
        }
        for line in session.output_log() {
            rows.push((line.clone(), String::new(), String::new()));
        }
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE-285: diff hunks ----

    fn scm_diff_hunks(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for staged in [false, true] {
            if let Ok(fd) = crate::core::diff_hunks::file_diff(&root, &rel, staged) {
                for (i, h) in fd.hunks.iter().enumerate() {
                    rows.push((
                        format!(
                            "{} {} (+{} −{})",
                            if staged { "● staged" } else { "○ unstaged" },
                            h.label(),
                            h.added(),
                            h.removed()
                        ),
                        format!(
                            "Enter {} this hunk",
                            if staged { "unstages" } else { "stages" }
                        ),
                        format!("{}\t{}\t{}", if staged { 1 } else { 0 }, rel, i),
                    ));
                    for line in h.preview(6).lines() {
                        rows.push((format!("    {line}"), String::new(), String::new()));
                    }
                }
            }
        }
        if rows.is_empty() {
            self.toast(format!("No diff hunks for {rel}"), ToastKind::Info);
            return;
        }
        self.open_list(ListKind::Hunks, rows);
    }

    // ---- UE-286: merge conflicts ----

    fn scm_conflicts(&mut self) {
        let root = self.explorer.root.clone();
        let mut files = crate::core::diff_hunks::conflicted_files(&root).unwrap_or_default();
        if files.is_empty()
            && let Some(rel) = self.rel_current_file()
        {
            files.push(rel);
        }
        let mut rows = Vec::new();
        for rel in &files {
            let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
                continue;
            };
            for (i, c) in crate::core::diff_hunks::parse_conflicts(&text)
                .iter()
                .enumerate()
            {
                rows.push((
                    format!(
                        "⚔ {rel}:{} — {} vs {} ({} vs {} lines)",
                        c.start_line + 1,
                        c.ours_label,
                        c.theirs_label,
                        c.ours.len(),
                        c.theirs.len()
                    ),
                    "Enter chooses a resolution".into(),
                    format!("{rel}\t{i}"),
                ));
            }
        }
        if rows.is_empty() {
            self.toast("No merge conflicts found", ToastKind::Info);
            return;
        }
        self.open_list(ListKind::Conflicts, rows);
    }

    fn conflict_resolution_list(&mut self, rel: &str, index: usize) {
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

    fn index_refresh(&mut self) {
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

    fn indexed_references(&mut self) {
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

    fn workspace_framework(&self) -> &'static str {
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

    fn test_run_structured(&mut self) {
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

    fn refresh_test_results(&mut self) -> bool {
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

    fn test_status_list(&mut self) {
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

    fn test_rerun_failed(&mut self) {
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

    fn all_tasks(&self) -> Vec<crate::core::tasks::Task> {
        let root = &self.explorer.root;
        let mut tasks = crate::core::tasks::discover_all(root);
        for builtin in crate::core::tasks::builtin_tasks(root) {
            if !tasks.iter().any(|t| t.label == builtin.label) {
                tasks.push(builtin);
            }
        }
        tasks
    }

    fn task_run_list(&mut self) {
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

    fn run_task_label(&mut self, label: &str) {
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

    fn run_shell_line(&mut self, line: &str) {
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

    fn task_problems_list(&mut self) {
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

    fn http_requests(&mut self) -> Vec<crate::core::http_client::HttpRequest> {
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let text = e.doc.rope.to_string();
        crate::core::http_client::parse_http_file(&text)
    }

    fn http_run_list(&mut self, copy_curl: bool) {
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

    fn http_execute(&mut self, index: usize) {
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

    fn data_table_export_list(&mut self) {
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

    fn data_table_profile(&mut self) {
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

    fn macro_edit_list(&mut self) {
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

    fn macro_steps_list(&mut self, name: &str) {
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

    fn macro_export_list(&mut self) {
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

    fn macro_import_clipboard(&mut self) {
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

    fn perf_graph(&mut self) {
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

    fn perf_startup(&mut self) {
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

    fn theme_tokens(&self) -> Vec<(String, (u8, u8, u8))> {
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

    fn theme_audit(&mut self) {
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

    fn theme_harmonies(&mut self) {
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

    fn theme_export(&mut self) {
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

    fn a11y_audit(&mut self) {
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

    fn profiles_path(&self) -> PathBuf {
        crate::config::config_dir().join("profiles.txt")
    }

    fn trust_path(&self) -> PathBuf {
        crate::config::config_dir().join("workspace-trust.txt")
    }

    pub fn workspace_restricted(&self) -> bool {
        self.trust_store.decision(&self.explorer.root) == crate::core::profiles::Trust::Restricted
    }

    fn capture_profile_settings(&self) -> Vec<(String, String)> {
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

    fn profile_list(&mut self) {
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

    fn profile_apply(&mut self, name: &str) {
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

    fn trust_set(&mut self, trust: crate::core::profiles::Trust) {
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

    fn split_focus_prev(&mut self) {
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        let group = self.split_layout.focus_prev();
        self.split_activate_group_editor();
        self.toast(format!("Editor group #{group} focused"), ToastKind::Info);
    }

    fn split_layout_path(&self) -> PathBuf {
        crate::config::config_dir().join("split-layout.txt")
    }

    fn split_layout_save(&mut self) {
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

    fn split_layout_restore(&mut self) {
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
