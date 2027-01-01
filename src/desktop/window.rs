//! Native desktop window (eframe/egui). Thin renderer over the shared
//! core: paints `core::session::snapshot`, translates egui input via
//! `core::input` into the same `App::handle_event`/`App::run` paths the
//! TUI uses. Panel visibility is derived from App state every frame
//! (search.visible, show_agent, show_sidebar, zen) — the desktop never
//! owns a parallel copy that can desync from the commands.

use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use crate::app::{App, Focus, SearchField};
use crate::commands::Command;
use crate::core::input::{self, Key, KeyInput, Modifiers};
use crate::core::session::{self, SessionView};
use crate::theme::Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Explorer,
    Search,
    Scm,
    Tests,
    // UE-345..347: data grid, debugger, task output panels.
    Data,
    Debug,
    Output,
    // AI policy settings, MCP hub, A2A peers/contracts panels.
    Ai,
    Mcp,
    A2a,
}

/// Chat text wrapping (Michael, 2026-12-31): every AI chat label wraps
/// to the panel width — long lines and unbroken tokens (URLs, paths,
/// code) break instead of overflowing/clipping. Frames size to their
/// content in egui, so callers also constrain max width; without that
/// a label inside a frame sees infinite width and never wraps.
fn wrap_label(ui: &mut egui::Ui, text: egui::RichText) {
    ui.set_max_width(ui.available_width());
    ui.add(egui::Label::new(text).wrap());
}

pub struct DesktopApp {
    app: App,
    activity: Activity,
    scroll_top: usize,
    scroll_col: usize,
    last_cursor: (usize, usize),
    last_active_tab: usize,
    editor_rect: Rect,
    caret_rect: Rect,
    font_size: f32,
    wheel_accum: f32,
    /// Selection identities last revealed by scrolling; a list reveals
    /// its selection only when the identity changes, never per frame.
    last_explorer_selected: Option<usize>,
    last_palette_selected: Option<usize>,
    last_completion_selected: Option<usize>,
    last_tab_revealed: usize,
    /// UE-232: cached egui texture for the active image preview, keyed
    /// by (path, width, height); rebuilt only when the key changes.
    image_tex: Option<(std::path::PathBuf, u32, u32, egui::TextureHandle)>,
    /// UE-332: palette identity the egui Visuals were last derived
    /// from (light?, bg, fg, accent); re-derive only on change.
    visuals_key: Option<(bool, Color32, Color32, Color32)>,
    /// Decipher minimap cache keyed by document version: per-line
    /// (length, indent, statistical class, cluster, anomaly, boundary
    /// confidence). Every painted element encodes a computed quantity.
    decipher_mm: Option<(u64, Vec<(usize, usize, &'static str, usize, f32, f64)>)>,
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
    let initial_pal = app.theme.palette.clone();
    eframe::run_native(
        "term-ed",
        options,
        Box::new(move |cc| {
            // UE-332: light themes get light visuals from frame one.
            cc.egui_ctx.set_visuals(visuals_for(&initial_pal));
            Ok(Box::new(DesktopApp {
                app,
                activity: Activity::Explorer,
                scroll_top: 0,
                scroll_col: 0,
                last_cursor: (0, 0),
                last_active_tab: usize::MAX,
                editor_rect: Rect::NOTHING,
                caret_rect: Rect::NOTHING,
                font_size: 14.0,
                wheel_accum: 0.0,
                last_explorer_selected: None,
                last_palette_selected: None,
                last_completion_selected: None,
                last_tab_revealed: usize::MAX,
                image_tex: None,
                visuals_key: None,
                decipher_mm: None,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("desktop window failed: {e}"))
}

fn col(c: ratatui::style::Color) -> Color32 {
    let (r, g, b) = crate::theme::rgb(c);
    Color32::from_rgb(r, g, b)
}

/// UE-332: perceived luminance (0..=1) of a palette colour.
fn luminance(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// UE-332: egui Visuals derived from the theme palette. The base is
/// light or dark by background luminance (a light theme no longer gets
/// hardcoded dark widgets/scrollbars/popups), then the surfaces egui
/// owns are mapped onto palette fields.
fn visuals_for(pal: &Palette) -> egui::Visuals {
    let mut v = if luminance(col(pal.bg)) > 0.5 {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    v.override_text_color = Some(col(pal.fg));
    // Agent depth indent (UE-330) draws its own card borders.
    v.indent_has_left_vline = false;
    v.panel_fill = col(pal.sidebar_bg);
    v.window_fill = col(pal.popup_bg);
    v.window_stroke = Stroke::new(1.0_f32, col(pal.border));
    v.faint_bg_color = col(pal.line_highlight);
    v.extreme_bg_color = col(pal.input_bg);
    v.code_bg_color = col(pal.input_bg);
    v.hyperlink_color = col(pal.accent);
    v.warn_fg_color = col(pal.warning);
    v.error_fg_color = col(pal.error);
    v.selection.bg_fill = col(pal.selection);
    v.selection.stroke = Stroke::new(1.0_f32, col(pal.accent));
    v.widgets.noninteractive.bg_fill = col(pal.sidebar_bg);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, col(pal.sidebar_dim));
    v.widgets.inactive.bg_fill = col(pal.line_highlight);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, col(pal.sidebar_fg));
    v.widgets.hovered.bg_fill = col(pal.sidebar_selected);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, col(pal.fg));
    v.widgets.active.bg_fill = col(pal.sidebar_selected);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, col(pal.accent));
    v.widgets.open.bg_fill = col(pal.popup_bg);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, col(pal.popup_fg));
    v
}

/// Palette colour at reduced alpha (diff/agent card backgrounds).
fn tint(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

/// UE-332: paint one styled text run honouring bold/italic/underline,
/// not colour alone. Italic/underline go through a LayoutJob
/// TextFormat; bold is a second offset paint of the same galley (egui
/// ships no bold monospace face, and a heavier strike reads as bold
/// without shifting the monospace grid).
fn paint_styled(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
    bold: bool,
    italic: bool,
    underline: bool,
) {
    if text.is_empty() {
        return;
    }
    if !bold && !italic && !underline {
        painter.text(pos, Align2::LEFT_TOP, text, font, color);
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::text::TextFormat {
            font_id: font,
            color,
            italics: italic,
            underline: if underline {
                Stroke::new(1.0_f32, color)
            } else {
                Stroke::NONE
            },
            ..Default::default()
        },
    );
    let galley = painter.layout_job(job);
    if bold {
        painter.galley(pos + Vec2::new(0.6, 0.0), galley.clone(), color);
    }
    painter.galley(pos, galley, color);
}

/// UE-332: coverage gutter colour for LineView.coverage
/// (1 covered, 2 uncovered, 3 partial; 0 = no mark).
fn coverage_color(pal: &Palette, coverage: u8) -> Option<Color32> {
    match coverage {
        1 => Some(col(pal.success)),
        2 => Some(col(pal.error)),
        3 => Some(col(pal.warning)),
        _ => None,
    }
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

/// Full-width selectable row with hover/selected/active backgrounds,
/// focus ring, and scroll-into-view for the keyboard selection.
fn row(
    ui: &mut egui::Ui,
    pal: &Palette,
    selected: bool,
    active: bool,
    focused: bool,
    reveal: bool,
    height: f32,
    paint: impl FnOnce(&egui::Painter, Rect),
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let bg = if selected {
        col(pal.sidebar_selected)
    } else if active || resp.hovered() {
        col(pal.line_highlight)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 3.0, bg);
    if selected && focused {
        ui.painter().rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0_f32, col(pal.accent)),
            egui::StrokeKind::Inside,
        );
    }
    paint(ui.painter(), rect);
    // Reveal only when the selection just changed. Scrolling the
    // selected row into view every frame pins the list to it and makes
    // it impossible to scroll away from the focused file.
    if selected && reveal {
        resp.scroll_to_me(Some(egui::Align::Center));
    }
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
        egui::Key::Colon => Key::Char(':'),
        egui::Key::Pipe => Key::Char('|'),
        egui::Key::Questionmark => Key::Char('?'),
        egui::Key::Exclamationmark => Key::Char('!'),
        egui::Key::Plus => Key::Char('+'),
        egui::Key::OpenCurlyBracket => Key::Char('{'),
        egui::Key::CloseCurlyBracket => Key::Char('}'),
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
        // The editor owns the keyboard: egui widget focus would let
        // Space/Enter re-fire the last clicked chip and arrows walk
        // invisible focus. Surrender it every frame.
        if let Some(focused) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }
        let (events, scroll, hover, mods_now) = ctx.input(|i| {
            (
                i.events.clone(),
                i.smooth_scroll_delta,
                i.pointer.hover_pos(),
                i.modifiers,
            )
        });
        if hover.is_some_and(|p| self.editor_rect.contains(p)) {
            if scroll.y != 0.0 && mods_now.ctrl {
                if scroll.y > 0.0 {
                    self.app.run(Command::ZoomIn);
                } else {
                    self.app.run(Command::ZoomOut);
                }
            } else if scroll.y != 0.0 {
                self.wheel_accum += scroll.y / (self.font_size * 1.35);
                let lines = self.wheel_accum.trunc() as i64;
                if lines != 0 {
                    self.wheel_accum -= lines as f32;
                    self.scroll_top = (self.scroll_top as i64 - lines).max(0) as usize;
                }
            }
            if scroll.x != 0.0 {
                let cols = (scroll.x / 8.0).round() as i64;
                if cols != 0 {
                    self.scroll_col = (self.scroll_col as i64 - cols).max(0) as usize;
                }
            }
        }
        for ev in &events {
            match ev {
                egui::Event::Text(text) => {
                    // Alt+char already ran as a chord; egui-winit still
                    // emits Text for it. AltGr (ctrl+alt) is real text.
                    if !(mods_now.alt && !mods_now.ctrl) {
                        input::apply_text(&mut self.app, text);
                    }
                }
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
                    if matches!(mapped, Key::Char(_)) && !mods.any_chord() {
                        continue;
                    }
                    let key = if *key == egui::Key::Tab && modifiers.shift && !modifiers.ctrl {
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
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.app.run(Command::Quit);
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        egui::TopBottomPanel::top("menu")
            .frame(egui::Frame::new().fill(col(pal.titlebar_bg)))
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("term-ed · {}", view.root_name))
                                .color(col(pal.accent))
                                .strong(),
                        );
                        ui.separator();
                        for (label, cmd, hint) in [
                            ("New", Command::NewFile, "Ctrl+N"),
                            ("Open…", Command::QuickOpen, "Ctrl+P"),
                            ("Save", Command::Save, "Ctrl+S"),
                            ("Save All", Command::SaveAll, "Ctrl+K S"),
                            ("Find", Command::Find, "Ctrl+F"),
                            ("Search Files", Command::FindInFiles, "Ctrl+Shift+I"),
                            ("Terminal", Command::NewTerminal, "Ctrl+Shift+`"),
                            ("Palette", Command::CommandPalette, "Ctrl+Shift+P"),
                            ("Theme", Command::SelectTheme, ""),
                            ("Settings", Command::Settings, "Ctrl+,"),
                            ("Agent", Command::AgentToggle, "Ctrl+K A"),
                            (
                                "✦ AI",
                                Command::OpenAiMenu,
                                "Invented actions for this context",
                            ),
                        ] {
                            let selected = (cmd == Command::AgentToggle && view.agent.visible)
                                || (cmd == Command::FindInFiles && view.search.visible);
                            if chip(ui, &pal, label, selected)
                                .on_hover_text(hint)
                                .clicked()
                            {
                                self.app.run(cmd);
                            }
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let s = &view.status;
        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::new().fill(col(pal.status_bg)))
            .show(ctx, |ui| {
                egui::ScrollArea::horizontal().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(branch) = &s.branch {
                            ui.label(
                                egui::RichText::new(format!("⎇ {branch}"))
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                            ui.separator();
                        }
                        if chip(
                            ui,
                            &pal,
                            &format!("✕ {}  ⚠ {}", s.errors, s.warnings),
                            false,
                        )
                        .on_hover_text("Problems (Ctrl+Shift+M)")
                        .clicked()
                        {
                            self.app.run(Command::Problems);
                        }
                        if chip(ui, &pal, &format!("Ln {}, Col {}", s.line, s.col), false)
                            .on_hover_text("Go to line")
                            .clicked()
                        {
                            self.app.run(Command::GotoLine);
                        }
                        if !s.language.is_empty()
                            && chip(ui, &pal, &s.language, false)
                                .on_hover_text("Select language mode")
                                .clicked()
                        {
                            self.app.run(Command::SelectLanguage);
                        }
                        for part in [s.encoding, s.line_ending] {
                            ui.label(
                                egui::RichText::new(part)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if !s.indent.is_empty() {
                            ui.label(
                                egui::RichText::new(&s.indent)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if s.dirty {
                            ui.label(
                                egui::RichText::new("● unsaved")
                                    .color(col(pal.accent))
                                    .size(12.0),
                            );
                        }
                        if view.bookmark_count > 0
                            && chip(ui, &pal, &format!("⚑ {}", view.bookmark_count), false)
                                .on_hover_text("Next bookmark")
                                .clicked()
                        {
                            self.app.run(Command::NextBookmark);
                        }
                        if (view.zoom - 1.0).abs() > f32::EPSILON {
                            ui.label(
                                egui::RichText::new(format!("{:.0}%", view.zoom * 100.0))
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if let Some(preview) = &view.preview {
                            ui.label(
                                egui::RichText::new(format!("{preview} preview · read-only"))
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        if !view.intelli.status.is_empty() {
                            ui.label(
                                egui::RichText::new(&view.intelli.status)
                                    .color(col(pal.status_fg))
                                    .size(12.0),
                            );
                        }
                        ui.label(
                            egui::RichText::new(s.focus)
                                .color(col(pal.status_fg))
                                .size(12.0),
                        );
                        if chip(
                            ui,
                            &pal,
                            &format!("Agent: {}", s.agent_state),
                            view.agent.visible,
                        )
                        .clicked()
                        {
                            self.app.run(Command::AgentToggle);
                        }
                        if chip(ui, &pal, &s.theme, false).clicked() {
                            self.app.run(Command::SelectTheme);
                        }
                    });
                });
            });
    }

    fn side_panels(&mut self, ctx: &egui::Context, view: &SessionView) {
        // Derive left-panel activity from App state: opening search by any
        // route (menu, key, palette, activity icon) shows the search panel;
        // closing it returns to the explorer.
        if view.search.visible {
            self.activity = Activity::Search;
        } else if self.activity == Activity::Search {
            self.activity = Activity::Explorer;
        }
        let pal = self.app.theme.palette.clone();
        egui::SidePanel::left("activity")
            .exact_width(46.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    for (icon, act, hint) in [
                        ("🗀", Activity::Explorer, "Explorer (Ctrl+E)"),
                        ("⌕", Activity::Search, "Search in files (Ctrl+Shift+I)"),
                        // UE-328/329: source control + test explorer.
                        ("⎇", Activity::Scm, "Source control"),
                        ("✓", Activity::Tests, "Tests"),
                        ("▦", Activity::Data, "Data table grid"),
                        ("⬤", Activity::Debug, "Debugger"),
                        ("☰", Activity::Output, "Task output"),
                        (
                            "✧",
                            Activity::Ai,
                            "AI settings (autonomy, verification, budgets)",
                        ),
                        ("🔌", Activity::Mcp, "MCP servers, tools, sampling, trace"),
                        ("⇄", Activity::A2a, "A2A peers, tasks, contracts"),
                    ] {
                        if chip(ui, &pal, icon, self.activity == act)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            match act {
                                Activity::Explorer => {
                                    self.activity = act;
                                    self.app.run(Command::FocusExplorer);
                                }
                                Activity::Search => {
                                    self.app.run(Command::FindInFiles);
                                }
                                // Snapshot panels: switching only; the
                                // snapshot already carries scm/tests.
                                Activity::Scm
                                | Activity::Tests
                                | Activity::Data
                                | Activity::Debug
                                | Activity::Output
                                | Activity::Ai
                                | Activity::Mcp
                                | Activity::A2a => {
                                    self.activity = act;
                                }
                            }
                        }
                        ui.add_space(6.0);
                    }
                    if chip(ui, &pal, "✦", view.agent.visible)
                        .on_hover_text("AI agent (Ctrl+K A)")
                        .clicked()
                    {
                        self.app.run(Command::AgentToggle);
                    }
                    ui.add_space(6.0);
                    if chip(ui, &pal, ">_", !view.terminals.is_empty())
                        .on_hover_text("New terminal (Ctrl+Shift+`)")
                        .clicked()
                    {
                        self.app.run(Command::NewTerminal);
                    }
                    ui.add_space(6.0);
                    if chip(ui, &pal, "⚙", false)
                        .on_hover_text("Settings (Ctrl+,)")
                        .clicked()
                    {
                        self.app.run(Command::Settings);
                    }
                });
            });
        let show_left = view.search.visible
            || view.show_sidebar
            || matches!(
                self.activity,
                Activity::Scm
                    | Activity::Tests
                    | Activity::Data
                    | Activity::Debug
                    | Activity::Output
                    | Activity::Ai
                    | Activity::Mcp
                    | Activity::A2a
            );
        if show_left {
            egui::SidePanel::left("side")
                .resizable(true)
                .default_width(280.0)
                .min_width(180.0)
                .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
                .show(ctx, |ui| match self.activity {
                    Activity::Explorer => self.explorer_panel(ui, view),
                    Activity::Search => self.search_panel(ui, view),
                    Activity::Scm => self.scm_panel(ui, view, &pal),
                    Activity::Tests => self.tests_panel(ui, view, &pal),
                    Activity::Data => self.data_panel(ui, view, &pal),
                    Activity::Debug => self.debug_panel(ui, view, &pal),
                    Activity::Output => self.output_panel(ui, view, &pal),
                    Activity::Ai => self.ai_panel(ui, view, &pal),
                    Activity::Mcp => self.mcp_panel(ui, view, &pal),
                    Activity::A2a => self.a2a_panel(ui, view, &pal),
                });
        }
        if view.agent.visible {
            egui::SidePanel::right("agent")
                .resizable(true)
                .default_width(if view.agent.expanded { 640.0 } else { 380.0 })
                .min_width(280.0)
                .frame(egui::Frame::new().fill(col(pal.sidebar_bg)))
                .show(ctx, |ui| self.agent_panel(ui, view));
        }
        if !view.terminals.is_empty() {
            egui::TopBottomPanel::bottom("terminal")
                .resizable(true)
                .default_height(200.0)
                .min_height(90.0)
                .frame(egui::Frame::new().fill(col(pal.bg)))
                .show(ctx, |ui| self.terminal_panel(ui, view));
        }
    }

    /// UE-328: source-control panel, painted from the snapshot only
    /// (view.scm); actions go through the existing SCM commands.
    fn scm_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let scm = &view.scm;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("SOURCE CONTROL")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "↻", false)
                .on_hover_text("Refresh status")
                .clicked()
            {
                self.app.run(Command::ScmStatus);
            }
        });
        ui.label(
            egui::RichText::new(match &scm.branch {
                Some(branch) => format!("⎇ {branch}"),
                None => "⎇ no branch".to_owned(),
            })
            .color(col(pal.accent))
            .size(13.0)
            .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Stage all", false).clicked() {
                self.app.run(Command::ScmStageAll);
            }
            if chip(ui, pal, "Commit", false).clicked() {
                self.app.run(Command::ScmCommit);
            }
            if chip(ui, pal, "Stash", false)
                .on_hover_text("Stash push")
                .clicked()
            {
                self.app.run(Command::ScmStashPush);
            }
        });
        ui.separator();
        if scm.rows.is_empty() {
            ui.label(
                egui::RichText::new(if scm.branch.is_some() {
                    "No changes. Working tree clean."
                } else {
                    "No repository / no changes."
                })
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
            return;
        }
        // Conflicts first (they block everything), then staged, then
        // unstaged changes — same grouping as the TUI SCM list.
        let groups = ["Merge conflicts", "Staged changes", "Changes"];
        let mut clicked = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (group_idx, title) in groups.iter().enumerate() {
                let rows: Vec<_> = scm
                    .rows
                    .iter()
                    .filter(|r| match group_idx {
                        0 => r.conflict,
                        1 => r.staged && !r.conflict,
                        _ => !r.staged && !r.conflict,
                    })
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!("{title}  ({})", rows.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                for r in rows {
                    let path: &str = &r.path;
                    let status: &str = &r.status;
                    let status_color = if r.conflict {
                        col(pal.error)
                    } else if status.contains('A') {
                        col(pal.diff_added)
                    } else if status.contains('D') {
                        col(pal.diff_deleted)
                    } else if status.contains('M') || status.contains('R') {
                        col(pal.diff_modified)
                    } else {
                        col(pal.sidebar_dim)
                    };
                    let (dir, name) = match path.rfind('/') {
                        Some(i) => (&path[..i + 1], &path[i + 1..]),
                        None => ("", path),
                    };
                    let name = name.to_owned();
                    let dir = dir.to_owned();
                    let status_text = status.trim().to_owned();
                    let resp = row(
                        ui,
                        pal,
                        false,
                        false,
                        false,
                        false,
                        22.0,
                        |painter, rect| {
                            // Status chip: tinted pill, status letter(s).
                            let chip_rect = Rect::from_min_size(
                                Pos2::new(rect.left() + 6.0, rect.center().y - 8.0),
                                Vec2::new(30.0, 16.0),
                            );
                            painter.rect_filled(chip_rect, 4.0, tint(status_color, 48));
                            painter.text(
                                chip_rect.center(),
                                Align2::CENTER_CENTER,
                                &status_text,
                                FontId::monospace(11.0),
                                status_color,
                            );
                            painter.text(
                                Pos2::new(rect.left() + 42.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                &name,
                                FontId::proportional(13.0),
                                col(pal.sidebar_fg),
                            );
                            if !dir.is_empty() {
                                let name_w = painter
                                    .layout_no_wrap(
                                        name.clone(),
                                        FontId::proportional(13.0),
                                        col(pal.sidebar_fg),
                                    )
                                    .size()
                                    .x;
                                painter.text(
                                    Pos2::new(rect.left() + 48.0 + name_w, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    &dir,
                                    FontId::proportional(11.0),
                                    col(pal.sidebar_dim),
                                );
                            }
                        },
                    );
                    if resp.on_hover_text(path.to_owned()).clicked() {
                        clicked = true;
                    }
                }
            }
        });
        if clicked {
            self.app.run(Command::ScmStatus);
        }
    }

    /// UE-329: test panel, painted from the snapshot only
    /// (view.tests); actions go through the existing test commands.
    fn tests_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let tests = &view.tests;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("TESTS")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "▶ Run all", false).clicked() {
                self.app.run(Command::TestRunAll);
            }
            if chip(ui, pal, "↻ Failed", false)
                .on_hover_text("Re-run failed tests")
                .clicked()
            {
                self.app.run(Command::TestRerunFailed);
            }
        });
        // Summary chips: pass / fail / ignored counts from the snapshot.
        ui.horizontal_wrapped(|ui| {
            for (text, color) in [
                (format!("✓ {} passed", tests.passed), col(pal.success)),
                (format!("✕ {} failed", tests.failed), col(pal.error)),
                (format!("○ {} ignored", tests.ignored), col(pal.sidebar_dim)),
            ] {
                let galley =
                    ui.painter()
                        .layout_no_wrap(text.clone(), FontId::proportional(12.0), color);
                let (rect, _) =
                    ui.allocate_exact_size(galley.size() + Vec2::new(14.0, 6.0), Sense::hover());
                ui.painter().rect_filled(rect, 8.0, tint(color, 40));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    &text,
                    FontId::proportional(12.0),
                    color,
                );
            }
        });
        ui.separator();
        if tests.rows.is_empty() {
            ui.label(
                egui::RichText::new("No test results yet. Run all to populate.")
                    .color(col(pal.sidebar_dim))
                    .size(12.0),
            );
            return;
        }
        let mut clicked = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for r in &tests.rows {
                let name: &str = &r.name;
                let status: &str = &r.status;
                let detail: &str = &r.detail;
                let lower = status.to_ascii_lowercase();
                let (glyph, color) = if lower.contains("pass") || lower == "ok" {
                    ("✓", col(pal.success))
                } else if lower.contains("fail") || lower.contains("error") {
                    ("✕", col(pal.error))
                } else if lower.contains("ignor") || lower.contains("skip") {
                    ("○", col(pal.sidebar_dim))
                } else if lower.contains("run") {
                    ("◐", col(pal.warning))
                } else {
                    ("•", col(pal.sidebar_dim))
                };
                let name = name.to_owned();
                let detail = detail.to_owned();
                let hover = if detail.is_empty() {
                    format!("{name} — {status}")
                } else {
                    format!("{name} — {status}: {detail}")
                };
                let resp = row(
                    ui,
                    pal,
                    false,
                    false,
                    false,
                    false,
                    22.0,
                    |painter, rect| {
                        painter.text(
                            Pos2::new(rect.left() + 8.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            glyph,
                            FontId::proportional(13.0),
                            color,
                        );
                        painter.text(
                            Pos2::new(rect.left() + 26.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &name,
                            FontId::proportional(12.5),
                            col(pal.sidebar_fg),
                        );
                        if !detail.is_empty() {
                            painter.text(
                                Pos2::new(rect.right() - 6.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                &detail,
                                FontId::proportional(11.0),
                                col(pal.sidebar_dim),
                            );
                        }
                    },
                );
                if resp.on_hover_text(hover).clicked() {
                    clicked = true;
                }
            }
        });
        if clicked {
            self.app.run(Command::TestExplorer);
        }
    }

    /// UE-345: data-table grid panel (snapshot-only painting).
    fn data_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let grid = &view.data_grid;
        ui.label(
            egui::RichText::new("DATA")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        if grid.headers.is_empty() {
            ui.label(
                egui::RichText::new(
                    "No table loaded. Open a CSV/TSV/JSONL and run Data: Table Grid Panel.",
                )
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
            if chip(ui, pal, "Load table", false).clicked() {
                self.app.run(Command::DataGridPanel);
            }
            return;
        }
        ui.label(
            egui::RichText::new(format!("{} · {} rows", grid.source, grid.total_rows))
                .color(col(pal.accent))
                .size(12.0)
                .strong(),
        );
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Sort / columns", false).clicked() {
                self.app.run(Command::DataTableSort);
            }
            if chip(ui, pal, "Query (SQL)", false).clicked() {
                self.app.run(Command::DataTableQuery);
            }
            if chip(ui, pal, "Export", false).clicked() {
                self.app.run(Command::DataTableExport);
            }
        });
        ui.separator();
        egui::ScrollArea::both().show(ui, |ui| {
            egui::Grid::new("data-grid")
                .striped(true)
                .spacing([14.0, 3.0])
                .show(ui, |ui| {
                    for h in &grid.headers {
                        ui.label(
                            egui::RichText::new(h)
                                .color(col(pal.accent))
                                .size(12.0)
                                .strong(),
                        );
                    }
                    ui.end_row();
                    for row in &grid.rows {
                        for cell in row {
                            ui.label(
                                egui::RichText::new(cell)
                                    .color(col(pal.sidebar_fg))
                                    .size(12.0),
                            );
                        }
                        ui.end_row();
                    }
                });
            if grid.total_rows > grid.rows.len() {
                ui.label(
                    egui::RichText::new(format!(
                        "… {} more rows (snapshot cap)",
                        grid.total_rows - grid.rows.len()
                    ))
                    .color(col(pal.sidebar_dim))
                    .size(11.0),
                );
            }
        });
    }

    /// UE-346: debugger panel — session, stopped line, breakpoints, watch.
    fn debug_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        let dbg = &view.debug;
        ui.label(
            egui::RichText::new("RUN AND DEBUG")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        ui.label(
            egui::RichText::new(format!("Session: {}", dbg.session_label))
                .color(col(pal.accent))
                .size(12.0)
                .strong(),
        );
        if let Some(stopped) = &dbg.stopped {
            ui.label(
                egui::RichText::new(format!("⬤ stopped at {stopped}"))
                    .color(col(pal.warning))
                    .size(12.0),
            );
        }
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Launch live", false).clicked() {
                self.app.run(Command::DebugLaunchLive);
            }
            if chip(ui, pal, "Continue", false).clicked() {
                self.app.run(Command::DebugContinue);
            }
            if chip(ui, pal, "Step over", false).clicked() {
                self.app.run(Command::DebugStepOver);
            }
            if chip(ui, pal, "Step in", false).clicked() {
                self.app.run(Command::DebugStepIn);
            }
            if chip(ui, pal, "Step out", false).clicked() {
                self.app.run(Command::DebugStepOut);
            }
            if chip(ui, pal, "Stop", false).clicked() {
                self.app.run(Command::DebugStop);
            }
        });
        ui.separator();
        ui.label(
            egui::RichText::new(format!("BREAKPOINTS ({})", dbg.breakpoints.len()))
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("dbg-bps")
            .max_height(220.0)
            .show(ui, |ui| {
                if dbg.breakpoints.is_empty() {
                    ui.label(
                        egui::RichText::new("None. Toggle one at the caret.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for bp in &dbg.breakpoints {
                    ui.label(
                        egui::RichText::new(format!("⬤ {bp}"))
                            .color(col(pal.error))
                            .size(12.0),
                    );
                }
            });
        ui.separator();
        ui.label(
            egui::RichText::new(format!("WATCH ({})", dbg.watches.len()))
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("dbg-watch")
            .show(ui, |ui| {
                if dbg.watches.is_empty() {
                    ui.label(
                        egui::RichText::new("No watch expressions.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for w in &dbg.watches {
                    ui.label(
                        egui::RichText::new(w)
                            .color(col(pal.sidebar_fg))
                            .size(12.0)
                            .monospace(),
                    );
                }
            });
    }

    /// UE-347: task output channel panel.
    fn output_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("TASK OUTPUT")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "Problems", false).clicked() {
                self.app.run(Command::TaskProblems);
            }
            if chip(ui, pal, "Watch", false).clicked() {
                self.app.run(Command::TaskWatchToggle);
            }
        });
        ui.separator();
        if view.task_output.is_empty() {
            ui.label(
                egui::RichText::new("No task output yet. Run a task to populate the channel.")
                    .color(col(pal.sidebar_dim))
                    .size(12.0),
            );
            return;
        }
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| {
                for line in &view.task_output {
                    ui.label(
                        egui::RichText::new(line)
                            .color(col(pal.sidebar_fg))
                            .size(11.5)
                            .monospace(),
                    );
                }
            });
    }

    /// Persist one AI-policy mutation through the same validated
    /// save path as the settings palette; failures toast, never
    /// pretend to have saved.
    fn save_ai(&mut self, mutate: impl FnOnce(&mut crate::config::AiConfig)) {
        let mut prefs = self.app.preferences.clone();
        mutate(&mut prefs.agent.ai);
        if let Err(e) = self.app.save_preferences(prefs) {
            self.app
                .toast(format!("AI settings: {e:#}"), crate::app::ToastKind::Error);
        }
    }

    /// AI settings panel: presets first, raw knobs under them, all
    /// painted from the snapshot row model; a click cycles the value
    /// and persists it.
    fn ai_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.label(
            egui::RichText::new("AI SETTINGS")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        ui.label(
            egui::RichText::new(&view.ai_settings.summary)
                .color(col(pal.accent))
                .size(11.5),
        );
        ui.horizontal_wrapped(|ui| {
            if chip(ui, pal, "Agent config", false)
                .on_hover_text("Full agent configuration palette")
                .clicked()
            {
                self.app.run(Command::AgentSettings);
            }
            if chip(ui, pal, "MCP", false).clicked() {
                self.activity = Activity::Mcp;
            }
            if chip(ui, pal, "A2A", false).clicked() {
                self.activity = Activity::A2a;
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("ai-settings")
            .show(ui, |ui| {
                let mut group = "";
                for row in &view.ai_settings.rows {
                    if row.group != group {
                        group = row.group;
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(group.to_uppercase())
                                .color(col(pal.sidebar_dim))
                                .size(11.0)
                                .strong(),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&row.label)
                                .color(col(pal.sidebar_fg))
                                .size(12.0),
                        );
                        if chip(ui, pal, &row.value, false)
                            .on_hover_text(row.hint)
                            .clicked()
                        {
                            let id = row.id;
                            self.save_ai(|ai| {
                                ai.cycle(id);
                            });
                        }
                    });
                }
            });
    }

    /// MCP panel: servers with health/latency, persisted enable +
    /// authority ceiling + sampling budget, per-tool enable and a
    /// test-call entry, then the recent trace log.
    fn mcp_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("MCP SERVERS")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "Hub", false)
                .on_hover_text("MCP hub list (refreshes discovery)")
                .clicked()
            {
                self.app.run(Command::McpHubPanel);
            }
            if chip(ui, pal, "Prompts", false).clicked() {
                self.app.run(Command::McpPrompts);
            }
            if chip(ui, pal, "Resources", false).clicked() {
                self.app.run(Command::McpResources);
            }
        });
        ui.label(
            egui::RichText::new(&view.mcp.health)
                .color(col(pal.accent))
                .size(11.5),
        );
        ui.label(
            egui::RichText::new(&view.mcp.sampling_line)
                .color(col(pal.sidebar_dim))
                .size(11.5),
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("mcp-servers")
            .max_height(420.0)
            .show(ui, |ui| {
                if view.mcp.servers.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No MCP servers discovered (.mcp.json / Cursor / VS Code / Zed / Claude configs).",
                        )
                        .color(col(pal.sidebar_dim))
                        .size(12.0),
                    );
                }
                for server in &view.mcp.servers {
                    let dot = if !server.enabled {
                        "○"
                    } else if server.connected {
                        "●"
                    } else {
                        "◐"
                    };
                    ui.horizontal_wrapped(|ui| {
                        if chip(ui, pal, &format!("{dot} {}", server.name), server.enabled)
                            .on_hover_text("Enable / disable server (persisted)")
                            .clicked()
                        {
                            let name = server.name.clone();
                            self.save_ai(|ai| {
                                ai.mcp.toggle_server(&name);
                            });
                        }
                        ui.label(
                            egui::RichText::new(&server.status)
                                .color(col(if server.connected {
                                    pal.success
                                } else {
                                    pal.sidebar_dim
                                }))
                                .size(11.5),
                        );
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {} tools · {} resources · {} prompts{}",
                            server.transport,
                            server.tools.len(),
                            server.resource_count,
                            server.prompt_count,
                            if server.env_keys.is_empty() {
                                String::new()
                            } else {
                                format!(" · env: {}", server.env_keys.join(", "))
                            },
                        ))
                        .color(col(pal.sidebar_dim))
                        .size(11.0),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if chip(
                            ui,
                            pal,
                            &format!("ceiling: {}", server.authority_ceiling),
                            false,
                        )
                        .on_hover_text("Authority ceiling for this server's tools")
                        .clicked()
                        {
                            let name = server.name.clone();
                            self.save_ai(|ai| {
                                ai.mcp.cycle_ceiling(&name);
                            });
                        }
                        if chip(
                            ui,
                            pal,
                            &format!(
                                "sampling: {} left of {}",
                                server.sampling_remaining, server.sampling_budget
                            ),
                            false,
                        )
                        .on_hover_text("Per-server sampling budget override")
                        .clicked()
                        {
                            let name = server.name.clone();
                            self.save_ai(|ai| {
                                ai.mcp.cycle_sampling_budget(&name);
                            });
                        }
                    });
                    for tool in &server.tools {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(14.0);
                            if chip(
                                ui,
                                pal,
                                &format!(
                                    "{} {}",
                                    if tool.enabled { "●" } else { "○" },
                                    tool.name
                                ),
                                tool.enabled,
                            )
                            .on_hover_text(if tool.description.is_empty() {
                                "Enable / disable tool (persisted)"
                            } else {
                                &tool.description
                            })
                            .clicked()
                            {
                                let (srv, name) = (server.name.clone(), tool.name.clone());
                                self.save_ai(|ai| {
                                    ai.mcp.toggle_tool(&srv, &name);
                                });
                            }
                            if chip(ui, pal, "test", false)
                                .on_hover_text("Stage a permission-gated test call in the agent input")
                                .clicked()
                            {
                                self.mcp_test_call(&tool.namespaced, &tool.required_args);
                            }
                        });
                    }
                    ui.add_space(6.0);
                }
            });
        ui.separator();
        ui.label(
            egui::RichText::new("TRACE")
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
        );
        egui::ScrollArea::vertical()
            .id_salt("mcp-trace")
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if view.mcp.trace_lines.is_empty() {
                    ui.label(
                        egui::RichText::new("No trace events yet.")
                            .color(col(pal.sidebar_dim))
                            .size(11.5),
                    );
                }
                for line in &view.mcp.trace_lines {
                    ui.label(
                        egui::RichText::new(line)
                            .color(col(pal.sidebar_fg))
                            .size(11.0)
                            .monospace(),
                    );
                }
                for line in &view.mcp.slowest_tools {
                    ui.label(
                        egui::RichText::new(format!("slow: {line}"))
                            .color(col(pal.warning))
                            .size(11.0)
                            .monospace(),
                    );
                }
            });
    }

    /// Validate a test call against the hub inventory, then stage it
    /// in the agent input so it runs through the normal
    /// permission-gated tool path — never executed from the panel.
    fn mcp_test_call(&mut self, namespaced: &str, required_args: &[String]) {
        match self.app.mcp_hub_view.build_test_call(namespaced, "{}") {
            Ok(plan) => {
                self.app.agent.input = format!(
                    "Call the MCP tool {} with arguments {} and report the result.",
                    plan.namespaced, plan.args_json
                );
                self.app.agent.cursor = self.app.agent.input.chars().count();
                self.app.show_agent = true;
                self.app.focus = Focus::Agent;
            }
            Err(e) => {
                let hint = if required_args.is_empty() {
                    e
                } else {
                    format!("{e} (required: {})", required_args.join(", "))
                };
                self.app.toast(hint, crate::app::ToastKind::Info);
                self.app.agent.input = format!("Call the MCP tool {namespaced} with arguments: ");
                self.app.agent.cursor = self.app.agent.input.chars().count();
                self.app.show_agent = true;
                self.app.focus = Focus::Agent;
            }
        }
    }

    /// A2A panel: configured peers (agent-card info, enable,
    /// ceiling), roster/task states, contracts, contract defaults.
    fn a2a_panel(&mut self, ui: &mut egui::Ui, view: &SessionView, pal: &Palette) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("A2A AGENTS")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            if chip(ui, pal, "Roster", false).clicked() {
                self.app.run(Command::AgentRoster);
            }
            if chip(ui, pal, "Contracts", false).clicked() {
                self.app.run(Command::AgentContracts);
            }
        });
        ui.label(
            egui::RichText::new(format!("defaults: {}", view.a2a.contract_defaults_line))
                .color(col(pal.sidebar_dim))
                .size(11.5),
        );
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("a2a-panel")
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!("PEERS ({})", view.a2a.peers.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                if view.a2a.peers.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No A2A peers configured. Add peers under agent.ai.a2a.peers in settings.",
                        )
                        .color(col(pal.sidebar_dim))
                        .size(12.0),
                    );
                }
                for peer in &view.a2a.peers {
                    ui.horizontal_wrapped(|ui| {
                        if chip(
                            ui,
                            pal,
                            &format!(
                                "{} {}",
                                if peer.enabled { "●" } else { "○" },
                                if peer.name.is_empty() { &peer.id } else { &peer.name }
                            ),
                            peer.enabled,
                        )
                        .on_hover_text("Enable / disable peer (persisted)")
                        .clicked()
                        {
                            let id = peer.id.clone();
                            self.save_ai(|ai| {
                                ai.a2a.toggle_peer(&id);
                            });
                        }
                        if chip(ui, pal, &format!("ceiling: {}", peer.authority_ceiling), false)
                            .clicked()
                        {
                            let id = peer.id.clone();
                            self.save_ai(|ai| {
                                ai.a2a.cycle_peer_ceiling(&id);
                            });
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "{}{}",
                            peer.endpoint,
                            if peer.skills.is_empty() {
                                String::new()
                            } else {
                                format!(" · skills: {}", peer.skills.join(", "))
                            },
                        ))
                        .color(col(pal.sidebar_dim))
                        .size(11.0),
                    );
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("TASKS ({})", view.a2a.agents.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                if view.a2a.agents.is_empty() {
                    ui.label(
                        egui::RichText::new("No agents in the roster yet.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for agent in &view.a2a.agents {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} {} · {} · {}{}",
                            if agent.active { "●" } else { "○" },
                            agent.name,
                            agent.role,
                            agent.status,
                            agent
                                .parent
                                .as_ref()
                                .map(|p| format!(" · under {p}"))
                                .unwrap_or_default(),
                        ))
                        .color(col(if agent.over_budget {
                            pal.error
                        } else {
                            pal.sidebar_fg
                        }))
                        .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "  {} {}",
                            agent.budget_bar, agent.budget_line
                        ))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .monospace(),
                    );
                }
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("CONTRACTS ({})", view.a2a.contracts.len()))
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                if view.a2a.contracts.is_empty() {
                    ui.label(
                        egui::RichText::new("No contracts yet.")
                            .color(col(pal.sidebar_dim))
                            .size(12.0),
                    );
                }
                for contract in &view.a2a.contracts {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} · {} · {}",
                            contract.title, contract.agent_id, contract.state
                        ))
                        .color(col(if contract.terminal {
                            pal.sidebar_dim
                        } else {
                            pal.accent
                        }))
                        .size(12.0),
                    );
                    ui.label(
                        egui::RichText::new(format!("  {}", contract.budget_line))
                            .color(col(pal.sidebar_dim))
                            .size(11.0),
                    );
                    for criterion in &contract.criteria {
                        ui.label(
                            egui::RichText::new(format!("  · {criterion}"))
                                .color(col(pal.sidebar_dim))
                                .size(11.0),
                        );
                    }
                }
            });
    }

    fn explorer_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(view.root_name.to_uppercase())
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            )
            .on_hover_text(view.root.display().to_string());
            if chip(ui, &pal, "↻", false)
                .on_hover_text("Refresh")
                .clicked()
            {
                self.app.explorer.refresh();
            }
            if chip(ui, &pal, "+", false)
                .on_hover_text("New file")
                .clicked()
            {
                self.app.run(Command::NewFile);
            }
            if chip(ui, &pal, "⌕", false)
                .on_hover_text("Quick open (Ctrl+P)")
                .clicked()
            {
                self.app.run(Command::QuickOpen);
            }
            if chip(ui, &pal, "⊟", false)
                .on_hover_text("Collapse folders")
                .clicked()
            {
                self.app.explorer.expanded.clear();
                self.app.explorer.rebuild();
            }
        });
        ui.separator();
        // PageUp/PageDown in the explorer use the visible row count.
        let page = ((ui.available_height() / 22.0) as u16).max(1);
        self.app.layout.sidebar_list.height = page;
        let focused = view.focus == Focus::Explorer;
        let explorer_selected = view.explorer.iter().find(|r| r.selected).map(|r| r.index);
        let explorer_reveal = explorer_selected != self.last_explorer_selected;
        self.last_explorer_selected = explorer_selected;
        let mut open: Option<std::path::PathBuf> = None;
        let mut toggle: Option<usize> = None;
        let mut reveal: Option<std::path::PathBuf> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for r in &view.explorer {
                let glyph = if r.is_dir {
                    if r.expanded { "▾" } else { "▸" }
                } else {
                    " "
                };
                // UE-319: snapshot icon (nerd_font + per-type colour),
                // same table as the TUI explorer.
                let icon = r.icon;
                let icon_color = r.icon_color;
                let name = r.name.clone();
                let depth = r.depth;
                let dirty = r.dirty;
                let archive = r.is_archive;
                let resp = row(
                    ui,
                    &pal,
                    r.selected,
                    r.active,
                    focused,
                    explorer_reveal,
                    22.0,
                    |painter, rect| {
                        let mut x = rect.left() + 6.0 + depth as f32 * 14.0;
                        for d in 0..depth {
                            let gx = rect.left() + 12.0 + d as f32 * 14.0;
                            painter.line_segment(
                                [Pos2::new(gx, rect.top()), Pos2::new(gx, rect.bottom())],
                                Stroke::new(1.0_f32, col(pal.indent_guide)),
                            );
                        }
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            glyph,
                            FontId::proportional(12.0),
                            col(pal.sidebar_dim),
                        );
                        x += 14.0;
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            icon,
                            FontId::proportional(12.0),
                            col(icon_color),
                        );
                        x += 20.0;
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            &name,
                            FontId::proportional(13.0),
                            if r.active {
                                col(pal.accent)
                            } else {
                                col(pal.sidebar_fg)
                            },
                        );
                        if archive {
                            painter.text(
                                Pos2::new(rect.right() - 34.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                "ZIP",
                                FontId::proportional(10.0),
                                col(pal.sidebar_dim),
                            );
                        }
                        if dirty {
                            painter.circle_filled(
                                Pos2::new(rect.right() - 10.0, rect.center().y),
                                3.5,
                                col(pal.accent),
                            );
                        }
                    },
                );
                let resp = resp.on_hover_text(r.path.display().to_string());
                if resp.clicked() {
                    self.app.explorer.selected = r.index;
                    self.app.focus = Focus::Explorer;
                    if r.is_dir || r.is_archive {
                        toggle = Some(r.index);
                    } else {
                        open = Some(r.path.clone());
                    }
                }
                let path = r.path.clone();
                let is_dir = r.is_dir;
                resp.context_menu(|ui| {
                    if chip(ui, &pal, "Open", false).clicked() {
                        if is_dir {
                            toggle = Some(r.index);
                        } else {
                            open = Some(path.clone());
                        }
                        ui.close();
                    }
                    if chip(ui, &pal, "Reveal in explorer", false).clicked() {
                        reveal = Some(path.clone());
                        ui.close();
                    }
                    if chip(ui, &pal, "Copy path", false).clicked() {
                        ui.ctx().copy_text(path.display().to_string());
                        ui.close();
                    }
                    if chip(ui, &pal, "Search in files", false).clicked() {
                        self.app.run(Command::FindInFiles);
                        ui.close();
                    }
                    // UE-215: invented AI entries for the clicked file.
                    if !is_dir {
                        for entry in self
                            .app
                            .ai_entries_for_file(&path, crate::core::ai_menu::MenuOrigin::Explorer)
                        {
                            if chip(ui, &pal, &entry.title, false)
                                .on_hover_text(entry.hint())
                                .clicked()
                            {
                                self.app.run_invented_ai(&entry);
                                ui.close();
                            }
                        }
                    }
                });
            }
        });
        if let Some(idx) = toggle {
            self.app.explorer.toggle(idx);
        }
        if let Some(path) = reveal {
            self.app.explorer.reveal(&path);
            self.app.focus = Focus::Explorer;
        }
        if let Some(path) = open {
            self.app.open_file(&path);
            self.scroll_top = 0;
            self.scroll_col = 0;
        }
    }

    fn search_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let s = &view.search;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(if s.replace {
                    "SEARCH & REPLACE"
                } else {
                    "SEARCH"
                })
                .color(col(pal.sidebar_dim))
                .size(11.0)
                .strong(),
            );
            if chip(ui, &pal, "✕", false)
                .on_hover_text("Close (Esc)")
                .clicked()
            {
                self.app.search.visible = false;
                self.app.focus = Focus::Editor;
            }
        });
        let fields: [(&str, &str, SearchField); 6] = [
            ("query", "Search…", SearchField::Query),
            ("replace", "Replace…", SearchField::Replace),
            ("root", "Where (empty = project)", SearchField::Root),
            ("dirs", "Dirs src;!bin", SearchField::Dirs),
            ("filter", "Files *.rs;!*.toml", SearchField::Filter),
            ("limit", "Limit", SearchField::Limit),
        ];
        for (name, placeholder, field) in fields {
            if name == "replace" && !s.replace {
                continue;
            }
            let value = match name {
                "query" => &s.query,
                "replace" => &s.replacement,
                "root" => &s.root,
                "dirs" => &s.dirs,
                "filter" => &s.filter,
                _ => &s.limit,
            };
            let focused = s.field == name && view.focus == Focus::Search;
            let text = if value.is_empty() {
                placeholder.to_owned()
            } else if focused {
                format!("{value}▏")
            } else {
                value.clone()
            };
            let resp = row(
                ui,
                &pal,
                focused,
                false,
                focused,
                false,
                24.0,
                |painter, rect| {
                    painter.text(
                        Pos2::new(rect.left() + 8.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &text,
                        FontId::proportional(13.0),
                        if value.is_empty() {
                            col(pal.sidebar_dim)
                        } else {
                            col(pal.fg)
                        },
                    );
                },
            );
            if resp.clicked() {
                self.app.search.field = field;
                self.app.focus = Focus::Search;
            }
        }
        ui.horizontal(|ui| {
            for (label, flag) in [
                ("Aa", s.case_sensitive),
                ("Word", s.whole_word),
                (".*", s.regex),
            ] {
                if chip(ui, &pal, label, flag).clicked() {
                    match label {
                        "Aa" => self.app.search.case_sensitive = !flag,
                        "Word" => self.app.search.whole_word = !flag,
                        _ => self.app.search.regex = !flag,
                    }
                    self.app.focus = Focus::Search;
                }
            }
            if s.replace
                && chip(ui, &pal, "Replace all", false)
                    .on_hover_text("Ctrl+Enter in search")
                    .clicked()
            {
                self.app.focus = Focus::Search;
                input::apply_key(
                    &mut self.app,
                    KeyInput {
                        key: Key::Enter,
                        modifiers: Modifiers {
                            ctrl: true,
                            ..Default::default()
                        },
                    },
                );
            }
        });
        if !s.status.is_empty() {
            ui.label(
                egui::RichText::new(&s.status)
                    .color(if s.error {
                        col(pal.error)
                    } else {
                        col(pal.sidebar_dim)
                    })
                    .size(12.0),
            );
        }
        ui.separator();
        if s.rows.is_empty() {
            ui.label(
                egui::RichText::new(if s.query.is_empty() {
                    "Type to search the project. Enter opens a hit."
                } else {
                    "No results."
                })
                .color(col(pal.sidebar_dim))
                .size(12.0),
            );
        }
        let focused = view.focus == Focus::Search;
        let mut open_hit: Option<(usize, usize)> = None;
        let mut replace_hit: Option<(usize, usize)> = None;
        let mut toggle_file: Option<std::path::PathBuf> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for r in &s.rows {
                if r.is_file {
                    let label = format!(
                        "{} {}  ({})",
                        if r.collapsed { "▸" } else { "▾" },
                        r.rel,
                        r.count
                    );
                    let resp = row(
                        ui,
                        &pal,
                        r.selected,
                        false,
                        focused,
                        false,
                        22.0,
                        |painter, rect| {
                            painter.text(
                                Pos2::new(rect.left() + 6.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                &label,
                                FontId::proportional(12.5),
                                col(pal.accent),
                            );
                        },
                    );
                    if resp.clicked() {
                        toggle_file = Some(r.path.clone());
                    }
                } else {
                    let text = r.text.trim().to_owned();
                    let line_no = r.line + 1;
                    let resp = row(
                        ui,
                        &pal,
                        r.selected,
                        false,
                        focused,
                        false,
                        22.0,
                        |painter, rect| {
                            painter.text(
                                Pos2::new(rect.left() + 22.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{line_no}: {text}"),
                                FontId::monospace(12.0),
                                col(pal.sidebar_fg),
                            );
                        },
                    );
                    if resp.clicked() {
                        open_hit = Some((r.file_index, r.match_index));
                    }
                    {
                        let (fi, mi) = (r.file_index, r.match_index);
                        let show_replace = s.replace;
                        let hit_path = r.path.clone();
                        let hit_line = r.line;
                        let hit_text = r.text.clone();
                        let query = s.query.clone();
                        resp.context_menu(|ui| {
                            if show_replace && chip(ui, &pal, "Replace this match", false).clicked()
                            {
                                replace_hit = Some((fi, mi));
                                ui.close();
                            }
                            // UE-217: invented AI entries for this match.
                            for entry in self
                                .app
                                .ai_entries_for_search(&hit_path, &query, hit_line, &hit_text)
                            {
                                if chip(ui, &pal, &entry.title, false)
                                    .on_hover_text(entry.hint())
                                    .clicked()
                                {
                                    self.app.run_invented_ai(&entry);
                                    ui.close();
                                }
                            }
                        });
                    }
                }
            }
        });
        if let Some(path) = toggle_file {
            if !self.app.search.collapsed.remove(&path) {
                self.app.search.collapsed.insert(path);
            }
        }
        if let Some((fi, mi)) = replace_hit {
            self.app.search_replace_one(fi, mi);
        }
        if let Some((fi, mi)) = open_hit {
            self.app.search.selected = Some((fi, mi));
            self.app.open_search_hit(fi, mi);
            self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
        }
    }

    fn agent_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            wrap_label(ui,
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
            if chip(ui, &pal, "⚙", false)
                .on_hover_text("Agent settings")
                .clicked()
            {
                self.app.run(Command::AgentSettings);
            }
            if chip(ui, &pal, "⤢", view.agent.expanded)
                .on_hover_text("Expand / dock")
                .clicked()
            {
                self.app.agent_expanded = !self.app.agent_expanded;
            }
            if chip(ui, &pal, "✕", false).clicked() {
                self.app.run(Command::AgentToggle);
            }
        });
        let mut meta = view.agent.state_label.clone();
        if let Some(model) = &view.agent.model_label {
            meta.push_str(&format!(" · {model}"));
        }
        if let Some(context) = &view.agent.context_label {
            meta.push_str(&format!(" · {context}"));
        }
        wrap_label(ui,
            egui::RichText::new(meta)
                .color(col(pal.sidebar_dim))
                .size(12.0),
        );
        if view.agent.working {
            let turn = view.agent.turn_secs.unwrap_or(0);
            let idle = view.agent.idle_secs;
            wrap_label(ui,
                egui::RichText::new(format!(
                    "Working {turn}s · last activity {idle}s ago{}",
                    if idle >= 20 {
                        " — waiting on the model/provider"
                    } else {
                        ""
                    }
                ))
                .color(if idle >= 60 {
                    col(pal.warning)
                } else {
                    col(pal.accent)
                })
                .size(12.0),
            );
        }
        ui.separator();
        let mut answer: Option<(usize, String)> = None;
        egui::ScrollArea::vertical()
            .stick_to_bottom(view.agent.working)
            .max_height((ui.available_height() - 110.0).max(80.0))
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width());
                if view.agent.lines.is_empty() {
                    wrap_label(ui,
                        egui::RichText::new(
                            "Ask the agent to edit, explain or build. Enter sends; permission prompts appear here as buttons.",
                        )
                        .color(col(pal.sidebar_dim)),
                    );
                }
                // UE-330: paint by kind — diffs, code, tool cards and
                // headings keep their shape instead of flattening to
                // tag + plain label. Depth indents nested tool work.
                for (line_idx, line) in view.agent.lines.iter().enumerate() {
                    let indent = (line.depth.min(8) as f32) * 14.0;
                    ui.spacing_mut().indent = indent;
                    ui.indent(("agent-line", line_idx), |ui| {
                        let text = &line.text;
                        let tag_label = |ui: &mut egui::Ui, tag: &str, color: Color32| {
                            wrap_label(ui,
                                egui::RichText::new(tag).color(color).size(11.0).strong(),
                            );
                        };
                        match line.kind {
                            "heading" => {
                                ui.add_space(4.0);
                                if !text.is_empty() {
                                    wrap_label(ui,
                                        egui::RichText::new(text)
                                            .color(col(pal.accent))
                                            .size(14.0)
                                            .strong(),
                                    );
                                }
                                ui.separator();
                            }
                            "diff-add" | "diff-del" => {
                                let added = line.kind == "diff-add";
                                let color = if added {
                                    col(pal.diff_added)
                                } else {
                                    col(pal.diff_deleted)
                                };
                                let resp = egui::Frame::new()
                                    .fill(tint(color, 36))
                                    .inner_margin(egui::Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        wrap_label(ui,
                                            egui::RichText::new(text)
                                                .color(col(pal.fg))
                                                .font(FontId::monospace(12.5)),
                                        );
                                    });
                                // Solid edge in the diff colour.
                                let r = resp.response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
                                    0.0,
                                    color,
                                );
                            }
                            "code" => {
                                egui::Frame::new()
                                    .fill(col(pal.input_bg))
                                    .stroke(Stroke::new(1.0_f32, col(pal.border)))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        wrap_label(ui,
                                            egui::RichText::new(text)
                                                .color(col(pal.fg))
                                                .font(FontId::monospace(12.5)),
                                        );
                                    });
                            }
                            "tool" | "tool-error" => {
                                let failed = line.kind == "tool-error";
                                let edge = if failed {
                                    col(pal.error)
                                } else {
                                    col(pal.accent)
                                };
                                let resp = egui::Frame::new()
                                    .fill(col(pal.popup_bg))
                                    .stroke(Stroke::new(1.0_f32, col(pal.border)))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(
                                            ui,
                                            if failed { "Tool error" } else { "Tool" },
                                            if failed {
                                                col(pal.error)
                                            } else {
                                                col(pal.sidebar_dim)
                                            },
                                        );
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(if failed {
                                                        col(pal.error)
                                                    } else {
                                                        col(pal.fg)
                                                    })
                                                    .font(FontId::monospace(12.0)),
                                            );
                                        }
                                    });
                                // Left border marks the card as tool work.
                                let r = resp.response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
                                    0.0,
                                    edge,
                                );
                            }
                            "error" => {
                                let resp = egui::Frame::new()
                                    .fill(tint(col(pal.error), 32))
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(ui, "Error", col(pal.error));
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(col(pal.error))
                                                    .size(13.0),
                                            );
                                        }
                                    });
                                let r = resp.response.rect;
                                ui.painter().rect_filled(
                                    Rect::from_min_size(r.min, Vec2::new(3.0, r.height())),
                                    0.0,
                                    col(pal.error),
                                );
                            }
                            "permission" => {
                                egui::Frame::new()
                                    .fill(tint(col(pal.accent), 28))
                                    .stroke(Stroke::new(1.0_f32, col(pal.accent)))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(ui, "Permission needed", col(pal.accent));
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(col(pal.fg))
                                                    .size(13.0),
                                            );
                                        }
                                    });
                            }
                            "user" => {
                                egui::Frame::new()
                                    .fill(tint(col(pal.sidebar_selected), 160))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 5))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width());
                                        tag_label(ui, "You", col(pal.accent));
                                        if !text.is_empty() {
                                            wrap_label(ui,
                                                egui::RichText::new(text)
                                                    .color(col(pal.fg))
                                                    .size(13.0),
                                            );
                                        }
                                    });
                            }
                            "thought" | "notice" => {
                                if !text.is_empty() {
                                    wrap_label(ui,
                                        egui::RichText::new(text)
                                            .color(col(pal.sidebar_dim))
                                            .size(12.5)
                                            .italics(),
                                    );
                                }
                            }
                            // assistant / agent / plan / anything new:
                            // prose, plan keeps its accent tag.
                            other => {
                                if other == "plan" {
                                    tag_label(ui, "Plan", col(pal.accent));
                                }
                                if !text.is_empty() {
                                    wrap_label(ui,
                                        egui::RichText::new(text)
                                            .color(col(pal.fg))
                                            .size(13.0),
                                    );
                                }
                            }
                        }
                        if !line.options.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for (idx, (id, label, chosen)) in
                                    line.options.iter().enumerate()
                                {
                                    let text = format!("{}. {label}", idx + 1);
                                    if chip(ui, &pal, &text, *chosen).clicked() && !chosen {
                                        answer = Some((line.entry, id.clone()));
                                    }
                                }
                            });
                        }
                    });
                    ui.add_space(6.0);
                }
                ui.spacing_mut().indent = 18.0;
            });
        if let Some((entry, option)) = answer {
            self.app.agent_answer_permission(entry, Some(&option));
        }
        ui.separator();
        let input_text = if view.agent.input.is_empty() {
            "Message the agent… (Enter sends)".to_owned()
        } else {
            let chars: Vec<char> = view.agent.input.chars().collect();
            let cursor = view.agent.input_cursor.min(chars.len());
            let before: String = chars[..cursor].iter().collect();
            let after: String = chars[cursor..].iter().collect();
            format!("{before}▏{after}")
        };
        let focused = view.focus == Focus::Agent;
        // Wrapped input: long messages wrap to panel width and the
        // row grows with the wrapped line count (capped), instead of
        // clipping at the panel edge.
        let input_wrap_w = (ui.available_width() - 16.0).max(40.0);
        let input_galley = ui.painter().layout(
            input_text.clone(),
            FontId::proportional(13.0),
            if view.agent.input.is_empty() {
                col(pal.sidebar_dim)
            } else {
                col(pal.fg)
            },
            input_wrap_w,
        );
        let input_h = (input_galley.size().y + 14.0).clamp(30.0, 120.0);
        let resp = row(
            ui,
            &pal,
            focused,
            false,
            focused,
            false,
            input_h,
            |painter, rect| {
                painter.galley(
                    Pos2::new(rect.left() + 8.0, rect.top() + 7.0),
                    input_galley.clone(),
                    col(pal.fg),
                );
            },
        );
        if resp.clicked() {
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
            if chip(ui, &pal, "Diagnostics", false).clicked() {
                self.app.run(Command::AgentDiagnostics);
            }
        });
    }

    fn terminal_panel(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("TERMINAL")
                    .color(col(pal.sidebar_dim))
                    .size(11.0)
                    .strong(),
            );
            for term in &view.terminals {
                if chip(ui, &pal, &term.title, term.focused).clicked() {
                    for t in &mut self.app.terminals {
                        t.focused = t.id == term.id;
                    }
                    self.app.terminal_focused = true;
                    self.app.focus = Focus::Terminal;
                }
            }
            if chip(ui, &pal, "+", false)
                .on_hover_text("New terminal")
                .clicked()
            {
                self.app.run(Command::NewTerminal);
            }
            if chip(ui, &pal, "✕", false)
                .on_hover_text("Close terminal")
                .clicked()
            {
                self.app.run(Command::CloseTerminal);
            }
        });
        if let Some(term) = view
            .terminals
            .iter()
            .find(|t| t.focused)
            .or_else(|| view.terminals.first())
        {
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .max_height((ui.available_height() - 34.0).max(40.0))
                .show(ui, |ui| {
                    for line in &term.lines {
                        ui.label(
                            egui::RichText::new(line)
                                .color(col(pal.fg))
                                .font(FontId::monospace(12.5)),
                        );
                    }
                });
            let prompt = format!("> {}▏", term.input);
            let focused = view.focus == Focus::Terminal;
            let resp = row(
                ui,
                &pal,
                focused,
                false,
                focused,
                false,
                26.0,
                |painter, rect| {
                    painter.text(
                        Pos2::new(rect.left() + 8.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &prompt,
                        FontId::monospace(12.5),
                        col(pal.fg),
                    );
                },
            );
            if resp.clicked() {
                self.app.focus = Focus::Terminal;
                self.app.terminal_focused = true;
            }
        }
    }

    fn tabs_and_crumbs(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        let mut activate: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut pin: Option<usize> = None;
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                for tab in &view.tabs {
                    let label = format!(
                        "{}{}{}{}",
                        if tab.pinned { "📌 " } else { "" },
                        if tab.read_only { "🔒 " } else { "" },
                        tab.title,
                        if tab.dirty { " ●" } else { "" }
                    );
                    let resp = chip(ui, &pal, &label, tab.active).on_hover_text(
                        tab.path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| tab.title.clone()),
                    );
                    if tab.active && self.last_tab_revealed != tab.index {
                        self.last_tab_revealed = tab.index;
                        resp.scroll_to_me(Some(egui::Align::Center));
                    }
                    if resp.clicked() {
                        activate = Some(tab.index);
                    }
                    if resp.middle_clicked() {
                        close = Some(tab.index);
                    }
                    let idx = tab.index;
                    let tab_path = tab.path.clone();
                    resp.context_menu(|ui| {
                        if chip(ui, &pal, "Close", false).clicked() {
                            close = Some(idx);
                            ui.close();
                        }
                        if chip(ui, &pal, "Pin / unpin", false).clicked() {
                            pin = Some(idx);
                            ui.close();
                        }
                        if chip(ui, &pal, "Close saved editors", false).clicked() {
                            self.app.run(Command::CloseSavedEditors);
                            ui.close();
                        }
                        if chip(ui, &pal, "Reveal in explorer", false).clicked() {
                            activate = Some(idx);
                            self.app.run(Command::RevealInExplorer);
                            ui.close();
                        }
                        // UE-216: invented AI entries for this tab's file.
                        if let Some(path) = &tab_path {
                            for entry in self
                                .app
                                .ai_entries_for_file(path, crate::core::ai_menu::MenuOrigin::Tab)
                            {
                                if chip(ui, &pal, &entry.title, false)
                                    .on_hover_text(entry.hint())
                                    .clicked()
                                {
                                    self.app.run_invented_ai(&entry);
                                    ui.close();
                                }
                            }
                        }
                    });
                    if chip(ui, &pal, "✕", false)
                        .on_hover_text("Close tab")
                        .clicked()
                    {
                        close = Some(tab.index);
                    }
                }
                if chip(ui, &pal, "+", false)
                    .on_hover_text("New file (Ctrl+N)")
                    .clicked()
                {
                    self.app.run(Command::NewFile);
                }
            });
        });
        if let Some(idx) = pin {
            self.app.active = idx;
            self.app.run(Command::TogglePinTab);
        }
        if let Some(idx) = activate {
            self.app.active = idx;
            self.app.focus = Focus::Editor;
            self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
            self.scroll_col = 0;
        }
        if let Some(idx) = close {
            self.app.active = idx;
            self.app.focus = Focus::Editor;
            self.app.run(Command::CloseTab);
        }
        if !view.crumb_paths.is_empty() {
            ui.horizontal(|ui| {
                let last = view.crumb_paths.len() - 1;
                for (i, (name, path)) in view.crumb_paths.iter().enumerate() {
                    if i > 0 {
                        ui.label(
                            egui::RichText::new("›")
                                .color(col(pal.sidebar_dim))
                                .size(12.0),
                        );
                    }
                    if chip(ui, &pal, name, i == last)
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        if i == last {
                            self.app.run(Command::RevealInExplorer);
                        } else {
                            self.activity = Activity::Explorer;
                            self.app.explorer.reveal(path);
                            self.app.focus = Focus::Explorer;
                        }
                    }
                }
            });
        }
    }

    fn find_bar(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        if !view.find.visible {
            return;
        }
        let pal = self.app.theme.palette.clone();
        egui::ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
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
                    if chip(ui, &pal, "Replace", false)
                        .on_hover_text("Replace current match")
                        .clicked()
                    {
                        self.app.focus = Focus::Find;
                        self.app.find.on_replace = true;
                        input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
                    }
                    if chip(ui, &pal, "Replace all", false).clicked() {
                        self.app.focus = Focus::Find;
                        self.app.find.on_replace = true;
                        input::apply_key(
                            &mut self.app,
                            KeyInput {
                                key: Key::Enter,
                                modifiers: Modifiers {
                                    ctrl: true,
                                    ..Default::default()
                                },
                            },
                        );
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
                if chip(ui, &pal, "↑", false)
                    .on_hover_text("Previous match")
                    .clicked()
                {
                    self.app.run(Command::FindPrev);
                }
                if chip(ui, &pal, "↓", false)
                    .on_hover_text("Next match")
                    .clicked()
                {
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
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        ui.vertical_centered(|ui| {
            ui.add_space(60.0);
            ui.label(
                egui::RichText::new("term-ed")
                    .color(col(pal.accent))
                    .size(34.0)
                    .strong(),
            );
            ui.label(
                egui::RichText::new(&view.root_name)
                    .color(col(pal.sidebar_dim))
                    .size(14.0),
            );
            ui.add_space(18.0);
            for (label, cmd) in [
                ("Quick open  Ctrl+P", Command::QuickOpen),
                ("New file  Ctrl+N", Command::NewFile),
                ("Command palette  Ctrl+Shift+P", Command::CommandPalette),
                ("Search in files  Ctrl+Shift+I", Command::FindInFiles),
                ("AI agent  Ctrl+K A", Command::AgentToggle),
                ("Settings  Ctrl+,", Command::Settings),
            ] {
                if chip(ui, &pal, label, false).clicked() {
                    self.app.run(cmd);
                }
                ui.add_space(4.0);
            }
            if !view.recent_files.is_empty() {
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new("RECENT")
                        .color(col(pal.sidebar_dim))
                        .size(11.0)
                        .strong(),
                );
                let mut open: Option<std::path::PathBuf> = None;
                for rel in view.recent_files.iter().take(10) {
                    if chip(ui, &pal, rel, false).clicked() {
                        open = Some(view.root.join(rel));
                    }
                }
                if let Some(path) = open {
                    self.app.open_file(&path);
                    self.scroll_top = 0;
                }
            }
        });
    }

    /// UE-230: editor right-click menu — static edit actions plus the
    /// invented AI entries for the caret context (UE-201..UE-220),
    /// following the explorer/tab/search menu pattern. Entries are
    /// generated inside the closure so menu-open is the only cost.
    fn editor_context_menu(&mut self, resp: &egui::Response, pal: &Palette) {
        resp.context_menu(|ui| {
            for (label, cmd, hint) in [
                ("Cut", Command::Cut, "Ctrl+X"),
                ("Copy", Command::Copy, "Ctrl+C"),
                ("Paste", Command::Paste, "Ctrl+V"),
                ("Select All", Command::SelectAll, "Ctrl+A"),
                ("Find", Command::Find, "Ctrl+F"),
                ("Go to Definition", Command::GotoDefinition, "F12"),
            ] {
                if chip(ui, pal, label, false).on_hover_text(hint).clicked() {
                    self.app.run(cmd);
                    ui.close();
                }
            }
            let invented = self
                .app
                .invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
            if !invented.is_empty() {
                ui.separator();
                for entry in &invented {
                    if chip(ui, pal, &entry.title, false)
                        .on_hover_text(entry.hint())
                        .clicked()
                    {
                        let entry = entry.clone();
                        self.app.run_invented_ai(&entry);
                        ui.close();
                    }
                }
            }
        });
    }

    /// UE-232/233: paint an image/archive preview instead of editor
    /// text. Returns true when a preview owned the surface.
    fn paint_preview(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette, line_h: f32) -> bool {
        let kind = match self.app.editor().and_then(|e| e.doc.preview.as_ref()) {
            Some(crate::document::Preview::Image(_)) => 1,
            Some(crate::document::Preview::Archive(_)) => 2,
            _ => return false,
        };
        if kind == 1 {
            self.paint_image_preview(ui, rect, pal);
        } else {
            self.paint_archive_preview(ui, rect, pal, line_h);
        }
        true
    }

    /// UE-232: actual image, fit-to-rect (aspect preserved, centred),
    /// honouring the view's zoom/pan/actual-size state. The texture is
    /// cached by (path, width, height) and downscaled to a 2048 cap.
    fn paint_image_preview(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette) {
        // Phase 1 (borrowed): metadata + a downscaled copy on cache miss.
        let mut fresh: Option<egui::ColorImage> = None;
        let meta = {
            let Some(editor) = self.app.editor() else {
                return;
            };
            let Some(crate::document::Preview::Image(view)) = &editor.doc.preview else {
                return;
            };
            let (w, h) = view.dimensions();
            let path = editor.doc.path.clone().unwrap_or_default();
            let hit = matches!(&self.image_tex, Some((p, tw, th, _)) if *p == path && *tw == w && *th == h);
            if !hit && w > 0 && h > 0 {
                let cap = 2048u32;
                let down = (w.max(h) as f32 / cap as f32).max(1.0);
                let tw = ((w as f32 / down).round() as u32).clamp(1, cap);
                let th = ((h as f32 / down).round() as u32).clamp(1, cap);
                let raw = view.pixels.as_raw();
                let mut bytes = Vec::with_capacity((tw * th * 4) as usize);
                for y in 0..th {
                    let sy = (u64::from(y) * u64::from(h) / u64::from(th)) as u32;
                    for x in 0..tw {
                        let sx = (u64::from(x) * u64::from(w) / u64::from(tw)) as u32;
                        let i = ((sy * w + sx) * 4) as usize;
                        match raw.get(i..i + 4) {
                            Some(px) => bytes.extend_from_slice(px),
                            None => bytes.extend_from_slice(&[0, 0, 0, 0]),
                        }
                    }
                }
                fresh = Some(egui::ColorImage::from_rgba_unmultiplied(
                    [tw as usize, th as usize],
                    &bytes,
                ));
            }
            (
                path,
                editor.doc.name(),
                view.format.clone(),
                w,
                h,
                view.zoom,
                view.actual_pixels,
                view.pan_x,
                view.pan_y,
            )
        };
        let (path, name, format, w, h, zoom, actual, pan_x, pan_y) = meta;
        if let Some(image) = fresh {
            let handle = ui.ctx().load_texture(
                format!("preview:{}", path.display()),
                image,
                egui::TextureOptions::LINEAR,
            );
            self.image_tex = Some((path, w, h, handle));
        }
        let Some((_, _, _, handle)) = &self.image_tex else {
            return;
        };
        let tex_id = handle.id();
        let painter = ui.painter_at(rect);
        let caption_h = 30.0;
        let avail = Rect::from_min_max(
            rect.min + Vec2::new(16.0, 16.0),
            Pos2::new(rect.right() - 16.0, rect.bottom() - caption_h),
        );
        if avail.width() > 4.0 && avail.height() > 4.0 && w > 0 && h > 0 {
            let fit = (avail.width() / w as f32).min(avail.height() / h as f32);
            let scale = if actual {
                1.0
            } else {
                fit * 2f32.powf(f32::from(zoom) / 2.0)
            };
            let size = Vec2::new(w as f32 * scale, h as f32 * scale);
            let centre = avail.center() + Vec2::new(pan_x as f32, pan_y as f32);
            let img_rect = Rect::from_center_size(centre, size);
            painter.rect_filled(img_rect, 0.0, col(pal.sidebar_bg));
            painter.image(
                tex_id,
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                img_rect,
                0.0,
                Stroke::new(1.0_f32, col(pal.border)),
                egui::StrokeKind::Outside,
            );
            let pct = (scale * 100.0).round() as i64;
            painter.text(
                Pos2::new(rect.center().x, rect.bottom() - caption_h / 2.0),
                Align2::CENTER_CENTER,
                format!("{name} · {w}×{h} · {format} · {pct}% · +/− zoom · 0 fit · 1 actual size"),
                FontId::proportional(12.5),
                col(pal.sidebar_dim),
            );
        }
    }

    /// UE-233: archive entry list (name + size) instead of the raw
    /// summary text; only the visible rows are painted and the wheel
    /// scroll (scroll_top) walks the entry list.
    fn paint_archive_preview(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Palette, line_h: f32) {
        let painter = ui.painter_at(rect);
        let header_h = line_h * 2.4;
        let footer_h = line_h;
        let visible = (((rect.height() - header_h - footer_h) / line_h) as usize).max(1);
        let mut clamped_top = self.scroll_top;
        {
            let Some(editor) = self.app.editor() else {
                return;
            };
            let Some(crate::document::Preview::Archive(index)) = &editor.doc.preview else {
                return;
            };
            let entries = &index.entries;
            let total: u64 = entries.iter().fold(0u64, |n, e| n.saturating_add(e.size));
            painter.text(
                Pos2::new(rect.left() + 16.0, rect.top() + 8.0),
                Align2::LEFT_TOP,
                editor.doc.name(),
                FontId::proportional(16.0),
                col(pal.accent),
            );
            painter.text(
                Pos2::new(rect.left() + 16.0, rect.top() + 8.0 + line_h * 1.1),
                Align2::LEFT_TOP,
                format!(
                    "{} entries · {} expanded · expand the ZIP in Explorer to open a member",
                    entries.len(),
                    crate::archive::byte_label(total)
                ),
                FontId::proportional(12.5),
                col(pal.sidebar_dim),
            );
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 16.0, rect.top() + header_h - 4.0),
                    Pos2::new(rect.right() - 16.0, rect.top() + header_h - 4.0),
                ],
                Stroke::new(1.0_f32, col(pal.border)),
            );
            clamped_top = self.scroll_top.min(entries.len().saturating_sub(visible));
            let name_clip = Rect::from_min_max(
                Pos2::new(rect.left() + 16.0, rect.top() + header_h),
                Pos2::new(rect.right() - 150.0, rect.bottom() - footer_h),
            );
            let name_painter = painter.with_clip_rect(name_clip);
            for (i, entry) in entries.iter().skip(clamped_top).take(visible).enumerate() {
                let y = rect.top() + header_h + i as f32 * line_h;
                if i % 2 == 1 {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(rect.left() + 8.0, y),
                            Vec2::new(rect.width() - 16.0, line_h),
                        ),
                        3.0,
                        col(pal.line_highlight),
                    );
                }
                let label = format!(
                    "{}{}{}",
                    entry.name,
                    if entry.directory { "/" } else { "" },
                    if entry.symlink { "  [link]" } else { "" }
                );
                name_painter.text(
                    Pos2::new(rect.left() + 16.0, y + 1.0),
                    Align2::LEFT_TOP,
                    label,
                    FontId::monospace(13.0),
                    if entry.directory {
                        col(pal.accent)
                    } else {
                        col(pal.fg)
                    },
                );
                painter.text(
                    Pos2::new(rect.right() - 16.0, y + 1.0),
                    Align2::RIGHT_TOP,
                    crate::archive::byte_label(entry.size),
                    FontId::monospace(13.0),
                    col(pal.sidebar_dim),
                );
            }
            let shown_end = (clamped_top + visible).min(entries.len());
            painter.text(
                Pos2::new(rect.right() - 16.0, rect.bottom() - footer_h + 2.0),
                Align2::RIGHT_TOP,
                format!(
                    "{}–{} of {}",
                    clamped_top + usize::from(!entries.is_empty()),
                    shown_end,
                    entries.len()
                ),
                FontId::proportional(12.0),
                col(pal.sidebar_dim),
            );
        }
        self.scroll_top = clamped_top;
    }

    fn editor_surface(&mut self, ui: &mut egui::Ui, view: &SessionView) {
        if view.tabs.is_empty() {
            self.editor_rect = ui.available_rect_before_wrap();
            self.welcome(ui, view);
            return;
        }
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
        let (full_rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        // UE-331: split painting from the snapshot. Each pane paints
        // in its normalized rect inside the editor area; the active
        // pane gets the full editor surface below, inactive panes
        // paint title + snapshot lines/spans, click focuses the pane
        // (same focus mechanism as the old right-stack preview, which
        // this replaces). Dragging the active pane's inner edge
        // resizes it.
        let mut rect = full_rect;
        let mut pane_click = false;
        if view.splits.len() > 1 {
            let pane_rect = |norm: (f32, f32, f32, f32)| {
                Rect::from_min_size(
                    Pos2::new(
                        full_rect.left() + norm.0.clamp(0.0, 1.0) * full_rect.width(),
                        full_rect.top() + norm.1.clamp(0.0, 1.0) * full_rect.height(),
                    ),
                    Vec2::new(
                        norm.2.clamp(0.0, 1.0) * full_rect.width(),
                        norm.3.clamp(0.0, 1.0) * full_rect.height(),
                    ),
                )
                .intersect(full_rect)
            };
            for pane in &view.splits {
                if pane.active {
                    rect = pane_rect(pane.rect);
                }
            }
            if resp.dragged()
                && let Some(pos) = resp.interact_pointer_pos()
            {
                if rect.right() < full_rect.right() - 2.0 && (pos.x - rect.right()).abs() < 8.0 {
                    self.app
                        .split_layout
                        .resize_active(resp.drag_delta().x / full_rect.width().max(1.0));
                    pane_click = true;
                } else if rect.bottom() < full_rect.bottom() - 2.0
                    && (pos.y - rect.bottom()).abs() < 8.0
                {
                    self.app
                        .split_layout
                        .resize_active(resp.drag_delta().y / full_rect.height().max(1.0));
                    pane_click = true;
                }
            }
            let painter = ui.painter_at(full_rect);
            for pane in &view.splits {
                let pr = pane_rect(pane.rect);
                if pr.width() < 40.0 || pr.height() < line_h {
                    continue;
                }
                painter.rect_stroke(
                    pr,
                    0.0,
                    Stroke::new(
                        1.0_f32,
                        if pane.active {
                            col(pal.accent)
                        } else {
                            col(pal.border)
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                if pane.active {
                    continue;
                }
                if resp.clicked()
                    && let Some(pos) = resp.interact_pointer_pos()
                    && pr.contains(pos)
                {
                    pane_click = true;
                    let cur = self.app.split_layout.active_group;
                    let active_idx = self.app.active;
                    self.app.split_group_editors.retain(|(g, _)| *g != cur);
                    self.app.split_group_editors.push((cur, active_idx));
                    if self.app.split_layout.focus_group(pane.group)
                        && let Some((_, idx)) = self
                            .app
                            .split_group_editors
                            .iter()
                            .find(|(g, _)| *g == pane.group)
                            .copied()
                        && idx < self.app.editors.len()
                    {
                        self.app.active = idx;
                    }
                }
                let pane_painter = painter.with_clip_rect(pr);
                pane_painter.rect_filled(pr, 0.0, col(pal.bg));
                pane_painter.rect_filled(
                    Rect::from_min_size(pr.min, Vec2::new(pr.width(), line_h)),
                    0.0,
                    col(pal.tab_inactive_bg),
                );
                let title: &str = &pane.title;
                pane_painter.text(
                    Pos2::new(pr.left() + 8.0, pr.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{title} #{}", pane.group),
                    FontId::proportional(12.0),
                    col(pal.tab_inactive_fg),
                );
                let gutter_w = 48.0;
                let rows = ((pr.height() - line_h) / line_h).max(0.0) as usize;
                for (row, line) in pane.lines.iter().take(rows).enumerate() {
                    let y = pr.top() + line_h + row as f32 * line_h;
                    if line.is_cursor_line {
                        pane_painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(pr.left(), y),
                                Vec2::new(pr.width(), line_h),
                            ),
                            0.0,
                            col(pal.line_highlight),
                        );
                    }
                    if let Some(color) = coverage_color(&pal, line.coverage) {
                        pane_painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(pr.left() + gutter_w - 5.0, y + 2.0),
                                Vec2::new(3.0, line_h - 4.0),
                            ),
                            1.0,
                            color,
                        );
                    }
                    pane_painter.text(
                        Pos2::new(pr.left() + gutter_w - 10.0, y + 1.0),
                        Align2::RIGHT_TOP,
                        format!("{}", line.number + 1),
                        font.clone(),
                        col(pal.gutter_fg),
                    );
                    // Expand tabs to stops, remembering each char's
                    // display column so spans land on the painted text.
                    let chars: Vec<char> = line.text.chars().collect();
                    let mut dc_of = vec![0usize; chars.len() + 1];
                    let mut display = String::new();
                    let mut dc = 0usize;
                    for (i, c) in chars.iter().enumerate() {
                        dc_of[i] = dc;
                        if *c == '\t' {
                            let n = 4 - (dc % 4);
                            display.extend(std::iter::repeat_n(' ', n));
                            dc += n;
                        } else {
                            display.push(*c);
                            dc += 1;
                        }
                    }
                    dc_of[chars.len()] = dc;
                    let text_x = pr.left() + gutter_w;
                    pane_painter.text(
                        Pos2::new(text_x, y + 1.0),
                        Align2::LEFT_TOP,
                        &display,
                        font.clone(),
                        col(pal.fg),
                    );
                    for span in &line.spans {
                        let start = span.start.min(chars.len());
                        let end = span.end.min(chars.len());
                        if start >= end {
                            continue;
                        }
                        let seg: String = display
                            .chars()
                            .skip(dc_of[start])
                            .take(dc_of[end] - dc_of[start])
                            .collect();
                        paint_styled(
                            &pane_painter,
                            Pos2::new(text_x + dc_of[start] as f32 * char_w, y + 1.0),
                            &seg,
                            font.clone(),
                            col(span.fg),
                            span.bold,
                            span.italic,
                            span.underline,
                        );
                    }
                }
            }
        }
        self.editor_rect = rect;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, col(pal.bg));
        // UE-230: editor right-click menu (attached before every early
        // return so the popup persists across frames).
        self.editor_context_menu(&resp, &pal);

        let rows = ((rect.height() / line_h) as usize).max(1);
        // Tab switch: restore that editor's scroll (palette/keyboard opens too).
        if view.active_tab != self.last_active_tab {
            self.last_active_tab = view.active_tab;
            self.scroll_top = self.app.editor().map(|e| e.scroll_line).unwrap_or(0);
            self.scroll_col = 0;
            self.last_cursor = view.cursor;
        }
        // UE-232/233: image/archive previews paint instead of text.
        if self.paint_preview(ui, rect, &pal, line_h) {
            self.caret_rect = Rect::NOTHING;
            return;
        }
        // UE-231: soft wrap paints visual rows; horizontal scroll is
        // meaningless while wrapping, so it is ignored (not cleared).
        let wrap = self.app.word_wrap();
        let scroll_x_cols = if wrap { 0 } else { self.scroll_col };
        // UE-238: sticky-scroll scope rows pinned above the body. Sync
        // the editor's scroll first so the scope matches this frame.
        if let Some(editor) = self.app.editors.get_mut(self.app.active) {
            editor.scroll_line = self.scroll_top;
        }
        let sticky = self.app.sticky_scroll_lines();
        let sticky_rows = sticky.len().min(8).min(rows.saturating_sub(2));
        let sticky_h = sticky_rows as f32 * line_h;
        let body_rows = (rows - sticky_rows).max(1);
        if view.cursor != self.last_cursor {
            self.last_cursor = view.cursor;
            if view.cursor.0 < self.scroll_top {
                self.scroll_top = view.cursor.0;
            } else if view.cursor.0 >= self.scroll_top + body_rows {
                self.scroll_top = view.cursor.0 + 1 - body_rows;
            }
            if !wrap {
                // Horizontal follow: keep the caret on screen.
                let gutter = if view.line_numbers { 56.0 } else { 12.0 };
                let visible_cols = ((rect.width() - gutter - 90.0) / char_w).max(10.0) as usize;
                if view.cursor.1 < self.scroll_col {
                    self.scroll_col = view.cursor.1;
                } else if view.cursor.1 >= self.scroll_col + visible_cols {
                    self.scroll_col = view.cursor.1 + 1 - visible_cols;
                }
            }
        }
        let max_top = view.line_count.saturating_sub(1);
        self.scroll_top = self.scroll_top.min(max_top);
        if let Some(editor) = self.app.editors.get_mut(self.app.active) {
            editor.scroll_line = self.scroll_top;
            editor.view_height = body_rows;
        }
        let lines = session::visible_lines(&mut self.app, self.scroll_top, body_rows);
        let digits = format!("{}", view.line_count.max(1)).len();
        let gutter_w = if view.line_numbers {
            digits as f32 * char_w + 20.0
        } else {
            12.0
        };
        let minimap_w = if view.minimap { 72.0 } else { 0.0 };
        let text_x = rect.left() + gutter_w;
        painter.line_segment(
            [
                Pos2::new(rect.left() + gutter_w - 8.0, rect.top()),
                Pos2::new(rect.left() + gutter_w - 8.0, rect.bottom()),
            ],
            Stroke::new(1.0_f32, col(pal.border)),
        );

        let tab_width = self.app.editor().map(|e| e.doc.tab_width).unwrap_or(4);
        // Display-column mapping: a tab advances to the next tab stop, so
        // caret/selection/spans/diagnostics align with the painted text.
        let display_col = |text: &str, char_col: usize| -> usize {
            let mut dc = 0usize;
            for (i, c) in text.chars().enumerate() {
                if i >= char_col {
                    break;
                }
                if c == '\t' {
                    dc += tab_width.max(1) - (dc % tab_width.max(1));
                } else {
                    dc += 1;
                }
            }
            dc
        };
        // UE-231: expand the visible lines into visual rows. Wrap off
        // is one whole-line segment per line (end = MAX so every
        // decoration range passes through unclipped, exactly as
        // before); wrap on uses the shared wrap_line segments, each
        // consuming one line_h below the sticky band (UE-238).
        let width_cols = (((rect.right() - minimap_w - 10.0 - text_x) / char_w) as usize).max(4);
        // (index into lines, segment, is first row of line, is last)
        let mut visual: Vec<(usize, crate::editor::Seg, bool, bool)> = Vec::new();
        for (line_idx, line) in lines.iter().enumerate() {
            if visual.len() >= body_rows {
                break;
            }
            let segs = if wrap {
                crate::editor::wrap_line(&line.text, width_cols, tab_width)
            } else {
                vec![crate::editor::Seg {
                    start: 0,
                    end: usize::MAX,
                    dstart: 0,
                    indent: 0,
                }]
            };
            let seg_count = segs.len();
            for (k, seg) in segs.into_iter().enumerate() {
                if visual.len() >= body_rows {
                    break;
                }
                visual.push((line_idx, seg, k == 0, k + 1 == seg_count));
            }
        }
        for (row_idx, &(line_idx, seg, first_seg, _last_seg)) in visual.iter().enumerate() {
            let line = &lines[line_idx];
            let seg_end = seg.end.min(line.text.chars().count());
            let y = rect.top() + sticky_h + row_idx as f32 * line_h;
            // Display column -> x on this visual row: continuation rows
            // shift by their indent and drop the columns already shown.
            let x_of = |dc: usize| {
                text_x
                    + (seg.indent as i64 + dc as i64 - seg.dstart as i64 - scroll_x_cols as i64)
                        as f32
                        * char_w
            };
            if line.is_cursor_line && view.cursor_line_highlight {
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), line_h)),
                    0.0,
                    col(pal.line_highlight),
                );
            }
            if let Some(((sl, sc), (el, ec))) = view.selection {
                if line.number >= sl && line.number <= el {
                    let from = if line.number == sl { sc } else { 0 };
                    let to = if line.number == el {
                        ec
                    } else {
                        line.text.chars().count()
                    };
                    // Clip to this visual row's segment (UE-231).
                    let from = from.max(seg.start);
                    let to = to.min(seg.end);
                    if from <= to {
                        let x0 = x_of(display_col(&line.text, from));
                        let x1 = x_of(display_col(&line.text, to));
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(x0, y),
                                Vec2::new((x1 - x0).max(2.0), line_h),
                            ),
                            0.0,
                            col(pal.selection),
                        );
                    }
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
                        // Clip to this visual row's segment (UE-231);
                        // wrap-off keeps the original painting.
                        let from = mc.max(seg.start);
                        let to = ec.min(seg.end);
                        if from <= to || !wrap {
                            let x0 = x_of(display_col(&line.text, from));
                            let x1 = x_of(display_col(&line.text, to));
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(x0, y),
                                    Vec2::new((x1 - x0).max(char_w), line_h),
                                ),
                                0.0,
                                bg,
                            );
                        }
                    }
                }
            }
            // UE-332: coverage gutter bar (covered/uncovered/partial)
            // from the snapshot, left of the text column.
            if first_seg && let Some(color) = coverage_color(&pal, line.coverage) {
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(text_x - 5.0, y + 2.0),
                        Vec2::new(3.0, line_h - 4.0),
                    ),
                    1.0,
                    color,
                );
            }
            if first_seg && line.bookmark {
                painter.circle_filled(
                    Pos2::new(rect.left() + 6.0, y + line_h / 2.0),
                    3.5,
                    col(pal.accent),
                );
            }
            // UE-297: breakpoint gutter dots + debug stopped marker.
            if first_seg {
                if let Some(editor) = self.app.editor() {
                    if let Some(path) = &editor.doc.path {
                        let rel = crate::search::relative(&self.app.explorer.root, path);
                        if self.app.breakpoints.get(&rel, line.number).is_some() {
                            painter.circle_filled(
                                Pos2::new(rect.left() + 6.0, y + line_h / 2.0),
                                4.5,
                                col(pal.error),
                            );
                        }
                        if let Some((stopped_path, stopped_line)) = &self.app.dap_stopped
                            && *stopped_line == line.number
                            && (stopped_path == &rel || stopped_path.ends_with(&rel))
                        {
                            painter.text(
                                Pos2::new(rect.left() + 2.0, y),
                                Align2::LEFT_TOP,
                                "▶",
                                FontId::proportional(11.0),
                                col(pal.warning),
                            );
                        }
                    }
                }
            }
            // UE-67: change markers vs the saved file, same colours and
            // meaning as the TUI gutter (added / modified / deleted-above).
            if first_seg && line.change > 0 {
                let color = match line.change {
                    1 => col(pal.diff_added),
                    2 => col(pal.diff_modified),
                    _ => col(pal.diff_deleted),
                };
                if line.change == 3 {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(10.0, 2.5)),
                        0.0,
                        color,
                    );
                } else {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(3.0, line_h)),
                        0.0,
                        color,
                    );
                }
            }
            if line.diag_severity > 0 {
                let color = if line.diag_severity == 1 {
                    col(pal.error)
                } else {
                    col(pal.warning)
                };
                // UE-78: the diagnostics gutter/underline preferences gate
                // desktop painting exactly as they gate the TUI.
                if first_seg && self.app.preferences.intellisense.diagnostics_gutter {
                    painter.text(
                        Pos2::new(rect.left() + gutter_w - 12.0, y + line_h / 2.0),
                        Align2::RIGHT_CENTER,
                        if line.diag_severity == 1 {
                            "✕"
                        } else {
                            "⚠"
                        },
                        FontId::proportional(11.0),
                        color,
                    );
                }
                for (start, end, sev) in &line.diag_ranges {
                    if !self.app.preferences.intellisense.diagnostics_underline {
                        break;
                    }
                    let start = (*start).max(seg.start);
                    let end = (*end).min(seg.end);
                    if start >= end && wrap {
                        continue;
                    }
                    let x0 = x_of(display_col(&line.text, start));
                    let x1 = x_of(display_col(&line.text, end));
                    let c = if *sev == 1 {
                        col(pal.error)
                    } else {
                        col(pal.warning)
                    };
                    painter.line_segment(
                        [
                            Pos2::new(x0, y + line_h - 2.0),
                            Pos2::new(x1.max(x0 + char_w), y + line_h - 2.0),
                        ],
                        Stroke::new(1.5_f32, c),
                    );
                }
            }
            if self.app.settings.indent_guides {
                let unit = tab_width.max(1);
                let lead = display_col(
                    &line.text,
                    line.text
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .count(),
                );
                let mut g = unit;
                while g < lead {
                    let x = text_x + (g as i64 - scroll_x_cols as i64) as f32 * char_w;
                    painter.line_segment(
                        [Pos2::new(x, y), Pos2::new(x, y + line_h)],
                        Stroke::new(1.0_f32, col(pal.indent_guide)),
                    );
                    g += unit;
                }
            }
            if first_seg && view.line_numbers {
                painter.text(
                    Pos2::new(rect.left() + gutter_w - 14.0, y + 1.0),
                    Align2::RIGHT_TOP,
                    format!(
                        "{}",
                        if view.relative_line_numbers && !line.is_cursor_line {
                            line.number.abs_diff(view.cursor.0)
                        } else {
                            line.number + 1
                        }
                    ),
                    font.clone(),
                    if line.is_cursor_line {
                        col(pal.gutter_fg_active)
                    } else {
                        col(pal.gutter_fg)
                    },
                );
            }
            // Expand tabs to tab stops for display (this segment only;
            // tab stops stay relative to the whole line via dstart).
            let mut display = String::new();
            let mut dc = seg.dstart;
            for c in line.text.chars().skip(seg.start).take(seg_end - seg.start) {
                if c == '\t' {
                    let n = tab_width.max(1) - (dc % tab_width.max(1));
                    display.extend(std::iter::repeat_n(' ', n));
                    dc += n;
                } else {
                    display.push(c);
                    dc += 1;
                }
            }
            let clip = Rect::from_min_max(
                Pos2::new(text_x, rect.top()),
                Pos2::new(rect.right() - minimap_w, rect.bottom()),
            );
            let text_painter = painter.with_clip_rect(clip);
            text_painter.text(
                Pos2::new(x_of(seg.dstart), y + 1.0),
                Align2::LEFT_TOP,
                &display,
                font.clone(),
                col(pal.fg),
            );
            // UE-332: spans paint bold/italic/underline as well as
            // colour; segment text is tab-expanded like the base line
            // so styled runs align with the painted grid.
            let chars: Vec<char> = line.text.chars().collect();
            for span in &line.spans {
                let start = span.start.max(seg.start).min(seg_end);
                let end = span.end.min(seg_end).max(seg.start);
                if start >= end {
                    continue;
                }
                let mut text = String::new();
                let mut dc = display_col(&line.text, start);
                for c in &chars[start..end] {
                    if *c == '\t' {
                        let n = tab_width.max(1) - (dc % tab_width.max(1));
                        text.extend(std::iter::repeat_n(' ', n));
                        dc += n;
                    } else {
                        text.push(*c);
                        dc += 1;
                    }
                }
                paint_styled(
                    &text_painter,
                    Pos2::new(x_of(display_col(&line.text, start)), y + 1.0),
                    &text,
                    font.clone(),
                    col(span.fg),
                    span.bold,
                    span.italic,
                    span.underline,
                );
            }
            // UE-29/30: bracket-pair highlight + bracket colorization,
            // parity with the TUI (session carries pair + per-line depths).
            if let Some(((l1, c1), (l2, c2))) = view.bracket_pair {
                for (bl, bc) in [(l1, c1), (l2, c2)] {
                    if bl == line.number && bc >= seg.start && bc < seg.end {
                        let x = x_of(display_col(&line.text, bc));
                        painter.rect_filled(
                            Rect::from_min_size(Pos2::new(x, y), Vec2::new(char_w, line_h)),
                            0.0,
                            col(pal.bracket_match),
                        );
                    }
                }
            }
            for (bcol, depth) in line
                .brackets
                .iter()
                .filter(|(bcol, _)| *bcol >= seg.start && *bcol < seg.end)
            {
                if let Some(ch) = line.text.chars().nth(*bcol) {
                    text_painter.text(
                        Pos2::new(x_of(display_col(&line.text, *bcol)), y + 1.0),
                        Align2::LEFT_TOP,
                        ch.to_string(),
                        font.clone(),
                        col(pal.brackets[depth % 3]),
                    );
                }
            }
            if self.app.settings.whitespace {
                for (ci, c) in line
                    .text
                    .chars()
                    .enumerate()
                    .skip(seg.start)
                    .take(seg_end - seg.start)
                {
                    if c == ' ' || c == '\t' {
                        painter.circle_filled(
                            Pos2::new(
                                x_of(display_col(&line.text, ci)) + char_w / 2.0,
                                y + line_h / 2.0,
                            ),
                            1.2,
                            col(pal.whitespace),
                        );
                    }
                }
            }
        }

        // UE-238: sticky-scroll rows pinned at the top of the editor
        // rect (distinct background, line numbers; click jumps, below).
        if sticky_rows > 0 {
            let hover = resp.hover_pos();
            for (i, (ln, text)) in sticky.iter().take(sticky_rows).enumerate() {
                let y = rect.top() + i as f32 * line_h;
                let row_rect = Rect::from_min_size(
                    Pos2::new(rect.left(), y),
                    Vec2::new(rect.width() - minimap_w, line_h),
                );
                let hovered = hover.is_some_and(|pos| row_rect.contains(pos));
                painter.rect_filled(
                    row_rect,
                    0.0,
                    if hovered {
                        col(pal.line_highlight)
                    } else {
                        col(pal.popup_bg)
                    },
                );
                if view.line_numbers {
                    painter.text(
                        Pos2::new(rect.left() + gutter_w - 14.0, y + 1.0),
                        Align2::RIGHT_TOP,
                        format!("{}", ln + 1),
                        font.clone(),
                        col(pal.gutter_fg),
                    );
                }
                let clip = Rect::from_min_max(
                    Pos2::new(text_x, y),
                    Pos2::new(rect.right() - minimap_w, y + line_h),
                );
                painter.with_clip_rect(clip).text(
                    Pos2::new(text_x, y + 1.0),
                    Align2::LEFT_TOP,
                    text.replace('\t', &" ".repeat(tab_width.max(1))),
                    font.clone(),
                    col(pal.fg),
                );
            }
            painter.line_segment(
                [
                    Pos2::new(rect.left(), rect.top() + sticky_h),
                    Pos2::new(rect.right() - minimap_w, rect.top() + sticky_h),
                ],
                Stroke::new(1.0_f32, col(pal.border)),
            );
        }

        // Caret (blinking unless reduced motion), editor focus only.
        // UE-231: the caret paints on the visual row whose segment
        // contains its column (last segment also owns end-of-line).
        self.caret_rect = Rect::NOTHING;
        if view.focus == Focus::Editor && view.palette.is_none() && view.dialog.is_none() {
            let (cl, cc) = view.cursor;
            let caret_row = visual
                .iter()
                .enumerate()
                .find(|(_, v)| lines[v.0].number == cl && cc >= v.1.start && (cc < v.1.end || v.3));
            if let Some((row_idx, vrow)) = caret_row {
                let line_text = self
                    .app
                    .editor()
                    .map(|e| e.doc.line_str(cl))
                    .unwrap_or_default();
                let x = text_x
                    + (vrow.1.indent as i64 + display_col(&line_text, cc) as i64
                        - vrow.1.dstart as i64
                        - scroll_x_cols as i64) as f32
                        * char_w;
                let y = rect.top() + sticky_h + row_idx as f32 * line_h;
                self.caret_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(2.0, line_h));
                let blink =
                    view.reduced_motion || (ui.ctx().input(|i| i.time) * 1.6) as i64 % 2 == 0;
                if blink {
                    painter.line_segment(
                        [Pos2::new(x, y + 2.0), Pos2::new(x, y + line_h - 2.0)],
                        Stroke::new(2.0_f32, col(pal.accent)),
                    );
                }
            }
        }

        // Minimap: line-density strip with viewport + click/drag to jump.
        if view.minimap && view.line_count > 0 {
            let mm = Rect::from_min_max(
                Pos2::new(rect.right() - minimap_w, rect.top()),
                rect.right_bottom(),
            );
            painter.rect_filled(mm, 0.0, col(pal.sidebar_bg));
            let scale = mm.height() / view.line_count as f32;
            // Ultra-graphics decipher minimap: bar length = line length,
            // x offset = indent, color = embedding cluster (data channel),
            // red tick = anomaly spike, accent tick = entropy boundary.
            if let Some(editor) = self.app.editor() {
                let version = editor.doc.version;
                if self.decipher_mm.as_ref().map(|(v, _)| *v) != Some(version) {
                    let text: String =
                        editor.doc.rope.to_string().chars().take(2_000_000).collect();
                    let (sil, _) = crate::core::ai_decipher::silhouette(&text, 0);
                    let emb = crate::core::ai_decipher::window_embeddings(&text, 16, None);
                    let scores = crate::core::ai_decipher::anomaly_scores(&emb);
                    let curve = crate::core::ai_decipher::entropy_curve(&text, 16);
                    let rows = sil
                        .iter()
                        .map(|l| {
                            (
                                l.length,
                                l.indent,
                                l.class,
                                l.cluster,
                                scores.get(l.line / 16).copied().unwrap_or(0.0),
                                curve.get(l.line / 16).map(|(_, _, c)| *c).unwrap_or(0.0),
                            )
                        })
                        .collect();
                    self.decipher_mm = Some((version, rows));
                }
            }
            if let Some((_, rows)) = &self.decipher_mm {
                let step = (view.line_count / 600).max(1);
                let mut l = 0usize;
                while l < view.line_count && l < rows.len() {
                    let (len, indent, _class, cluster, anomaly, boundary) = rows[l];
                    if len > 0 {
                        let y = mm.top() + l as f32 * scale;
                        let h = (scale * step as f32).max(1.0);
                        let (r, g, b) = crate::core::ai_decipher::cluster_color(cluster);
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(mm.left() + 4.0 + indent.min(24) as f32 * 0.5, y),
                                Vec2::new((len.min(90) as f32 * 0.7).max(1.0), h),
                            ),
                            0.0,
                            Color32::from_rgb(r, g, b),
                        );
                        if anomaly > 0.6 {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(mm.right() - 4.0, y),
                                    Vec2::new(3.0, h.max(2.0)),
                                ),
                                0.0,
                                Color32::from_rgb(255, 70, 60),
                            );
                        }
                        if boundary >= 0.35 {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(mm.left(), y),
                                    Vec2::new(3.0, h.max(2.0)),
                                ),
                                0.0,
                                col(pal.accent),
                            );
                        }
                    }
                    l += step;
                }
            }
            let vy = mm.top() + self.scroll_top as f32 * scale;
            let vh = (body_rows as f32 * scale).max(12.0);
            painter.rect_stroke(
                Rect::from_min_size(Pos2::new(mm.left(), vy), Vec2::new(minimap_w, vh)),
                0.0,
                Stroke::new(1.0_f32, col(pal.accent)),
                egui::StrokeKind::Inside,
            );
            if (resp.clicked() || resp.dragged())
                && let Some(pos) = resp.interact_pointer_pos()
                && mm.contains(pos)
            {
                let line =
                    (((pos.y - mm.top()) / scale) as usize).min(view.line_count.saturating_sub(1));
                self.scroll_top = line;
                return;
            }
        }

        // Scrollbar thumb (draggable) + overview marks.
        if view.line_count > body_rows {
            let track_h = rect.height();
            let thumb_h = (body_rows as f32 / view.line_count as f32 * track_h).max(24.0);
            let thumb_y = rect.top()
                + (self.scroll_top as f32 / view.line_count as f32) * (track_h - thumb_h);
            let sb_x = rect.right() - minimap_w - 8.0;
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(sb_x, thumb_y), Vec2::new(5.0, thumb_h)),
                2.0,
                col(pal.scrollbar_thumb),
            );
            if resp.dragged()
                && let Some(pos) = resp.interact_pointer_pos()
                && pos.x >= sb_x - 4.0
                && pos.x <= sb_x + 9.0
            {
                let frac = ((pos.y - rect.top()) / track_h).clamp(0.0, 1.0);
                self.scroll_top = (frac * view.line_count.saturating_sub(1) as f32) as usize;
                return;
            }
        }

        if !pane_click && (resp.clicked() || resp.dragged()) {
            if let Some(pos) = resp.interact_pointer_pos() {
                // UE-238: clicking a sticky row jumps scroll + caret to it.
                if sticky_rows > 0 && pos.y < rect.top() + sticky_h {
                    if resp.clicked() {
                        let i = ((pos.y - rect.top()) / line_h).max(0.0) as usize;
                        if let Some((ln, _)) = sticky.get(i) {
                            let ln = *ln;
                            self.scroll_top = ln;
                            input::click_to_cursor(&mut self.app, ln, 0, false);
                            self.last_cursor =
                                self.app.editor().map(|e| e.cursor()).unwrap_or((0, 0));
                        }
                    }
                    return;
                }
                if pos.x < text_x {
                    return;
                }
                // UE-231: map the clicked visual row back through the
                // painted row table to (line, segment); below the last
                // painted row falls back to the plain line mapping.
                let row_idx = ((pos.y - rect.top() - sticky_h) / line_h).max(0.0) as usize;
                let (line, seg) = match visual.get(row_idx) {
                    Some(v) => (lines[v.0].number, v.1),
                    None => (
                        (self.scroll_top + row_idx).min(view.line_count.saturating_sub(1)),
                        crate::editor::Seg {
                            start: 0,
                            end: usize::MAX,
                            dstart: 0,
                            indent: 0,
                        },
                    ),
                };
                let disp_col = (((pos.x - text_x) / char_w).round() as i64 + scroll_x_cols as i64
                    - seg.indent as i64
                    + seg.dstart as i64)
                    .max(0) as usize;
                // Map display column back to a char column (tab stops).
                let line_text = self
                    .app
                    .editor()
                    .map(|e| e.doc.line_str(line))
                    .unwrap_or_default();
                let mut col_idx = line_text.chars().count();
                for ci in 0..=line_text.chars().count() {
                    if display_col(&line_text, ci) >= disp_col {
                        col_idx = ci;
                        break;
                    }
                }
                let col_idx = col_idx.clamp(seg.start, seg.end.min(line_text.chars().count()));
                let extend = ui.ctx().input(|i| i.modifiers.shift) || resp.dragged();
                if resp.double_clicked() {
                    input::double_click_word(&mut self.app, line, col_idx);
                } else {
                    input::click_to_cursor(&mut self.app, line, col_idx, extend);
                }
                self.last_cursor = self.app.editor().map(|e| e.cursor()).unwrap_or((0, 0));
            }
        }
    }

    fn overlays(&mut self, ctx: &egui::Context, view: &SessionView) {
        let pal = self.app.theme.palette.clone();
        // IntelliSense: completion / hover / signature anchored at the caret.
        if view.palette.is_none() && self.caret_rect != Rect::NOTHING {
            let anchor = Pos2::new(self.caret_rect.left(), self.caret_rect.bottom() + 4.0);
            let completion_reveal = view.intelli.completion.as_ref().map(|c| c.selected)
                != self.last_completion_selected;
            self.last_completion_selected = view.intelli.completion.as_ref().map(|c| c.selected);
            if let Some(comp) = &view.intelli.completion {
                let mut chosen: Option<usize> = None;
                egui::Area::new(egui::Id::new("completion"))
                    .fixed_pos(anchor)
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                ui.set_max_width(520.0);
                                egui::ScrollArea::vertical()
                                    .max_height(260.0)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        for (i, (label, detail)) in comp.items.iter().enumerate() {
                                            let text = if detail.is_empty() {
                                                label.clone()
                                            } else {
                                                format!("{label}   {detail}")
                                            };
                                            let resp = row(
                                                ui,
                                                &pal,
                                                i == comp.selected,
                                                false,
                                                true,
                                                completion_reveal,
                                                22.0,
                                                |painter, rect| {
                                                    painter.text(
                                                        Pos2::new(
                                                            rect.left() + 6.0,
                                                            rect.center().y,
                                                        ),
                                                        Align2::LEFT_CENTER,
                                                        &text,
                                                        FontId::monospace(12.5),
                                                        col(pal.popup_fg),
                                                    );
                                                },
                                            );
                                            if resp.clicked() {
                                                chosen = Some(i);
                                            }
                                        }
                                    });
                                if !comp.detail.is_empty() {
                                    ui.separator();
                                    ui.label(
                                        egui::RichText::new(&comp.detail)
                                            .color(col(pal.sidebar_dim))
                                            .size(12.0),
                                    );
                                }
                            });
                    });
                if let Some(i) = chosen {
                    if let Some(state) = &mut self.app.lsp.completion {
                        state.selected = i;
                    }
                    input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
                }
            } else if let Some(hover) = &view.intelli.hover {
                egui::Area::new(egui::Id::new("hover"))
                    .fixed_pos(anchor)
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_max_width(560.0);
                                ui.label(
                                    egui::RichText::new(hover)
                                        .color(col(pal.popup_fg))
                                        .size(12.5),
                                );
                            });
                    });
            }
            if let Some(sig) = &view.intelli.signature {
                egui::Area::new(egui::Id::new("signature"))
                    .fixed_pos(Pos2::new(
                        self.caret_rect.left(),
                        (self.caret_rect.top() - 34.0).max(0.0),
                    ))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, col(pal.border)))
                            .corner_radius(6.0)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(sig)
                                        .color(col(pal.popup_fg))
                                        .font(FontId::monospace(12.5)),
                                );
                            });
                    });
            }
        }
        let palette_selected = view
            .palette
            .as_ref()
            .and_then(|p| p.items.iter().position(|i| i.selected));
        let palette_reveal = palette_selected != self.last_palette_selected;
        self.last_palette_selected = palette_selected;
        if let Some(palette) = &view.palette {
            let screen = ctx.content_rect();
            let mut dismiss = false;
            egui::Area::new(egui::Id::new("palette-dim"))
                .fixed_pos(screen.min)
                .order(egui::Order::Middle)
                .show(ctx, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter()
                        .rect_filled(rect, 0.0, Color32::from_black_alpha(110));
                    if resp.clicked() {
                        dismiss = true;
                    }
                });
            if dismiss {
                input::apply_key(&mut self.app, KeyInput::plain(Key::Escape));
                return;
            }
            let mut chosen: Option<usize> = None;
            egui::Window::new(palette.title)
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(true)
                .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 60.0))
                .default_size(Vec2::new(680.0, 480.0))
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    // Input row with real caret position / placeholder.
                    let (display, dim) = if palette.input.is_empty() {
                        (palette.placeholder.to_owned(), true)
                    } else {
                        let chars: Vec<char> = palette.input.chars().collect();
                        let cursor = palette.cursor.min(chars.len());
                        let before: String = chars[..cursor].iter().collect();
                        let after: String = chars[cursor..].iter().collect();
                        (format!("› {before}▏{after}"), false)
                    };
                    let resp = row(ui, &pal, true, false, true, false, 30.0, |painter, rect| {
                        painter.text(
                            Pos2::new(rect.left() + 8.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &display,
                            FontId::proportional(15.0),
                            if dim {
                                col(pal.sidebar_dim)
                            } else {
                                col(pal.fg)
                            },
                        );
                        painter.text(
                            Pos2::new(rect.right() - 8.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            format!("{}", palette.items.len()),
                            FontId::proportional(11.0),
                            col(pal.sidebar_dim),
                        );
                    });
                    let _ = resp;
                    ui.separator();
                    if palette.items.is_empty() {
                        ui.label(
                            egui::RichText::new("No matching results")
                                .color(col(pal.sidebar_dim))
                                .size(13.0),
                        );
                    }
                    egui::ScrollArea::vertical()
                        .max_height(360.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            for item in &palette.items {
                                let label = item.label.clone();
                                let hint = if palette.managed {
                                    String::new()
                                } else {
                                    item.hint.clone()
                                };
                                let matches = item.match_positions.clone();
                                let resp = row(
                                    ui,
                                    &pal,
                                    item.selected,
                                    false,
                                    true,
                                    palette_reveal,
                                    24.0,
                                    |painter, rect| {
                                        // Label with fuzzy-match highlighting.
                                        let font = FontId::proportional(13.0);
                                        let mut x = rect.left() + 8.0;
                                        let y = rect.center().y;
                                        let mut run = String::new();
                                        let mut run_match = false;
                                        let flush = |painter: &egui::Painter,
                                                     x: &mut f32,
                                                     run: &mut String,
                                                     matched: bool| {
                                            if run.is_empty() {
                                                return;
                                            }
                                            let galley = painter.layout_no_wrap(
                                                run.clone(),
                                                font.clone(),
                                                col(pal.popup_fg),
                                            );
                                            painter.text(
                                                Pos2::new(*x, y),
                                                Align2::LEFT_CENTER,
                                                run.as_str(),
                                                font.clone(),
                                                if matched {
                                                    col(pal.accent)
                                                } else {
                                                    col(pal.popup_fg)
                                                },
                                            );
                                            *x += galley.size().x;
                                            run.clear();
                                        };
                                        for (ci, c) in label.chars().enumerate() {
                                            let matched = matches.contains(&ci);
                                            if matched != run_match && !run.is_empty() {
                                                flush(painter, &mut x, &mut run, run_match);
                                            }
                                            run_match = matched;
                                            run.push(c);
                                        }
                                        flush(painter, &mut x, &mut run, run_match);
                                        if !hint.is_empty() {
                                            painter.text(
                                                Pos2::new(rect.right() - 8.0, y),
                                                Align2::RIGHT_CENTER,
                                                &hint,
                                                FontId::proportional(11.5),
                                                col(pal.sidebar_dim),
                                            );
                                        }
                                    },
                                );
                                if resp.clicked() {
                                    chosen = Some(item.position);
                                }
                            }
                        });
                    if palette.managed && !palette.footer_hint.is_empty() {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(&palette.footer_hint)
                                .color(col(pal.sidebar_dim))
                                .size(12.0),
                        );
                    }
                });
            if let Some(position) = chosen {
                if let Some(p) = &mut self.app.palette {
                    p.selected = position;
                }
                input::apply_key(&mut self.app, KeyInput::plain(Key::Enter));
            }
        }
        if let Some(dialog) = &view.dialog {
            // Modal dim: the editor behind must not take clicks.
            let screen = ctx.content_rect();
            egui::Area::new(egui::Id::new("dialog-dim"))
                .fixed_pos(screen.min)
                .order(egui::Order::Middle)
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter()
                        .rect_filled(rect, 0.0, Color32::from_black_alpha(140));
                });
            let mut chosen: Option<usize> = None;
            egui::Window::new(&dialog.title)
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .frame(egui::Frame::new().fill(col(pal.popup_bg)))
                .show(ctx, |ui| {
                    ui.set_max_width(480.0);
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
                        let color = match toast.kind {
                            crate::app::ToastKind::Error => col(pal.error),
                            crate::app::ToastKind::Success => col(pal.success),
                            crate::app::ToastKind::Info => col(pal.popup_fg),
                        };
                        egui::Frame::new()
                            .fill(col(pal.popup_bg))
                            .stroke(Stroke::new(1.0_f32, color))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_max_width(420.0);
                                ui.label(egui::RichText::new(&toast.text).color(color).size(12.0));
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
        // Same pumps the TUI loop runs every frame. While the agent works
        // we repaint on a bounded cadence below, so stream events are
        // pumped continuously and overwatch measures real model silence,
        // never frame starvation.
        let mut busy = self.app.tick();
        busy |= self.app.pump_agent();
        busy |= self.app.pump_plugins();
        busy |= self.app.pump_search();
        if self.app.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Explorer PageUp/PageDown page size + reveal target geometry.
        self.app.layout.sidebar_list.height = 24;
        let view = session::snapshot(&self.app);
        // UE-332: re-derive egui Visuals when the palette changes
        // (theme switch), keyed so steady frames skip it.
        {
            let pal = &self.app.theme.palette;
            let key = (
                luminance(col(pal.bg)) > 0.5,
                col(pal.bg),
                col(pal.fg),
                col(pal.accent),
            );
            if self.visuals_key != Some(key) {
                self.visuals_key = Some(key);
                ctx.set_visuals(visuals_for(pal));
            }
        }
        if view.zen {
            let pal = self.app.theme.palette.clone();
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(col(pal.bg)))
                .show(ctx, |ui| {
                    self.editor_surface(ui, &view);
                });
        } else {
            self.menu_bar(ctx, &view);
            self.status_bar(ctx, &view);
            self.side_panels(ctx, &view);
            let pal = self.app.theme.palette.clone();
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(col(pal.bg)))
                .show(ctx, |ui| {
                    self.tabs_and_crumbs(ui, &view);
                    self.find_bar(ui, &view);
                    ui.separator();
                    self.editor_surface(ui, &view);
                });
        }
        self.overlays(ctx, &view);
        if busy || self.app.agent_animating() || self.app.search_running() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else if view.reduced_motion {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        } else {
            // Caret blink + toast expiry.
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
    }
}
