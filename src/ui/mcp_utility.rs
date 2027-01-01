//! MCP Utility page (TUI): near-fullscreen three-pane browser over the
//! shared core state (`core::mcp_utility::UtilityState`) — servers on the
//! left, tabbed tools/resources/prompts/log/config in the middle, and the
//! selected item's schema form plus call result on the right. Rendering
//! only; every key is routed by `App` (see `app::mcp_utility`), exactly
//! like `render_palette`. The desktop twin lives in
//! `desktop::window::mcp_utility` and mirrors this layout.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, BorderType, Borders, Widget};

use super::util::{bold, ellipsize, fgbg, fill, put, width, wrap_text};
use crate::app::App;
use crate::core::mcp_utility::{
    ServerInfo, UtilityFocus, UtilityState, UtilityTab, pretty_json, template_config,
};
use crate::theme::Palette;

const KEY_HELP: &str = "Tab focus · ←/→ tabs · ↑↓ move · Enter select · / search · \
e edit field · Ctrl+R run · r reconnect · p ping · s save test · b batch · \
y copy · j raw JSON · u subscribe · i insert · o open config · Esc close";

/// Status glyph + colour for one server. `status` is the core's free-form
/// label ("connected", "connecting", "failed", "disabled", ...); matching
/// is substring-based so new labels degrade to the dim unknown glyph
/// instead of breaking the rail.
fn status_glyph(server: &ServerInfo, pal: &Palette) -> (&'static str, Color) {
    let s = server.status.to_ascii_lowercase();
    if !server.enabled || s.contains("disabled") {
        ("○", pal.popup_dim)
    } else if s.contains("fail") || s.contains("error") {
        ("✗", pal.error)
    } else if s.contains("connecting") || s.contains("starting") || s.contains("pending") {
        ("◌", pal.warning)
    } else if s.contains("connected") || s.contains("ready") || s == "ok" {
        ("●", pal.success)
    } else {
        ("○", pal.popup_dim)
    }
}

fn is_connected(server: &ServerInfo) -> bool {
    let s = server.status.to_ascii_lowercase();
    server.enabled && (s.contains("connected") && !s.contains("disconnected") || s == "ok")
}

/// Authority badge colour, keyed to the lattice labels
/// (read/draft/write/execute/delegate/payment).
fn authority_color(authority: &str, pal: &Palette) -> Color {
    match authority.trim().to_ascii_lowercase().as_str() {
        "read" | "readonly" | "read-only" => pal.success,
        "draft" => pal.match_fg,
        "write" => pal.warning,
        "execute" | "exec" | "delegate" | "payment" | "pay" => pal.error,
        _ => pal.popup_dim,
    }
}

/// First row index to draw so `sel` fits in `avail` rows given per-row
/// heights (comfortable rows are 2–3 lines, compact rows 1).
fn scroll_start(heights: &[u16], sel: usize, avail: u16) -> usize {
    if heights.is_empty() || avail == 0 {
        return 0;
    }
    let sel = sel.min(heights.len() - 1);
    // Walk back from the selection while rows still fit: the selection
    // is always visible, with as much preceding context as fits.
    let mut start = sel;
    let mut used = heights[sel];
    while start > 0 && used + heights[start - 1] <= avail {
        start -= 1;
        used += heights[start];
    }
    start
}

/// Pane title row; the focused pane's title is accent + a ▸ marker so
/// keyboard focus is visible without relying on colour alone.
fn pane_title(buf: &mut Buffer, r: Rect, text: &str, focused: bool, pal: &Palette) {
    let style = if focused {
        bold(fgbg(pal.accent, pal.popup_bg))
    } else {
        bold(fgbg(pal.popup_dim, pal.popup_bg))
    };
    let label = if focused {
        format!("▸ {text}")
    } else {
        format!("  {text}")
    };
    put(
        buf,
        r.x + 1,
        r.y,
        &ellipsize(&label, r.width.saturating_sub(2) as usize),
        style,
        r.right(),
    );
}

/// One ellipsized line at (r.x + indent, y), clipped to the pane.
fn line(buf: &mut Buffer, r: Rect, y: u16, indent: u16, text: &str, style: Style) {
    if y >= r.bottom() {
        return;
    }
    let max = r.width.saturating_sub(indent + 1) as usize;
    put(buf, r.x + indent, y, &ellipsize(text, max), style, r.right());
}

/// Wrapped text block starting at `y`; returns the next free row.
/// At most `max_lines` rows are drawn (the last one ellipsized when the
/// text continues past it).
#[allow(clippy::too_many_arguments)]
fn wrapped(
    buf: &mut Buffer,
    r: Rect,
    mut y: u16,
    indent: u16,
    text: &str,
    style: Style,
    max_lines: usize,
) -> u16 {
    let max = r.width.saturating_sub(indent + 1).max(1) as usize;
    let lines = wrap_text(text, max);
    let total = lines.len();
    for (i, l) in lines.into_iter().take(max_lines).enumerate() {
        if y >= r.bottom() {
            break;
        }
        let shown = if i + 1 == max_lines && total > max_lines {
            ellipsize(&format!("{l} …"), max)
        } else {
            l
        };
        put(buf, r.x + indent, y, &shown, style, r.right());
        y += 1;
    }
    y
}

pub fn render_mcp_utility(
    buf: &mut Buffer,
    area: Rect,
    app: &mut App,
    pal: &Palette,
) -> Option<Position> {
    let state = app.mcp_utility.as_ref()?;
    let compact_density = state.density == "compact";
    // Near-fullscreen like the large palette; edge-to-edge on a phone.
    let r = if app.compact || area.width < 60 || area.height < 20 {
        area
    } else {
        Rect::new(
            area.x + 1,
            area.y + 1,
            area.width.saturating_sub(2),
            area.height.saturating_sub(2),
        )
    };
    if r.width < 24 || r.height < 8 {
        fill(buf, r, pal.popup_bg);
        line(
            buf,
            r,
            r.y,
            1,
            "MCP Utility — terminal too small",
            bold(fgbg(pal.accent, pal.popup_bg)),
        );
        return None;
    }
    fill(buf, r, pal.popup_bg);
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.accent).bg(pal.popup_bg))
        .style(Style::default().bg(pal.popup_bg))
        .render(r, buf);
    let inner = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height - 2);

    // Header: title + summary, then sampling policy + live status.
    let mut x = put(
        buf,
        inner.x + 1,
        inner.y,
        "MCP Utility",
        bold(fgbg(pal.accent, pal.popup_bg)),
        inner.right(),
    );
    let header = state.header_line();
    if !header.is_empty() {
        x = put(
            buf,
            x,
            inner.y,
            &format!("  ·  {header}"),
            fgbg(pal.popup_fg, pal.popup_bg),
            inner.right(),
        );
    }
    let busy = if state.connecting {
        "◌ connecting…"
    } else if state.busy {
        "◌ working…"
    } else {
        ""
    };
    if !busy.is_empty() {
        let bx = inner.right().saturating_sub(width(busy) + 1);
        if bx > x {
            put(buf, bx, inner.y, busy, bold(fgbg(pal.warning, pal.popup_bg)), inner.right());
        }
    }
    if !state.sampling_line.is_empty() {
        line(
            buf,
            inner,
            inner.y + 1,
            1,
            &state.sampling_line,
            fgbg(pal.popup_dim, pal.popup_bg),
        );
    }
    if !state.status_line.is_empty() {
        // Status wins the right half of the second header row.
        let max = (inner.width / 2).max(10) as usize;
        let text = ellipsize(&state.status_line, max);
        let sx = inner.right().saturating_sub(width(&text) + 1);
        put(buf, sx, inner.y + 1, &text, fgbg(pal.match_fg, pal.popup_bg), inner.right());
    }
    separator(buf, inner, inner.y + 2, pal);

    // Footer: wrapped key help, two rows.
    let help_y = inner.bottom().saturating_sub(2);
    separator(buf, inner, help_y.saturating_sub(1), pal);
    for (i, l) in wrap_text(KEY_HELP, inner.width.saturating_sub(2) as usize)
        .into_iter()
        .take(2)
        .enumerate()
    {
        put(
            buf,
            inner.x + 1,
            help_y + i as u16,
            &l,
            fgbg(pal.popup_dim, pal.popup_bg),
            inner.right(),
        );
    }

    let body = Rect::new(
        inner.x,
        inner.y + 3,
        inner.width,
        help_y.saturating_sub(1).saturating_sub(inner.y + 3),
    );
    if body.height == 0 {
        return None;
    }
    if state.servers.is_empty() {
        render_no_servers(buf, body, state, pal);
        return None;
    }

    // Three panes: servers 28% · items 34% · detail the rest.
    let left_w = (body.width as u32 * 28 / 100) as u16;
    let mid_w = (body.width as u32 * 34 / 100) as u16;
    let left = Rect::new(body.x, body.y, left_w, body.height);
    let mid = Rect::new(body.x + left_w + 1, body.y, mid_w, body.height);
    let right = Rect::new(
        mid.right() + 1,
        body.y,
        body.right().saturating_sub(mid.right() + 1),
        body.height,
    );
    for y in body.y..body.bottom() {
        put(buf, left.right(), y, "│", fgbg(pal.border, pal.popup_bg), left.right() + 1);
        put(buf, mid.right(), y, "│", fgbg(pal.border, pal.popup_bg), mid.right() + 1);
    }

    render_servers(buf, left, state, pal, compact_density);
    let mut cursor = None;
    render_items(buf, mid, state, pal, compact_density, &mut cursor);
    render_detail(buf, right, state, pal, compact_density, &mut cursor);
    cursor
}

fn separator(buf: &mut Buffer, r: Rect, y: u16, pal: &Palette) {
    if y >= r.bottom() {
        return;
    }
    put(
        buf,
        r.x,
        y,
        &"─".repeat(r.width as usize),
        fgbg(pal.border, pal.popup_bg),
        r.right(),
    );
}

/// No servers configured: say where we looked and show a template the
/// user can paste (`o` opens the config file).
fn render_no_servers(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette) {
    let mut y = r.y;
    line(
        buf,
        r,
        y,
        1,
        "No MCP servers configured yet.",
        bold(fgbg(pal.popup_fg, pal.popup_bg)),
    );
    y += 2;
    y = wrapped(
        buf,
        r,
        y,
        1,
        "Add a server to one of the config files below, then press r to reconnect \
         (o opens the config). Stdio servers run a local command; HTTP servers \
         take a URL. Environment values are referenced by name only — secrets \
         are never shown on this page.",
        fgbg(pal.popup_dim, pal.popup_bg),
        3,
    );
    y += 1;
    line(buf, r, y, 1, "Checked:", bold(fgbg(pal.accent, pal.popup_bg)));
    y += 1;
    if state.checked_files.is_empty() {
        line(buf, r, y, 3, "(no config files checked)", fgbg(pal.popup_dim, pal.popup_bg));
        y += 1;
    }
    for path in &state.checked_files {
        if y >= r.bottom() {
            return;
        }
        line(buf, r, y, 3, path, fgbg(pal.popup_fg, pal.popup_bg));
        y += 1;
    }
    y += 1;
    if y >= r.bottom() {
        return;
    }
    line(buf, r, y, 1, "Template:", bold(fgbg(pal.accent, pal.popup_bg)));
    y += 1;
    for l in template_config().lines() {
        if y >= r.bottom() {
            return;
        }
        line(buf, r, y, 3, l, fgbg(pal.success, pal.popup_bg));
        y += 1;
    }
}

fn render_servers(
    buf: &mut Buffer,
    r: Rect,
    state: &UtilityState,
    pal: &Palette,
    compact: bool,
) {
    pane_title(
        buf,
        r,
        &format!("Servers · {}", state.servers.len()),
        state.focus == UtilityFocus::Servers,
        pal,
    );
    let list = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1));
    let heights: Vec<u16> = state
        .servers
        .iter()
        .map(|s| {
            if compact {
                1
            } else if s.error.is_some() {
                3
            } else {
                2
            }
        })
        .collect();
    let start = scroll_start(&heights, state.server_sel, list.height);
    let mut y = list.y;
    for (i, server) in state.servers.iter().enumerate().skip(start) {
        let h = heights[i];
        if y + h > list.bottom() && y > list.y {
            break;
        }
        let selected = i == state.server_sel;
        let bg = if selected { pal.popup_selected } else { pal.popup_bg };
        fill(buf, Rect::new(list.x, y, list.width, h.min(list.bottom() - y)), bg);
        if selected {
            put(buf, list.x, y, "▌", fgbg(pal.accent, bg), list.right());
        }
        let (glyph, glyph_color) = status_glyph(server, pal);
        let mut x = put(buf, list.x + 1, y, glyph, fgbg(glyph_color, bg), list.right());
        x = put(
            buf,
            x + 1,
            y,
            &ellipsize(&server.name, list.width.saturating_sub(4) as usize),
            if selected {
                bold(fgbg(pal.popup_fg, bg))
            } else {
                fgbg(pal.popup_fg, bg)
            },
            list.right(),
        );
        if !server.enabled {
            put(buf, x + 1, y, "disabled", fgbg(pal.popup_dim, bg), list.right());
        }
        let latency = server
            .latency_ms
            .map(|ms| format!(" · {ms} ms"))
            .unwrap_or_default();
        let meta = format!(
            "{} · {}t {}r {}p{}",
            server.transport, server.tool_count, server.resource_count, server.prompt_count,
            latency
        );
        if compact {
            // Meta rides the same row, right-aligned when it fits.
            let mx = list.right().saturating_sub(width(&meta) + 1);
            if mx > x + 1 {
                put(buf, mx, y, &meta, fgbg(pal.popup_dim, bg), list.right());
            }
        } else {
            line(buf, list, y + 1, 3, &meta, fgbg(pal.popup_dim, bg));
            if let Some(error) = &server.error {
                line(buf, list, y + 2, 3, error, fgbg(pal.error, bg));
            }
        }
        y += h;
        if y >= list.bottom() {
            break;
        }
    }
}

fn tab_count(state: &UtilityState, tab: UtilityTab) -> Option<usize> {
    let server = state.selected_server();
    match tab {
        UtilityTab::Tools => server.map(|s| s.tool_count),
        UtilityTab::Resources => server.map(|s| s.resource_count),
        UtilityTab::Prompts => server.map(|s| s.prompt_count),
        UtilityTab::Log => Some(state.history.len()),
        UtilityTab::Config => None,
    }
}

fn render_items(
    buf: &mut Buffer,
    r: Rect,
    state: &UtilityState,
    pal: &Palette,
    compact: bool,
    cursor: &mut Option<Position>,
) {
    // Tab bar.
    let mut x = r.x + 1;
    for tab in [
        UtilityTab::Tools,
        UtilityTab::Resources,
        UtilityTab::Prompts,
        UtilityTab::Log,
        UtilityTab::Config,
    ] {
        let label = match tab_count(state, tab) {
            Some(n) => format!(" {} {n} ", tab.label()),
            None => format!(" {} ", tab.label()),
        };
        let style = if tab == state.tab {
            bold(fgbg(pal.popup_bg, pal.accent))
        } else {
            fgbg(pal.popup_dim, pal.popup_bg)
        };
        x = put(buf, x, r.y, &label, style, r.right()) + 1;
        if x >= r.right() {
            break;
        }
    }
    if state.focus == UtilityFocus::Items {
        put(buf, r.right().saturating_sub(1), r.y, "▸", bold(fgbg(pal.accent, pal.popup_bg)), r.right());
    }

    // Search line.
    let sy = r.y + 1;
    let field = Rect::new(r.x + 1, sy, r.width.saturating_sub(2), 1);
    fill(buf, field, pal.input_bg);
    let count = format!("{} results", state.item_count());
    let mut x = put(
        buf,
        field.x + 1,
        sy,
        "/",
        bold(fgbg(pal.accent, pal.input_bg)),
        field.right(),
    );
    if state.search.is_empty() && !state.searching {
        put(
            buf,
            x + 1,
            sy,
            "search this tab",
            fgbg(pal.popup_dim, pal.input_bg).add_modifier(Modifier::ITALIC),
            field.right(),
        );
    } else {
        x = put(buf, x + 1, sy, &state.search, fgbg(pal.popup_fg, pal.input_bg), field.right());
        if state.searching {
            *cursor = Some(Position::new(x.min(field.right().saturating_sub(1)), sy));
        }
    }
    let cx = field.right().saturating_sub(width(&count) + 1);
    put(buf, cx, sy, &count, fgbg(pal.popup_dim, pal.input_bg), field.right());

    let list = Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(2));
    match state.tab {
        UtilityTab::Tools => render_tools(buf, list, state, pal, compact),
        UtilityTab::Resources => render_resources(buf, list, state, pal, compact),
        UtilityTab::Prompts => render_prompts(buf, list, state, pal, compact),
        UtilityTab::Log => render_log(buf, list, state, pal),
        UtilityTab::Config => render_config(buf, list, state, pal),
    }
}

/// Honest empty state for an item tab, keyed to the selected server.
fn empty_items(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette, what: &str) {
    let msg = match state.selected_server() {
        None => "No server selected.".to_string(),
        Some(server) if !server.enabled => {
            format!("{} is disabled — enable it in the config (o), then r to reconnect.", server.name)
        }
        Some(server) if is_connected(server) => {
            format!("{} exposes no {what}.", server.name)
        }
        Some(server) => format!(
            "No {what} yet — {} is not connected ({}). Press r to reconnect, p to ping.",
            server.name, server.status
        ),
    };
    let msg = if state.search.is_empty() {
        msg
    } else {
        format!("Nothing matches “{}”. Esc clears the search.", state.search)
    };
    wrapped(buf, r, r.y, 2, &msg, fgbg(pal.popup_dim, pal.popup_bg), 4);
}

fn row_bg(buf: &mut Buffer, r: Rect, y: u16, h: u16, selected: bool, pal: &Palette) -> Color {
    let bg = if selected { pal.popup_selected } else { pal.popup_bg };
    fill(buf, Rect::new(r.x, y, r.width, h.min(r.bottom().saturating_sub(y))), bg);
    if selected {
        put(buf, r.x, y, "▌", fgbg(pal.accent, bg), r.right());
    }
    bg
}

fn render_tools(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette, compact: bool) {
    let tools = state.visible_tools();
    if tools.is_empty() {
        empty_items(buf, r, state, pal, "tools");
        return;
    }
    let heights: Vec<u16> = tools
        .iter()
        .map(|t| {
            if compact || t.description.is_empty() {
                1
            } else {
                3 // name + up to two wrapped description lines
            }
        })
        .collect();
    let start = scroll_start(&heights, state.item_sel, r.height);
    let mut y = r.y;
    for (i, tool) in tools.iter().enumerate().skip(start) {
        let h = heights[i];
        if y + h > r.bottom() && y > r.y {
            break;
        }
        let selected = i == state.item_sel;
        let bg = row_bg(buf, r, y, h, selected, pal);
        let badge = format!(" {} ", tool.authority);
        let badge_w = width(&badge) + 1;
        let name_max = r.width.saturating_sub(badge_w + 3) as usize;
        put(
            buf,
            r.x + 2,
            y,
            &ellipsize(&tool.name, name_max),
            if selected {
                bold(fgbg(pal.popup_fg, bg))
            } else {
                fgbg(pal.popup_fg, bg)
            },
            r.right(),
        );
        if !tool.authority.is_empty() {
            put(
                buf,
                r.right().saturating_sub(badge_w),
                y,
                &badge,
                bold(fgbg(authority_color(&tool.authority, pal), bg)),
                r.right(),
            );
        }
        if h > 1 {
            let desc = Rect::new(r.x, y + 1, r.width, h - 1);
            wrapped(buf, desc, y + 1, 2, &tool.description, fgbg(pal.popup_dim, bg), 2);
        } else if compact && !tool.description.is_empty() {
            let dx = r.x + 2 + width(&ellipsize(&tool.name, name_max)) + 2;
            if dx < r.right().saturating_sub(badge_w) {
                put(
                    buf,
                    dx,
                    y,
                    &ellipsize(
                        &tool.description,
                        r.right().saturating_sub(badge_w + dx) as usize,
                    ),
                    fgbg(pal.popup_dim, bg),
                    r.right().saturating_sub(badge_w),
                );
            }
        }
        y += h;
        if y >= r.bottom() {
            break;
        }
    }
}

fn render_resources(
    buf: &mut Buffer,
    r: Rect,
    state: &UtilityState,
    pal: &Palette,
    compact: bool,
) {
    let resources = state.visible_resources();
    if resources.is_empty() {
        empty_items(buf, r, state, pal, "resources");
        return;
    }
    let heights: Vec<u16> = resources.iter().map(|_| if compact { 1 } else { 2 }).collect();
    let start = scroll_start(&heights, state.item_sel, r.height);
    let mut y = r.y;
    for (i, res) in resources.iter().enumerate().skip(start) {
        let h = heights[i];
        if y + h > r.bottom() && y > r.y {
            break;
        }
        let selected = i == state.item_sel;
        let bg = row_bg(buf, r, y, h, selected, pal);
        let title = if res.name.is_empty() { &res.uri } else { &res.name };
        let mime_w = if res.mime.is_empty() { 0 } else { width(&res.mime) + 2 };
        line(
            buf,
            Rect::new(r.x, y, r.width.saturating_sub(mime_w), 1),
            y,
            2,
            title,
            if selected {
                bold(fgbg(pal.popup_fg, bg))
            } else {
                fgbg(pal.popup_fg, bg)
            },
        );
        if !res.mime.is_empty() {
            put(
                buf,
                r.right().saturating_sub(mime_w),
                y,
                &res.mime,
                fgbg(pal.match_fg, bg),
                r.right(),
            );
        }
        if h > 1 {
            let sub = if res.name.is_empty() {
                res.description.clone()
            } else if res.description.is_empty() {
                res.uri.clone()
            } else {
                format!("{} · {}", res.uri, res.description)
            };
            line(buf, r, y + 1, 2, &sub, fgbg(pal.popup_dim, bg));
        }
        y += h;
        if y >= r.bottom() {
            break;
        }
    }
}

fn render_prompts(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette, compact: bool) {
    let prompts = state.visible_prompts();
    if prompts.is_empty() {
        empty_items(buf, r, state, pal, "prompts");
        return;
    }
    let heights: Vec<u16> = prompts
        .iter()
        .map(|p| if compact || p.description.is_empty() { 1 } else { 3 })
        .collect();
    let start = scroll_start(&heights, state.item_sel, r.height);
    let mut y = r.y;
    for (i, prompt) in prompts.iter().enumerate().skip(start) {
        let h = heights[i];
        if y + h > r.bottom() && y > r.y {
            break;
        }
        let selected = i == state.item_sel;
        let bg = row_bg(buf, r, y, h, selected, pal);
        let required = prompt.args.iter().filter(|a| a.required).count();
        let meta = if prompt.args.is_empty() {
            "no args".to_string()
        } else {
            format!("{} args · {required} required", prompt.args.len())
        };
        let meta_w = width(&meta) + 1;
        line(
            buf,
            Rect::new(r.x, y, r.width.saturating_sub(meta_w), 1),
            y,
            2,
            &prompt.name,
            if selected {
                bold(fgbg(pal.popup_fg, bg))
            } else {
                fgbg(pal.popup_fg, bg)
            },
        );
        put(
            buf,
            r.right().saturating_sub(meta_w),
            y,
            &meta,
            fgbg(pal.popup_dim, bg),
            r.right(),
        );
        if h > 1 {
            let desc = Rect::new(r.x, y + 1, r.width, h - 1);
            wrapped(buf, desc, y + 1, 2, &prompt.description, fgbg(pal.popup_dim, bg), 2);
        }
        y += h;
        if y >= r.bottom() {
            break;
        }
    }
}

fn render_log(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette) {
    if state.history.is_empty() {
        wrapped(
            buf,
            r,
            r.y,
            2,
            "No calls yet this session. Run a tool with Ctrl+R and it lands here \
             with its arguments, authority decision and duration.",
            fgbg(pal.popup_dim, pal.popup_bg),
            4,
        );
        return;
    }
    let heights = vec![1u16; state.history.len()];
    let start = scroll_start(&heights, state.item_sel, r.height);
    let mut y = r.y;
    for (i, record) in state.history.iter().enumerate().skip(start) {
        if y >= r.bottom() {
            break;
        }
        let selected = i == state.item_sel;
        let bg = row_bg(buf, r, y, 1, selected, pal);
        let color = if record.ok { pal.success } else { pal.error };
        put(buf, r.x + 2, y, if record.ok { "✓" } else { "✗" }, fgbg(color, bg), r.right());
        line(buf, r, y, 4, &record.line(), fgbg(pal.popup_fg, bg));
        y += 1;
    }
    if !state.decisions.is_empty() && y + 1 < r.bottom() {
        y += 1;
        line(buf, r, y, 2, "authority decisions", bold(fgbg(pal.accent, pal.popup_bg)));
        y += 1;
        for decision in &state.decisions {
            if y >= r.bottom() {
                break;
            }
            line(buf, r, y, 4, decision, fgbg(pal.popup_dim, pal.popup_bg));
            y += 1;
        }
    }
}

fn config_server(state: &UtilityState) -> Option<&ServerInfo> {
    state
        .servers
        .get(state.item_sel)
        .or_else(|| state.selected_server())
}

fn render_config(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette) {
    let Some(server) = config_server(state) else {
        empty_items(buf, r, state, pal, "config");
        return;
    };
    let mut y = r.y;
    let rows: [(&str, String); 4] = [
        ("server", server.name.clone()),
        ("transport", server.transport.clone()),
        ("source", server.source.clone()),
        (
            "state",
            format!(
                "{}{}",
                server.status,
                if server.enabled { "" } else { " · disabled" }
            ),
        ),
    ];
    for (label, value) in rows {
        if y >= r.bottom() {
            return;
        }
        line(
            buf,
            r,
            y,
            2,
            &format!("{label}: {value}"),
            fgbg(pal.popup_fg, pal.popup_bg),
        );
        y += 1;
    }
    y += 1;
    if y >= r.bottom() {
        return;
    }
    line(
        buf,
        r,
        y,
        2,
        &format!("env keys · {} (values never shown)", server.env_keys.len()),
        bold(fgbg(pal.accent, pal.popup_bg)),
    );
    y += 1;
    if server.env_keys.is_empty() {
        line(buf, r, y, 4, "(none declared)", fgbg(pal.popup_dim, pal.popup_bg));
        y += 1;
    }
    for key in &server.env_keys {
        if y >= r.bottom() {
            return;
        }
        line(buf, r, y, 4, &format!("● {key}"), fgbg(pal.success, pal.popup_bg));
        y += 1;
    }
    y += 1;
    if y >= r.bottom() {
        return;
    }
    line(buf, r, y, 2, "config preview · o opens the file", bold(fgbg(pal.accent, pal.popup_bg)));
    y += 1;
    for l in server.config_preview.lines() {
        if y >= r.bottom() {
            return;
        }
        line(buf, r, y, 4, l, fgbg(pal.popup_dim, pal.popup_bg));
        y += 1;
    }
}

fn render_detail(
    buf: &mut Buffer,
    r: Rect,
    state: &UtilityState,
    pal: &Palette,
    compact: bool,
    cursor: &mut Option<Position>,
) {
    pane_title(
        buf,
        r,
        "Detail",
        state.focus == UtilityFocus::Detail,
        pal,
    );
    // Result pane takes the bottom ~45%; detail/form the top.
    let result_h = (r.height as u32 * 45 / 100) as u16;
    let detail = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1 + result_h));
    let result = Rect::new(r.x, r.bottom() - result_h, r.width, result_h);
    let mut y = detail.y;

    match state.tab {
        UtilityTab::Tools => {
            if let Some(tool) = state.visible_tools().get(state.item_sel) {
                y = wrapped(
                    buf,
                    detail,
                    y,
                    2,
                    &format!("{} · {}", tool.name, tool.server),
                    bold(fgbg(pal.popup_fg, pal.popup_bg)),
                    2,
                );
                if !tool.authority.is_empty() && y < detail.bottom() {
                    line(
                        buf,
                        detail,
                        y,
                        2,
                        &format!("authority: {}", tool.authority),
                        bold(fgbg(authority_color(&tool.authority, pal), pal.popup_bg)),
                    );
                    y += 1;
                }
                if !tool.description.is_empty() {
                    y = wrapped(
                        buf,
                        detail,
                        y,
                        2,
                        &tool.description,
                        fgbg(pal.popup_fg, pal.popup_bg),
                        if compact { 3 } else { 6 },
                    );
                }
                y += 1;
                y = render_form(buf, detail, y, state, pal, cursor);
                // Saved tests for this tool.
                let saved: Vec<&str> = state
                    .saved
                    .iter()
                    .filter(|s| s.server == tool.server && s.tool == tool.name)
                    .map(|s| s.name.as_str())
                    .collect();
                if y < detail.bottom() {
                    y += 1;
                    let text = if saved.is_empty() {
                        "Saved tests · 0 — s saves the current arguments".to_string()
                    } else {
                        format!("Saved tests · {}: {}", saved.len(), saved.join(", "))
                    };
                    wrapped(buf, detail, y, 2, &text, fgbg(pal.popup_dim, pal.popup_bg), 2);
                }
            } else {
                wrapped(
                    buf,
                    detail,
                    y,
                    2,
                    "Select a tool to see its schema form here. e edits a field, \
                     j toggles raw JSON, Ctrl+R runs it.",
                    fgbg(pal.popup_dim, pal.popup_bg),
                    4,
                );
            }
        }
        UtilityTab::Resources => {
            if let Some(res) = state.visible_resources().get(state.item_sel) {
                let title = if res.name.is_empty() { &res.uri } else { &res.name };
                y = wrapped(buf, detail, y, 2, title, bold(fgbg(pal.popup_fg, pal.popup_bg)), 2);
                for (label, value) in [
                    ("uri", res.uri.as_str()),
                    ("mime", res.mime.as_str()),
                    ("server", res.server.as_str()),
                ] {
                    if !value.is_empty() && y < detail.bottom() {
                        y = wrapped(
                            buf,
                            detail,
                            y,
                            2,
                            &format!("{label}: {value}"),
                            fgbg(pal.popup_dim, pal.popup_bg),
                            2,
                        );
                    }
                }
                if !res.description.is_empty() {
                    y += 1;
                    wrapped(
                        buf,
                        detail,
                        y,
                        2,
                        &res.description,
                        fgbg(pal.popup_fg, pal.popup_bg),
                        if compact { 3 } else { 8 },
                    );
                }
            } else {
                wrapped(buf, detail, y, 2, "Select a resource to inspect it.", fgbg(pal.popup_dim, pal.popup_bg), 3);
            }
        }
        UtilityTab::Prompts => {
            if let Some(prompt) = state.visible_prompts().get(state.item_sel) {
                y = wrapped(
                    buf,
                    detail,
                    y,
                    2,
                    &format!("{} · {}", prompt.name, prompt.server),
                    bold(fgbg(pal.popup_fg, pal.popup_bg)),
                    2,
                );
                if !prompt.description.is_empty() {
                    y = wrapped(
                        buf,
                        detail,
                        y,
                        2,
                        &prompt.description,
                        fgbg(pal.popup_fg, pal.popup_bg),
                        if compact { 3 } else { 6 },
                    );
                }
                y += 1;
                if y < detail.bottom() {
                    line(buf, detail, y, 2, "arguments", bold(fgbg(pal.accent, pal.popup_bg)));
                    y += 1;
                }
                if prompt.args.is_empty() && y < detail.bottom() {
                    line(buf, detail, y, 4, "(none)", fgbg(pal.popup_dim, pal.popup_bg));
                }
                for arg in &prompt.args {
                    if y >= detail.bottom() {
                        break;
                    }
                    let req = if arg.required { "*" } else { "" };
                    let text = if arg.description.is_empty() {
                        format!("{}{req}", arg.name)
                    } else {
                        format!("{}{req} — {}", arg.name, arg.description)
                    };
                    y = wrapped(buf, detail, y, 4, &text, fgbg(pal.popup_fg, pal.popup_bg), 2);
                }
            } else {
                wrapped(buf, detail, y, 2, "Select a prompt to see its arguments.", fgbg(pal.popup_dim, pal.popup_bg), 3);
            }
        }
        UtilityTab::Log => {
            if let Some(record) = state.history.get(state.item_sel) {
                y = wrapped(
                    buf,
                    detail,
                    y,
                    2,
                    &format!("{} · {}", record.tool, record.server),
                    bold(fgbg(pal.popup_fg, pal.popup_bg)),
                    2,
                );
                let rows = [
                    ("when", record.when.clone()),
                    (
                        "outcome",
                        format!(
                            "{} · {} ms",
                            if record.ok { "ok" } else { "failed" },
                            record.duration_ms
                        ),
                    ),
                    ("decision", record.decision.clone()),
                    ("args", record.args_json.clone()),
                ];
                for (label, value) in rows {
                    if value.is_empty() || y >= detail.bottom() {
                        continue;
                    }
                    y = wrapped(
                        buf,
                        detail,
                        y,
                        2,
                        &format!("{label}: {value}"),
                        fgbg(pal.popup_dim, pal.popup_bg),
                        3,
                    );
                }
                if !record.result_preview.is_empty() && y < detail.bottom() {
                    y += 1;
                    wrapped(buf, detail, y, 2, &record.result_preview, fgbg(pal.popup_fg, pal.popup_bg), 6);
                }
            } else {
                wrapped(buf, detail, y, 2, "Select a call to inspect it.", fgbg(pal.popup_dim, pal.popup_bg), 3);
            }
        }
        UtilityTab::Config => {
            if let Some(server) = config_server(state) {
                y = wrapped(buf, detail, y, 2, &server.name, bold(fgbg(pal.popup_fg, pal.popup_bg)), 2);
                let rows = [
                    ("transport", server.transport.clone()),
                    ("source", server.source.clone()),
                    ("status", server.status.clone()),
                    (
                        "inventory",
                        format!(
                            "{} tools · {} resources · {} prompts",
                            server.tool_count, server.resource_count, server.prompt_count
                        ),
                    ),
                ];
                for (label, value) in rows {
                    if y >= detail.bottom() {
                        break;
                    }
                    y = wrapped(
                        buf,
                        detail,
                        y,
                        2,
                        &format!("{label}: {value}"),
                        fgbg(pal.popup_dim, pal.popup_bg),
                        2,
                    );
                }
                if let Some(error) = &server.error {
                    if y < detail.bottom() {
                        y += 1;
                        y = wrapped(buf, detail, y, 2, error, fgbg(pal.error, pal.popup_bg), 4);
                    }
                }
                if y < detail.bottom() {
                    y += 1;
                    wrapped(
                        buf,
                        detail,
                        y,
                        2,
                        "o opens the config file · r reconnects · p pings. \
                         Env values are referenced by name and never displayed.",
                        fgbg(pal.popup_dim, pal.popup_bg),
                        3,
                    );
                }
            }
        }
    }

    render_result(buf, result, state, pal);
}

/// Schema form (or raw JSON) for the selected tool. Returns next row.
fn render_form(
    buf: &mut Buffer,
    r: Rect,
    mut y: u16,
    state: &UtilityState,
    pal: &Palette,
    cursor: &mut Option<Position>,
) -> u16 {
    if y >= r.bottom() {
        return y;
    }
    if state.raw_json {
        line(
            buf,
            r,
            y,
            2,
            if state.editing {
                "arguments · raw JSON (editing — Esc done, Ctrl+R run)"
            } else {
                "arguments · raw JSON (e edit, j form)"
            },
            bold(fgbg(pal.accent, pal.popup_bg)),
        );
        y += 1;
        let text = if state.raw_text.is_empty() { "{}" } else { &state.raw_text };
        let mut last_x = r.x + 2;
        let mut last_y = y;
        for l in text.lines() {
            if y >= r.bottom() {
                break;
            }
            let bg = if state.editing { pal.input_bg } else { pal.popup_bg };
            fill(buf, Rect::new(r.x + 2, y, r.width.saturating_sub(3), 1), bg);
            last_x = put(
                buf,
                r.x + 2,
                y,
                &ellipsize(l, r.width.saturating_sub(3) as usize),
                fgbg(pal.success, bg),
                r.right(),
            );
            last_y = y;
            y += 1;
        }
        if state.editing {
            *cursor = Some(Position::new(last_x.min(r.right().saturating_sub(1)), last_y));
        }
        return y;
    }
    line(
        buf,
        r,
        y,
        2,
        "arguments · e edit · Ctrl+R run · j raw JSON",
        bold(fgbg(pal.accent, pal.popup_bg)),
    );
    y += 1;
    if state.form.is_empty() {
        if y < r.bottom() {
            line(
                buf,
                r,
                y,
                4,
                "no arguments — Ctrl+R runs with {}",
                fgbg(pal.popup_dim, pal.popup_bg),
            );
            y += 1;
        }
        return y;
    }
    let heights: Vec<u16> = state
        .form
        .iter()
        .map(|f| {
            1 + u16::from(!f.description.is_empty() || !f.enum_values.is_empty())
        })
        .collect();
    let avail = r.bottom().saturating_sub(y);
    let start = scroll_start(&heights, state.form_sel, avail);
    for (i, field) in state.form.iter().enumerate().skip(start) {
        let h = heights[i];
        if y + h > r.bottom() && y > r.y {
            break;
        }
        let selected = i == state.form_sel;
        let editing = selected && state.editing;
        let bg = if editing {
            pal.input_bg
        } else if selected {
            pal.popup_selected
        } else {
            pal.popup_bg
        };
        fill(buf, Rect::new(r.x, y, r.width, h.min(r.bottom() - y)), bg);
        if selected {
            put(buf, r.x, y, "▌", fgbg(pal.accent, bg), r.right());
        }
        let req = if field.required { "*" } else { "" };
        let value = if field.value.is_empty() {
            "∅".to_string()
        } else {
            field.value.clone()
        };
        let text = format!("{}{req}: {} = {value}", field.name, field.ty);
        let end_x = put(
            buf,
            r.x + 2,
            y,
            &ellipsize(&text, r.width.saturating_sub(3) as usize),
            if selected {
                bold(fgbg(pal.popup_fg, bg))
            } else {
                fgbg(pal.popup_fg, bg)
            },
            r.right(),
        );
        if editing {
            *cursor = Some(Position::new(end_x.min(r.right().saturating_sub(1)), y));
        }
        if h > 1 {
            let sub = if !field.enum_values.is_empty() {
                format!("one of: {}", field.enum_values.join(" | "))
            } else {
                field.description.clone()
            };
            line(buf, r, y + 1, 4, &sub, fgbg(pal.popup_dim, bg));
        }
        y += h;
        if y >= r.bottom() {
            break;
        }
    }
    y
}

fn render_result(buf: &mut Buffer, r: Rect, state: &UtilityState, pal: &Palette) {
    if r.height == 0 {
        return;
    }
    separator(buf, r, r.y, pal);
    let title = if state.result_title.is_empty() {
        "Result".to_string()
    } else {
        state.result_title.clone()
    };
    line(buf, r, r.y + 1, 2, &title, bold(fgbg(pal.accent, pal.popup_bg)));
    let body = Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(2));
    if state.result_text.is_empty() {
        wrapped(
            buf,
            body,
            body.y,
            2,
            "Nothing run yet. Pick a tool, fill its arguments (e), then Ctrl+R. \
             b runs the saved tests as a batch; y copies the result.",
            fgbg(pal.popup_dim, pal.popup_bg),
            4,
        );
        return;
    }
    // Pretty-print compact JSON; already-pretty text renders as-is
    // (and skips a re-parse every frame).
    let trimmed = state.result_text.trim_start();
    let pretty;
    let text: &str = if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && state.result_text.lines().count() <= 1
    {
        pretty = pretty_json(&state.result_text);
        &pretty
    } else {
        &state.result_text
    };
    let lines: Vec<&str> = text.lines().collect();
    let scroll = state.result_scroll.min(lines.len().saturating_sub(1));
    let mut y = body.y;
    for l in lines.iter().skip(scroll) {
        if y >= body.bottom() {
            break;
        }
        line(buf, body, y, 2, l, fgbg(pal.popup_fg, pal.popup_bg));
        y += 1;
    }
    if lines.len() > body.height as usize {
        let pos = format!("{}/{}", scroll + 1, lines.len());
        put(
            buf,
            r.right().saturating_sub(width(&pos) + 1),
            r.y + 1,
            &pos,
            fgbg(pal.popup_dim, pal.popup_bg),
            r.right(),
        );
    }
}
