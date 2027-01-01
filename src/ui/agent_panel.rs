//! The AI agent panel: conversation, tool activity with inline diffs, plans,
//! permission prompts and a prompt box. Docked on the right on wide screens,
//! a full-screen sheet on phones.

use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::util::{bold, ellipsize, fgbg, fill, put, width, wrap_text};
use crate::agent::{Entry, PlanStatus, State, ToolCard, ToolStatus};
use crate::app::{AgentSelection, AgentTarget, App, Focus, is_free_model};
use crate::theme::{Palette, mix};

mod text;
use text::*;
mod icons;
use icons::*;
mod highlight;
use highlight::*;
mod markdown;
use markdown::*;
mod spans;
use spans::*;
mod entry_rows;
use entry_rows::*;
mod rows;
use rows::*;
#[cfg(test)]
mod tests;

pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, pal: &Palette) -> Option<Position> {
    let compact = app.compact;
    let panel_bg = pal.sidebar_bg;
    fill(buf, area, panel_bg);
    app.layout.agent_panel = area;
    let mut x0 = area.x;
    if !compact {
        for y in area.top()..area.bottom() {
            put(
                buf,
                area.x,
                y,
                "│",
                fgbg(pal.border, panel_bg),
                area.right(),
            );
        }
        x0 += 1;
    }
    let inner = Rect::new(x0, area.y, area.right().saturating_sub(x0), area.height);
    if inner.width < 12 || inner.height < 6 {
        return None;
    }

    // Header: agent, model (tap to change), new chat, close.
    let head_bg = mix(panel_bg, pal.titlebar_bg, 0.6);
    let head = Rect::new(inner.x, inner.y, inner.width, 1);
    fill(buf, head, head_bg);
    let mut x = put(
        buf,
        inner.x + 1,
        inner.y,
        "✦ ",
        bold(fgbg(pal.logo[0], head_bg)),
        head.right(),
    );
    let agent_name = app.agent.name();
    let nx = x;
    x = put(
        buf,
        x,
        inner.y,
        &ellipsize(&agent_name, 14),
        bold(fgbg(pal.fg, head_bg)),
        head.right(),
    );
    if app.agent.available.len() > 1 {
        app.layout
            .agent_targets
            .push((Rect::new(nx, inner.y, x - nx, 1), AgentTarget::PickAgent));
    }
    // Header right side: settings · full transcript copy · local diagnostics ·
    // new chat · expand/restore · close. Button widths come from the labels.
    let diagnostics_in_header = inner.width >= 64;
    let right = if diagnostics_in_header {
        " ⚙  📋  🔍  + New  ⤢  ✕ "
    } else {
        " ⚙  📋  + New  ⤢  ✕ "
    };
    let rx = head.right().saturating_sub(width(right));
    if let Some(label) = app.agent.model_label() {
        // Shorten a provider-qualified model label for compact panels.
        let label = label.rsplit('/').next().unwrap_or(&label).to_string();
        let free = app.agent.model.as_deref().is_some_and(is_free_model);
        let room = rx.saturating_sub(x + 3) as usize;
        if room >= 6 {
            let chip = format!(
                " {} ▾",
                ellipsize(&label, room.saturating_sub(if free { 8 } else { 3 }))
            );
            let mx = x + 1;
            x = put(buf, mx, inner.y, &chip, fgbg(pal.popup_dim, head_bg), rx);
            if free && x + 6 < rx {
                x = put(
                    buf,
                    x + 1,
                    inner.y,
                    " free ",
                    bold(fgbg(pal.accent_fg, pal.success)),
                    rx,
                );
            }
            app.layout
                .agent_targets
                .push((Rect::new(mx, inner.y, x - mx, 1), AgentTarget::Model));
        }
    }
    put(buf, rx, inner.y, " ⚙ ", fgbg(pal.fg, head_bg), head.right());
    app.layout.agent_targets.push((
        Rect::new(rx, inner.y, width(" ⚙ "), 1),
        AgentTarget::Settings,
    ));
    let rx = rx + width(" ⚙ ");
    put(
        buf,
        rx,
        inner.y,
        " 📋 ",
        fgbg(pal.fg, head_bg),
        head.right(),
    );
    app.layout.agent_targets.push((
        Rect::new(rx, inner.y, width(" 📋 "), 1),
        AgentTarget::CopyAll,
    ));
    let rx = rx + width(" 📋 ");
    let rx = if diagnostics_in_header {
        put(
            buf,
            rx,
            inner.y,
            " 🔍 ",
            fgbg(pal.fg, head_bg),
            head.right(),
        );
        app.layout.agent_targets.push((
            Rect::new(rx, inner.y, width(" 🔍 "), 1),
            AgentTarget::Diagnostics,
        ));
        rx + width(" 🔍 ")
    } else {
        rx
    };
    put(
        buf,
        rx,
        inner.y,
        " + New ",
        fgbg(pal.fg, head_bg),
        head.right(),
    );
    app.layout.agent_targets.push((
        Rect::new(rx, inner.y, width(" + New "), 1),
        AgentTarget::NewChat,
    ));
    let rx = rx + width(" + New ");
    let expand_glyph = if app.agent_expanded { "⤡" } else { "⤢" };
    let expand_label = format!(" {expand_glyph} ");
    put(
        buf,
        rx,
        inner.y,
        &expand_label,
        fgbg(pal.fg, head_bg),
        head.right(),
    );
    app.layout.agent_targets.push((
        Rect::new(rx, inner.y, width(&expand_label), 1),
        AgentTarget::Expand,
    ));
    let rx = rx + width(&expand_label);
    put(buf, rx, inner.y, " ✕ ", fgbg(pal.fg, head_bg), head.right());
    app.layout
        .agent_targets
        .push((Rect::new(rx, inner.y, width(" ✕ "), 1), AgentTarget::Close));

    // Input box (grows to 5 lines), with the attached-context chip above it.
    let text_w = inner.width.saturating_sub(7).max(1) as usize;
    let input = app.agent.input.clone();
    let lines: Vec<String> = if input.is_empty() {
        vec![String::new()]
    } else {
        input.split('\n').flat_map(|l| chunk(l, text_w)).collect()
    };
    let input_h = (lines.len() as u16).clamp(1, 5);
    let ctx = app.agent_context_label();
    let ctx_h = u16::from(ctx.is_some());
    let box_top = inner.bottom().saturating_sub(input_h + 1);
    let ctx_y = box_top.saturating_sub(ctx_h);
    let records: Vec<_> = app
        .automation
        .overwatch
        .records
        .iter()
        .filter(|r| r.turn == app.automation.overwatch.turn)
        .collect();
    let overwatch_h = u16::from(app.automation.overwatch.owned_turn || !records.is_empty());
    if overwatch_h > 0 {
        let live = records.iter().filter(|r| !r.status.terminal()).count();
        let waiting = records
            .iter()
            .filter(|r| {
                matches!(
                    r.status,
                    crate::supervision::Status::Queued
                        | crate::supervision::Status::WaitingChild
                        | crate::supervision::Status::WaitingPermission
                )
            })
            .count();
        let done = records
            .iter()
            .filter(|r| r.status == crate::supervision::Status::Completed)
            .count();
        let failed = records.len().saturating_sub(live + done);
        let remaining = app
            .automation
            .overwatch
            .root_deadline
            .map(|d| {
                format!(
                    " · {}s",
                    d.saturating_duration_since(std::time::Instant::now())
                        .as_secs()
                )
            })
            .unwrap_or_default();
        let label = format!(
            "Overwatch{remaining} · {live} workers · {waiting} wait · {done} done · {failed} stopped"
        );
        put(
            buf,
            inner.x + 1,
            inner.y + 1,
            &ellipsize(&label, inner.width.saturating_sub(2) as usize),
            fgbg(pal.accent, panel_bg),
            inner.right(),
        );
    }
    let body = Rect::new(
        inner.x,
        inner.y + 1 + overwatch_h,
        inner.width,
        ctx_y.saturating_sub(inner.y + 1 + overwatch_h),
    );

    // Transcript.
    let tw = body.width.saturating_sub(2) as usize;
    let rows = build_rows(app, tw, panel_bg);
    let h = body.height as usize;
    let max_scroll = rows.len().saturating_sub(h);
    app.agent.scroll = app.agent.scroll.min(max_scroll);
    let start = max_scroll - app.agent.scroll;
    app.layout.agent_body = body;
    app.layout.agent_rows_start = start;
    app.layout.agent_rows_total = rows.len();
    let selection = app.agent_selection;
    app.agent_selection_text = match selection {
        Some(s) if s.start != s.end => selection_text(&rows, s, tw),
        _ => String::new(),
    };
    // Full transcript plain text (copy-all): every non-empty text row, in
    // order, with trailing whitespace trimmed.
    app.agent_transcript_text = rows
        .iter()
        .map(|r| {
            r.spans
                .iter()
                .map(|(s, _)| s.as_str())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    for (k, row) in rows.iter().skip(start).take(h).enumerate() {
        let y = body.y + k as u16;
        let rx0 = body.x + 1;
        let full = Rect::new(body.x, y, body.width, 1);
        let bg = row.bg.unwrap_or(panel_bg);
        let sel_cols = selection.and_then(|s| selection_cols(s, start + k, tw as u16));
        if row.bg.is_some() {
            fill(buf, full, bg);
        }
        let mut cx = rx0;
        for (s, st) in &row.spans {
            let st = if st.bg.is_none() { st.bg(bg) } else { *st };
            cx = put(buf, cx, y, s, st, body.right().saturating_sub(1));
        }
        // Selection: repaint the selected cell backgrounds in place so the
        // glyphs and styles stay intact.
        if let Some((lo, hi)) = sel_cols {
            for x in (rx0 + lo)..(rx0 + hi) {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_bg(pal.selection);
                }
            }
        }
        if let Some(t) = &row.target {
            app.layout.agent_targets.push((full, t.clone()));
        }
        for (bx, bw, t) in &row.buttons {
            app.layout
                .agent_targets
                .push((Rect::new(rx0 + bx, y, *bw, 1), t.clone()));
        }
    }
    if app.agent.scroll > 0 && body.height > 0 {
        let label = format!(" ↓ {} more ", app.agent.scroll);
        let lw = width(&label);
        let sx = body.right().saturating_sub(lw + 1);
        let sy = body.bottom().saturating_sub(1);
        put(
            buf,
            sx,
            sy,
            &label,
            bold(fgbg(pal.accent_fg, pal.accent)),
            body.right(),
        );
    }

    if let Some(c) = ctx {
        put(
            buf,
            inner.x + 1,
            ctx_y,
            &ellipsize(&format!("@ {c}"), inner.width.saturating_sub(2) as usize),
            fgbg(pal.popup_dim, panel_bg),
            inner.right(),
        );
    }

    // Compute caret wrapped row/col before drawing the input slice so the
    // 5-line input viewport scrolls to keep the caret visible.
    let before: String = input.chars().take(app.agent.cursor).collect();
    let mut caret_row = 0usize;
    let mut caret_col = 0usize;
    for (k, part) in before.split('\n').enumerate() {
        let chunks = chunk(part, text_w);
        if k > 0 {
            caret_row += 1;
        }
        caret_row += chunks.len() - 1;
        caret_col = UnicodeWidthStr::width(chunks.last().map(String::as_str).unwrap_or(""));
    }
    let max_skip = lines.len().saturating_sub(input_h as usize);
    let skip = caret_row
        .saturating_sub((input_h as usize).saturating_sub(1))
        .min(max_skip);

    // Input.
    let ib = Rect::new(inner.x, box_top, inner.width, input_h + 1);
    let focused = app.focus == Focus::Agent;
    let border = if focused { pal.accent } else { pal.border };
    put(
        buf,
        ib.x,
        ib.y,
        &"─".repeat(ib.width as usize),
        fgbg(border, panel_bg),
        ib.right(),
    );
    let field = Rect::new(ib.x, ib.y + 1, ib.width, input_h);
    fill(buf, field, pal.input_bg);
    app.layout.agent_input = field;
    put(
        buf,
        field.x + 1,
        field.y,
        "›",
        bold(fgbg(pal.accent, pal.input_bg)),
        field.right(),
    );
    let working = app.agent.is_working() || app.automation.busy();
    let (btn, btn_bg, target) = if working {
        (" ■ ", pal.error, AgentTarget::Stop)
    } else {
        (
            " ➤ ",
            if input.trim().is_empty() {
                mix(pal.input_bg, pal.fg, 0.15)
            } else {
                pal.accent
            },
            AgentTarget::Send,
        )
    };
    let bx = field.right().saturating_sub(4);
    put(
        buf,
        bx,
        field.y,
        btn,
        bold(fgbg(pal.accent_fg, btn_bg)),
        field.right(),
    );
    app.layout
        .agent_targets
        .push((Rect::new(bx, field.y, 3, 1), target));
    let tx = field.x + 3;
    if input.is_empty() {
        let hint = if app.agent.pending_permission().is_some() {
            "Tap a button above, or press its number".to_string()
        } else {
            format!("Ask {agent_name} to change or explain code…")
        };
        put(
            buf,
            tx,
            field.y,
            &ellipsize(&hint, text_w),
            fgbg(pal.popup_dim, pal.input_bg).add_modifier(Modifier::ITALIC),
            bx,
        );
    } else {
        for (k, l) in lines.iter().skip(skip).take(input_h as usize).enumerate() {
            put(
                buf,
                tx,
                field.y + k as u16,
                l,
                fgbg(pal.fg, pal.input_bg),
                bx,
            );
        }
    }
    if !focused {
        return None;
    }
    let vis = caret_row.checked_sub(skip)?;
    Some(Position::new(
        (tx + caret_col as u16).min(bx.saturating_sub(1)),
        field.y + vis as u16,
    ))
}
