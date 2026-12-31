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
pub struct IntelliView {
    pub completion: Option<CompletionView>,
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
    pub kind: &'static str,
    pub text: String,
    /// Transcript entry index (permission buttons answer by entry).
    pub entry: usize,
    /// Permission options (option id, label, chosen).
    pub options: Vec<(String, String, bool)>,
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

/// Flatten agent transcript entries to plain lines both surfaces can show.
/// Rich rendering (faces, paper post, diffs) stays surface-specific; the
/// content and order come from here.
fn agent_lines(app: &App) -> Vec<AgentLine> {
    let mut out = Vec::new();
    for (entry_idx, entry) in app.agent.entries.iter().enumerate() {
        let (kind, text, options) = match entry {
            Entry::User(text) => ("user", text.clone(), Vec::new()),
            Entry::Agent(text) => ("agent", text.clone(), Vec::new()),
            Entry::Thought(text) => ("thought", text.clone(), Vec::new()),
            Entry::Tool(card) => {
                let mut text = format!("{} — {:?}", card.title, card.status);
                if let Some(body) = &card.text {
                    if !body.is_empty() {
                        text.push('\n');
                        text.push_str(body);
                    }
                }
                ("tool", text, Vec::new())
            }
            Entry::Plan(items) => (
                "plan",
                items
                    .iter()
                    .map(|(title, status)| format!("{status:?}  {title}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Vec::new(),
            ),
            Entry::Permission(card) => (
                "permission",
                card.title.clone(),
                card.options
                    .iter()
                    .map(|(id, label, _)| {
                        (
                            id.clone(),
                            label.clone(),
                            card.chosen.as_deref() == Some(id.as_str()),
                        )
                    })
                    .collect(),
            ),
            Entry::Notice { text, error } => (
                if *error { "error" } else { "notice" },
                text.clone(),
                Vec::new(),
            ),
        };
        out.push(AgentLine {
            kind,
            text,
            entry: entry_idx,
            options,
        });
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
        .map(|(index, e)| TabView {
            index,
            title: e.doc.name(),
            path: e.doc.path.clone(),
            dirty: e.doc.is_dirty(),
            active: index == app.active,
            read_only: e.doc.is_read_only(),
            pinned: app.is_pinned(e.doc.id),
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
            dirty: app
                .editors
                .iter()
                .any(|ed| ed.doc.path.as_deref() == Some(e.path.as_path()) && ed.doc.is_dirty()),
            active: app.editor().and_then(|ed| ed.doc.path.as_deref()) == Some(e.path.as_path()),
            icon: icon.glyph,
            icon_color: icon.color,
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
                .map(|(position, scored)| PaletteItem {
                    position,
                    label: p.items.get(scored.index).cloned().unwrap_or_default(),
                    hint: p.hints.get(scored.index).cloned().unwrap_or_default(),
                    selected: position == p.selected,
                    match_positions: scored.positions.clone(),
                })
                .collect(),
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
    }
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
    let bookmarked: Vec<usize> = app
        .editor()
        .and_then(|e| e.doc.path.as_deref())
        .map(|p| app.bookmark_lines(p))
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
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_of_empty_app_is_coherent() {
        let root = std::env::temp_dir().join("termed-core-session-test");
        let _ = std::fs::create_dir_all(&root);
        let app = App::new(root, Vec::new(), "Visual Studio Dark", false);
        let view = snapshot(&app);
        assert_eq!(view.theme_name, app.theme.name);
        assert_eq!(view.status.theme, app.theme.name);
        assert!(view.palette.is_none());
    }
}
