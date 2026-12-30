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
}

#[derive(Clone, Debug)]
pub struct PaletteView {
    pub mode: PaletteMode,
    pub title: &'static str,
    pub input: String,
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
    pub lines: Vec<AgentLine>,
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
}

fn palette_title(mode: PaletteMode) -> &'static str {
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
    for entry in &app.agent.entries {
        match entry {
            Entry::User(text) => out.push(AgentLine {
                kind: "user",
                text: text.clone(),
            }),
            Entry::Agent(text) => out.push(AgentLine {
                kind: "agent",
                text: text.clone(),
            }),
            Entry::Thought(text) => out.push(AgentLine {
                kind: "thought",
                text: text.clone(),
            }),
            Entry::Tool(card) => {
                let mut text = format!("{} — {:?}", card.title, card.status);
                if let Some(body) = &card.text {
                    if !body.is_empty() {
                        text.push('\n');
                        text.push_str(body);
                    }
                }
                out.push(AgentLine { kind: "tool", text });
            }
            Entry::Plan(items) => {
                let text = items
                    .iter()
                    .map(|(title, status)| format!("{status:?}  {title}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                out.push(AgentLine { kind: "plan", text });
            }
            Entry::Permission(card) => {
                let options = card
                    .options
                    .iter()
                    .map(|(_, label, _)| label.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ");
                out.push(AgentLine {
                    kind: "permission",
                    text: format!("{}\n{options}", card.title),
                });
            }
            Entry::Notice { text, error } => out.push(AgentLine {
                kind: if *error { "error" } else { "notice" },
                text: text.clone(),
            }),
        }
    }
    out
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
        .map(|(index, e)| ExplorerRow {
            index,
            name: e.name.clone(),
            path: e.path.clone(),
            depth: e.depth,
            is_dir: e.is_dir,
            is_archive: e.is_archive,
            expanded: app.explorer.expanded.contains(&e.path),
            selected: index == app.explorer.selected,
        })
        .collect();

    let palette = app.palette.as_ref().map(|p| PaletteView {
        mode: p.mode,
        title: palette_title(p.mode),
        input: p.input.clone(),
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
            })
            .collect(),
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
            lines: agent_lines(app),
        },
        dialog: app.dialog.as_ref().map(|d| DialogView {
            title: d.title.clone(),
            message: d.message.clone(),
            buttons: ["Save", "Don't Save", "Cancel"],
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
    }
}

/// Make sure syntax highlighting covers `top..=bottom` of the active
/// editor (bounded per frame, like the TUI renderer), then return the
/// visible lines with styled spans.
pub fn visible_lines(app: &mut App, top: usize, count: usize) -> Vec<LineView> {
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
    let bottom = (top + count - 1).min(total - 1);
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
    (top..=bottom)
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
