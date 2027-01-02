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

mod ai_panels;
#[allow(unused_imports)]
use ai_panels::*;
mod chrome;
#[allow(unused_imports)]
use chrome::*;
mod dock_panels;
#[allow(unused_imports)]
use dock_panels::*;
mod editor;
#[allow(unused_imports)]
use editor::*;
mod explorer_search;
#[allow(unused_imports)]
use explorer_search::*;
mod input_handling;
mod mcp_utility;
#[allow(unused_imports)]
use input_handling::*;
mod overlays;
#[allow(unused_imports)]
use overlays::*;
mod panels;
#[allow(unused_imports)]
use panels::*;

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
    /// UE-231: first visible wrapped segment of `scroll_top` when a
    /// single line is taller than the viewport (mirrors the TUI
    /// editor's `scroll_seg`); 0 in the common case. Coordinator:
    /// read/write this in window/editor.rs cursor-follow + visual
    /// row expansion, then drop the allow.
    #[allow(dead_code)]
    scroll_seg: usize,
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
    /// UE-275/284/331: inactive split-pane span cache; primed
    /// before each snapshot so inactive panes paint styled spans
    /// (see session::prime_inactive_pane_spans).
    pane_spans: crate::core::splits::PaneSpanCache<session::SpanView>,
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
                scroll_seg: 0,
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
                pane_spans: Default::default(),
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
        // UE-275/284/331: highlight inactive panes (cache-gated)
        // before the &App snapshot reads their spans.
        session::prime_inactive_pane_spans(&mut self.app, &mut self.pane_spans);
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
        self.mcp_utility_overlay(ctx);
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
