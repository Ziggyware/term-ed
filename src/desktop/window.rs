//! Native desktop window (eframe/egui). Thin renderer over the shared
//! core: paints `core::session::snapshot`, translates egui input via
//! `core::input` into the same `App::handle_event`/`App::run` paths the
//! TUI uses. No feature logic lives here.

use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use crate::app::{App, Focus};
use crate::commands::Command;
use crate::core::input::{self, Key, KeyInput, Modifiers};
use crate::core::session::{self, SessionView};
use crate::theme::Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Explorer,
    Search,
    Agent,
}

pub struct DesktopApp {
    app: App,
    activity: Activity,
    scroll_top: usize,
    last_cursor: (usize, usize),
    editor_rect: Rect,
    font_size: f32,
}

pub fn run(app: App) -> anyhow::Result<()> {
    let title = format!("term-ed — {}", app.explorer.root_name());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0])
            .with_title(title),
        ..Default::default()
    };
    eframe::run_native(
        "term-ed",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(DesktopApp {
                app,
                activity: Activity::Explorer,
                scroll_top: 0,
                last_cursor: (0, 0),
                editor_rect: Rect::NOTHING,
                font_size: 14.0,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("desktop window failed: {e}"))
}

fn col(c: ratatui::style::Color) -> Color32 {
    let (r, g, b) = crate::theme::rgb(c);
    Color32::from_rgb(r, g, b)
}

/// Non-focusable clickable chip (buttons would steal Space/Enter from the
/// editor after a click; the editor owns the keyboard, as in the TUI).
fn chip(ui: &mut egui::Ui, pal: &Palette, text: &str, selected: bool) -> egui::Response {
    let font = FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), col(pal.fg));
    let size = galley.size() + Vec2::new(14.0, 7.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected {
        col(pal.sidebar_selected)
    } else if resp.hovered() {
        col(pal.line_highlight)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, bg);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font,
        if selected {
            col(pal.accent)
        } else {
            col(pal.fg)
        },
    );
    resp
}

fn map_key(key: egui::Key) -> Option<Key> {
    Some(match key {
        egui::Key::Enter => Key::Enter,
        egui::Key::Tab => Key::Tab,
        egui::Key::Backspace => Key::Backspace,
        egui::Key::Delete => Key::Delete,
        egui::Key::Escape => Key::Escape,
        egui::Key::ArrowLeft => Key::Left,
        egui::Key::ArrowRight => Key::Right,
        egui::Key::ArrowUp => Key::Up,
        egui::Key::ArrowDown => Key::Down,
        egui::Key::Home => Key::Home,
        egui::Key::End => Key::End,
        egui::Key::PageUp => Key::PageUp,
        egui::Key::PageDown => Key::PageDown,
        egui::Key::Insert => Key::Insert,
        egui::Key::F1 => Key::F(1),
        egui::Key::F2 => Key::F(2),
        egui::Key::F3 => Key::F(3),
        egui::Key::F4 => Key::F(4),
        egui::Key::F5 => Key::F(5),
        egui::Key::F6 => Key::F(6),
        egui::Key::F7 => Key::F(7),
        egui::Key::F8 => Key::F(8),
        egui::Key::F9 => Key::F(9),
        egui::Key::F10 => Key::F(10),
        egui::Key::F11 => Key::F(11),
        egui::Key::F12 => Key::F(12),
        egui::Key::Space => Key::Char(' '),
        egui::Key::Comma => Key::Char(','),
        egui::Key::Period => Key::Char('.'),
        egui::Key::Slash => Key::Char('/'),
        egui::Key::Backslash => Key::Char('\\'),
        egui::Key::Semicolon => Key::Char(';'),
        egui::Key::Quote => Key::Char('\''),
        egui::Key::OpenBracket => Key::Char('['),
        egui::Key::CloseBracket => Key::Char(']'),
        egui::Key::Minus => Key::Char('-'),
        egui::Key::Equals => Key::Char('='),
        egui::Key::Backtick => Key::Char('`'),
        egui::Key::Num0 => Key::Char('0'),
        egui::Key::Num1 => Key::Char('1'),
        egui::Key::Num2 => Key::Char('2'),
        egui::Key::Num3 => Key::Char('3'),
        egui::Key::Num4 => Key::Char('4'),
        egui::Key::Num5 => Key::Char('5'),
        egui::Key::Num6 => Key::Char('6'),
        egui::Key::Num7 => Key::Char('7'),
        egui::Key::Num8 => Key::Char('8'),
        egui::Key::Num9 => Key::Char('9'),
        other => {
            // Letters A-Z: egui names them Key::A .. Key::Z.
            let name = format!("{other:?}");
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_uppercase() => Key::Char(c.to_ascii_lowercase()),
                _ => return None,
            }
        }
    })
}

impl DesktopApp {
    fn handle_input(&mut self, ctx: &egui::Context) {
        let (events, scroll, hover) = ctx.input(|i| {
            (
                i.events.clone(),
                i.smooth_scroll_delta,
                i.pointer.hover_pos(),
            )
        });
        if scroll.y != 0.0 && hover.is_some_and(|p| self.editor_rect.contains(p)) {
            let lines = (scroll.y / (self.font_size * 1.35)).round() as i64;
            if lines != 0 {
                self.scroll_top = (self.scroll_top as i64 - lines).max(0) as usize;
            }
        }
        for ev in &events {
            match ev {
                egui::Event::Text(text) => input::apply_text(&mut self.app, text),
                egui::Event::Paste(text) => input::apply_paste(&mut self.app, text),
                egui::Event::Copy => input::apply_key(&mut self.app, KeyInput::ctrl('c')),
                egui::Event::Cut => input::apply_key(&mut self.app, KeyInput::ctrl('x')),
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    let Some(mapped) = map_key(*key) else {
                        continue;
                    };
                    let mods = Modifiers {
                        ctrl: modifiers.ctrl,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                        command: modifiers.command,
                    };
                    // Plain printable keys already arrived as Text events.
                    if matches!(mapped, Key::Char(_)) && !mods.any_chord() {
                        continue;
                    }
                    let key = if *key == egui::Key::Tab && modifiers.shift {
                        Key::BackTab
                    } else {
                        mapped
                    };
                    input::apply_key(
                        &mut self.app,
                        KeyInput {
                            key,
                            modifiers: mods,
                        },
                    );
                }
                _ => {}
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.app.quit {
            // Route through the same dirty-tab dialog as Ctrl+Q.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.app.run(Command::Quit);
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        egui::TopBottomPanel::top("menu")
            .frame(egui::Frame::new().fill(col(pal.titlebar_bg)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("term-ed · {}", view.root_name))
                            .color(col(pal.accent))
                            .strong(),
                    );
                    ui.separator();
                    for (label, cmd) in [
                        ("New", Command::NewFile),
                        ("Open…", Command::QuickOpen),
                        ("Save", Command::Save),
                        ("Save All", Command::SaveAll),
                        ("Find", Command::Find),
                        ("Replace", Command::Replace),
                        ("Palette", Command::CommandPalette),
                        ("Theme", Command::SelectTheme),
                        ("Settings", Command::Settings),
                        ("Agent", Command::AgentToggle),
                    ] {
                        if chip(ui, &pal, label, false).clicked() {
                            self.app.run(cmd);
                        }
                    }
                });
            });
    }

    fn status_bar(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let s = &view.status;
        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::new().fill(col(pal.status_bg)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let fg = col(pal.status_fg);
                    let mut parts: Vec<String> = Vec::new();
                    if let Some(branch) = &s.branch {
                        parts.push(format!("⎇ {branch}"));
                    }
                    if s.errors + s.warnings > 0 {
                        parts.push(format!("✕ {}  ⚠ {}", s.errors, s.warnings));
                    }
                    parts.push(format!("Ln {}, Col {}", s.line, s.col));
                    if !s.language.is_empty() {
                        parts.push(s.language.clone());
                    }
                    parts.push(s.encoding.to_owned());
                    parts.push(s.line_ending.to_owned());
                    if !s.indent.is_empty() {
                        parts.push(s.indent.clone());
                    }
                    if s.dirty {
                        parts.push("● unsaved".to_owned());
                    }
                    parts.push(s.focus.to_owned());
                    parts.push(format!("Agent: {}", s.agent_state));
                    for part in parts {
                        ui.label(egui::RichText::new(part).color(fg).size(12.0));
                        ui.separator();
                    }
                    if chip(ui, &pal, &s.theme, false).clicked() {
                        self.app.run(Command::SelectTheme);
                    }
                });
            });
    }

    fn side_panel(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        egui::SidePanel::left("activity")
            .exact_width(46.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    for (icon, act, hint) in [
                        ("🗀", Activity::Explorer, "Explorer"),
                        ("⌕", Activity::Search, "Search in files"),
                        ("✦", Activity::Agent, "AI agent"),
                    ] {
                        if chip(ui, &pal, icon, self.activity == act)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            self.activity = act;
                            if act == Activity::Search {
                                self.app.run(Command::FindInFiles);
                            }
                            if act == Activity::Agent && !self.app.show_agent {
                                self.app.run(Command::AgentToggle);
                            }
                        }
                        ui.add_space(6.0);
                    }
                    if chip(ui, &pal, "⚙", false)
                        .on_hover_text("Settings")
                        .clicked()
                    {
                        self.app.run(Command::Settings);
                    }
                });
            });
        if !view.show_sidebar && self.activity == Activity::Explorer {
            return;
        }
        egui::SidePanel::left("side")
            .resizable(true)
            .default_width(260.0)
            .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
            .show(ctx, |ui| match self.activity {
                Activity::Explorer | Activity::Search => self.explorer_panel(ui, view),
                Activity::Agent => self.agent_panel(ui, view),
            });
    }

    fn explorer_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.label(
            egui::RichText::new(view.root_name.to_uppercase())
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        ui.separator();
        let mut open: Option<std::path::PathBuf> = None;
        let mut toggle: Option<usize> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for row in &view.explorer {
                let icon = if row.is_dir {
                    if row.expanded { "▾ 📁" } else { "▸ 📁" }
                } else if row.is_archive {
                    "🗜"
                } else {
                    "📄"
                };
                let indent = "  ".repeat(row.depth);
                let text = format!("{indent}{icon} {}", row.name);
                let resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new(text)
                            .color(if row.selected {
                                col(pal.accent)
                            } else {
                                col(pal.sidebar_fg)
                            })
                            .size(13.0),
                    )
                    .sense(Sense::click()),
                );
                if resp.clicked() {
                    self.app.explorer.selected = row.index;
                    self.app.focus = Focus::Explorer;
                    if row.is_dir || row.is_archive {
                        toggle = Some(row.index);
                    } else {
                        open = Some(row.path.clone());
                    }
                }
            }
        });
        if let Some(idx) = toggle {
            self.app.explorer.toggle(idx);
        }
        if let Some(path) = open {
            self.app.open_file(&path);
            self.scroll_top = 0;
        }
    }

    fn agent_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("AI AGENT")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, &pal, "New", false).clicked() {
                self.app.run(Command::AgentNewChat);
            }
            if view.agent.working && chip(ui, &pal, "Stop", false).clicked() {
                self.app.run(Command::AgentStop);
            }
            if chip(ui, &pal, "Model", false).clicked() {
                self.app.run(Command::AgentModel);
            }
        });
        let mut meta = view.agent.state_label.clone();
        if let Some(model) = &view.agent.model_label {
            meta.push_str(&format!(" · {model}"));
        }
        if let Some(context) = &view.agent.context_label {
            meta.push_str(&format!(" · {context}"));
        }
        ui.label(
            egui::RichText::new(meta)
                .color(col(pal.sidebar_dim))
                .size(12.0),
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .max_height(ui.available_height() - 90.0)
            .show(ui, |ui| {
                if view.agent.lines.is_empty() {
                    ui.label(
                        egui::RichText::new("Ask the agent to edit, explain or build.")
                            .color(col(pal.sidebar_dim)),
                    );
                }
                for line in &view.agent.lines {
                    let (tag, color) = match line.kind {
                        "user" => ("You", col(pal.accent)),
                        "agent" => ("Agent", col(pal.fg)),
                        "thought" => ("Thinking", col(pal.sidebar_dim)),
                        "tool" => ("Tool", col(pal.sidebar_dim)),
                        "plan" => ("Plan", col(pal.accent)),
                        "permission" => ("Permission", col(pal.accent)),
                        "error" => ("Error", Color32::from_rgb(240, 100, 100)),
                        _ => ("Note", col(pal.sidebar_dim)),
                    };
                    ui.label(egui::RichText::new(tag).color(color).size(11.0).strong());
                    ui.label(
                        egui::RichText::new(&line.text)
                            .color(col(pal.fg))
                            .size(13.0),
                    );
                    ui.add_space(6.0);
                }
            });
        ui.separator();
        let input_resp = ui.add(
            egui::Label::new(
                egui::RichText::new(if view.agent.input.is_empty() {
                    "Message the agent… (Enter sends)".to_owned()
                } else {
                    format!("{}▏", view.agent.input)
                })
                .color(col(pal.fg))
                .size(13.0),
            )
            .sense(Sense::click()),
        );
        if input_resp.clicked() {
            self.app.focus = Focus::Agent;
        }
        ui.horizontal(|ui| {
            if chip(ui, &pal, "Send", true).clicked() {
                self.app.focus = Focus::Agent;
                self.app.agent_send();
            }
            if chip(ui, &pal, "Pick agent", false).clicked() {
                self.app.run(Command::AgentPick);
            }
        });
    }

    fn tabs_and_crumbs(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal_wrapped(|ui| {
            for tab in &view.tabs {
                let label = format!(
                    "{}{}{}",
                    if tab.pinned { "📌 " } else { "" },
                    if tab.dirty { "● " } else { "" },
                    tab.title
                );
                if chip(ui, &pal, &label, tab.active).clicked() {
                    self.app.active = tab.index;
                    self.app.focus = Focus::Editor;
                    self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
                }
                if tab.active && chip(ui, &pal, "✕", false).clicked() {
                    self.app.run(Command::CloseTab);
                }
            }
            if chip(ui, &pal, "+", false).clicked() {
                self.app.run(Command::NewFile);
            }
        });
        if !view.breadcrumbs.is_empty() {
            ui.label(
                egui::RichText::new(view.breadcrumbs.join("  ›  "))
                    .color(col(pal.sidebar_dim))
                    .size(12.0),
            );
        }
    }

    fn find_bar(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        if !view.find.visible {
            return;
        }
        let pal = self.app.theme.palette.clone();
        ui.horizontal_wrapped(|ui| {
            let query = if view.find.query.is_empty() {
                "Find…".to_owned()
            } else {
                format!(
                    "{}{}",
                    view.find.query,
                    if view.find.on_replace { "" } else { "▏" }
                )
            };
            if chip(ui, &pal, &query, !view.find.on_replace).clicked() {
                self.app.focus = Focus::Find;
                self.app.find.on_replace = false;
            }
            if view.find.show_replace {
                let replace = if view.find.replace.is_empty() {
                    "Replace…".to_owned()
                } else {
                    format!(
                        "{}{}",
                        view.find.replace,
                        if view.find.on_replace { "▏" } else { "" }
                    )
                };
                if chip(ui, &pal, &replace, view.find.on_replace).clicked() {
                    self.app.focus = Focus::Find;
                    self.app.find.on_replace = true;
                }
            }
            let count = match view.find.current {
                Some(i) => format!("{}/{}", i + 1, view.find.match_count),
                None => format!("{} matches", view.find.match_count),
            };
            ui.label(
                egui::RichText::new(if view.find.error {
                    "invalid pattern".to_owned()
                } else {
                    count
                })
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
            if chip(ui, &pal, "↑", false).clicked() {
                self.app.run(Command::FindPrev);
            }
            if chip(ui, &pal, "↓", false).clicked() {
                self.app.run(Command::FindNext);
            }
            for (label, flag) in [
                ("Aa", view.find.case_sensitive),
                ("Word", view.find.whole_word),
                (".*", view.find.regex),
            ] {
                if chip(ui, &pal, label, flag).clicked() {
                    match label {
                        "Aa" => self.app.find.case_sensitive = !flag,
                        "Word" => self.app.find.whole_word = !flag,
                        _ => self.app.find.regex = !flag,
                    }
                    self.app.update_find();
                }
            }
            if chip(ui, &pal, "✕", false).clicked() {
                input::apply_key(&mut self.app, KeyInput::plain(Key::Escape));
            }
        });
    }

    fn editor_surface(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let font_size = (self.font_size * view.zoom).clamp(8.0, 40.0);
        let line_h = font_size * 1.35;
        let font = FontId::monospace(font_size);
        let char_w = ui
            .painter()
            .layout_no_wrap("M".to_owned(), font.clone(), col(pal.fg))
            .size()
            .x
            .max(1.0);
        let avail = ui.available_size();
        let (rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        self.editor_rect = rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, col(pal.bg));

        let rows = ((rect.height() / line_h) as usize).max(1);
        // Follow the caret when it moves (typing, goto, find-next, …).
        if view.cursor != self.last_cursor {
            self.last_cursor = view.cursor;
            if view.cursor.0 < self.scroll_top {
                self.scroll_top = view.cursor.0;
            } else if view.cursor.0 >= self.scroll_top + rows {
                self.scroll_top = view.cursor.0 + 1 - rows;
            }
        }
        let max_top = view.line_count.saturating_sub(1);
        self.scroll_top = self.scroll_top.min(max_top);
        let lines = session::visible_lines(&mut self.app, self.scroll_top, rows);
        let digits = format!("{}", view.line_count.max(1)).len();
        let gutter_w = digits as f32 * char_w + 20.0;
        let text_x = rect.left() + gutter_w;
        painter.line_segment(
            [
                Pos2::new(rect.left() + gutter_w - 8.0, rect.top()),
                Pos2::new(rect.left() + gutter_w - 8.0, rect.bottom()),
            ],
            Stroke::new(1.0_f32, col(pal.border)),
        );

        let tab_width = self.app.editor().map(|e| e.doc.tab_width).unwrap_or(4);
        for (row, line) in lines.iter().enumerate() {
            let y = rect.top() + row as f32 * line_h;
            if line.is_cursor_line {
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), line_h)),
                    0.0,
                    col(pal.line_highlight),
                );
            }
            // Selection + find-match backgrounds.
            if let Some(((sl, sc), (el, ec))) = view.selection {
                if line.number >= sl && line.number <= el {
                    let from = if line.number == sl { sc } else { 0 };
                    let to = if line.number == el {
                        ec
                    } else {
                        line.text.chars().count()
                    };
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(text_x + from as f32 * char_w, y),
                            Vec2::new((to.saturating_sub(from)) as f32 * char_w, line_h),
                        ),
                        0.0,
                        col(pal.selection),
                    );
                }
            }
            if view.find.visible {
                if let Some(editor) = self.app.editor() {
                    for (i, (start, end)) in self.app.find.matches.iter().enumerate() {
                        let (ml, mc) = editor.doc.pos(*start);
                        if ml != line.number {
                            continue;
                        }
                        let (_, ec) = editor.doc.pos(*end);
                        let bg = if view.find.current == Some(i) {
                            col(pal.find_match_current)
                        } else {
                            col(pal.find_match)
                        };
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(text_x + mc as f32 * char_w, y),
                                Vec2::new((ec.saturating_sub(mc)).max(1) as f32 * char_w, line_h),
                            ),
                            0.0,
                            bg,
                        );
                    }
                }
            }
            if line.bookmark {
                painter.circle_filled(
                    Pos2::new(rect.left() + 6.0, y + line_h / 2.0),
                    3.5,
                    col(pal.accent),
                );
            }
            // Indent guides + whitespace marks (parity with the TUI).
            if self.app.settings.indent_guides {
                let unit = self
                    .app
                    .editor()
                    .map(|e| e.doc.tab_width.max(1))
                    .unwrap_or(4);
                let lead = line
                    .text
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .map(|c| if c == '\t' { unit } else { 1 })
                    .sum::<usize>();
                let mut g = unit;
                while g < lead {
                    let x = text_x + g as f32 * char_w;
                    painter.line_segment(
                        [Pos2::new(x, y), Pos2::new(x, y + line_h)],
                        Stroke::new(1.0_f32, col(pal.indent_guide)),
                    );
                    g += unit;
                }
            }
            if self.app.settings.whitespace {
                for (ci, c) in line.text.chars().enumerate() {
                    if c == ' ' || c == '\t' {
                        painter.circle_filled(
                            Pos2::new(text_x + ci as f32 * char_w + char_w / 2.0, y + line_h / 2.0),
                            1.2,
                            col(pal.whitespace),
                        );
                    }
                }
            }
            painter.text(
                Pos2::new(rect.left() + gutter_w - 14.0, y + 1.0),
                Align2::RIGHT_TOP,
                format!("{}", line.number + 1),
                font.clone(),
                if line.is_cursor_line {
                    col(pal.gutter_fg_active)
                } else {
                    col(pal.gutter_fg)
                },
            );
            let display: String = line
                .text
                .chars()
                .flat_map(|c| {
                    if c == '\t' {
                        vec![' '; tab_width.max(1)]
                    } else {
                        vec![c]
                    }
                })
                .collect();
            painter.text(
                Pos2::new(text_x, y + 1.0),
                Align2::LEFT_TOP,
                &display,
                font.clone(),
                col(pal.fg),
            );
            let chars: Vec<char> = line.text.chars().collect();
            for span in &line.spans {
                let start = span.start.min(chars.len());
                let end = span.end.min(chars.len());
                if start >= end {
                    continue;
                }
                let text: String = chars[start..end].iter().collect();
                painter.text(
                    Pos2::new(text_x + start as f32 * char_w, y + 1.0),
                    Align2::LEFT_TOP,
                    text,
                    font.clone(),
                    col(span.fg),
                );
            }
        }

        // Caret (blinking), only when the editor owns input.
        if view.focus == Focus::Editor && view.palette.is_none() && view.dialog.is_none() {
            let (cl, cc) = view.cursor;
            if cl >= self.scroll_top && cl < self.scroll_top + rows {
                let blink = (ui.ctx().input(|i| i.time) * 1.6) as i64 % 2 == 0;
                if blink {
                    let x = text_x + cc as f32 * char_w;
                    let y = rect.top() + (cl - self.scroll_top) as f32 * line_h;
                    painter.line_segment(
                        [Pos2::new(x, y + 2.0), Pos2::new(x, y + line_h - 2.0)],
                        Stroke::new(2.0_f32, col(pal.accent)),
                    );
                }
            }
        }

        // Scrollbar thumb.
        if view.line_count > rows {
            let track_h = rect.height();
            let thumb_h = (rows as f32 / view.line_count as f32 * track_h).max(24.0);
            let thumb_y = rect.top()
                + (self.scroll_top as f32 / view.line_count as f32) * (track_h - thumb_h);
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(rect.right() - 8.0, thumb_y),
                    Vec2::new(5.0, thumb_h),
                ),
                2.0,
                col(pal.scrollbar_thumb),
            );
        }

        if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let (line, col_idx) = input::hit_test(
                    self.scroll_top,
                    pos.x - text_x,
                    pos.y - rect.top(),
                    char_w,
                    line_h,
                );
                let line = line.min(view.line_count.saturating_sub(1));
                let line_len = self.app.editor().map(|e| e.doc.line_len(line)).unwrap_or(0);
                let extend = ui.ctx().input(|i| i.modifiers.shift) || resp.dragged();
                if resp.double_clicked() {
                    input::double_click_word(&mut self.app, line, col_idx.min(line_len));
                } else {
                    input::click_to_cursor(&mut self.app, line, col_idx.min(line_len), extend);
                }
                self.last_cursor = self.app.editor().map(|e| e.cursor()).unwrap_or((0, 0));
            }
        }
    }

    fn overlays(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        if let Some(palette) = &view.palette {
            let mut chosen: Option<usize> = None;
            egui::Window::new(palette.title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 70.0))
                .fixed_size(Vec2::new(640.0, 460.0))
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    ui.label(
                        egui::RichText::new(format!("› {}▏", palette.input))
                            .color(col(pal.fg))
                            .size(15.0),
                    );
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for item in &palette.items {
                            let text = if item.hint.is_empty() {
                                item.label.clone()
                            } else {
                                format!("{}    {}", item.label, item.hint)
                            };
                            let resp = ui.add(
                                egui::Label::new(
                                    egui::RichText::new(text)
                                        .color(if item.selected {
                                            col(pal.accent)
                                        } else {
                                            col(pal.popup_fg)
                                        })
                                        .size(13.0),
                                )
                                .sense(Sense::click()),
                            );
                            if resp.clicked() {
                                chosen = Some(item.position);
                            }
                        }
                    });
                });
            if let Some(position) = chosen {
                if let Some(p) = &mut self.app.palette {
                    p.selected = position;
                }
                input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
            }
        }
        if let Some(dialog) = &view.dialog {
            let mut chosen: Option<usize> = None;
            egui::Window::new(&dialog.title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    ui.label(egui::RichText::new(&dialog.message).color(col(pal.fg)));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (i, label) in dialog.buttons.iter().enumerate() {
                            if chip(ui, &pal, label, i == dialog.selected).clicked() {
                                chosen = Some(i);
                            }
                        }
                    });
                });
            if let Some(i) = chosen {
                if let Some(d) = &mut self.app.dialog {
                    d.selected = i;
                }
                input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
            }
        }
        if !view.toasts.is_empty() {
            egui::Area::new(egui::Id::new("toasts"))
                .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-12.0, -36.0))
                .show(ctx, |ui| {
                    for toast in &view.toasts {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(&toast.text)
                                        .color(col(pal.popup_fg))
                                        .size(12.0),
                                );
                            });
                        ui.add_space(4.0);
                    }
                });
        }
    }
}

impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_input(ctx);
        // Same pumps the TUI loop runs every frame.
        let mut busy = self.app.tick();
        busy |= self.app.pump_agent();
        busy |= self.app.pump_plugins();
        busy |= self.app.pump_search();
        if self.app.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let view = session::snapshot(&self.app);
        self.menu_bar(ctx, &view);
        self.status_bar(ctx, &view);
        self.side_panel(ctx, &view);
        let pal = self.app.theme.palette.clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(col(pal.bg)))
            .show(ctx, |ui| {
                self.tabs_and_crumbs(ui, &view);
                self.find_bar(ui, &view);
                ui.separator();
                self.editor_surface(ui, &view);
            });
        self.overlays(ctx, &view);
        if busy || self.app.agent.is_working() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else {
            // Caret blink + toast expiry.
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
    }
}
