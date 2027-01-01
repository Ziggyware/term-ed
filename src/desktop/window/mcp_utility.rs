//! MCP Utility page (desktop): near-fullscreen three-pane overlay over
//! the shared core state (`core::mcp_utility::UtilityState`), mirroring
//! the TUI renderer in `ui::mcp_utility` — servers left, tabbed
//! tools/resources/prompts/log/config middle, schema form + result right.
//!
//! Mouse: clicking a server/item/tab/form field mutates the shared
//! selections directly (and rebuilds the form), exactly like the palette
//! click path in `overlays.rs`. Action buttons (Run/Reconnect/Ping/...)
//! synthesize the same keys the keyboard sends via `input::apply_key`,
//! so authority checks, editing/search guards and the bridge all behave
//! identically on both surfaces. Plain-letter buttons are inert while
//! searching or editing a field, where those letters are text.

use super::*;
use crate::core::mcp_utility::{
    ServerInfo, UtilityFocus, UtilityState, UtilityTab, pretty_json, template_config,
};

const KEY_HELP: &str = "Tab focus · ←/→ tabs · ↑↓ move · Enter select · / search · \
e edit field · Ctrl+R run · r reconnect · p ping · s save test · b batch · \
y copy · j raw JSON · u subscribe · i insert · o open config · Esc close";

fn status_glyph(server: &ServerInfo, pal: &Palette) -> (&'static str, Color32) {
    let s = server.status.to_ascii_lowercase();
    if !server.enabled || s.contains("disabled") {
        ("○", col(pal.popup_dim))
    } else if s.contains("fail") || s.contains("error") {
        ("✗", col(pal.error))
    } else if s.contains("connecting") || s.contains("starting") || s.contains("pending") {
        ("◌", col(pal.warning))
    } else if s.contains("connected") || s.contains("ready") || s == "ok" {
        ("●", col(pal.success))
    } else {
        ("○", col(pal.popup_dim))
    }
}

fn is_connected(server: &ServerInfo) -> bool {
    let s = server.status.to_ascii_lowercase();
    server.enabled && (s.contains("connected") && !s.contains("disconnected") || s == "ok")
}

fn authority_color(authority: &str, pal: &Palette) -> Color32 {
    match authority.trim().to_ascii_lowercase().as_str() {
        "read" | "readonly" | "read-only" => col(pal.success),
        "draft" => col(pal.match_fg),
        "write" => col(pal.warning),
        "execute" | "exec" | "delegate" | "payment" | "pay" => col(pal.error),
        _ => col(pal.popup_dim),
    }
}

fn text(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) {
    wrap_label(ui, egui::RichText::new(s).color(color).size(size));
}

fn strong(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) {
    wrap_label(ui, egui::RichText::new(s).color(color).size(size).strong());
}

fn mono(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) {
    wrap_label(
        ui,
        egui::RichText::new(s).color(color).size(size).font(FontId::monospace(size)),
    );
}

fn pane_title(ui: &mut egui::Ui, pal: &Palette, label: &str, focused: bool) {
    let (marker, color) = if focused {
        ("▸ ", col(pal.accent))
    } else {
        ("  ", col(pal.popup_dim))
    };
    strong(ui, &format!("{marker}{label}"), 13.5, color);
}

/// One clickable list row: title line (with a right-aligned badge) and an
/// optional wrapped description under it. Returns the row response.
#[allow(clippy::too_many_arguments)]
fn item_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    selected: bool,
    reveal: bool,
    title: &str,
    title_color: Color32,
    badge: &str,
    badge_color: Color32,
    desc: &str,
    compact: bool,
) -> egui::Response {
    let comfortable = !compact && !desc.is_empty();
    let height = if comfortable { 58.0 } else { 26.0 };
    row(ui, pal, selected, false, true, reveal, height, |painter, rect| {
        let title_y = if comfortable {
            rect.top() + 13.0
        } else {
            rect.center().y
        };
        painter.text(
            Pos2::new(rect.left() + 10.0, title_y),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(14.0),
            title_color,
        );
        if !badge.is_empty() {
            painter.text(
                Pos2::new(rect.right() - 10.0, title_y),
                Align2::RIGHT_CENTER,
                badge,
                FontId::proportional(12.0),
                badge_color,
            );
        }
        if comfortable {
            let galley = painter.layout(
                desc.to_owned(),
                FontId::proportional(12.5),
                col(pal.popup_dim),
                (rect.width() - 20.0).max(80.0),
            );
            painter.galley(
                Pos2::new(rect.left() + 10.0, rect.top() + 24.0),
                galley,
                col(pal.popup_dim),
            );
        }
    })
}

fn empty_items(ui: &mut egui::Ui, pal: &Palette, state: &UtilityState, what: &str) {
    let msg = match state.selected_server() {
        None => "No server selected.".to_string(),
        Some(server) if !server.enabled => format!(
            "{} is disabled — enable it in the config (o), then reconnect (r).",
            server.name
        ),
        Some(server) if is_connected(server) => format!("{} exposes no {what}.", server.name),
        Some(server) => format!(
            "No {what} yet — {} is not connected ({}). Reconnect (r) or ping (p).",
            server.name, server.status
        ),
    };
    let msg = if state.search.is_empty() {
        msg
    } else {
        format!("Nothing matches “{}”. Esc clears the search.", state.search)
    };
    text(ui, &msg, 13.0, col(pal.popup_dim));
}

fn config_server(state: &UtilityState) -> Option<&ServerInfo> {
    // On the Config tab item_sel indexes servers (core item_count).
    state
        .servers
        .get(state.item_sel)
        .or_else(|| state.selected_server())
}

impl DesktopApp {
    pub(super) fn mcp_utility_overlay(&mut self, ctx: &egui::Context) {
        if self.app.mcp_utility.is_none() {
            return;
        }
        let pal = self.app.theme.palette.clone();
        let screen = ctx.content_rect();
        // Modal dim, like the palette: the editor behind takes no clicks,
        // and clicking the dim closes (synthesized Esc).
        let mut dismiss = false;
        egui::Area::new(egui::Id::new("mcp-utility-dim"))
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
        // Reveal keyboard selections only when they change (row() would
        // otherwise pin the lists and fight mouse scrolling).
        let reveal_id = egui::Id::new("mcp-utility-reveal");
        let prev_sel: Option<(usize, usize, u8)> = ctx.data(|d| d.get_temp(reveal_id));

        let win_w = screen.width() * 0.96;
        let win_h = screen.height() * 0.92;
        let win_pos = Pos2::new(
            screen.center().x - win_w / 2.0,
            screen.center().y - win_h / 2.0,
        );
        let mut pending: Option<KeyInput> = None;
        egui::Window::new("MCP Utility")
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(true)
            .fixed_pos(win_pos)
            .fixed_size(Vec2::new(win_w, win_h))
            .frame(egui::Frame::new().fill(col(pal.popup_bg)))
            .show(ctx, |ui| {
                let Some(state) = self.app.mcp_utility.as_mut() else {
                    return;
                };
                ui.set_min_size(Vec2::new(win_w - 16.0, win_h - 40.0));
                let compact = state.density == "compact";
                let reveal_server = prev_sel.map(|p| p.0) != Some(state.server_sel);
                let reveal_item = prev_sel.map(|p| (p.1, p.2))
                    != Some((state.item_sel, state.tab as u8));

                // Header: title + summary, sampling policy, live status.
                ui.horizontal_wrapped(|ui| {
                    strong(ui, "MCP Utility", 17.0, col(pal.accent));
                    text(ui, &state.header_line(), 13.5, col(pal.popup_fg));
                    if state.connecting {
                        strong(ui, "◌ connecting…", 13.5, col(pal.warning));
                    } else if state.busy {
                        strong(ui, "◌ working…", 13.5, col(pal.warning));
                    }
                });
                if !state.sampling_line.is_empty() {
                    text(ui, &state.sampling_line.clone(), 12.5, col(pal.popup_dim));
                }
                if !state.status_line.is_empty() {
                    text(ui, &state.status_line.clone(), 12.5, col(pal.match_fg));
                }
                // Action buttons synthesize the keyboard path (see module
                // docs); plain letters are inert while typing.
                let typing = state.searching || state.editing;
                ui.horizontal_wrapped(|ui| {
                    for (label, key, letter) in [
                        ("Run (Ctrl+R)", KeyInput::ctrl('r'), false),
                        ("Reconnect (r)", KeyInput::plain(Key::Char('r')), true),
                        ("Ping (p)", KeyInput::plain(Key::Char('p')), true),
                        ("Save test (s)", KeyInput::plain(Key::Char('s')), true),
                        ("Batch (b)", KeyInput::plain(Key::Char('b')), true),
                        ("Copy (y)", KeyInput::plain(Key::Char('y')), true),
                        ("Raw JSON (j)", KeyInput::plain(Key::Char('j')), true),
                        ("Open config (o)", KeyInput::plain(Key::Char('o')), true),
                        ("Close (Esc)", KeyInput::plain(Key::Escape), false),
                    ] {
                        if chip(ui, &pal, label, false).clicked() && !(letter && typing) {
                            pending = Some(key);
                        }
                    }
                });
                ui.separator();

                if state.servers.is_empty() {
                    Self::mcp_no_servers(ui, &pal, state);
                } else {
                    let body_h = (win_h - 250.0).max(180.0);
                    let total_w = (win_w - 48.0).max(600.0);
                    let left_w = total_w * 0.28;
                    let mid_w = total_w * 0.34;
                    let right_w = (total_w - left_w - mid_w - 16.0).max(200.0);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(left_w);
                            Self::mcp_servers(ui, &pal, state, compact, body_h, reveal_server);
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.set_width(mid_w);
                            Self::mcp_items(
                                ui,
                                &pal,
                                state,
                                compact,
                                body_h,
                                reveal_item,
                                &mut pending,
                            );
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.set_width(right_w);
                            Self::mcp_detail(ui, &pal, state, body_h, &mut pending);
                        });
                    });
                }
                ui.separator();
                text(ui, KEY_HELP, 12.0, col(pal.popup_dim));
            });
        if let Some(state) = &self.app.mcp_utility {
            ctx.data_mut(|d| {
                d.insert_temp(reveal_id, (state.server_sel, state.item_sel, state.tab as u8))
            });
        }
        if let Some(key) = pending {
            input::apply_key(&mut self.app, key);
        }
    }

    fn mcp_no_servers(ui: &mut egui::Ui, pal: &Palette, state: &UtilityState) {
        strong(ui, "No MCP servers configured yet.", 15.0, col(pal.popup_fg));
        ui.add_space(6.0);
        text(
            ui,
            "Add a server to one of the config files below, then press r to reconnect \
             (o opens the config). Stdio servers run a local command; HTTP servers \
             take a URL. Environment values are referenced by name only — secrets \
             are never shown on this page.",
            13.0,
            col(pal.popup_dim),
        );
        ui.add_space(8.0);
        strong(ui, "Checked:", 13.0, col(pal.accent));
        if state.checked_files.is_empty() {
            text(ui, "(no config files checked)", 12.5, col(pal.popup_dim));
        }
        for path in &state.checked_files {
            mono(ui, path, 12.5, col(pal.popup_fg));
        }
        ui.add_space(8.0);
        strong(ui, "Template:", 13.0, col(pal.accent));
        egui::Frame::new()
            .fill(col(pal.input_bg))
            .corner_radius(6.0)
            .inner_margin(8.0)
            .show(ui, |ui| {
                mono(ui, template_config(), 12.5, col(pal.success));
            });
    }

    fn mcp_servers(
        ui: &mut egui::Ui,
        pal: &Palette,
        state: &mut UtilityState,
        compact: bool,
        body_h: f32,
        reveal: bool,
    ) {
        pane_title(
            ui,
            pal,
            &format!("Servers · {}", state.servers.len()),
            state.focus == UtilityFocus::Servers,
        );
        // Clone the display fields so clicks can mutate state below.
        let servers: Vec<(String, Color32, String, String, Option<String>)> = state
            .servers
            .iter()
            .map(|s| {
                let (glyph, glyph_color) = status_glyph(s, pal);
                let latency = s
                    .latency_ms
                    .map(|ms| format!(" · {ms} ms"))
                    .unwrap_or_default();
                (
                    glyph.to_string(),
                    glyph_color,
                    format!("{}{}", s.name, if s.enabled { "" } else { " · disabled" }),
                    format!(
                        "{} · {}t {}r {}p{} · {}",
                        s.transport, s.tool_count, s.resource_count, s.prompt_count, latency,
                        s.status
                    ),
                    s.error.clone(),
                )
            })
            .collect();
        egui::ScrollArea::vertical()
            .id_salt("mcp-utility-servers")
            .max_height(body_h)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, (glyph, glyph_color, name, meta, error)) in servers.iter().enumerate() {
                    let height = if compact {
                        26.0
                    } else if error.is_some() {
                        62.0
                    } else {
                        46.0
                    };
                    let resp = row(
                        ui,
                        pal,
                        i == state.server_sel,
                        false,
                        true,
                        reveal,
                        height,
                        |painter, rect| {
                            let title_y = if compact {
                                rect.center().y
                            } else {
                                rect.top() + 13.0
                            };
                            painter.text(
                                Pos2::new(rect.left() + 10.0, title_y),
                                Align2::LEFT_CENTER,
                                glyph,
                                FontId::proportional(14.0),
                                *glyph_color,
                            );
                            painter.text(
                                Pos2::new(rect.left() + 30.0, title_y),
                                Align2::LEFT_CENTER,
                                name,
                                FontId::proportional(14.0),
                                col(pal.popup_fg),
                            );
                            if !compact {
                                painter.text(
                                    Pos2::new(rect.left() + 30.0, rect.top() + 32.0),
                                    Align2::LEFT_CENTER,
                                    meta,
                                    FontId::proportional(12.0),
                                    col(pal.popup_dim),
                                );
                                if let Some(error) = error {
                                    painter.text(
                                        Pos2::new(rect.left() + 30.0, rect.top() + 50.0),
                                        Align2::LEFT_CENTER,
                                        error,
                                        FontId::proportional(12.0),
                                        col(pal.error),
                                    );
                                }
                            }
                        },
                    );
                    if resp.clicked() {
                        state.server_sel = i;
                        state.item_sel = 0;
                        state.focus = UtilityFocus::Servers;
                        state.rebuild_form();
                    }
                }
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn mcp_items(
        ui: &mut egui::Ui,
        pal: &Palette,
        state: &mut UtilityState,
        compact: bool,
        body_h: f32,
        reveal: bool,
        pending: &mut Option<KeyInput>,
    ) {
        // Tab bar with live counts.
        ui.horizontal_wrapped(|ui| {
            for tab in UtilityTab::all() {
                let count = match tab {
                    UtilityTab::Tools => state.selected_server().map(|s| s.tool_count),
                    UtilityTab::Resources => {
                        state.selected_server().map(|s| s.resource_count)
                    }
                    UtilityTab::Prompts => state.selected_server().map(|s| s.prompt_count),
                    UtilityTab::Log => Some(state.history.len()),
                    UtilityTab::Config => None,
                };
                let label = match count {
                    Some(n) => format!("{} {n}", tab.label()),
                    None => tab.label().to_string(),
                };
                if chip(ui, pal, &label, tab == state.tab).clicked() {
                    state.tab = tab;
                    state.item_sel = 0;
                    state.focus = UtilityFocus::Items;
                    state.rebuild_form();
                }
            }
            if state.focus == UtilityFocus::Items {
                strong(ui, "▸", 13.0, col(pal.accent));
            }
        });
        // Search line; clicking it starts searching (same as `/`).
        let count = format!("{} results", state.item_count());
        let display = if state.search.is_empty() && !state.searching {
            "/ search this tab".to_string()
        } else if state.searching {
            format!("/ {}▏", state.search)
        } else {
            format!("/ {}", state.search)
        };
        let resp = row(ui, pal, state.searching, false, true, false, 30.0, |painter, rect| {
            painter.text(
                Pos2::new(rect.left() + 10.0, rect.center().y),
                Align2::LEFT_CENTER,
                &display,
                FontId::proportional(14.0),
                if state.search.is_empty() && !state.searching {
                    col(pal.popup_dim)
                } else {
                    col(pal.popup_fg)
                },
            );
            painter.text(
                Pos2::new(rect.right() - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                &count,
                FontId::proportional(12.0),
                col(pal.popup_dim),
            );
        });
        if resp.clicked() {
            state.searching = true;
            state.focus = UtilityFocus::Items;
        }

        let list_h = (body_h - 76.0).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("mcp-utility-items")
            .max_height(list_h)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                match state.tab {
                    UtilityTab::Tools => {
                        let tools: Vec<(String, String, String)> = state
                            .visible_tools()
                            .iter()
                            .map(|t| (t.name.clone(), t.authority.clone(), t.description.clone()))
                            .collect();
                        if tools.is_empty() {
                            empty_items(ui, pal, state, "tools");
                        }
                        for (i, (name, authority, desc)) in tools.iter().enumerate() {
                            let resp = item_row(
                                ui,
                                pal,
                                i == state.item_sel,
                                reveal,
                                name,
                                col(pal.popup_fg),
                                authority,
                                authority_color(authority, pal),
                                desc,
                                compact,
                            );
                            if resp.clicked() {
                                state.item_sel = i;
                                state.focus = UtilityFocus::Items;
                                state.rebuild_form();
                            }
                            if resp.double_clicked() {
                                *pending = Some(KeyInput::plain(Key::Enter));
                            }
                        }
                    }
                    UtilityTab::Resources => {
                        let resources: Vec<(String, String, String)> = state
                            .visible_resources()
                            .iter()
                            .map(|r| {
                                let title = if r.name.is_empty() {
                                    r.uri.clone()
                                } else {
                                    r.name.clone()
                                };
                                let sub = if r.name.is_empty() {
                                    r.description.clone()
                                } else if r.description.is_empty() {
                                    r.uri.clone()
                                } else {
                                    format!("{} · {}", r.uri, r.description)
                                };
                                (title, r.mime.clone(), sub)
                            })
                            .collect();
                        if resources.is_empty() {
                            empty_items(ui, pal, state, "resources");
                        }
                        for (i, (title, mime, sub)) in resources.iter().enumerate() {
                            let resp = item_row(
                                ui,
                                pal,
                                i == state.item_sel,
                                reveal,
                                title,
                                col(pal.popup_fg),
                                mime,
                                col(pal.match_fg),
                                sub,
                                compact,
                            );
                            if resp.clicked() {
                                state.item_sel = i;
                                state.focus = UtilityFocus::Items;
                                state.rebuild_form();
                            }
                            if resp.double_clicked() {
                                *pending = Some(KeyInput::plain(Key::Enter));
                            }
                        }
                    }
                    UtilityTab::Prompts => {
                        let prompts: Vec<(String, String, String)> = state
                            .visible_prompts()
                            .iter()
                            .map(|p| {
                                let required = p.args.iter().filter(|a| a.required).count();
                                let meta = if p.args.is_empty() {
                                    "no args".to_string()
                                } else {
                                    format!("{} args · {required} required", p.args.len())
                                };
                                (p.name.clone(), meta, p.description.clone())
                            })
                            .collect();
                        if prompts.is_empty() {
                            empty_items(ui, pal, state, "prompts");
                        }
                        for (i, (name, meta, desc)) in prompts.iter().enumerate() {
                            let resp = item_row(
                                ui,
                                pal,
                                i == state.item_sel,
                                reveal,
                                name,
                                col(pal.popup_fg),
                                meta,
                                col(pal.popup_dim),
                                desc,
                                compact,
                            );
                            if resp.clicked() {
                                state.item_sel = i;
                                state.focus = UtilityFocus::Items;
                                state.rebuild_form();
                            }
                            if resp.double_clicked() {
                                *pending = Some(KeyInput::plain(Key::Enter));
                            }
                        }
                    }
                    UtilityTab::Log => {
                        if state.history.is_empty() {
                            text(
                                ui,
                                "No calls yet this session. Run a tool with Ctrl+R and it \
                                 lands here with its arguments, authority decision and \
                                 duration.",
                                13.0,
                                col(pal.popup_dim),
                            );
                        }
                        let records: Vec<(bool, String)> =
                            state.history.iter().map(|r| (r.ok, r.line())).collect();
                        for (i, (ok, line)) in records.iter().enumerate() {
                            let resp = item_row(
                                ui,
                                pal,
                                i == state.item_sel,
                                reveal,
                                &format!("{} {line}", if *ok { "✓" } else { "✗" }),
                                if *ok { col(pal.success) } else { col(pal.error) },
                                "",
                                col(pal.popup_dim),
                                "",
                                true,
                            );
                            if resp.clicked() {
                                state.item_sel = i;
                                state.focus = UtilityFocus::Items;
                            }
                        }
                        if !state.decisions.is_empty() {
                            ui.add_space(8.0);
                            strong(ui, "Authority decisions", 13.0, col(pal.accent));
                            for decision in &state.decisions {
                                text(ui, decision, 12.5, col(pal.popup_dim));
                            }
                        }
                    }
                    UtilityTab::Config => {
                        let names: Vec<String> =
                            state.servers.iter().map(|s| s.name.clone()).collect();
                        for (i, name) in names.iter().enumerate() {
                            let resp = item_row(
                                ui,
                                pal,
                                i == state.item_sel,
                                reveal,
                                name,
                                col(pal.popup_fg),
                                "",
                                col(pal.popup_dim),
                                "",
                                true,
                            );
                            if resp.clicked() {
                                state.item_sel = i;
                                state.server_sel = i;
                                state.focus = UtilityFocus::Items;
                                state.rebuild_form();
                            }
                        }
                        if let Some(server) = config_server(state).cloned() {
                            ui.add_space(8.0);
                            for (label, value) in [
                                ("transport", server.transport.as_str()),
                                ("source", server.source.as_str()),
                                ("state", server.status.as_str()),
                            ] {
                                text(
                                    ui,
                                    &format!("{label}: {value}"),
                                    12.5,
                                    col(pal.popup_fg),
                                );
                            }
                            ui.add_space(6.0);
                            strong(
                                ui,
                                &format!(
                                    "env keys · {} (values never shown)",
                                    server.env_keys.len()
                                ),
                                13.0,
                                col(pal.accent),
                            );
                            if server.env_keys.is_empty() {
                                text(ui, "(none declared)", 12.5, col(pal.popup_dim));
                            }
                            for key in &server.env_keys {
                                text(ui, &format!("● {key}"), 12.5, col(pal.success));
                            }
                            ui.add_space(6.0);
                            strong(
                                ui,
                                "config preview · o opens the file",
                                13.0,
                                col(pal.accent),
                            );
                            mono(ui, &server.config_preview, 12.0, col(pal.popup_dim));
                        }
                    }
                }
            });
    }

    fn mcp_detail(
        ui: &mut egui::Ui,
        pal: &Palette,
        state: &mut UtilityState,
        body_h: f32,
        pending: &mut Option<KeyInput>,
    ) {
        pane_title(ui, pal, "Detail", state.focus == UtilityFocus::Detail);
        let detail_h = (body_h * 0.52).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("mcp-utility-detail")
            .max_height(detail_h)
            .show(ui, |ui| match state.tab {
                UtilityTab::Tools => {
                    let tool = state
                        .visible_tools()
                        .get(state.item_sel)
                        .map(|t| (t.name.clone(), t.server.clone(), t.authority.clone(), t.description.clone()));
                    match tool {
                        Some((name, server, authority, desc)) => {
                            strong(ui, &format!("{name} · {server}"), 15.0, col(pal.popup_fg));
                            if !authority.is_empty() {
                                strong(
                                    ui,
                                    &format!("authority: {authority}"),
                                    12.5,
                                    authority_color(&authority, pal),
                                );
                            }
                            if !desc.is_empty() {
                                text(ui, &desc, 13.0, col(pal.popup_fg));
                            }
                            ui.add_space(8.0);
                            Self::mcp_form(ui, pal, state, pending);
                            let saved: Vec<String> = state
                                .saved
                                .iter()
                                .filter(|s| s.server == server && s.tool == name)
                                .map(|s| s.name.clone())
                                .collect();
                            ui.add_space(8.0);
                            if saved.is_empty() {
                                text(
                                    ui,
                                    "Saved tests · 0 — s saves the current arguments",
                                    12.5,
                                    col(pal.popup_dim),
                                );
                            } else {
                                text(
                                    ui,
                                    &format!(
                                        "Saved tests · {}: {}",
                                        saved.len(),
                                        saved.join(", ")
                                    ),
                                    12.5,
                                    col(pal.popup_dim),
                                );
                            }
                        }
                        None => text(
                            ui,
                            "Select a tool to see its schema form here. e edits a \
                             field, j toggles raw JSON, Ctrl+R runs it.",
                            13.0,
                            col(pal.popup_dim),
                        ),
                    }
                }
                UtilityTab::Resources => {
                    let res = state.visible_resources().get(state.item_sel).map(|r| {
                        (
                            if r.name.is_empty() { r.uri.clone() } else { r.name.clone() },
                            r.uri.clone(),
                            r.mime.clone(),
                            r.server.clone(),
                            r.description.clone(),
                        )
                    });
                    match res {
                        Some((title, uri, mime, server, desc)) => {
                            strong(ui, &title, 15.0, col(pal.popup_fg));
                            for (label, value) in
                                [("uri", &uri), ("mime", &mime), ("server", &server)]
                            {
                                if !value.is_empty() {
                                    text(
                                        ui,
                                        &format!("{label}: {value}"),
                                        12.5,
                                        col(pal.popup_dim),
                                    );
                                }
                            }
                            if !desc.is_empty() {
                                ui.add_space(6.0);
                                text(ui, &desc, 13.0, col(pal.popup_fg));
                            }
                        }
                        None => text(ui, "Select a resource to inspect it.", 13.0, col(pal.popup_dim)),
                    }
                }
                UtilityTab::Prompts => {
                    let prompt = state.visible_prompts().get(state.item_sel).map(|p| {
                        (
                            p.name.clone(),
                            p.server.clone(),
                            p.description.clone(),
                            p.args
                                .iter()
                                .map(|a| (a.name.clone(), a.required, a.description.clone()))
                                .collect::<Vec<_>>(),
                        )
                    });
                    match prompt {
                        Some((name, server, desc, args)) => {
                            strong(ui, &format!("{name} · {server}"), 15.0, col(pal.popup_fg));
                            if !desc.is_empty() {
                                text(ui, &desc, 13.0, col(pal.popup_fg));
                            }
                            ui.add_space(8.0);
                            strong(ui, "arguments", 13.0, col(pal.accent));
                            if args.is_empty() {
                                text(ui, "(none)", 12.5, col(pal.popup_dim));
                            }
                            for (arg_name, required, arg_desc) in &args {
                                let req = if *required { "*" } else { "" };
                                let line = if arg_desc.is_empty() {
                                    format!("{arg_name}{req}")
                                } else {
                                    format!("{arg_name}{req} — {arg_desc}")
                                };
                                text(ui, &line, 12.5, col(pal.popup_fg));
                            }
                        }
                        None => {
                            text(ui, "Select a prompt to see its arguments.", 13.0, col(pal.popup_dim))
                        }
                    }
                }
                UtilityTab::Log => {
                    let record = state.history.get(state.item_sel).map(|r| {
                        (
                            r.tool.clone(),
                            r.server.clone(),
                            r.when.clone(),
                            r.ok,
                            r.duration_ms,
                            r.decision.clone(),
                            r.args_json.clone(),
                            r.result_preview.clone(),
                        )
                    });
                    match record {
                        Some((tool, server, when, ok, duration, decision, args, preview)) => {
                            strong(ui, &format!("{tool} · {server}"), 15.0, col(pal.popup_fg));
                            for (label, value) in [
                                ("when", when),
                                (
                                    "outcome",
                                    format!("{} · {duration} ms", if ok { "ok" } else { "failed" }),
                                ),
                                ("decision", decision),
                                ("args", args),
                            ] {
                                if !value.is_empty() {
                                    text(
                                        ui,
                                        &format!("{label}: {value}"),
                                        12.5,
                                        col(pal.popup_dim),
                                    );
                                }
                            }
                            if !preview.is_empty() {
                                ui.add_space(6.0);
                                mono(ui, &preview, 12.5, col(pal.popup_fg));
                            }
                        }
                        None => text(ui, "Select a call to inspect it.", 13.0, col(pal.popup_dim)),
                    }
                }
                UtilityTab::Config => {
                    if let Some(server) = config_server(state).cloned() {
                        strong(ui, &server.name, 15.0, col(pal.popup_fg));
                        for (label, value) in [
                            ("transport", server.transport.clone()),
                            ("source", server.source.clone()),
                            ("status", server.status.clone()),
                            (
                                "inventory",
                                format!(
                                    "{} tools · {} resources · {} prompts",
                                    server.tool_count,
                                    server.resource_count,
                                    server.prompt_count
                                ),
                            ),
                        ] {
                            text(ui, &format!("{label}: {value}"), 12.5, col(pal.popup_dim));
                        }
                        if let Some(error) = &server.error {
                            ui.add_space(6.0);
                            text(ui, error, 12.5, col(pal.error));
                        }
                        ui.add_space(8.0);
                        text(
                            ui,
                            "o opens the config file · r reconnects · p pings. \
                             Env values are referenced by name and never displayed.",
                            12.5,
                            col(pal.popup_dim),
                        );
                    }
                }
            });
        ui.separator();
        // Result pane. Keyboard scroll (result_scroll lines) skips lines;
        // the ScrollArea gives mouse-wheel access to the rest.
        let title = if state.result_title.is_empty() {
            "Result".to_string()
        } else {
            state.result_title.clone()
        };
        strong(ui, &title, 13.5, col(pal.accent));
        let result_h = (body_h - detail_h - 64.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("mcp-utility-result")
            .max_height(result_h)
            .show(ui, |ui| {
                if state.result_text.is_empty() {
                    text(
                        ui,
                        "Nothing run yet. Pick a tool, fill its arguments (e), then \
                         Ctrl+R. b runs the saved tests as a batch; y copies the result.",
                        13.0,
                        col(pal.popup_dim),
                    );
                    return;
                }
                let trimmed = state.result_text.trim_start();
                let pretty;
                let full: &str = if (trimmed.starts_with('{') || trimmed.starts_with('['))
                    && state.result_text.lines().count() <= 1
                {
                    pretty = pretty_json(&state.result_text);
                    &pretty
                } else {
                    &state.result_text
                };
                let shown: String = full
                    .lines()
                    .skip(state.result_scroll)
                    .collect::<Vec<_>>()
                    .join("\n");
                mono(ui, &shown, 12.5, col(pal.popup_fg));
            });
    }

    fn mcp_form(
        ui: &mut egui::Ui,
        pal: &Palette,
        state: &mut UtilityState,
        pending: &mut Option<KeyInput>,
    ) {
        if state.raw_json {
            strong(
                ui,
                if state.editing {
                    "arguments · raw JSON (editing — Esc done, Ctrl+R run)"
                } else {
                    "arguments · raw JSON (e edit, j form)"
                },
                13.0,
                col(pal.accent),
            );
            let raw = if state.raw_text.is_empty() {
                "{}".to_string()
            } else {
                state.raw_text.clone()
            };
            egui::Frame::new()
                .fill(col(pal.input_bg))
                .corner_radius(6.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    mono(ui, &raw, 12.5, col(pal.success));
                    if state.editing {
                        strong(ui, "▏", 12.5, col(pal.accent));
                    }
                });
            return;
        }
        strong(
            ui,
            "arguments · e edit · Ctrl+R run · j raw JSON",
            13.0,
            col(pal.accent),
        );
        if state.form.is_empty() {
            text(ui, "no arguments — Ctrl+R runs with {}", 12.5, col(pal.popup_dim));
            return;
        }
        let fields: Vec<(String, String)> = state
            .form
            .iter()
            .map(|f| {
                let req = if f.required { "*" } else { "" };
                let value = if f.value.is_empty() { "∅" } else { &f.value };
                let title = format!("{}{req}: {} = {value}", f.name, f.ty);
                let sub = if !f.enum_values.is_empty() {
                    format!("one of: {}", f.enum_values.join(" | "))
                } else {
                    f.description.clone()
                };
                (title, sub)
            })
            .collect();
        for (i, (title, sub)) in fields.iter().enumerate() {
            let editing = i == state.form_sel && state.editing;
            let shown = if editing {
                format!("{title}▏")
            } else {
                title.clone()
            };
            let resp = item_row(
                ui,
                pal,
                i == state.form_sel,
                false,
                &shown,
                col(pal.popup_fg),
                if editing { "editing" } else { "" },
                col(pal.accent),
                sub,
                false,
            );
            if resp.clicked() {
                state.form_sel = i;
                state.focus = UtilityFocus::Detail;
            }
            if resp.double_clicked() && !state.searching && !state.editing {
                state.form_sel = i;
                state.focus = UtilityFocus::Detail;
                *pending = Some(KeyInput::plain(Key::Char('e')));
            }
        }
    }
}
