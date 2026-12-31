//! Floating UI: command palette / quick open, find & replace widget,
//! confirmation dialog and toast notifications.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType, Borders, Widget};
use unicode_width::UnicodeWidthChar;

use super::util::{bold, ellipsize, fg, fgbg, fill, put, put_char, shadow, width, wrap_text};
use crate::app::{App, Focus, ListKind, PaletteMode, ToastKind};
use crate::icons;
use crate::theme::mix;

fn panel(buf: &mut Buffer, r: Rect, border: Color, bg: Color, title: Option<&str>) {
    shadow(buf, Rect::new(r.x + 1, r.bottom(), r.width, 1));
    shadow(buf, Rect::new(r.right(), r.y + 1, 1, r.height));
    fill(buf, r, bg);
    let mut b = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border).bg(bg))
        .style(Style::default().bg(bg));
    if let Some(t) = title {
        b = b
            .title(format!(" {t} "))
            .title_style(Style::default().fg(border).add_modifier(Modifier::BOLD));
    }
    b.render(r, buf);
}

/// Draw an editable single-line field; returns the caret position.
#[allow(clippy::too_many_arguments)]
fn input(
    buf: &mut Buffer,
    r: Rect,
    text: &str,
    cursor: usize,
    placeholder: &str,
    fgc: Color,
    dim: Color,
    bg: Color,
) -> Position {
    fill(buf, r, bg);
    let w = r.width.saturating_sub(1) as usize;
    let before: usize = text
        .chars()
        .take(cursor)
        .map(|c| c.width().unwrap_or(0))
        .sum();
    let skip_w = before.saturating_sub(w);
    let mut skipped = 0;
    let visible: String = text
        .chars()
        .skip_while(|c| {
            let keep = skipped >= skip_w;
            if !keep {
                skipped += c.width().unwrap_or(0);
            }
            !keep
        })
        .collect();
    if text.is_empty() {
        put(
            buf,
            r.x,
            r.y,
            placeholder,
            fgbg(dim, bg).add_modifier(Modifier::ITALIC),
            r.right(),
        );
    } else {
        put(buf, r.x, r.y, &visible, fgbg(fgc, bg), r.right());
    }
    Position::new(r.x + (before - skip_w) as u16, r.y)
}

pub fn render_palette(
    buf: &mut Buffer,
    screen: Rect,
    app: &mut App,
    pal: &crate::theme::Palette,
) -> Option<Position> {
    let nerd = app.settings.nerd_font;
    let (cur_line, total_lines) = app
        .editor()
        .map(|e| (e.cursor().0 + 1, e.doc.len_lines()))
        .unwrap_or((0, 0));
    let compact = app.compact;
    // Rows taken at the bottom by the toolbar and status bar.
    let reserved = 1 + if app.toolbar_visible() { 2 } else { 0 };
    let edit = app.management.edit.clone();
    let list_kind = app.list_kind;
    let p = app.palette.as_mut()?;
    let managed = matches!(
        p.mode,
        PaletteMode::AiMenu
            | PaletteMode::ContextMenu
            | PaletteMode::Locations
            | PaletteMode::Inspect
            | PaletteMode::Review
            | PaletteMode::Backends
            | PaletteMode::Settings
            | PaletteMode::AgentSettings
            | PaletteMode::SubAgents
            | PaletteMode::SubAgentSettings
            | PaletteMode::Skills
            | PaletteMode::SkillActions
            | PaletteMode::PluginActions
            | PaletteMode::PluginCommands
            | PaletteMode::ConfirmRemoveSkill
            | PaletteMode::ConfirmRemoveSubAgent
            | PaletteMode::LspList
            | PaletteMode::OptionPicker
    );
    let footer_h = if managed { 3 } else { 0 };
    // Phones: edge-to-edge sheet just under the title bar.
    let (w, x, top) = if compact {
        let w = screen.width.saturating_sub(2).max(10);
        (w, screen.x + 1, screen.y + 1)
    } else {
        // Settings/managed panels carry long label+value rows and 100+
        // entries: give them the width and height the screen allows
        // instead of the command palette's compact box.
        let max_w = if managed { 120 } else { 90 };
        let w = (screen.width.saturating_sub(8))
            .clamp(30, max_w)
            .min(screen.width);
        (w, screen.x + (screen.width - w) / 2, screen.y + 2)
    };
    let list_rows = match p.mode {
        PaletteMode::GotoLine | PaletteMode::SaveAs => 1,
        PaletteMode::Input => 4.min(
            screen
                .height
                .saturating_sub(top + 4 + reserved + footer_h)
                .max(1),
        ),
        _ => (p.filtered.len() as u16)
            .clamp(1, if managed { 24 } else { 14 })
            .min(
                screen
                    .height
                    .saturating_sub(top + 4 + reserved + footer_h)
                    .max(1),
            ),
    };
    let h = list_rows + 4 + footer_h;
    let r = Rect::new(x, top, w, h);
    let title = match p.mode {
        PaletteMode::Commands => "Command Palette",
        PaletteMode::Files => "Go to File",
        PaletteMode::GotoLine => "Go to Line",
        PaletteMode::Themes => "Color Theme",
        PaletteMode::Languages => "Language Mode",
        PaletteMode::AgentModels => "Agent Model",
        PaletteMode::AgentPicker => "AI Agent",
        PaletteMode::SaveAs => "Save As",
        PaletteMode::Plugins | PaletteMode::PluginActions | PaletteMode::PluginCommands => {
            "Plugins"
        }
        PaletteMode::Settings => "Settings · User",
        PaletteMode::AgentSettings => "AI Agent Configuration",
        PaletteMode::SubAgents | PaletteMode::SubAgentSettings => {
            "Sub-agents · Built-in Specialists"
        }
        PaletteMode::Skills | PaletteMode::SkillActions => "Skills",
        PaletteMode::Input => edit
            .as_ref()
            .map(|e| e.title.as_str())
            .unwrap_or("Edit Setting"),
        PaletteMode::ConfirmRemoveSkill => "Delete Skill?",
        PaletteMode::ConfirmRemoveSubAgent => "Delete Sub-agent?",
        PaletteMode::ContextMenu => "Editor Context Menu",
        PaletteMode::Locations => "References",
        PaletteMode::Inspect => "Symbol Inspection",
        PaletteMode::Backends => "Backends & Services",
        PaletteMode::Review => "Unattended Review · nothing applied",
        PaletteMode::LspList => "IntelliSense",
        PaletteMode::OptionPicker => app
            .management
            .picker
            .as_ref()
            .map(|p| p.title.as_str())
            .unwrap_or("Choose"),
        PaletteMode::Keybindings => "Keyboard Shortcuts · Enter runs the command",
        PaletteMode::Bookmarks => "Bookmarks · Enter jumps",
        PaletteMode::OpenEditors => "Open Editors · Enter switches",
        PaletteMode::AiMenu => "Invented AI Actions · Enter runs via agent",
        PaletteMode::List => match list_kind {
            ListKind::Info => "Info · Enter selects",
            ListKind::Scm => "Source Control · Enter selects",
            ListKind::Branches => "Branches · Enter switches",
            ListKind::Stash => "Stash · Enter selects",
            ListKind::History => "History · Enter selects",
            ListKind::Macros => "Macros · Enter plays",
            ListKind::MacroDelete => "Delete Macro · Enter deletes",
            ListKind::Keybindings => "User Keybindings · Enter selects",
            ListKind::Symbols => "Workspace Symbols · Enter jumps",
            ListKind::Tests => "Tests · Enter runs",
            ListKind::Breakpoints => "Breakpoints · Enter jumps",
            ListKind::Launch => "Launch Configurations · Enter selects",
            ListKind::DataColumns => "Data Columns · Enter selects",
            ListKind::Perf => "Performance · Enter selects",
            ListKind::LaunchLive => "Launch Live · Enter selects",
            ListKind::DebugStack => "Debug Call Stack · Enter jumps",
            ListKind::DebugVars => "Debug Variables · Enter selects",
            ListKind::Hunks => "Diff Hunks · Enter selects",
            ListKind::Conflicts => "Merge Conflicts · Enter resolves",
            ListKind::ConflictResolve => "Resolve Conflict · Enter applies",
            ListKind::References => "References · Enter jumps",
            ListKind::RenamePlan => "Rename Preview · Enter applies",
            ListKind::TestStatus => "Test Status · Enter selects",
            ListKind::Tasks => "Tasks · Enter runs",
            ListKind::Problems => "Problems · Enter jumps",
            ListKind::HttpRequests => "HTTP Requests · Enter sends",
            ListKind::HttpCurl => "HTTP as cURL · Enter copies",
            ListKind::DataExport => "Data Export · Enter exports",
            ListKind::MacroEdit => "Edit Macro · Enter selects",
            ListKind::MacroSteps => "Macro Steps · Enter selects",
            ListKind::MacroExport => "Export Macro · Enter exports",
            ListKind::ThemeFix => "Theme Fixes · Enter applies",
            ListKind::ThemeCss => "Theme CSS · Enter selects",
            ListKind::Profiles => "Profiles · Enter switches",
        },
    };
    panel(buf, r, pal.accent, pal.popup_bg, Some(title));

    // Input row.
    let (prompt, placeholder) = match p.mode {
        PaletteMode::Commands => ("›", "Type a command · Alt+letter to run"),
        PaletteMode::Files => ("⌕", "Search files by name (fuzzy)"),
        PaletteMode::GotoLine => (":", "line[:column]"),
        PaletteMode::Themes => ("◐", "Select a color theme (↑↓ to preview)"),
        PaletteMode::Languages => ("{}", "Select language mode"),
        PaletteMode::AgentModels => ("✦", "Choose a model (free ones first)"),
        PaletteMode::AgentPicker => ("✦", "Choose an AI agent"),
        PaletteMode::SaveAs => ("⤓", "path/relative/to/project"),
        PaletteMode::Input => ("›", "Enter a value; empty restores the default"),
        PaletteMode::ContextMenu => ("»", "Filter actions · Enter to run · Esc to close"),
        PaletteMode::AiMenu => ("✦", "Filter invented actions · Enter to run · Esc to close"),
        PaletteMode::Locations => ("≡", "Filter references · Enter to jump"),
        PaletteMode::Inspect => ("?", "Enter to close"),
        PaletteMode::Backends => ("⚙", "Enter to change · Esc to close"),
        PaletteMode::Review => ("!", "Enter to open · every change needs approval"),
        PaletteMode::LspList => ("✦", "Filter · Enter to select · Esc to close"),
        PaletteMode::OptionPicker => ("▾", "↑↓ choose · Enter select · Esc back"),
        _ => ("⚙", "Filter options · ↑↓ · Enter to select · Esc to close"),
    };
    let iy = r.y + 1;
    let field = Rect::new(r.x + 2, iy, r.width.saturating_sub(4), 1);
    fill(buf, field, pal.input_bg);
    put(
        buf,
        field.x + 1,
        iy,
        prompt,
        bold(fgbg(pal.accent, pal.input_bg)),
        field.right(),
    );
    let px = field.x + width(prompt) + 2;
    let secret = p.mode == PaletteMode::Input && edit.as_ref().is_some_and(|e| e.secret);
    let masked = if secret {
        "•".repeat(p.input.chars().count())
    } else {
        String::new()
    };
    let display = if secret {
        masked.as_str()
    } else {
        p.input.as_str()
    };
    // Palette cursors are character offsets. A secret is masked one bullet
    // per character, so its caret uses the same offset; slicing at a character
    // offset as though it were a byte offset can panic for non-ASCII secrets.
    let cursor = p.cursor.min(p.input.chars().count());
    let caret = input(
        buf,
        Rect::new(px, iy, field.right().saturating_sub(px + 1), 1),
        display,
        cursor,
        placeholder,
        pal.popup_fg,
        pal.popup_dim,
        pal.input_bg,
    );
    if p.input_selected {
        for x in px..field.right().saturating_sub(1) {
            if let Some(cell) = buf.cell_mut((x, iy)) {
                cell.set_style(Style::default().add_modifier(Modifier::REVERSED));
            }
        }
    }
    // Separator.
    let sep = "─".repeat(r.width.saturating_sub(2) as usize);
    put(
        buf,
        r.x + 1,
        iy + 1,
        &sep,
        fgbg(pal.border, pal.popup_bg),
        r.right() - 1,
    );

    let list = Rect::new(r.x + 1, iy + 2, r.width.saturating_sub(2), list_rows);
    app.layout.palette_list = list;
    match p.mode {
        PaletteMode::Input => {
            let hint = edit.as_ref().map(|e| e.hint.as_str()).unwrap_or("");
            let text = format!("Enter: save · Esc: cancel · Ctrl+A: select all\n{hint}");
            for (row, line) in wrap_text(&text, list.width.saturating_sub(4) as usize)
                .into_iter()
                .take(list_rows as usize)
                .enumerate()
            {
                put(
                    buf,
                    list.x + 2,
                    list.y + row as u16,
                    &line,
                    fgbg(pal.popup_dim, pal.popup_bg),
                    list.right(),
                );
            }
            return Some(caret);
        }
        PaletteMode::GotoLine => {
            let msg = format!(
                "Current line: {cur_line} of {total_lines}. Type a line number between 1 and {total_lines}."
            );
            put(
                buf,
                list.x + 2,
                list.y,
                &msg,
                fgbg(pal.popup_dim, pal.popup_bg),
                list.right(),
            );
            return Some(caret);
        }
        PaletteMode::SaveAs => {
            put(
                buf,
                list.x + 2,
                list.y,
                "Enter ↵ to save · Esc to cancel",
                fgbg(pal.popup_dim, pal.popup_bg),
                list.right(),
            );
            return Some(caret);
        }
        _ => {}
    }
    if p.filtered.is_empty() {
        put(
            buf,
            list.x + 2,
            list.y,
            "No matching results",
            fgbg(pal.popup_dim, pal.popup_bg),
            list.right(),
        );
        return Some(caret);
    }
    if p.selected < p.scroll {
        p.scroll = p.selected;
    } else if p.selected >= p.scroll + list_rows as usize {
        p.scroll = p.selected + 1 - list_rows as usize;
    }
    for row in 0..list_rows as usize {
        let i = p.scroll + row;
        let Some(item) = p.filtered.get(i) else { break };
        let y = list.y + row as u16;
        let selected = i == p.selected;
        let bg = if selected {
            pal.popup_selected
        } else {
            pal.popup_bg
        };
        fill(buf, Rect::new(list.x, y, list.width, 1), bg);
        if selected {
            put(buf, list.x, y, "▌", fgbg(pal.accent, bg), list.right());
        }
        let label = &p.items[item.index];
        let hint = p.hints.get(item.index).cloned().unwrap_or_default();
        let mut x = list.x + 2;
        if p.mode == PaletteMode::Commands
            && let Some(letter) = crate::commands::menu_letter(item.index)
        {
            let end = list.right();
            x = put(buf, x, y, "Alt+", fgbg(pal.popup_dim, bg), end);
            x = put_char(
                buf,
                x,
                y,
                letter.to_ascii_uppercase(),
                bold(fgbg(pal.match_fg, bg)),
                end,
            );
            x = x.saturating_add(1);
        }
        let display = if p.mode == PaletteMode::Files {
            let name = label.rsplit('/').next().unwrap_or(label);
            let icon = icons::file_icon(name, nerd);
            x = put(buf, x, y, icon.glyph, fgbg(icon.color, bg), list.right()) + 1;
            label.clone()
        } else {
            label.clone()
        };
        // Keyboard hints are noise on a phone and steal width from the label.
        let hint = if managed
            || (compact && matches!(p.mode, PaletteMode::Commands | PaletteMode::Files))
        {
            String::new()
        } else {
            hint
        };
        let hint = ellipsize(&hint, (list.width / 3) as usize);
        let hint_w = if hint.is_empty() { 0 } else { width(&hint) + 3 };
        let max_x = list.right().saturating_sub(hint_w + 1);
        // Menu labels are "Area: Action"; tinting the area prefix by area makes
        // a long list scannable without reading every row. Match highlights
        // still win, so search stays legible.
        // Byte offset of the value start, converted to a char count:
        // comparing a byte offset against char indices colours the
        // value's first character as label whenever the label holds a
        // multibyte character (e.g. the "·" in grouped settings rows).
        let area_bytes = display
            .find(": ")
            .filter(|_| p.mode == PaletteMode::Commands || managed)
            .map(|i| i + 2)
            .unwrap_or(0);
        let area_len = display[..area_bytes].chars().count();
        let area_style = fgbg(area_color(&display[..area_bytes], pal), bg);
        // Managed rows are "Group · Label: value": the value gets its
        // own colour so the eye lands on the current setting, and the
        // modified-from-default marker is called out in warning.
        let value_style = fgbg(pal.success, bg);
        let total_chars = display.chars().count();
        for (ci, ch) in display.chars().enumerate() {
            if x >= max_x.saturating_sub(1) && ci + 1 < total_chars {
                put_char(buf, x, y, '…', fgbg(pal.popup_dim, bg), max_x);
                break;
            }
            let hit = item.positions.binary_search(&ci).is_ok();
            let st = if hit {
                bold(fgbg(pal.match_fg, bg))
            } else if ci < area_len {
                area_style
            } else if managed && area_len > 0 && ch == '●' {
                bold(fgbg(pal.warning, bg))
            } else if managed && area_len > 0 {
                value_style
            } else if selected {
                bold(fgbg(pal.popup_fg, bg))
            } else {
                fgbg(pal.popup_fg, bg)
            };
            x = put_char(buf, x, y, ch, st, max_x);
        }
        if p.mode == PaletteMode::Themes && *label == app.theme.name {
            put(buf, x + 1, y, "✓", fgbg(pal.success, bg), max_x);
        }
        if !hint.is_empty() {
            let hx = list.right().saturating_sub(width(&hint) + 2);
            let st = if p.mode == PaletteMode::Commands {
                fgbg(pal.popup_fg, mix(bg, pal.popup_fg, 0.12))
            } else {
                fgbg(pal.popup_dim, bg)
            };
            put(buf, hx, y, &format!(" {hint} "), st, list.right());
        }
    }
    // Scrollbar: a settings list is 100+ rows in a 24-row window, so
    // position in the list must be visible, not guessed.
    if p.filtered.len() > list_rows as usize && list_rows > 1 {
        let total = p.filtered.len();
        let thumb_h = ((list_rows as usize * list_rows as usize) / total).max(1);
        let thumb_y = (p.scroll * (list_rows as usize - thumb_h)) / total.max(1);
        for row in 0..list_rows as usize {
            let in_thumb = row >= thumb_y && row < thumb_y + thumb_h;
            put(
                buf,
                list.right().saturating_sub(1),
                list.y + row as u16,
                if in_thumb { "█" } else { "│" },
                fgbg(if in_thumb { pal.accent } else { pal.border }, pal.popup_bg),
                list.right(),
            );
        }
    }
    if managed {
        let y = list.bottom();
        put(
            buf,
            list.x + 1,
            y,
            &"─".repeat(list.width.saturating_sub(2) as usize),
            fgbg(pal.border, pal.popup_bg),
            list.right(),
        );
        let hint = p
            .filtered
            .get(p.selected)
            .and_then(|item| p.hints.get(item.index))
            .map(String::as_str)
            .unwrap_or("");
        for (row, line) in wrap_text(hint, list.width.saturating_sub(4) as usize)
            .into_iter()
            .take(2)
            .enumerate()
        {
            put(
                buf,
                list.x + 2,
                y + 1 + row as u16,
                &line,
                fgbg(pal.popup_dim, pal.popup_bg),
                list.right(),
            );
        }
    }
    // Count badge.
    let count = format!(" {} ", p.filtered.len());
    put(
        buf,
        r.right().saturating_sub(width(&count) + 2),
        r.bottom() - 1,
        &count,
        fgbg(pal.popup_dim, pal.popup_bg),
        r.right(),
    );
    Some(caret)
}

/// Colour for a menu row's area prefix (`File:`, `Edit:`, `Agent:`, ...).
/// Related areas share a hue so the palette reads as groups rather than a
/// uniform wall of text.
fn area_color(label: &str, pal: &crate::theme::Palette) -> Color {
    // Grouped settings rows are "Group · Label: value"; command rows are
    // "Area: Action". The group/area is whichever separator comes first.
    let area = label
        .split([':', '·'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match area.as_str() {
        "file" => pal.accent,
        "edit" | "selection" => pal.success,
        "view" | "window" | "editor" => pal.warning,
        "go" | "navigate" => pal.match_fg,
        "agent" | "ai" | "onnx runtime" => pal.error,
        "onnx advanced" | "onnx advanced · memory" => pal.warning,
        "retrieval" | "search" | "intellisense" => pal.match_fg,
        "ludicrous ai" => pal.error,
        "plugins" | "skills" | "preferences" | "settings" | "general" => pal.popup_dim,
        "markdown" | "statistics" | "text" => pal.success,
        _ => pal.accent,
    }
}

pub fn render_find(
    buf: &mut Buffer,
    editor: Rect,
    app: &mut App,
    pal: &crate::theme::Palette,
) -> Option<Position> {
    let f = &app.find;
    let compact = app.compact;
    let w = if compact {
        editor.width
    } else {
        64u16.min(editor.width.saturating_sub(4))
    };
    if w < 24 {
        return None;
    }
    let h = if f.show_replace { 4 } else { 3 };
    let minimap_pad = if app.settings.minimap { 16 } else { 3 };
    let x = if compact {
        editor.x
    } else {
        editor.right().saturating_sub(w + minimap_pad).max(editor.x)
    };
    let r = Rect::new(x, editor.y, w, h);
    let focused = app.focus == Focus::Find;
    panel(
        buf,
        r,
        if focused { pal.accent } else { pal.border },
        pal.popup_bg,
        None,
    );
    app.layout.find_box = r;
    let bg = pal.popup_bg;

    // Toggle for replace row.
    let tx = r.x + 1;
    put(
        buf,
        tx,
        r.y + 1,
        if f.show_replace { "⌄" } else { "›" },
        fgbg(pal.popup_fg, bg),
        r.right(),
    );
    app.layout
        .find_buttons
        .push((Rect::new(tx, r.y + 1, 1, 1), 8));

    let field_w = w.saturating_sub(30);
    let fx = r.x + 3;
    let qbg = if f.error {
        mix(pal.input_bg, pal.error, 0.35)
    } else {
        pal.input_bg
    };
    let mut caret = input(
        buf,
        Rect::new(fx, r.y + 1, field_w, 1),
        &f.query,
        f.query_cursor,
        "Find",
        pal.popup_fg,
        pal.popup_dim,
        qbg,
    );
    if f.query_selected && !f.query.is_empty() {
        // Pre-filled text is selected: typing replaces it.
        let qw = width(&f.query).min(field_w.saturating_sub(1));
        for i in 0..qw {
            super::util::set_bg(buf, fx + i, r.y + 1, pal.selection);
        }
    }
    // Option toggles, VS style.
    let mut bx = fx + field_w + 1;
    for (i, (label, on)) in [
        ("Aa", f.case_sensitive),
        ("ab", f.whole_word),
        (".*", f.regex),
    ]
    .iter()
    .enumerate()
    {
        let st = if *on {
            bold(fgbg(pal.accent_fg, pal.accent))
        } else {
            fgbg(pal.popup_dim, pal.input_bg)
        };
        put(buf, bx, r.y + 1, label, st, r.right());
        app.layout
            .find_buttons
            .push((Rect::new(bx, r.y + 1, 2, 1), i as u8));
        bx += 3;
    }
    let status = if f.query.is_empty() {
        "".to_string()
    } else if f.matches.is_empty() {
        "No results".to_string()
    } else {
        format!(
            "{} of {}",
            f.current.map(|c| c + 1).unwrap_or(0),
            f.matches.len()
        )
    };
    let sc = if !f.query.is_empty() && f.matches.is_empty() {
        pal.error
    } else {
        pal.popup_fg
    };
    let nav_x = r.right().saturating_sub(8);
    put(
        buf,
        bx,
        r.y + 1,
        &ellipsize(&status, nav_x.saturating_sub(bx + 1) as usize),
        fgbg(sc, bg),
        nav_x,
    );
    for (i, sym) in ["↑", "↓", "×"].iter().enumerate() {
        let x = nav_x + i as u16 * 2;
        put(buf, x, r.y + 1, sym, fgbg(pal.popup_fg, bg), r.right());
        app.layout
            .find_buttons
            .push((Rect::new(x, r.y + 1, 1, 1), 3 + i as u8));
    }

    if f.show_replace {
        let c2 = input(
            buf,
            Rect::new(fx, r.y + 2, field_w, 1),
            &f.replace,
            f.replace_cursor,
            "Replace",
            pal.popup_fg,
            pal.popup_dim,
            pal.input_bg,
        );
        if f.on_replace {
            caret = c2;
        }
        let bx = fx + field_w + 1;
        put(
            buf,
            bx,
            r.y + 2,
            "⇄ One",
            fgbg(pal.popup_fg, mix(bg, pal.popup_fg, 0.1)),
            r.right(),
        );
        app.layout
            .find_buttons
            .push((Rect::new(bx, r.y + 2, 5, 1), 6));
        put(
            buf,
            bx + 6,
            r.y + 2,
            "⇄ All",
            fgbg(pal.popup_fg, mix(bg, pal.popup_fg, 0.1)),
            r.right(),
        );
        app.layout
            .find_buttons
            .push((Rect::new(bx + 6, r.y + 2, 5, 1), 7));
    }
    focused.then_some(caret)
}

/// Show text with chars `[start, end)` highlighted, clipped at `max_x`.
/// Leading whitespace is trimmed, and long lines scroll horizontally so the
/// match stays in view.
#[allow(clippy::too_many_arguments)]
fn put_hit_text(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    text: &str,
    start: usize,
    end: usize,
    base: ratatui::style::Style,
    hl: ratatui::style::Style,
    max_x: u16,
) {
    let avail = max_x.saturating_sub(x) as usize;
    if avail == 0 {
        return;
    }
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c == '\t' || c.is_control() { ' ' } else { c })
        .collect();
    let lead = chars
        .iter()
        .position(|c| !c.is_whitespace())
        .unwrap_or(chars.len());
    let mut from = lead;
    let mut s = start.saturating_sub(lead);
    let mut e = end.saturating_sub(lead);
    if s >= avail {
        let shift = s.saturating_sub(avail / 3);
        from = (lead + shift).min(chars.len());
        s -= shift;
        e = e.saturating_sub(shift);
    }
    let mut cx = x;
    for (i, ch) in chars.iter().enumerate().skip(from) {
        if cx >= max_x {
            break;
        }
        let off = i - from;
        let st = if off >= s && off < e { hl } else { base };
        let nx = put_char(buf, cx, y, *ch, st, max_x);
        cx = if nx > cx { nx } else { cx + 1 };
    }
}

/// Find/Replace in Files: a full-height, virtualized result workbench.
pub fn render_search(
    buf: &mut Buffer,
    editor: Rect,
    app: &mut App,
    pal: &crate::theme::Palette,
) -> Option<Position> {
    use crate::app::SearchField;
    if !app.search.visible {
        return None;
    }
    let compact = app.compact;
    let replace = app.search.replace;
    let w = if compact {
        editor.width
    } else {
        (editor.width.saturating_mul(9) / 10)
            .clamp(60, 120)
            .min(editor.width.saturating_sub(2))
    };
    // query, targets, root, dirs, files, limit/options, progress, footer + borders.
    let fixed = 10 + u16::from(replace);
    let h = editor.height.saturating_sub(u16::from(!compact));
    if w < 30 || h <= fixed {
        return None;
    }
    let r = Rect::new(
        editor.x + (editor.width - w) / 2,
        editor.y + u16::from(!compact),
        w,
        h,
    );
    let bg = pal.popup_bg;
    panel(
        buf,
        r,
        pal.accent,
        bg,
        Some(if replace {
            "Replace in Files"
        } else {
            "Find in Files"
        }),
    );
    app.layout.search_box = r;
    let focused = app.focus == Focus::Search;
    let mut caret = None;
    let active_field = app.search.field;
    let mut field =
        |buf: &mut Buffer, y, id, icon: &str, text: &str, cursor, hint: &str, target| {
            put(buf, r.x + 2, y, icon, bold(fgbg(pal.accent, bg)), r.right());
            let input_width = if id == 0 {
                r.width.saturating_sub(17)
            } else {
                r.width.saturating_sub(7)
            };
            let c = input(
                buf,
                Rect::new(r.x + 5, y, input_width, 1),
                text,
                cursor,
                hint,
                pal.popup_fg,
                pal.popup_dim,
                pal.input_bg,
            );
            if focused && active_field == target {
                caret = Some(c);
            }
            app.layout
                .search_fields
                .push((Rect::new(r.x + 1, y, r.width - 2, 1), id));
        };
    let qy = r.y + 1;
    field(
        buf,
        qy,
        0,
        "⌕",
        &app.search.query,
        app.search.query_cursor,
        "Search text or names…",
        SearchField::Query,
    );
    // Overlay the familiar compact matcher toggles at the end of the query.
    let mut bx = r.right().saturating_sub(10);
    for (i, (label, on)) in [
        ("Aa", app.search.case_sensitive),
        ("ab", app.search.whole_word),
        (".*", app.search.regex),
    ]
    .iter()
    .enumerate()
    {
        let st = if *on {
            bold(fgbg(pal.accent_fg, pal.accent))
        } else {
            fgbg(pal.popup_fg, pal.input_bg)
        };
        put(buf, bx, qy, label, st, r.right());
        app.layout
            .search_buttons
            .push((Rect::new(bx, qy, 3, 1), i as u8));
        bx += 3;
    }
    if app.search.query_selected && !app.search.query.is_empty() {
        let qx = r.x + 5;
        let end = (qx + width(&app.search.query)).min(bx);
        for x in qx..end {
            super::util::set_bg(buf, x, qy, pal.selection);
        }
    }
    let mut y = qy + 1;
    if replace {
        field(
            buf,
            y,
            1,
            "⇄",
            &app.search.replacement,
            app.search.replace_cursor,
            "Replace content with… ($1 for capture groups)",
            SearchField::Replace,
        );
        y += 1;
    }
    let target_y = y;
    put(buf, r.x + 2, y, "IN", fgbg(pal.popup_dim, bg), r.right());
    let mut x = r.x + 5;
    for (label, on, id) in [
        (
            if compact { "Text" } else { "Content" },
            app.search.options.content,
            6,
        ),
        (
            if compact { "Files" } else { "File names" },
            app.search.options.file_names,
            7,
        ),
        (
            if compact { "Dirs" } else { "Directory names" },
            app.search.options.directory_names,
            8,
        ),
    ] {
        let text = format!("{} {label}", if on { "✓" } else { "○" });
        let bw = width(&text) + 2;
        let st = if on {
            bold(fgbg(pal.accent_fg, pal.accent))
        } else {
            fgbg(pal.popup_fg, pal.input_bg)
        };
        put(buf, x, y, &format!(" {text} "), st, r.right());
        app.layout.search_buttons.push((Rect::new(x, y, bw, 1), id));
        x += bw + 1;
    }
    y += 1;
    let project = crate::search::root_label(&app.explorer.root);
    field(
        buf,
        y,
        2,
        "⌂",
        &app.search.root,
        app.search.root_cursor,
        &format!("Folder · {project}"),
        SearchField::Root,
    );
    y += 1;
    field(
        buf,
        y,
        3,
        "▤",
        &app.search.dirs,
        app.search.dirs_cursor,
        if compact {
            "Folders: src;!bin"
        } else {
            "Only folders: src;!bin   (! excludes)"
        },
        SearchField::Dirs,
    );
    y += 1;
    field(
        buf,
        y,
        4,
        "⚑",
        &app.search.filter,
        app.search.filter_cursor,
        if compact {
            "Files: *.rs;!*.lock"
        } else {
            "File filter: *.rs;*.toml;!*.lock"
        },
        SearchField::Filter,
    );
    y += 1;
    let limit_w = 8;
    let lx = r.right().saturating_sub(limit_w + 2);
    put(
        buf,
        r.x + 2,
        y,
        if compact { "Max" } else { "Result limit" },
        fgbg(pal.popup_fg, bg),
        lx,
    );
    let c = input(
        buf,
        Rect::new(lx, y, limit_w, 1),
        &app.search.limit_input,
        app.search.limit_cursor,
        "10000",
        if app.search.limit_error {
            pal.error
        } else {
            pal.popup_fg
        },
        pal.popup_dim,
        pal.input_bg,
    );
    if focused && app.search.field == SearchField::Limit {
        caret = Some(c);
    }
    app.layout
        .search_fields
        .push((Rect::new(lx, y, limit_w, 1), 5));
    let binary = format!(
        " {} Skip binary (NUL) ",
        if app.search.options.ignore_binary {
            "✓"
        } else {
            "○"
        }
    );
    let binary_x = r.x + (if compact { 6 } else { 15 });
    if binary_x + width(&binary) < lx {
        let st = if app.search.options.ignore_binary {
            fgbg(pal.accent, bg)
        } else {
            fgbg(pal.popup_dim, bg)
        };
        put(buf, binary_x, y, &binary, st, lx);
        app.layout
            .search_buttons
            .push((Rect::new(binary_x, y, width(&binary), 1), 9));
    } else {
        // Phone: binary toggle replaces the verbose label, stays touch-accessible.
        put(buf, r.x + 2, y, "NUL", fgbg(pal.popup_fg, bg), lx);
        let label = if app.search.options.ignore_binary {
            "✓ Skip"
        } else {
            "○ Include"
        };
        let st = fgbg(pal.accent, bg);
        put(buf, r.x + 6, y, label, st, lx);
        app.layout
            .search_buttons
            .push((Rect::new(r.x + 2, y, lx.saturating_sub(r.x + 2), 1), 9));
    }
    y += 1;
    if replace {
        let mut x = r.x + 2;
        for (label, id) in [
            (" Replace all ", 3),
            (" Replace file ", 4),
            (" Find only ", 11),
        ] {
            put(
                buf,
                x,
                y,
                label,
                fgbg(pal.popup_fg, pal.input_bg),
                r.right(),
            );
            app.layout
                .search_buttons
                .push((Rect::new(x, y, width(label), 1), id));
            x += width(label) + 1;
        }
        y += 1;
    }
    let _status_y = y;
    let running = app.search_running();
    let action = if running { "■ Stop" } else { "↻ Run" };
    let action_x = r.right().saturating_sub(10);
    let status = app.search_progress_label();
    let color = if app.search.error || app.search.limit_error {
        pal.error
    } else if !app.search.results.warnings.is_empty() || app.search.results.truncated {
        pal.warning
    } else if running {
        pal.accent
    } else {
        pal.popup_fg
    };
    put(
        buf,
        r.x + 2,
        y,
        &ellipsize(&status, action_x.saturating_sub(r.x + 3) as usize),
        fgbg(color, bg),
        action_x,
    );
    put(
        buf,
        action_x,
        y,
        action,
        bold(fgbg(pal.accent, bg)),
        r.right(),
    );
    app.layout
        .search_buttons
        .push((Rect::new(action_x, y, 6, 1), 10));
    let close_x = r.right().saturating_sub(3);
    put(buf, close_x, y, "×", fgbg(pal.popup_fg, bg), r.right());
    app.layout
        .search_buttons
        .push((Rect::new(close_x, y, 1, 1), 5));
    y += 1;
    let list = Rect::new(
        r.x + 1,
        y,
        r.width.saturating_sub(3),
        r.bottom().saturating_sub(y + 2),
    );
    app.layout.search_list = list;
    let rows = app.search_row_count();
    let page = list.height as usize;
    let max_scroll = rows.saturating_sub(page);
    app.search.scroll = app.search.scroll.min(max_scroll);
    let visible = app.search_visible_rows(app.search.scroll, page);
    if rows == 0 {
        let msg = if app.search.error {
            "Fix the pattern or folder to continue"
        } else if app.search.limit_error {
            "Enter a result limit from 1 to 100000"
        } else if running {
            "Searching… results appear here as they arrive"
        } else if app.search.query.is_empty() {
            "Try a symbol, filename, or folder name"
        } else {
            "No matches — check targets, folder, and filters"
        };
        put(
            buf,
            list.x + 2,
            list.y + 1,
            &ellipsize(msg, list.width.saturating_sub(4) as usize),
            fgbg(pal.popup_dim, bg),
            list.right(),
        );
    }
    let track = Rect::new(list.right(), list.y, 1, list.height);
    app.layout.search_scrollbar = track;
    if rows > page && page > 0 {
        fill(buf, track, pal.input_bg);
        let thumb = (page * page / rows).clamp(1, page) as u16;
        let at = (app.search.scroll * (page - thumb as usize) / max_scroll.max(1)) as u16;
        fill(buf, Rect::new(track.x, track.y + at, 1, thumb), pal.accent);
    }
    let nerd = app.settings.nerd_font;
    for (row, (fi, mi)) in visible.into_iter().enumerate() {
        let Some(f) = app.search.results.files.get(fi) else {
            continue;
        };
        let y = list.y + row as u16;
        match mi {
            None => {
                let hbg = mix(bg, pal.bg, 0.4);
                fill(buf, Rect::new(list.x, y, list.width, 1), hbg);
                let collapsed = app.search.collapsed.contains(&f.path);
                let is_dir = f
                    .matches
                    .first()
                    .is_some_and(|m| m.kind == crate::search::MatchKind::DirectoryName);
                let mut x = put(
                    buf,
                    list.x + 1,
                    y,
                    if collapsed { "▸" } else { "▾" },
                    fgbg(pal.popup_dim, hbg),
                    list.right(),
                );
                let icon = if is_dir {
                    icons::file_icon("folder", nerd)
                } else {
                    icons::file_icon(&f.rel, nerd)
                };
                x = put(
                    buf,
                    x + 1,
                    y,
                    icon.glyph,
                    fgbg(icon.color, hbg),
                    list.right(),
                );
                let count = format!("{} ", f.matches.len());
                let name_w = (list.width as usize).saturating_sub(12);
                put(
                    buf,
                    x + 1,
                    y,
                    &ellipsize(&f.rel, name_w),
                    bold(fgbg(pal.popup_fg, hbg)),
                    list.right(),
                );
                put(
                    buf,
                    list.right().saturating_sub(width(&count) + 1),
                    y,
                    &count,
                    fgbg(pal.popup_dim, hbg),
                    list.right(),
                );
                app.layout
                    .search_files
                    .push((Rect::new(list.x, y, list.width, 1), fi));
            }
            Some(mi) => {
                let Some(hit) = f.matches.get(mi) else {
                    continue;
                };
                let selected = app.search.selected == Some((fi, mi));
                let hbg = if selected { pal.popup_selected } else { bg };
                fill(buf, Rect::new(list.x, y, list.width, 1), hbg);
                if selected {
                    put(buf, list.x, y, "▌", fgbg(pal.accent, hbg), list.right());
                }
                let name_hit = hit.kind != crate::search::MatchKind::Content;
                let lnum = if name_hit {
                    " name".into()
                } else {
                    format!("{:>5}", hit.line + 1)
                };
                let x = put(
                    buf,
                    list.x + 2,
                    y,
                    &lnum,
                    fgbg(pal.gutter_fg, hbg),
                    list.right(),
                ) + 1;
                let mut right = list.right();
                if replace && !name_hit {
                    let btn = Rect::new(list.right().saturating_sub(2), y, 2, 1);
                    put(buf, btn.x, y, "⇄", fgbg(pal.popup_dim, hbg), list.right());
                    app.layout.search_replace_hits.push((btn, (fi, mi)));
                    right = btn.x.saturating_sub(1);
                }
                let hl = if selected {
                    bold(fgbg(pal.accent_fg, pal.accent))
                } else {
                    bold(fgbg(pal.match_fg, hbg))
                };
                put_hit_text(
                    buf,
                    x,
                    y,
                    &hit.text,
                    hit.start.saturating_sub(hit.text_offset),
                    hit.end.saturating_sub(hit.text_offset),
                    fgbg(pal.popup_fg, hbg),
                    hl,
                    right,
                );
                app.layout
                    .search_hits
                    .push((Rect::new(list.x, y, list.width, 1), (fi, mi)));
            }
        }
    }
    let footer_y = r.bottom() - 2;
    let left = if rows == 0 { 0 } else { app.search.scroll + 1 };
    let summary = format!(
        "{left}–{} / {rows} rows",
        (app.search.scroll + page).min(rows)
    );
    put(
        buf,
        r.x + 2,
        footer_y,
        &summary,
        fgbg(pal.popup_dim, bg),
        r.right(),
    );
    let hint = if compact {
        "Tab fields · ↑↓ · Enter"
    } else if replace {
        "Ctrl+Enter all · Alt+Enter file · Ctrl+Shift+Enter one"
    } else {
        "Tab fields · ↑↓/PgUp/PgDn · Enter open · F5 refresh · Alt+1/2/3 targets"
    };
    let hx = r.x + 24;
    put(
        buf,
        hx,
        footer_y,
        &ellipsize(hint, r.right().saturating_sub(hx + 1) as usize),
        fgbg(pal.popup_dim, bg),
        r.right(),
    );
    let _ = target_y;
    focused.then_some(caret).flatten()
}

pub fn render_dialog(buf: &mut Buffer, screen: Rect, app: &mut App, pal: &crate::theme::Palette) {
    let Some(d) = &app.dialog else { return };
    // Dim everything behind the modal.
    shadow(buf, screen);
    let w = 64u16.min(screen.width.saturating_sub(2));
    let text_w = w.saturating_sub(9) as usize;
    let mut lines = wrap_text(&d.message, text_w);
    let first_detail = lines.len();
    let deleting = matches!(d.action, crate::app::PendingClose::DeleteExplorer(_));
    if !deleting {
        lines.extend(wrap_text(
            "Your changes will be lost if you don't save them.",
            text_w,
        ));
    }
    let narrow = w < 40;
    let labels: [&str; 3] = if deleting {
        ["  Delete  ", "  Keep  ", "  Cancel  "]
    } else if narrow {
        [" Save ", " Don't Save ", " Cancel "]
    } else {
        ["  Save  ", "  Don't Save  ", "  Cancel  "]
    };
    let total: u16 = labels.iter().map(|l| width(l) + 2).sum();
    // Stack the buttons when they don't fit on one row.
    let stacked = total + 4 > w;
    let button_rows = if stacked { 3 * 2 - 1 } else { 1 };
    let h = 5 + lines.len() as u16 + button_rows;
    let r = Rect::new(
        screen.x + (screen.width - w) / 2,
        screen.y + screen.height.saturating_sub(h) / 2,
        w,
        h,
    );
    panel(buf, r, pal.warning, pal.popup_bg, Some(&d.title));
    put(
        buf,
        r.x + 3,
        r.y + 2,
        "⚠",
        fgbg(pal.warning, pal.popup_bg),
        r.right(),
    );
    for (i, l) in lines.iter().enumerate() {
        let st = if i < first_detail {
            bold(fgbg(pal.popup_fg, pal.popup_bg))
        } else {
            fgbg(pal.popup_dim, pal.popup_bg)
        };
        put(buf, r.x + 6, r.y + 2 + i as u16, l, st, r.right() - 2);
    }
    let mut x = r.right().saturating_sub(total + 2);
    let mut y = r.y + 3 + lines.len() as u16;
    let mut buttons = Vec::new();
    for (i, l) in labels.iter().enumerate() {
        let selected = i == d.selected;
        let st = if selected {
            bold(fgbg(pal.accent_fg, pal.accent))
        } else {
            fgbg(pal.popup_fg, pal.input_bg)
        };
        if stacked {
            let br = Rect::new(r.x + 3, y, w.saturating_sub(6), 1);
            fill(buf, br, st.bg.unwrap_or(pal.input_bg));
            put(
                buf,
                br.x + (br.width.saturating_sub(width(l.trim()))) / 2,
                y,
                l.trim(),
                st,
                br.right(),
            );
            buttons.push((br, i));
            y += 2;
        } else {
            let nx = put(buf, x, y, l, st, r.right());
            buttons.push((Rect::new(x, y, nx - x, 1), i));
            x = nx + 2;
        }
    }
    app.layout.dialog_buttons = buttons;
}

pub fn render_toasts(buf: &mut Buffer, area: Rect, app: &App, top: bool) {
    let pal = &app.theme.palette;
    let mut y = if top { area.y + 1 } else { area.bottom() };
    for t in app.toasts.iter().rev() {
        let (icon, color) = match t.kind {
            ToastKind::Info => ("ℹ", pal.accent),
            ToastKind::Success => ("✔", pal.success),
            ToastKind::Error => ("✖", pal.error),
        };
        let text = ellipsize(&t.text, (area.width as usize).saturating_sub(10).min(70));
        let w = width(&text) + 7;
        if w > area.width || (!top && y < area.y + 4) || (top && y + 3 > area.bottom()) {
            break;
        }
        let ty = if top { y } else { y - 3 };
        y = if top { y + 3 } else { y - 3 };
        let x = area
            .right()
            .saturating_sub(w + 1 + app.layout.minimap.width + app.layout.scrollbar.width);
        let r = Rect::new(x, ty, w, 3);
        panel(buf, r, mix(pal.popup_bg, color, 0.6), pal.popup_bg, None);
        put(
            buf,
            r.x + 2,
            r.y + 1,
            icon,
            bold(fg(color).bg(pal.popup_bg)),
            r.right(),
        );
        put(
            buf,
            r.x + 4,
            r.y + 1,
            &text,
            fgbg(pal.popup_fg, pal.popup_bg),
            r.right() - 1,
        );
    }
}

/// Completion / hover / signature popups anchored near the caret.
pub fn render_intellisense(
    buf: &mut Buffer,
    area: Rect,
    app: &mut App,
    pal: &crate::theme::Palette,
) {
    let Some(editor) = app.editor() else { return };
    let (line, col) = editor.cursor();
    let text_area = app.layout.text;
    if text_area.width < 10 || text_area.height < 4 {
        return;
    }
    // Caret screen position, approximately (visual row via editor).
    let (row, x) = editor.visual_x(line, col);
    let caret_y = text_area.y + (row.saturating_sub(editor.scroll_line)) as u16;
    let caret_x = text_area.x + x.saturating_sub(editor.scroll_col) as u16;
    if let Some(state) = &app.lsp.completion {
        let rows = state.filtered.len().min(10) as u16;
        if rows == 0 {
            return;
        }
        let w = 56u16.min(area.width.saturating_sub(2));
        let detail_h = if state
            .filtered
            .get(state.selected)
            .and_then(|&i| state.items.get(i))
            .is_some_and(|item| !item.detail.is_empty() || !item.documentation.is_empty())
        {
            3
        } else {
            0
        };
        let h = rows + detail_h + 2;
        let px = caret_x.min(area.right().saturating_sub(w + 1));
        let py = if caret_y + 1 + h < area.bottom() {
            caret_y + 1
        } else {
            caret_y.saturating_sub(h)
        };
        let rect = Rect::new(px, py, w, h.min(area.height));
        panel(buf, rect, pal.accent, pal.popup_bg, Some("Completion"));
        let start = state
            .selected
            .saturating_sub((rows as usize).saturating_sub(1));
        for (row, &index) in state
            .filtered
            .iter()
            .skip(start)
            .take(rows as usize)
            .enumerate()
        {
            let item = &state.items[index];
            let y = rect.y + 1 + row as u16;
            let selected = start + row == state.selected;
            let bg = if selected {
                pal.popup_selected
            } else {
                pal.popup_bg
            };
            fill(buf, Rect::new(rect.x + 1, y, rect.width - 2, 1), bg);
            let kind = crate::lsp::completion_kind_label(item.kind);
            let label = format!("{}  {}", item.label, kind);
            put(
                buf,
                rect.x + 2,
                y,
                &label,
                fgbg(pal.popup_fg, bg),
                rect.right() - 1,
            );
            if !item.detail.is_empty() {
                let detail = ellipsize(&item.detail, 24);
                let dx = rect.right().saturating_sub(width(&detail) + 2);
                put(
                    buf,
                    dx,
                    y,
                    &detail,
                    fgbg(pal.popup_dim, bg),
                    rect.right() - 1,
                );
            }
        }
        if detail_h > 0
            && let Some(&index) = state.filtered.get(state.selected)
            && let Some(item) = state.items.get(index)
        {
            let y = rect.y + 1 + rows;
            let text = if item.documentation.is_empty() {
                item.detail.clone()
            } else {
                format!("{} — {}", item.detail, item.documentation)
            };
            for (i, wrapped) in wrap_text(&text, (rect.width - 4) as usize)
                .into_iter()
                .take(detail_h as usize)
                .enumerate()
            {
                put(
                    buf,
                    rect.x + 2,
                    y + i as u16,
                    &wrapped,
                    fgbg(pal.popup_dim, pal.popup_bg),
                    rect.right() - 1,
                );
            }
        }
        return;
    }
    if let Some(signature) = &app.lsp.signature {
        let w = (width(signature) + 4)
            .min(area.width.saturating_sub(2))
            .max(12);
        let rect = Rect::new(
            caret_x.min(area.right().saturating_sub(w + 1)),
            caret_y.saturating_sub(1).max(area.y),
            w,
            1,
        );
        fill(buf, rect, pal.popup_bg);
        put(
            buf,
            rect.x + 1,
            rect.y,
            signature,
            fgbg(pal.popup_fg, pal.popup_bg),
            rect.right() - 1,
        );
        return;
    }
    if let Some(hover) = &app.lsp.hover {
        let lines = wrap_text(&hover.text, 64);
        let h = (lines.len().min(12) + 2) as u16;
        let w = 68u16.min(area.width.saturating_sub(2));
        let py = if caret_y + 1 + h < area.bottom() {
            caret_y + 1
        } else {
            caret_y.saturating_sub(h)
        };
        let rect = Rect::new(
            caret_x.min(area.right().saturating_sub(w + 1)),
            py,
            w,
            h.min(area.height),
        );
        panel(buf, rect, pal.accent, pal.popup_bg, Some("Hover"));
        for (i, wrapped) in lines.into_iter().take(12).enumerate() {
            put(
                buf,
                rect.x + 2,
                rect.y + 1 + i as u16,
                &wrapped,
                fgbg(pal.popup_fg, pal.popup_bg),
                rect.right() - 1,
            );
        }
    }
}
