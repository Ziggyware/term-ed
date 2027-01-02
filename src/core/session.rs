//! Shared view-model: an immutable snapshot of everything a surface needs
//! to paint one frame, derived from `App` in one place. The desktop
//! surface renders this; the TUI renders `App` directly today and can
//! migrate panel by panel. New features add their state here once and
//! both surfaces see it.
//!
//! The snapshot is deliberately plain data (strings, bools, ranges) with
//! no rendering types, so it is testable headlessly and cheap to rebuild
//! per frame for the visible region only.

use std::path::PathBuf;
use std::time::Instant;

use ratatui::style::Color;

use crate::agent::{Entry, State as AgentState};
use crate::app::{App, Focus, PaletteMode, ToastKind};
use crate::text_encoding::TextEncoding;

#[derive(Clone, Debug, Default)]
pub struct TabView {
    pub index: usize,
    pub title: String,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub active: bool,
    pub read_only: bool,
    pub pinned: bool,
    /// Diagnostics in this tab's file (errors, warnings).
    pub errors: usize,
    pub warnings: usize,
    /// Lines in the buffer.
    pub lines: usize,
}

#[derive(Clone, Debug)]
pub struct ExplorerRow {
    pub index: usize,
    pub name: String,
    pub path: PathBuf,
    pub depth: usize,
    pub is_dir: bool,
    pub is_archive: bool,
    pub expanded: bool,
    pub selected: bool,
    /// Open in a tab with unsaved changes.
    pub dirty: bool,
    /// The active editor's file.
    pub active: bool,
    /// UE-319: real file/folder icon glyph (nerd_font honoured) + colour,
    /// from the same `icons` table the TUI explorer paints.
    pub icon: &'static str,
    pub icon_color: Color,
    /// Git status letter for this path ("M", "A", "?", …), if changed.
    pub git_status: String,
    /// Diagnostics in this file (errors + warnings).
    pub diag_count: usize,
}

#[derive(Clone, Debug)]
pub struct PaletteView {
    pub mode: PaletteMode,
    pub title: &'static str,
    /// Display input, already masked when `secret` (never the raw secret).
    pub input: String,
    pub cursor: usize,
    pub input_selected: bool,
    pub secret: bool,
    pub placeholder: &'static str,
    /// Selected row's hint, shown as a footer in managed modes.
    pub footer_hint: String,
    /// Managed modes suppress inline hints (footer carries them).
    pub managed: bool,
    pub items: Vec<PaletteItem>,
    pub selected: usize,
    /// Filter chips with live counts (empty when chips are off or the
    /// mode carries no row metadata).
    pub chips: Vec<crate::core::palette_info::FilterChip>,
    /// Active-filter summary line ("" when no filter is active).
    pub filter_summary: String,
    /// Rows before filtering / after query+filters.
    pub total_rows: usize,
    pub matched_rows: usize,
    /// Selected row detail for the detail pane.
    pub detail: Option<crate::core::palette_info::RowDetail>,
    /// Palette presentation settings, resolved for renderers.
    pub size: String,
    pub density: String,
    pub detail_on: bool,
}

#[derive(Clone, Debug)]
pub struct PaletteItem {
    /// Position in the filtered list (what a click selects).
    pub position: usize,
    pub label: String,
    pub hint: String,
    pub selected: bool,
    /// Char positions in `label` that matched the query.
    pub match_positions: Vec<usize>,
    /// Full readable description (never the keybinding).
    pub description: String,
    pub category: String,
    pub domain: String,
    pub slug: String,
    pub keys: String,
    pub usage: u32,
    pub kind: String,
}

/// One flattened row of the search-in-files results tree.
#[derive(Clone, Debug)]
pub struct SearchRow {
    pub is_file: bool,
    pub rel: String,
    pub path: PathBuf,
    pub file_index: usize,
    pub match_index: usize,
    pub line: usize,
    pub text: String,
    pub hit_start: usize,
    pub hit_end: usize,
    pub count: usize,
    pub collapsed: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SearchView {
    pub visible: bool,
    pub replace: bool,
    pub query: String,
    pub replacement: String,
    pub root: String,
    pub dirs: String,
    pub filter: String,
    pub limit: String,
    /// Focused field name: query/replace/root/dirs/filter/limit.
    pub field: &'static str,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub error: bool,
    pub status: String,
    pub rows: Vec<SearchRow>,
}

#[derive(Clone, Debug)]
pub struct TerminalView {
    pub id: u64,
    pub title: String,
    pub lines: Vec<String>,
    pub input: String,
    pub input_cursor: usize,
    pub focused: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CompletionView {
    pub items: Vec<(String, String)>,
    pub selected: usize,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct GhostView {
    pub text: String,
    pub source: String,
    pub confidence: u32,
    pub grounding_pct: u32,
    pub selected: usize,
    pub total: usize,
    pub streaming: bool,
    pub latency_ms: u64,
    pub opacity: u32,
    pub italic: bool,
    pub show_confidence: bool,
}

#[derive(Clone, Debug, Default)]
pub struct IntelliView {
    pub completion: Option<CompletionView>,
    /// Multi-line ghost completion snapshot for desktop painting.
    pub ghost: Option<GhostView>,
    pub hover: Option<String>,
    pub signature: Option<String>,
    pub status: String,
}

#[derive(Clone, Debug, Default)]
pub struct FindView {
    pub visible: bool,
    pub show_replace: bool,
    pub query: String,
    pub replace: String,
    pub on_replace: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub error: bool,
    pub match_count: usize,
    pub current: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct AgentLine {
    /// One of "user", "assistant", "tool", "tool-error", "diff-add",
    /// "diff-del", "code", "heading", "error", "notice", "permission",
    /// plus the pre-existing "thought" / "plan" for those entry types.
    pub kind: &'static str,
    pub text: String,
    /// Transcript entry index (permission buttons answer by entry).
    pub entry: usize,
    /// Permission options (option id, label, chosen).
    pub options: Vec<(String, String, bool)>,
    /// Nesting level: 0 = entry header / prose, 1 = nested body
    /// (tool output, code fences, plan items, thought), 2 = lines
    /// under a tool diff's path heading.
    pub depth: usize,
}

/// One changed file in the source-control view (UE-328).
#[derive(Clone, Debug, Default)]
pub struct ScmRow {
    pub path: String,
    pub status: String,
    pub staged: bool,
    pub conflict: bool,
}

/// Source-control snapshot: current branch + changed files (UE-328).
#[derive(Clone, Debug, Default)]
pub struct ScmView {
    pub branch: Option<String>,
    pub rows: Vec<ScmRow>,
}

/// One test in the test-explorer view (UE-329).
#[derive(Clone, Debug, Default)]
pub struct TestRow {
    pub name: String,
    /// "passed" | "failed" | "ignored" | "unknown" (not run yet).
    pub status: String,
    pub detail: String,
}

/// Test-explorer snapshot: per-test rows + run totals (UE-329).
#[derive(Clone, Debug, Default)]
pub struct TestsView {
    pub rows: Vec<TestRow>,
    pub passed: usize,
    pub failed: usize,
    pub ignored: usize,
}

/// One editor pane in a split layout (UE-330). `rect` is
/// (x, y, w, h) normalized to 0..1 of the editor area. `splits` is
/// empty when there is a single group (no split to paint).
#[derive(Clone, Debug)]
pub struct SplitPaneView {
    pub group: usize,
    pub active: bool,
    pub title: String,
    pub rect: (f32, f32, f32, f32),
    /// First ~60 lines; spans only where highlighting already exists
    /// (snapshot is `&App`, so it cannot force highlighting).
    pub lines: Vec<LineView>,
}

#[derive(Clone, Debug, Default)]
pub struct AgentView {
    pub visible: bool,
    pub expanded: bool,
    pub state_label: String,
    pub working: bool,
    pub model_label: Option<String>,
    pub context_label: Option<String>,
    pub input: String,
    pub input_cursor: usize,
    pub lines: Vec<AgentLine>,
    /// Seconds the current turn has run / been silent (stall visibility).
    pub turn_secs: Option<u64>,
    pub idle_secs: u64,
}

#[derive(Clone, Debug)]
pub struct DialogView {
    pub title: String,
    pub message: String,
    pub buttons: [&'static str; 3],
    pub selected: usize,
}

#[derive(Clone, Debug)]
pub struct ToastView {
    pub text: String,
    pub kind: ToastKind,
}

#[derive(Clone, Debug, Default)]
pub struct StatusView {
    pub branch: Option<String>,
    pub line: usize,
    pub col: usize,
    pub language: String,
    pub encoding: &'static str,
    pub line_ending: &'static str,
    pub indent: String,
    pub dirty: bool,
    pub errors: usize,
    pub warnings: usize,
    pub theme: String,
    pub focus: &'static str,
    pub agent_state: String,
    /// Information-density segments (real computed state only).
    pub dirty_tabs: usize,
    pub tab_count: usize,
    pub git_changed: usize,
    pub mcp_connected: usize,
    pub mcp_total: usize,
    pub a2a_active: usize,
    pub contracts_open: usize,
    pub tests_passed: usize,
    pub tests_failed: usize,
    pub cursor_pct: usize,
    pub selection_lines: usize,
    pub find_matches: usize,
}

/// One styled run inside a visible editor line (char range + color).
#[derive(Clone, Debug)]
pub struct SpanView {
    pub start: usize,
    pub end: usize,
    pub fg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug)]
pub struct LineView {
    pub number: usize,
    pub text: String,
    pub spans: Vec<SpanView>,
    pub is_cursor_line: bool,
    pub bookmark: bool,
    /// Worst diagnostic severity on this line (1=error, 2=warning, 0=none).
    pub diag_severity: u8,
    /// Diagnostic char ranges on this line.
    pub diag_ranges: Vec<(usize, usize, u8)>,
    /// Bracket chars on this line: (char col, nesting depth) for
    /// desktop bracket-pair colorization (UE-30; TUI already paints it).
    pub brackets: Vec<(usize, usize)>,
    /// Change vs the saved file (UE-67): 0 none, 1 added, 2 modified,
    /// 3 deleted-above. The TUI gutter already paints these markers;
    /// desktop now paints the same ones.
    pub change: u8,
    /// Coverage gutter mark (UE-331): 0 none, 1 covered,
    /// 2 uncovered, 3 partial-branch.
    pub coverage: u8,
    /// UE-238/278 fold gutter state: `Some(true)` folded header,
    /// `Some(false)` foldable-but-open header, `None` not a header.
    /// Desktop paints the chevron from this (TUI already does).
    pub fold: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct SessionView {
    pub root_name: String,
    pub root: PathBuf,
    pub tabs: Vec<TabView>,
    pub active_tab: usize,
    pub breadcrumbs: Vec<String>,
    pub explorer: Vec<ExplorerRow>,
    pub show_sidebar: bool,
    pub focus: Focus,
    pub palette: Option<PaletteView>,
    pub find: FindView,
    pub agent: AgentView,
    pub dialog: Option<DialogView>,
    pub toasts: Vec<ToastView>,
    pub status: StatusView,
    pub theme_name: String,
    pub quit: bool,
    /// Selection as ((line, col), (line, col)) in reading order, if any.
    pub selection: Option<((usize, usize), (usize, usize))>,
    pub cursor: (usize, usize),
    pub line_count: usize,
    /// UE round state, shared by both surfaces.
    pub zen: bool,
    pub reduced_motion: bool,
    pub zoom: f32,
    pub bookmark_count: usize,
    /// UE round 2 view toggles, shared by both surfaces.
    pub cursor_line_highlight: bool,
    pub relative_line_numbers: bool,
    pub bracket_pair_highlight: bool,
    /// Matching bracket pair ((line,col),(line,col)) for the caret.
    pub bracket_pair: Option<((usize, usize), (usize, usize))>,
    pub search: SearchView,
    pub terminals: Vec<TerminalView>,
    pub intelli: IntelliView,
    pub minimap: bool,
    pub word_wrap: bool,
    pub line_numbers: bool,
    pub recent_files: Vec<String>,
    /// Active editor is an image/archive preview (kind label), if any.
    pub preview: Option<String>,
    /// Breadcrumb segments with the path each segment reveals.
    pub crumb_paths: Vec<(String, PathBuf)>,
    /// UE-328: source-control branch + changed files.
    pub scm: ScmView,
    /// UE-329: test-explorer rows + totals.
    pub tests: TestsView,
    /// UE-330: split panes (empty for a single editor group).
    pub splits: Vec<SplitPaneView>,
    /// UE-345: data-table grid snapshot (empty headers = no table).
    pub data_grid: DataGridView,
    /// UE-346: debugger panel snapshot.
    pub debug: DebugView,
    /// UE-347: task output channel snapshot.
    pub task_output: Vec<String>,
    /// AI policy settings rows (presets + knobs), shared model.
    pub ai_settings: AiSettingsView,
    /// MCP hub: servers, health/latency, policy, trace.
    pub mcp: McpView,
    /// A2A: peers, roster/task states, contracts, defaults.
    pub a2a: A2aView,
}

/// UE-345: parsed table for the desktop grid panel.
#[derive(Clone, Debug, Default)]
pub struct DataGridView {
    pub source: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
}

/// UE-346: live debug session + breakpoints + watches for the panel.
#[derive(Clone, Debug, Default)]
pub struct DebugView {
    pub session_label: String,
    pub stopped: Option<String>,
    pub breakpoints: Vec<String>,
    pub watches: Vec<String>,
}

/// AI settings snapshot: the shared row model from
/// `config::AiConfig::rows`, so desktop and TUI render identical
/// presets/knobs and cycle them through `AiConfig::cycle`.
#[derive(Clone, Debug, Default)]
pub struct AiSettingsView {
    pub summary: String,
    pub rows: Vec<crate::config::AiSettingRow>,
}

/// One MCP tool row in the hub panel.
#[derive(Clone, Debug, Default)]
pub struct McpToolRow {
    pub name: String,
    pub namespaced: String,
    pub description: String,
    pub enabled: bool,
    pub required_args: Vec<String>,
}

/// One MCP server row: identity, health/latency, persisted policy
/// (enable, authority ceiling, sampling budget) and tool inventory.
#[derive(Clone, Debug, Default)]
pub struct McpServerRow {
    pub name: String,
    pub transport: String,
    pub status: String,
    pub connected: bool,
    pub latency_ms: Option<u64>,
    pub enabled: bool,
    pub authority_ceiling: String,
    pub sampling_budget: String,
    pub sampling_remaining: String,
    pub tools: Vec<McpToolRow>,
    pub resource_count: usize,
    pub prompt_count: usize,
    /// Env var names only, never values.
    pub env_keys: Vec<String>,
}

/// MCP hub snapshot: servers + sampling gate + recent trace lines.
#[derive(Clone, Debug, Default)]
pub struct McpView {
    pub health: String,
    pub sampling_line: String,
    pub servers: Vec<McpServerRow>,
    /// Recent agent-trace lines (tool calls/results), newest last,
    /// bounded by the configured trace capacity.
    pub trace_lines: Vec<String>,
    pub slowest_tools: Vec<String>,
}

/// One configured A2A peer (agent-card info + persisted policy).
#[derive(Clone, Debug, Default)]
pub struct A2aPeerRow {
    pub id: String,
    pub name: String,
    pub endpoint: String,
    pub enabled: bool,
    pub authority_ceiling: String,
    pub skills: Vec<String>,
}

/// One roster agent (local delegation graph node).
#[derive(Clone, Debug, Default)]
pub struct A2aAgentRow {
    pub id: String,
    pub name: String,
    pub role: String,
    pub status: String,
    pub active: bool,
    pub parent: Option<String>,
    pub budget_line: String,
    pub budget_bar: String,
    pub over_budget: bool,
}

/// One delegation contract and its lifecycle state.
#[derive(Clone, Debug, Default)]
pub struct A2aContractRow {
    pub id: String,
    pub agent_id: String,
    pub title: String,
    pub state: String,
    pub terminal: bool,
    pub budget_line: String,
    pub criteria: Vec<String>,
}

/// A2A snapshot: peers, roster/task states, contracts, defaults.
#[derive(Clone, Debug, Default)]
pub struct A2aView {
    pub peers: Vec<A2aPeerRow>,
    pub agents: Vec<A2aAgentRow>,
    pub contracts: Vec<A2aContractRow>,
    pub contract_defaults_line: String,
}

fn budget_line(budget: &crate::core::agent_roster::AgentBudget) -> String {
    let tokens = if budget.max_tokens > 0 {
        format!("{}/{} tokens", budget.used_tokens, budget.max_tokens)
    } else {
        format!("{} tokens", budget.used_tokens)
    };
    let cost = if budget.max_cost_cents > 0 {
        format!(
            "{}/{}",
            crate::core::mcp_hub::format_cents(budget.used_cost_cents),
            crate::core::mcp_hub::format_cents(budget.max_cost_cents)
        )
    } else {
        crate::core::mcp_hub::format_cents(budget.used_cost_cents)
    };
    format!("{tokens} · {cost}")
}

/// MCP snapshot with persisted policy overlaid on the discovered hub:
/// a server/tool disabled in settings renders disabled even before
/// the live client reconciles, and the sampling gate shows the
/// configured budget with runtime spend carried over.
fn mcp_view(app: &App) -> McpView {
    use crate::core::mcp_hub::{ServerStatus, format_cents};
    let cfg = &app.preferences.agent.ai.mcp;
    let mut hub = app.mcp_hub_view.clone();
    cfg.apply_to_hub(&mut hub);
    let mut policy = cfg.sampling_policy();
    policy.spent.clone_from(&app.mcp_sampling.spent);
    let servers = hub
        .servers
        .iter()
        .map(|server| {
            let budget = cfg.sampling_budget_for(&server.name);
            McpServerRow {
                name: server.name.clone(),
                transport: server.transport.label(),
                status: server.status.label(),
                connected: server.status.is_connected(),
                latency_ms: match server.status {
                    ServerStatus::Connected { latency_ms } => Some(latency_ms),
                    _ => None,
                },
                enabled: server.enabled,
                authority_ceiling: cfg.ceiling(&server.name).label().to_string(),
                sampling_budget: format_cents(budget),
                sampling_remaining: format_cents(
                    budget.saturating_sub(policy.spent_for(&server.name)),
                ),
                tools: server
                    .tools
                    .iter()
                    .map(|tool| McpToolRow {
                        name: tool.name.clone(),
                        namespaced: server.namespaced_tool(&tool.name),
                        description: tool.description.clone(),
                        enabled: server.tool_enabled(&tool.name)
                            && cfg.tool_enabled(&server.name, &tool.name),
                        required_args: tool.required_args.clone(),
                    })
                    .collect(),
                resource_count: server.resources.len(),
                prompt_count: server.prompts.len(),
                env_keys: server.env_keys.clone(),
            }
        })
        .collect();
    let trace = app.agent_trace.lines(None);
    let keep = cfg.trace_log_capacity.min(50);
    let trace_lines = trace[trace.len().saturating_sub(keep)..].to_vec();
    McpView {
        health: hub.health_summary(),
        sampling_line: policy.summary_line(),
        servers,
        trace_lines,
        slowest_tools: app
            .agent_trace
            .slowest_tools(5)
            .iter()
            .map(|t| t.line())
            .collect(),
    }
}

/// A2A snapshot: configured peers, live roster/task states and
/// contracts, plus the defaults new contracts are stamped with.
fn a2a_view(app: &App) -> A2aView {
    let cfg = &app.preferences.agent.ai.a2a;
    let d = &cfg.contract;
    A2aView {
        peers: cfg
            .peers
            .iter()
            .map(|peer| A2aPeerRow {
                id: peer.id.clone(),
                name: peer.name.clone(),
                endpoint: peer.endpoint.clone(),
                enabled: peer.enabled,
                authority_ceiling: peer.authority_ceiling.label().to_string(),
                skills: peer.skills.clone(),
            })
            .collect(),
        agents: app
            .agent_roster
            .nodes
            .iter()
            .map(|node| A2aAgentRow {
                id: node.id.clone(),
                name: node.name.clone(),
                role: node.role.title().to_string(),
                status: node.status.title(),
                active: node.status.is_active(),
                parent: node.parent.clone(),
                budget_line: budget_line(&node.budget),
                budget_bar: node.budget.bar(),
                over_budget: node.over_budget(),
            })
            .collect(),
        contracts: app
            .agent_contracts
            .iter()
            .map(|contract| A2aContractRow {
                id: contract.id.clone(),
                agent_id: contract.agent_id.clone(),
                title: contract.title.clone(),
                state: contract.state.title(),
                terminal: contract.state.is_terminal(),
                budget_line: budget_line(&contract.budget),
                criteria: contract.verification_criteria.clone(),
            })
            .collect(),
        contract_defaults_line: format!(
            "deadline {} · subdelegation {} · approval {} · max depth {} · budget {} tokens / {}",
            if d.deadline_secs == 0 {
                "none".to_string()
            } else {
                format!("{}s", d.deadline_secs)
            },
            if d.allow_subdelegation { "on" } else { "off" },
            if d.require_approval {
                "required"
            } else {
                "not required"
            },
            d.max_depth,
            d.budget_tokens,
            crate::core::mcp_hub::format_cents(d.budget_cost_cents),
        ),
    }
}

fn ai_settings_view(app: &App) -> AiSettingsView {
    let ai = &app.preferences.agent.ai;
    AiSettingsView {
        summary: ai.summary_line(),
        rows: ai.rows(),
    }
}

fn palette_title(mode: PaletteMode, list_kind: crate::app::ListKind) -> &'static str {
    match mode {
        PaletteMode::Commands => "Command Palette",
        PaletteMode::Files => "Go to File",
        PaletteMode::GotoLine => "Go to Line",
        PaletteMode::Themes => "Color Theme",
        PaletteMode::Languages => "Language Mode",
        PaletteMode::SaveAs => "Save As",
        PaletteMode::AgentModels => "Agent Model",
        PaletteMode::AgentPicker => "Choose Agent",
        PaletteMode::Plugins => "Plugins",
        PaletteMode::Settings => "Settings",
        PaletteMode::AgentSettings => "Agent Settings",
        PaletteMode::SubAgents => "Sub-agents",
        PaletteMode::SubAgentSettings => "Sub-agent Settings",
        PaletteMode::Skills => "Skills",
        PaletteMode::SkillActions => "Skill Actions",
        PaletteMode::PluginActions => "Plugin Actions",
        PaletteMode::PluginCommands => "Plugin Commands",
        PaletteMode::Input => "Input",
        PaletteMode::ConfirmRemoveSkill => "Remove Skill?",
        PaletteMode::ConfirmRemoveSubAgent => "Remove Sub-agent?",
        PaletteMode::ContextMenu => "Code Actions",
        PaletteMode::Locations => "Locations",
        PaletteMode::Inspect => "Inspect Symbol",
        PaletteMode::Backends => "Backend Services",
        PaletteMode::Review => "Review Findings",
        PaletteMode::LspList => "Results",
        PaletteMode::OptionPicker => "Choose Option",
        PaletteMode::Keybindings => "Keyboard Shortcuts",
        PaletteMode::Bookmarks => "Bookmarks",
        PaletteMode::OpenEditors => "Open Editors",
        PaletteMode::AiMenu => "Invented AI Actions",
        PaletteMode::List => list_kind.title(),
    }
}

fn focus_label(focus: Focus) -> &'static str {
    match focus {
        Focus::Editor => "Editor",
        Focus::Explorer => "Explorer",
        Focus::Find => "Find",
        Focus::Search => "Search",
        Focus::Agent => "Agent",
        Focus::Terminal => "Terminal",
        Focus::Palette => "Palette",
    }
}

fn agent_state_label(state: &AgentState) -> String {
    match state {
        AgentState::Idle => "Idle".to_owned(),
        AgentState::NoAgent => "No agent".to_owned(),
        AgentState::Starting => "Starting…".to_owned(),
        AgentState::Ready => "Ready".to_owned(),
        AgentState::Working => "Working…".to_owned(),
        AgentState::Failed(e) => format!("Failed: {e}"),
    }
}

fn encoding_label(encoding: TextEncoding) -> &'static str {
    match encoding {
        TextEncoding::Utf8 => "UTF-8",
        TextEncoding::Utf16Le => "UTF-16 LE",
        TextEncoding::Utf16Be => "UTF-16 BE",
    }
}

/// Classify one prose line (assistant/user markdown): headings and
/// fenced code get their own kinds, diff lines inside a fence become
/// diff-add/diff-del, everything else keeps the entry's base kind.
/// `in_fence` carries fence state across lines of one entry.
fn prose_line_kind(base: &'static str, line: &str, in_fence: &mut bool) -> (&'static str, usize) {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        *in_fence = !*in_fence;
        return ("code", 1);
    }
    if *in_fence {
        if line.starts_with('+') && !line.starts_with("+++") {
            return ("diff-add", 1);
        }
        if line.starts_with('-') && !line.starts_with("---") {
            return ("diff-del", 1);
        }
        return ("code", 1);
    }
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        return ("heading", 0);
    }
    (base, 0)
}

fn push_agent_line(
    out: &mut Vec<AgentLine>,
    kind: &'static str,
    text: &str,
    entry: usize,
    depth: usize,
) {
    out.push(AgentLine {
        kind,
        text: text.to_owned(),
        entry,
        options: Vec::new(),
        depth,
    });
}

/// Flatten agent transcript entries to plain lines both surfaces can show.
/// Rich rendering (faces, paper post, diffs) stays surface-specific; the
/// content and order come from here. Each entry becomes one line per
/// text line, classified by kind with a nesting depth (UE-332).
fn agent_lines(app: &App) -> Vec<AgentLine> {
    use crate::agent::ToolStatus;
    let mut out = Vec::new();
    for (entry_idx, entry) in app.agent.entries.iter().enumerate() {
        match entry {
            Entry::User(text) | Entry::Agent(text) => {
                let base = if matches!(entry, Entry::User(_)) {
                    "user"
                } else {
                    "assistant"
                };
                let mut in_fence = false;
                if text.is_empty() {
                    push_agent_line(&mut out, base, "", entry_idx, 0);
                }
                for line in text.lines() {
                    let (kind, depth) = prose_line_kind(base, line, &mut in_fence);
                    push_agent_line(&mut out, kind, line, entry_idx, depth);
                }
            }
            Entry::Thought(text) => {
                if text.is_empty() {
                    push_agent_line(&mut out, "thought", "", entry_idx, 1);
                }
                for line in text.lines() {
                    push_agent_line(&mut out, "thought", line, entry_idx, 1);
                }
            }
            Entry::Tool(card) => {
                let failed = card.status == ToolStatus::Failed;
                let header_kind = if failed { "tool-error" } else { "tool" };
                push_agent_line(
                    &mut out,
                    header_kind,
                    &format!("{} — {:?}", card.title, card.status),
                    entry_idx,
                    0,
                );
                if let Some(body) = &card.text {
                    let mut in_fence = false;
                    for line in body.lines() {
                        // Raw diff output in a tool body is classified
                        // even outside a fence; fenced code stays code.
                        let (kind, depth) = if !in_fence
                            && line.starts_with('+')
                            && !line.starts_with("+++")
                        {
                            ("diff-add", 1)
                        } else if !in_fence && line.starts_with('-') && !line.starts_with("---") {
                            ("diff-del", 1)
                        } else {
                            let (kind, depth) = prose_line_kind(header_kind, line, &mut in_fence);
                            // Headings inside tool output are body text.
                            if kind == "heading" {
                                (header_kind, 1)
                            } else if kind == header_kind {
                                (kind, 1)
                            } else {
                                (kind, depth)
                            }
                        };
                        let kind = if failed && matches!(kind, "tool" | "tool-error") {
                            "error"
                        } else {
                            kind
                        };
                        push_agent_line(&mut out, kind, line, entry_idx, depth);
                    }
                }
                for diff in &card.diffs {
                    push_agent_line(
                        &mut out,
                        "heading",
                        &diff.path.to_string_lossy(),
                        entry_idx,
                        1,
                    );
                    if let Some(old) = &diff.old {
                        for line in old.lines() {
                            push_agent_line(
                                &mut out,
                                "diff-del",
                                &format!("-{line}"),
                                entry_idx,
                                2,
                            );
                        }
                    }
                    for line in diff.new.lines() {
                        push_agent_line(&mut out, "diff-add", &format!("+{line}"), entry_idx, 2);
                    }
                }
            }
            Entry::Plan(items) => {
                for (title, status) in items {
                    push_agent_line(
                        &mut out,
                        "plan",
                        &format!("{status:?}  {title}"),
                        entry_idx,
                        1,
                    );
                }
            }
            Entry::Permission(card) => {
                let options = card
                    .options
                    .iter()
                    .map(|(id, label, _)| {
                        (
                            id.clone(),
                            label.clone(),
                            card.chosen.as_deref() == Some(id.as_str()),
                        )
                    })
                    .collect();
                let mut lines = card.title.lines();
                out.push(AgentLine {
                    kind: "permission",
                    text: lines.next().unwrap_or_default().to_owned(),
                    entry: entry_idx,
                    options,
                    depth: 0,
                });
                for line in lines {
                    push_agent_line(&mut out, "permission", line, entry_idx, 1);
                }
            }
            Entry::Notice { text, error } => {
                let kind = if *error { "error" } else { "notice" };
                if text.is_empty() {
                    push_agent_line(&mut out, kind, "", entry_idx, 0);
                }
                for (i, line) in text.lines().enumerate() {
                    push_agent_line(&mut out, kind, line, entry_idx, usize::from(i > 0));
                }
            }
        }
    }
    out
}

fn palette_placeholder(mode: PaletteMode) -> &'static str {
    match mode {
        PaletteMode::Commands => "Type a command",
        PaletteMode::Files => "Search files by name (fuzzy)",
        PaletteMode::GotoLine => "line[:column]",
        PaletteMode::Themes => "Select a color theme (up/down to preview)",
        PaletteMode::Languages => "Select language mode",
        PaletteMode::AgentModels => "Choose a model (free ones first)",
        PaletteMode::AgentPicker => "Choose an AI agent",
        PaletteMode::SaveAs => "path/relative/to/project",
        PaletteMode::Input => "Enter a value; empty restores the default",
        PaletteMode::ContextMenu => "Filter actions",
        PaletteMode::AiMenu => "Filter invented AI actions",
        PaletteMode::Locations => "Filter references",
        PaletteMode::Inspect => "Enter to close",
        PaletteMode::Backends => "Enter to change",
        PaletteMode::Review => "Enter to open; every change needs approval",
        PaletteMode::LspList => "Filter results",
        PaletteMode::OptionPicker => "Choose an option",
        _ => "Filter options",
    }
}

fn palette_managed(mode: PaletteMode) -> bool {
    matches!(
        mode,
        PaletteMode::Settings
            | PaletteMode::AgentSettings
            | PaletteMode::SubAgents
            | PaletteMode::SubAgentSettings
            | PaletteMode::Skills
            | PaletteMode::SkillActions
            | PaletteMode::PluginActions
            | PaletteMode::Plugins
            | PaletteMode::AiMenu
            | PaletteMode::ContextMenu
            | PaletteMode::Locations
            | PaletteMode::Inspect
            | PaletteMode::Backends
            | PaletteMode::Review
            | PaletteMode::LspList
            | PaletteMode::OptionPicker
            | PaletteMode::Keybindings
    )
}

/// Snapshot the whole session for one frame.
pub fn snapshot(app: &App) -> SessionView {
    let tabs: Vec<TabView> = app
        .editors
        .iter()
        .enumerate()
        .map(|(index, e)| {
            let diags = e
                .doc
                .path
                .as_deref()
                .map(|path| app.lsp.diagnostics_for(path))
                .unwrap_or(&[]);
            TabView {
                index,
                title: e.doc.name(),
                path: e.doc.path.clone(),
                dirty: e.doc.is_dirty(),
                active: index == app.active,
                read_only: e.doc.is_read_only(),
                pinned: app.is_pinned(e.doc.id),
                errors: diags.iter().filter(|d| d.severity == 1).count(),
                warnings: diags.iter().filter(|d| d.severity == 2).count(),
                lines: e.doc.len_lines(),
            }
        })
        .collect();

    let explorer: Vec<ExplorerRow> = app
        .explorer
        .entries
        .iter()
        .enumerate()
        .map(|(index, e)| {
            let icon = if e.is_dir {
                crate::icons::folder_icon(
                    app.explorer.expanded.contains(&e.path),
                    app.settings.nerd_font,
                )
            } else {
                crate::icons::file_icon(&e.name, app.settings.nerd_font)
            };
            ExplorerRow {
                index,
                name: e.name.clone(),
                path: e.path.clone(),
                depth: e.depth,
                is_dir: e.is_dir,
                is_archive: e.is_archive,
                expanded: app.explorer.expanded.contains(&e.path),
                selected: index == app.explorer.selected,
                dirty: app.editors.iter().any(|ed| {
                    ed.doc.path.as_deref() == Some(e.path.as_path()) && ed.doc.is_dirty()
                }),
                active: app.editor().and_then(|ed| ed.doc.path.as_deref())
                    == Some(e.path.as_path()),
                icon: icon.glyph,
                icon_color: icon.color,
                git_status: app
                    .scm_rows_cache
                    .iter()
                    .find(|(path, ..)| {
                        app.explorer.root.join(path) == e.path
                    })
                    .map(|(_, status, ..)| status.clone())
                    .unwrap_or_default(),
                diag_count: app.lsp.diagnostics_for(&e.path).len(),
            }
        })
        .collect();

    let palette = app.palette.as_ref().map(|p| {
        let secret =
            p.mode == PaletteMode::Input && app.management.edit.as_ref().is_some_and(|e| e.secret);
        let footer_hint = p
            .filtered
            .get(p.selected)
            .and_then(|scored| p.hints.get(scored.index))
            .cloned()
            .unwrap_or_default();
        PaletteView {
            mode: p.mode,
            title: palette_title(p.mode, app.list_kind),
            input: if secret {
                "\u{2022}".repeat(p.input.chars().count())
            } else {
                p.input.clone()
            },
            cursor: p.cursor,
            input_selected: p.input_selected,
            secret,
            placeholder: palette_placeholder(p.mode),
            footer_hint,
            managed: palette_managed(p.mode),
            selected: p.selected,
            items: p
                .filtered
                .iter()
                .enumerate()
                .map(|(position, scored)| {
                    let meta = p.rows_meta.get(scored.index);
                    PaletteItem {
                        position,
                        label: p.items.get(scored.index).cloned().unwrap_or_default(),
                        hint: p.hints.get(scored.index).cloned().unwrap_or_default(),
                        selected: position == p.selected,
                        match_positions: scored.positions.clone(),
                        description: meta
                            .map(|m| m.description.clone())
                            .unwrap_or_else(|| {
                                p.hints.get(scored.index).cloned().unwrap_or_default()
                            }),
                        category: meta.map(|m| m.category.clone()).unwrap_or_default(),
                        domain: meta
                            .map(|m| m.domain.label().to_string())
                            .unwrap_or_default(),
                        slug: meta.map(|m| m.slug.clone()).unwrap_or_default(),
                        keys: meta.map(|m| m.keys.clone()).unwrap_or_default(),
                        usage: meta.map(|m| m.usage).unwrap_or(0),
                        kind: meta
                            .map(|m| m.kind.label().to_string())
                            .unwrap_or_default(),
                    }
                })
                .collect(),
            chips: if app.preferences.editor.palette_filter_chips
                && p.rows_meta.len() == p.items.len()
                && !p.rows_meta.is_empty()
            {
                crate::core::palette_info::chips(&p.rows_meta, &p.filters)
            } else {
                Vec::new()
            },
            filter_summary: p.filters.summary(),
            total_rows: p.items.len(),
            matched_rows: p.filtered.len() + p.ranked_tail.len(),
            detail: p
                .filtered
                .get(p.selected)
                .and_then(|scored| p.rows_meta.get(scored.index))
                .map(|meta| crate::core::palette_info::detail(meta, &p.rows_meta)),
            size: app.preferences.editor.palette_size.clone(),
            density: app.preferences.editor.palette_density.clone(),
            detail_on: app.preferences.editor.palette_detail,
        }
    });

    let (cursor, selection, line_count, breadcrumbs) = match app.editor() {
        Some(editor) => {
            let cursor = editor.cursor();
            let selection = if editor.sel.is_empty() {
                None
            } else {
                Some((
                    editor.doc.pos(editor.sel.start()),
                    editor.doc.pos(editor.sel.end()),
                ))
            };
            let crumbs = match &editor.doc.path {
                Some(path) => {
                    let rel = path.strip_prefix(&app.explorer.root).unwrap_or(path);
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect()
                }
                None => vec![editor.doc.name()],
            };
            (cursor, selection, editor.doc.len_lines(), crumbs)
        }
        None => ((0, 0), None, 0, Vec::new()),
    };

    let mut breadcrumbs = breadcrumbs;
    if let Some(symbol) = app.breadcrumb_symbol() {
        breadcrumbs.push(symbol);
    }
    let (errors, warnings) = app.lsp.error_warning_counts();
    let status = StatusView {
        branch: app.git_branch.clone(),
        line: cursor.0 + 1,
        col: cursor.1 + 1,
        language: app
            .editor()
            .map(|e| e.language().to_owned())
            .unwrap_or_default(),
        encoding: app
            .editor()
            .map(|e| encoding_label(e.doc.encoding))
            .unwrap_or("UTF-8"),
        line_ending: app
            .editor()
            .map(|e| e.doc.line_ending.label())
            .unwrap_or("LF"),
        indent: app
            .editor()
            .map(|e| e.doc.indent.label())
            .unwrap_or_default(),
        dirty: app.editor().is_some_and(|e| e.doc.is_dirty()),
        errors,
        warnings,
        theme: app.theme.name.clone(),
        focus: focus_label(app.focus),
        agent_state: agent_state_label(&app.agent.state),
        dirty_tabs: app.editors.iter().filter(|e| e.doc.is_dirty()).count(),
        tab_count: app.editors.len(),
        git_changed: app.scm_rows_cache.len(),
        mcp_connected: app
            .mcp_hub_view
            .servers
            .iter()
            .filter(|s| s.status.is_connected())
            .count(),
        mcp_total: app.mcp_hub_view.servers.len(),
        a2a_active: app
            .agent_roster
            .nodes
            .iter()
            .filter(|n| n.status.is_active())
            .count(),
        contracts_open: app
            .agent_contracts
            .iter()
            .filter(|c| !c.state.is_terminal())
            .count(),
        tests_passed: app
            .test_results
            .iter()
            .filter(|r| r.status == crate::core::test_explorer::TestStatus::Passed)
            .count(),
        tests_failed: app
            .test_results
            .iter()
            .filter(|r| r.status == crate::core::test_explorer::TestStatus::Failed)
            .count(),
        cursor_pct: if line_count > 0 {
            (cursor.0 + 1) * 100 / line_count
        } else {
            0
        },
        selection_lines: selection
            .map(|(a, b)| b.0.saturating_sub(a.0) + 1)
            .unwrap_or(0),
        find_matches: app.find.matches.len(),
    };

    SessionView {
        root_name: app.explorer.root_name(),
        root: app.explorer.root.clone(),
        tabs,
        active_tab: app.active,
        breadcrumbs,
        explorer,
        show_sidebar: app.show_sidebar,
        focus: app.focus,
        palette,
        find: FindView {
            visible: app.find.visible,
            show_replace: app.find.show_replace,
            query: app.find.query.clone(),
            replace: app.find.replace.clone(),
            on_replace: app.find.on_replace,
            case_sensitive: app.find.case_sensitive,
            whole_word: app.find.whole_word,
            regex: app.find.regex,
            error: app.find.error,
            match_count: app.find.matches.len(),
            current: app.find.current,
        },
        agent: AgentView {
            visible: app.show_agent,
            expanded: app.agent_expanded,
            state_label: agent_state_label(&app.agent.state),
            working: app.agent.is_working(),
            model_label: app.agent.model_label(),
            context_label: app.agent_context_label(),
            input: app.agent.input.clone(),
            input_cursor: app.agent.cursor,
            lines: agent_lines(app),
            turn_secs: app.agent.turn_started.map(|t| t.elapsed().as_secs()),
            idle_secs: app.agent.idle_for().as_secs(),
        },
        dialog: app.dialog.as_ref().map(|d| DialogView {
            title: d.title.clone(),
            message: d.message.clone(),
            buttons: if matches!(d.action, crate::app::PendingClose::DeleteExplorer(_)) {
                ["Delete", "Keep", "Cancel"]
            } else {
                ["Save", "Don't Save", "Cancel"]
            },
            selected: d.selected,
        }),
        toasts: app
            .toasts
            .iter()
            .map(|t| ToastView {
                text: t.text.clone(),
                kind: t.kind,
            })
            .collect(),
        status,
        theme_name: app.theme.name.clone(),
        quit: app.quit,
        selection,
        cursor,
        line_count,
        zen: app.zen_restore.is_some(),
        reduced_motion: app.reduced_motion,
        zoom: app.zoom,
        bookmark_count: app.bookmarks.len(),
        cursor_line_highlight: app.cursor_line_highlight,
        relative_line_numbers: app.relative_line_numbers,
        bracket_pair_highlight: app.bracket_pair_highlight,
        bracket_pair: if app.bracket_pair_highlight {
            app.editor().and_then(|e| e.bracket_pair())
        } else {
            None
        },
        search: search_view(app),
        terminals: app
            .terminals
            .iter()
            .map(|t| TerminalView {
                id: t.id,
                title: t.title.clone(),
                lines: t.lines.clone(),
                input: t.input.clone(),
                input_cursor: t.input_cursor,
                focused: t.focused,
            })
            .collect(),
        intelli: IntelliView {
            completion: app.lsp.completion.as_ref().map(|c| CompletionView {
                items: c
                    .filtered
                    .iter()
                    .filter_map(|i| c.items.get(*i))
                    .map(|item| (item.label.clone(), item.detail.clone()))
                    .collect(),
                selected: c.selected,
                detail: c
                    .filtered
                    .get(c.selected)
                    .and_then(|i| c.items.get(*i))
                    .map(|item| {
                        if item.documentation.is_empty() {
                            item.detail.clone()
                        } else {
                            item.documentation.clone()
                        }
                    })
                    .unwrap_or_default(),
            }),
            ghost: if app.preferences.intellisense.multiline.desktop {
                app.multiline.current().map(|c| GhostView {
                    text: c.text.clone(),
                    source: c.source.label().to_string(),
                    confidence: c.confidence,
                    grounding_pct: (c.grounding * 100.0) as u32,
                    selected: app.multiline.selected,
                    total: app.multiline.candidates.len(),
                    streaming: app.multiline.streaming,
                    latency_ms: app.multiline.last_latency.as_millis() as u64,
                    opacity: app.preferences.intellisense.multiline.ghost_opacity,
                    italic: app.preferences.intellisense.multiline.ghost_italic,
                    show_confidence: app.preferences.intellisense.multiline.show_confidence,
                })
            } else {
                None
            },
            hover: app.lsp.hover.as_ref().map(|h| h.text.clone()),
            signature: app.lsp.signature.clone(),
            status: app.lsp.status.clone(),
        },
        minimap: app.settings.minimap,
        word_wrap: app.word_wrap(),
        line_numbers: app.settings.line_numbers,
        recent_files: app.recent_files.clone(),
        preview: app.editor().and_then(|e| match &e.doc.preview {
            Some(crate::document::Preview::Image(_)) => Some("image".to_owned()),
            Some(crate::document::Preview::Archive(_)) => Some("archive".to_owned()),
            Some(crate::document::Preview::Text(_)) => Some("preview".to_owned()),
            None => None,
        }),
        crumb_paths: crumb_paths(app),
        scm: scm_view(app),
        tests: tests_view(app),
        splits: splits_view(app),
        data_grid: data_grid_view(app),
        debug: debug_view(app),
        task_output: app.task_output_lines.clone(),
        ai_settings: ai_settings_view(app),
        mcp: mcp_view(app),
        a2a: a2a_view(app),
    }
}

/// UE-328: branch + changed files from the app's SCM caches
/// (populated by the coordinator; snapshot never shells out to git).
fn scm_view(app: &App) -> ScmView {
    ScmView {
        branch: app.scm_branch_cache.clone(),
        rows: app
            .scm_rows_cache
            .iter()
            .map(|(path, status, staged, conflict)| ScmRow {
                path: path.clone(),
                status: status.clone(),
                staged: *staged,
                conflict: *conflict,
            })
            .collect(),
    }
}

/// UE-329: discovered tests joined with structured results, plus any
/// result with no discovered case (so failures are never hidden).
/// Totals count `test_results` only.
fn tests_view(app: &App) -> TestsView {
    use crate::core::test_explorer::{TestStatus, status_for};
    let status_label = |status: TestStatus| match status {
        TestStatus::Passed => "passed",
        TestStatus::Failed => "failed",
        TestStatus::Ignored => "ignored",
        TestStatus::Unknown => "unknown",
    };
    // Same name matching as `status_for`: exact, or the discovered
    // name is the result's last `::` segment.
    let result_for = |name: &str| {
        app.test_results.iter().find(|r| {
            r.name == name
                || r.name.rsplit("::").next() == Some(name)
                || r.name.ends_with(&format!("::{name}"))
        })
    };
    let mut rows: Vec<TestRow> = app
        .test_cases
        .iter()
        .map(|case| {
            let result = result_for(&case.name);
            let mut detail = match result {
                Some(r) if !r.detail.is_empty() => r.detail.clone(),
                _ => format!("{}:{} · {}", case.path, case.line + 1, case.framework),
            };
            if let Some(ms) = result.and_then(|r| r.duration_ms) {
                detail.push_str(&format!(" · {ms:.1}ms"));
            }
            TestRow {
                name: case.name.clone(),
                status: status_label(status_for(case, &app.test_results)).to_owned(),
                detail,
            }
        })
        .collect();
    for result in &app.test_results {
        let matched = app.test_cases.iter().any(|case| {
            result.name == case.name
                || result.name.rsplit("::").next() == Some(case.name.as_str())
                || result.name.ends_with(&format!("::{}", case.name))
        });
        if !matched {
            let mut detail = result.detail.clone();
            if let Some(ms) = result.duration_ms {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str(&format!("{ms:.1}ms"));
            }
            rows.push(TestRow {
                name: result.name.clone(),
                status: status_label(result.status).to_owned(),
                detail,
            });
        }
    }
    let count = |status: TestStatus| {
        app.test_results
            .iter()
            .filter(|r| r.status == status)
            .count()
    };
    TestsView {
        rows,
        passed: count(TestStatus::Passed),
        failed: count(TestStatus::Failed),
        ignored: count(TestStatus::Ignored),
    }
}

/// UE-330: split panes with rects normalized to 0..1. Empty when a
/// single group is open. The active group shows `app.active`; other
/// groups show their remembered editor from `split_group_editors`.
fn splits_view(app: &App) -> Vec<SplitPaneView> {
    if app.split_layout.group_count() <= 1 {
        return Vec::new();
    }
    // Lay out on a large virtual grid, then normalize; the 1-cell
    // divider gap becomes a negligible 1/10000 sliver.
    const GRID: u16 = 10_000;
    app.split_layout
        .rects(crate::core::splits::Rect {
            x: 0,
            y: 0,
            w: GRID,
            h: GRID,
        })
        .into_iter()
        .map(|(group, rect)| {
            let active = group == app.split_layout.active_group;
            let editor_idx = if active {
                app.active
            } else {
                app.split_group_editors
                    .iter()
                    .find(|(g, _)| *g == group)
                    .map(|(_, i)| *i)
                    .unwrap_or(app.active)
            };
            let editor = app.editors.get(editor_idx);
            let lines = editor
                .map(|editor| {
                    let cursor_line = editor.cursor().0;
                    (0..editor.doc.len_lines().min(60))
                        .map(|line| {
                            let hl = editor.hl.line(line);
                            LineView {
                                number: line,
                                text: editor
                                    .doc
                                    .line_str(line)
                                    .trim_end_matches(['\n', '\r'])
                                    .to_owned(),
                                spans: hl
                                    .map(|hl| {
                                        hl.spans
                                            .iter()
                                            .map(|s| SpanView {
                                                start: s.start,
                                                end: s.end,
                                                fg: s.fg,
                                                bold: s.bold,
                                                italic: s.italic,
                                                underline: s.underline,
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default(),
                                is_cursor_line: line == cursor_line,
                                bookmark: false,
                                diag_severity: 0,
                                diag_ranges: Vec::new(),
                                brackets: hl
                                    .map(|hl| {
                                        hl.brackets.iter().map(|b| (b.col, b.depth)).collect()
                                    })
                                    .unwrap_or_default(),
                                change: 0,
                                coverage: 0,
                                // Split panes paint no fold gutter yet.
                                fold: None,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            SplitPaneView {
                group,
                active,
                title: editor.map(|e| e.doc.name()).unwrap_or_default(),
                rect: (
                    rect.x as f32 / GRID as f32,
                    rect.y as f32 / GRID as f32,
                    rect.w as f32 / GRID as f32,
                    rect.h as f32 / GRID as f32,
                ),
                lines,
            }
        })
        .collect()
}

fn crumb_paths(app: &App) -> Vec<(String, PathBuf)> {
    let Some(path) = app.editor().and_then(|e| e.doc.path.clone()) else {
        return Vec::new();
    };
    let rel = path.strip_prefix(&app.explorer.root).unwrap_or(&path);
    let mut cur = app.explorer.root.clone();
    let mut out = vec![(app.explorer.root_name(), cur.clone())];
    for c in rel.components() {
        cur = cur.join(c);
        out.push((c.as_os_str().to_string_lossy().into_owned(), cur.clone()));
    }
    out
}

fn search_view(app: &App) -> SearchView {
    use crate::app::SearchField;
    let s = &app.search;
    let mut rows = Vec::new();
    for (fi, file) in s.results.files.iter().enumerate() {
        let collapsed = s.collapsed.contains(&file.path);
        rows.push(SearchRow {
            is_file: true,
            rel: file.rel.clone(),
            path: file.path.clone(),
            file_index: fi,
            match_index: 0,
            line: 0,
            text: String::new(),
            hit_start: 0,
            hit_end: 0,
            count: file.matches.len(),
            collapsed,
            selected: s.selected == Some((fi, usize::MAX)),
        });
        if !collapsed {
            for (mi, hit) in file.matches.iter().enumerate() {
                rows.push(SearchRow {
                    is_file: false,
                    rel: file.rel.clone(),
                    path: file.path.clone(),
                    file_index: fi,
                    match_index: mi,
                    line: hit.line,
                    text: hit.text.clone(),
                    hit_start: hit.start,
                    hit_end: hit.end,
                    count: 0,
                    collapsed: false,
                    selected: s.selected == Some((fi, mi)),
                });
            }
        }
    }
    let status = if let Some(err) = &s.error_message {
        err.clone()
    } else if s.job.is_some() {
        format!(
            "Searching\u{2026} {} matches in {} files",
            s.results.matches,
            s.results.files.len()
        )
    } else if s.query.is_empty() {
        String::new()
    } else {
        format!(
            "{} matches in {} files{}",
            s.results.matches,
            s.results.files.len(),
            if s.results.truncated {
                " (truncated)"
            } else {
                ""
            }
        )
    };
    SearchView {
        visible: s.visible,
        replace: s.replace,
        query: s.query.clone(),
        replacement: s.replacement.clone(),
        root: s.root.clone(),
        dirs: s.dirs.clone(),
        filter: s.filter.clone(),
        limit: s.limit_input.clone(),
        field: match s.field {
            SearchField::Query => "query",
            SearchField::Replace => "replace",
            SearchField::Root => "root",
            SearchField::Dirs => "dirs",
            SearchField::Filter => "filter",
            SearchField::Limit => "limit",
        },
        case_sensitive: s.case_sensitive,
        whole_word: s.whole_word,
        regex: s.regex,
        error: s.error,
        status,
        rows,
    }
}

/// Make sure syntax highlighting covers `top..=bottom` of the active
/// editor (bounded per frame, like the TUI renderer), then return the
/// visible lines with styled spans.
pub fn visible_lines(app: &mut App, top: usize, count: usize) -> Vec<LineView> {
    // UE-238: folded lines are skipped (computed before the editor
    // borrow below).
    let hidden = app.folded_hidden_lines();
    // UE-278: fold gutter chevrons for the desktop, same marks the
    // TUI paints.
    let (folded_headers, foldable_headers) = app.fold_gutter_marks();
    let bookmarked: Vec<usize> = app
        .editor()
        .and_then(|e| e.doc.path.as_deref())
        .map(|p| app.bookmark_lines(p))
        .unwrap_or_default();
    // UE-331: coverage gutter marks for the active file, keyed by
    // 1-based line. Reports record paths relative to some root, so
    // match by suffix on the root-relative path first, then the full
    // path. Computed before the editor borrow below.
    let coverage_marks: std::collections::BTreeMap<u32, u8> = app
        .coverage_report
        .as_ref()
        .and_then(|report| {
            let path = app.editor().and_then(|e| e.doc.path.as_deref())?;
            let rel = path.strip_prefix(&app.explorer.root).unwrap_or(path);
            report
                .file_by_suffix(&rel.to_string_lossy())
                .or_else(|| report.file_by_suffix(&path.to_string_lossy()))
        })
        .map(|file| {
            use crate::core::coverage::GutterMark;
            file.gutter_marks()
                .into_iter()
                .map(|(line, mark)| {
                    (
                        line,
                        match mark {
                            GutterMark::Covered => 1,
                            GutterMark::Uncovered => 2,
                            GutterMark::PartialBranch => 3,
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let Some(editor) = app.editors.get_mut(app.active) else {
        return Vec::new();
    };
    let total = editor.doc.len_lines();
    if total == 0 || count == 0 {
        return Vec::new();
    }
    let top = top.min(total - 1);
    let bottom = (top + count - 1 + hidden.len()).min(total - 1);
    let syntax_theme = app.theme.syntax.clone();
    let bg = app.theme.palette.bg;
    editor.hl.ensure_view(
        &editor.doc.rope,
        top,
        bottom,
        &syntax_theme,
        bg,
        Instant::now() + std::time::Duration::from_millis(8),
    );
    let cursor_line = editor.cursor().0;
    let changes: Vec<u8> = editor
        .line_changes()
        .iter()
        .map(|c| match c {
            crate::editor::LineChange::None => 0,
            crate::editor::LineChange::Added => 1,
            crate::editor::LineChange::Modified => 2,
            crate::editor::LineChange::DeletedAbove => 3,
        })
        .collect();
    let diags: Vec<(usize, usize, usize, u8)> = editor
        .doc
        .path
        .as_deref()
        .map(|path| {
            app.lsp
                .diagnostics_for(path)
                .iter()
                .map(|d| (d.line, d.col, d.end_col, d.severity))
                .collect()
        })
        .unwrap_or_default();
    (top..total)
        .filter(|line| !hidden.contains(line))
        .take(count)
        .map(|line| {
            let text = editor.doc.line_str(line);
            let spans = editor
                .hl
                .line(line)
                .map(|hl| {
                    hl.spans
                        .iter()
                        .map(|s| SpanView {
                            start: s.start,
                            end: s.end,
                            fg: s.fg,
                            bold: s.bold,
                            italic: s.italic,
                            underline: s.underline,
                        })
                        .collect()
                })
                .unwrap_or_default();
            LineView {
                number: line,
                text: text.trim_end_matches(['\n', '\r']).to_owned(),
                spans,
                is_cursor_line: line == cursor_line,
                bookmark: bookmarked.contains(&line),
                diag_severity: diags
                    .iter()
                    .filter(|d| d.0 == line)
                    .map(|d| d.3)
                    .min()
                    .unwrap_or(0),
                diag_ranges: diags
                    .iter()
                    .filter(|d| d.0 == line)
                    .map(|d| (d.1, d.2.max(d.1 + 1), d.3))
                    .collect(),
                brackets: editor
                    .hl
                    .line(line)
                    .map(|hl| hl.brackets.iter().map(|b| (b.col, b.depth)).collect())
                    .unwrap_or_default(),
                change: changes.get(line).copied().unwrap_or(0),
                coverage: u32::try_from(line + 1)
                    .ok()
                    .and_then(|one_based| coverage_marks.get(&one_based).copied())
                    .unwrap_or(0),
                fold: foldable_headers
                    .contains(&line)
                    .then(|| folded_headers.contains(&line)),
            }
        })
        .collect()
}

/// UE-027: view toggles that must survive across sessions, as one
/// value the session file can store/restore atomically. The app's
/// save/restore already carries these keys in its `view` object;
/// this is the single definition of the key set, defaults, and
/// clamping so save and restore cannot drift apart. Coordinator
/// wiring: build the saved `view` object from [`ViewToggles::to_pairs`]
/// and restore via [`ViewToggles::from_pairs`], and call
/// `save_session()` immediately in the toggle/zoom dispatch arms so
/// a crash does not lose a toggle made since the last quit/focus save.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewToggles {
    pub cursor_line_highlight: bool,
    pub relative_line_numbers: bool,
    pub bracket_pair_highlight: bool,
    pub reduced_motion: bool,
    pub zoom: f32,
}

impl Default for ViewToggles {
    fn default() -> Self {
        Self {
            cursor_line_highlight: true,
            relative_line_numbers: false,
            bracket_pair_highlight: true,
            reduced_motion: false,
            zoom: 1.0,
        }
    }
}

impl ViewToggles {
    pub fn capture(app: &App) -> Self {
        Self {
            cursor_line_highlight: app.cursor_line_highlight,
            relative_line_numbers: app.relative_line_numbers,
            bracket_pair_highlight: app.bracket_pair_highlight,
            reduced_motion: app.reduced_motion,
            zoom: app.zoom,
        }
    }

    pub fn apply(&self, app: &mut App) {
        app.cursor_line_highlight = self.cursor_line_highlight;
        app.relative_line_numbers = self.relative_line_numbers;
        app.bracket_pair_highlight = self.bracket_pair_highlight;
        app.reduced_motion = self.reduced_motion;
        app.zoom = self.zoom.clamp(0.5, 2.5);
    }

    /// Stable session-file pairs (`key`, string value).
    pub fn to_pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            (
                "cursor_line_highlight",
                self.cursor_line_highlight.to_string(),
            ),
            (
                "relative_line_numbers",
                self.relative_line_numbers.to_string(),
            ),
            (
                "bracket_pair_highlight",
                self.bracket_pair_highlight.to_string(),
            ),
            ("reduced_motion", self.reduced_motion.to_string()),
            ("zoom", format!("{:.3}", self.zoom)),
        ]
    }

    /// Restore from saved pairs. Unknown keys and unparseable values
    /// keep the default for that toggle (a hand-edited or older
    /// session file must never reset the rest); zoom is clamped to
    /// the same 0.5..=2.5 range the zoom commands enforce.
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut out = Self::default();
        for (key, value) in pairs {
            match key {
                "cursor_line_highlight" => {
                    if let Ok(v) = value.parse() {
                        out.cursor_line_highlight = v;
                    }
                }
                "relative_line_numbers" => {
                    if let Ok(v) = value.parse() {
                        out.relative_line_numbers = v;
                    }
                }
                "bracket_pair_highlight" => {
                    if let Ok(v) = value.parse() {
                        out.bracket_pair_highlight = v;
                    }
                }
                "reduced_motion" => {
                    if let Ok(v) = value.parse() {
                        out.reduced_motion = v;
                    }
                }
                "zoom" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.zoom = v.clamp(0.5, 2.5);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// UE-231: cursor-follow scroll in *visual* (wrapped) rows for the
/// desktop. The old follow compared line numbers against `body_rows`,
/// so a cursor on a later wrapped row of a long line could sit below
/// the painted rows while its line number looked "in view".
///
/// `row_count(line)` is the number of visual rows that line paints
/// (1 when wrap is off, `wrap_line(..).len()` when on; folded-hidden
/// lines should report 0). Returns the new `scroll_top` line: the
/// smallest move that puts the cursor's visual row inside
/// `body_rows` rows starting at the top line's first row. When the
/// cursor's own segment index is >= `body_rows` (one line taller
/// than the viewport) the top lands on the cursor line and the
/// caller must also apply a segment offset (`scroll_seg`) — a
/// line-only top cannot express that position.
pub fn visual_scroll_follow(
    scroll_top: usize,
    cursor_line: usize,
    cursor_seg: usize,
    body_rows: usize,
    row_count: impl Fn(usize) -> usize,
) -> usize {
    let body_rows = body_rows.max(1);
    if cursor_line < scroll_top {
        return cursor_line;
    }
    // Visual offset of the cursor row from the top line's first row,
    // capped just past the viewport so long documents stay O(viewport).
    let mut offset = cursor_seg;
    for line in scroll_top..cursor_line {
        offset = offset.saturating_add(row_count(line));
        if offset >= body_rows {
            break;
        }
    }
    if offset < body_rows {
        return scroll_top;
    }
    // Advance the top until the cursor row fits, never past the
    // cursor line itself.
    let mut top = scroll_top;
    let mut excess = offset + 1 - body_rows;
    while top < cursor_line && excess > 0 {
        excess = excess.saturating_sub(row_count(top).max(1));
        top += 1;
    }
    top
}

/// UE-231: segment-aware cursor-follow. Like
/// [`visual_scroll_follow`] but the window start is
/// `(scroll_top, scroll_seg)` — first visible wrapped segment of
/// the top line — so a single line taller than the viewport can
/// be followed row by row instead of pinning its first segment.
/// Returns the new `(scroll_top, scroll_seg)`; smallest move that
/// puts the cursor's visual row inside `body_rows`.
pub fn visual_scroll_follow_seg(
    scroll_top: usize,
    scroll_seg: usize,
    cursor_line: usize,
    cursor_seg: usize,
    body_rows: usize,
    row_count: impl Fn(usize) -> usize,
) -> (usize, usize) {
    let body_rows = body_rows.max(1);
    if cursor_line < scroll_top || (cursor_line == scroll_top && cursor_seg < scroll_seg) {
        // Above the window: cursor becomes the first row, unless its
        // own segment is deep in a tall line, then it sits at the
        // bottom row so preceding context stays visible.
        return if cursor_seg >= body_rows {
            (cursor_line, cursor_seg + 1 - body_rows)
        } else {
            (cursor_line, 0)
        };
    }
    // Visual offset of the cursor row from the window's first row.
    let mut offset = cursor_seg;
    if cursor_line == scroll_top {
        offset -= scroll_seg;
    } else {
        offset += row_count(scroll_top).saturating_sub(scroll_seg);
        for line in scroll_top + 1..cursor_line {
            offset = offset.saturating_add(row_count(line));
            if offset >= body_rows { break; }
        }
    }
    if offset < body_rows {
        return (scroll_top, scroll_seg);
    }
    // Below the window: walk back from the cursor filling
    // body_rows-1 rows above it (its own earlier segments first,
    // then whole preceding lines, then a partial line).
    let mut above = body_rows - 1;
    if cursor_seg >= above {
        return (cursor_line, cursor_seg - above);
    }
    above -= cursor_seg;
    let mut top = cursor_line;
    while top > 0 && above > 0 {
        top -= 1;
        let rows = row_count(top).max(1);
        if rows > above {
            return (top, rows - above);
        }
        above -= rows;
    }
    (top, 0)
}

/// UE-275/284/331: prime syntax highlighting for inactive split
/// panes so their snapshot lines carry styled spans, not plain
/// text. `snapshot` is `&App` and cannot force highlighting; the
/// desktop calls this (`&mut App`) before snapshotting. The
/// round-40 [`PaneSpanCache`](crate::core::splits::PaneSpanCache)
/// gates the work: a pane whose (buffer, revision, window) key is
/// cached is skipped entirely; on a miss the pane editor's
/// highlighter is ensured for the snapshot window (first 60
/// lines, bounded per pane) and the resulting spans are cached.
/// Revision folds in document version + theme name, so edits and
/// theme switches invalidate. Returns panes primed this call.
pub fn prime_inactive_pane_spans(
    app: &mut App,
    cache: &mut crate::core::splits::PaneSpanCache<SpanView>,
) -> usize {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    if app.split_layout.group_count() <= 1 {
        cache.retain_layout_groups(&app.split_layout);
        return 0;
    }
    cache.retain_layout_groups(&app.split_layout);
    let mut primed = 0;
    for group in app.split_layout.inactive_groups() {
        let Some(editor_idx) = app
            .split_group_editors
            .iter()
            .find(|(g, _)| *g == group)
            .map(|(_, i)| *i)
        else { continue };
        let Some(editor) = app.editors.get(editor_idx) else { continue };
        let line_count = editor.doc.len_lines().min(60);
        if line_count == 0 { continue; }
        let mut hasher = DefaultHasher::new();
        editor.doc.path.hash(&mut hasher);
        editor_idx.hash(&mut hasher);
        let buffer_id = hasher.finish();
        let mut hasher = DefaultHasher::new();
        editor.doc.version.hash(&mut hasher);
        app.theme.name.hash(&mut hasher);
        let key = crate::core::splits::PaneBufferKey {
            buffer_id,
            revision: hasher.finish(),
            first_line: 0,
            line_count,
        };
        if cache.get(group, &key).is_some() { continue; }
        let syntax_theme = app.theme.syntax.clone();
        let bg = app.theme.palette.bg;
        let editor = &mut app.editors[editor_idx];
        editor.hl.ensure_view(
            &editor.doc.rope,
            0,
            line_count - 1,
            &syntax_theme,
            bg,
            Instant::now() + std::time::Duration::from_millis(8),
        );
        let spans: Vec<Vec<SpanView>> = (0..line_count)
            .map(|line| {
                editor.hl.line(line).map(|hl| {
                    hl.spans.iter().map(|sp| SpanView {
                        start: sp.start, end: sp.end, fg: sp.fg,
                        bold: sp.bold, italic: sp.italic, underline: sp.underline,
                    }).collect()
                }).unwrap_or_default()
            })
            .collect();
        cache.get_or_compute(group, key, || spans);
        primed += 1;
    }
    primed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_toggles_round_trip_and_clamp() {
        let toggles = ViewToggles {
            cursor_line_highlight: false,
            relative_line_numbers: true,
            bracket_pair_highlight: false,
            reduced_motion: true,
            zoom: 1.75,
        };
        let pairs = toggles.to_pairs();
        let back = ViewToggles::from_pairs(pairs.iter().map(|(k, v)| (*k, v.as_str())));
        assert_eq!(back, toggles);
        // Malformed/unknown entries keep defaults; zoom clamps.
        let restored = ViewToggles::from_pairs([
            ("cursor_line_highlight", "maybe"),
            ("zoom", "99"),
            ("nonsense", "true"),
        ]);
        assert!(restored.cursor_line_highlight, "default kept");
        assert_eq!(restored.zoom, 2.5);
        let restored = ViewToggles::from_pairs([("zoom", "NaN")]);
        assert_eq!(restored.zoom, 1.0, "non-finite zoom rejected");
    }

    #[test]
    fn visual_scroll_follow_counts_wrapped_rows() {
        // Lines 0.. paint 1 row each except line 2, which wraps to 10.
        let rows = |line: usize| if line == 2 { 10 } else { 1 };
        // Cursor on line 3 with a 5-row body: line-based follow would
        // keep top=0 (3 < 5) but the cursor paints at visual row 12.
        assert_eq!(visual_scroll_follow(0, 3, 0, 5, rows), 3);
        // Cursor on wrapped segment 7 of line 2, body 5: top lands on
        // the cursor line (caller applies scroll_seg for the rest).
        assert_eq!(visual_scroll_follow(0, 2, 7, 5, rows), 2);
        // Already visible: no move. Above the top: jump to cursor.
        assert_eq!(visual_scroll_follow(0, 1, 0, 5, rows), 0);
        assert_eq!(visual_scroll_follow(9, 4, 0, 5, rows), 4);
        // Wrap off (every line 1 row) matches the old line follow.
        assert_eq!(visual_scroll_follow(0, 7, 0, 5, |_| 1), 3);
        assert_eq!(visual_scroll_follow(3, 7, 0, 5, |_| 1), 3);
    }


    #[test]
    fn visual_scroll_follow_seg_handles_tall_line() {
        // Line 2 wraps to 10 rows, others 1; body 5.
        let rows = |line: usize| if line == 2 { 10 } else { 1 };
        // Cursor seg 7 of tall line from top: window starts seg 3,
        // cursor on bottom row.
        assert_eq!(visual_scroll_follow_seg(0, 0, 2, 7, 5, rows), (2, 3));
        // Already visible inside tall line: no move.
        assert_eq!(visual_scroll_follow_seg(2, 3, 2, 7, 5, rows), (2, 3));
        // Cursor above window segment: jump up, cursor first row.
        assert_eq!(visual_scroll_follow_seg(2, 3, 2, 1, 5, rows), (2, 0));
        // Cursor below tall line: walk back through its segments.
        assert_eq!(visual_scroll_follow_seg(0, 0, 3, 0, 5, rows), (2, 6));
        // Wrap off matches line follow.
        assert_eq!(visual_scroll_follow_seg(0, 0, 7, 0, 5, |_| 1), (3, 0));
        assert_eq!(visual_scroll_follow_seg(3, 0, 7, 0, 5, |_| 1), (3, 0));
    }

    #[test]
    fn wide_char_display_columns_are_not_one_per_char() {
        // UE-231: the shared display_col the desktop should use counts
        // wide chars as 2 and expands tabs; the desktop's local
        // 1-per-char closure did not.
        assert_eq!(crate::editor::display_col("a\u{4e16}b", 2, 4), 3);
        assert_eq!(crate::editor::display_col("\tb", 1, 4), 4);
    }

    #[test]
    fn snapshot_of_empty_app_is_coherent() {
        let root = std::env::temp_dir().join("termed-core-session-test");
        let _ = std::fs::create_dir_all(&root);
        let app = App::new(root, Vec::new(), "Visual Studio Dark", false);
        let view = snapshot(&app);
        assert_eq!(view.theme_name, app.theme.name);
        assert_eq!(view.status.theme, app.theme.name);
        assert!(view.palette.is_none());
        // AI/MCP/A2A snapshot views are populated from config + hub
        // state even with nothing discovered or delegated yet.
        assert!(!view.ai_settings.rows.is_empty());
        assert!(view.ai_settings.summary.contains("autonomy"));
        assert!(view.mcp.servers.is_empty());
        assert!(view.mcp.sampling_line.contains("sampling"));
        assert!(view.a2a.peers.is_empty());
        assert!(view.a2a.contract_defaults_line.contains("deadline"));
    }

    #[test]
    fn mcp_snapshot_overlays_persisted_policy() {
        use crate::core::mcp_hub::{McpServerView, McpToolView, Transport};
        let root = std::env::temp_dir().join("termed-core-session-mcp-test");
        let _ = std::fs::create_dir_all(&root);
        let mut app = App::new(root, Vec::new(), "Visual Studio Dark", false);
        let mut server = McpServerView::new(
            "fs",
            Transport::Stdio {
                command: "mcp-fs".into(),
            },
        );
        server.tools.push(McpToolView::new("read_file", "read"));
        server.tools.push(McpToolView::new("write_file", "write"));
        app.mcp_hub_view.add_server(server);
        app.preferences.agent.ai.mcp.toggle_tool("fs", "write_file");
        app.preferences.agent.ai.mcp.cycle_sampling_budget("fs");
        let view = snapshot(&app);
        assert_eq!(view.mcp.servers.len(), 1);
        let row = &view.mcp.servers[0];
        assert!(row.enabled);
        assert!(row.tools[0].enabled);
        assert!(!row.tools[1].enabled);
        assert_eq!(row.sampling_budget, "$1.00");
        assert_eq!(row.authority_ceiling, "execute");
    }
}

/// UE-345: cap grid rows in the snapshot; total stays exact.
fn data_grid_view(app: &App) -> DataGridView {
    match &app.data_table {
        Some(table) => DataGridView {
            source: app.data_table_source.clone(),
            headers: table.headers.clone(),
            rows: table.rows.iter().take(200).cloned().collect(),
            total_rows: table.rows.len(),
        },
        None => DataGridView::default(),
    }
}

/// UE-346: session state label, stopped location, breakpoint labels
/// and watch displays — snapshot only, no DAP calls per frame.
fn debug_view(app: &App) -> DebugView {
    DebugView {
        session_label: match &app.dap_session {
            Some(session) => format!("{:?}", session.state()),
            None => "no session".to_string(),
        },
        stopped: app
            .dap_stopped
            .as_ref()
            .map(|(path, line)| format!("{path}:{}", line + 1)),
        breakpoints: app
            .breakpoints
            .breakpoints
            .iter()
            .map(|b| b.label())
            .collect(),
        watches: app
            .debug_console
            .watches
            .watches()
            .iter()
            .map(|w| w.display())
            .collect(),
    }
}
