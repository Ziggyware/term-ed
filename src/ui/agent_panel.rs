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
use crate::app::{AgentSelection, AgentTarget, App, Focus, SceneControl, is_free_model};
use crate::theme::{Palette, mix};

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn spinner() -> &'static str {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    SPINNER[(ms / 90) as usize % SPINNER.len()]
}

/// Seconds since the Unix epoch: the animation clock for AV-81 faces
/// (same source the spinner uses, so stage and spinner agree).
fn tick_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// One rendered row of the transcript.
#[derive(Default, Clone)]
struct Row {
    spans: Vec<(String, Style)>,
    bg: Option<Color>,
    target: Option<AgentTarget>,
    /// Extra click targets inside the row: (x offset, width, target).
    buttons: Vec<(u16, u16, AgentTarget)>,
}

impl Row {
    fn text(s: impl Into<String>, st: Style) -> Self {
        Row {
            spans: vec![(s.into(), st)],
            ..Default::default()
        }
    }
    fn blank() -> Self {
        Row::default()
    }
}

/// The display columns `[lo, hi)` of a row inside the selection, in display
/// column units.
fn selection_cols(sel: AgentSelection, abs_row: usize, tw: u16) -> Option<(u16, u16)> {
    let (lo, hi) = sel.ordered();
    if lo.0 == hi.0 {
        if abs_row != lo.0 || lo.1 == hi.1 {
            return None;
        }
        Some((lo.1, hi.1))
    } else if abs_row == lo.0 {
        Some((lo.1.min(tw), tw))
    } else if abs_row == hi.0 {
        Some((0, hi.1.min(tw)))
    } else if abs_row > lo.0 && abs_row < hi.0 {
        Some((0, tw))
    } else {
        None
    }
}

/// Slice a row's plain text from display column `col_start` to `col_end`
/// (display columns, not characters or bytes).
fn slice_by_cols(text: &str, col_start: usize, col_end: usize) -> String {
    let mut out = String::new();
    let mut w = 0usize;
    for ch in text.chars() {
        if w >= col_end {
            break;
        }
        if w >= col_start {
            out.push(ch);
        }
        w += UnicodeWidthChar::width(ch).unwrap_or(0);
    }
    out
}

/// Plain text of the current transcript selection.
fn selection_text(rows: &[Row], sel: AgentSelection, tw: usize) -> String {
    let (lo, hi) = sel.ordered();
    let mut lines = Vec::new();
    for abs in lo.0..=hi.0 {
        let Some(row) = rows.get(abs) else { continue };
        let text: String = row.spans.iter().map(|(s, _)| s.as_str()).collect();
        let (c_start, c_end) = if abs == lo.0 && abs == hi.0 {
            (lo.1 as usize, hi.1 as usize)
        } else if abs == lo.0 {
            (lo.1 as usize, tw)
        } else if abs == hi.0 {
            (0, hi.1 as usize)
        } else {
            (0, tw)
        };
        lines.push(slice_by_cols(&text, c_start, c_end));
    }
    lines.join("\n")
}

/// Split styled segments into words and greedily wrap them to `w` columns.
fn wrap_styled(segs: &[(String, Style)], w: usize, indent: &str) -> Vec<Vec<(String, Style)>> {
    let w = w.max(4);
    let indent_w = UnicodeWidthStr::width(indent).min(w.saturating_sub(2));
    let start_indent = || -> (Vec<(String, Style)>, usize) {
        if indent_w > 0 {
            (vec![(indent.to_string(), Style::default())], indent_w)
        } else {
            (Vec::new(), 0)
        }
    };

    let mut tokens: Vec<(String, Style)> = Vec::new();
    for (s, st) in segs {
        let mut cur = String::new();
        for c in s.chars() {
            let c = if c == '\t' { ' ' } else { c };
            if c.is_control() {
                continue;
            }
            if c == ' ' {
                if !cur.is_empty() {
                    tokens.push((std::mem::take(&mut cur), *st));
                }
                tokens.push((" ".into(), *st));
            } else {
                cur.push(c);
            }
        }
        if !cur.is_empty() {
            tokens.push((cur, *st));
        }
    }

    let mut lines: Vec<Vec<(String, Style)>> = vec![Vec::new()];
    let mut used = 0usize;

    for (tok, st) in tokens {
        let tw = UnicodeWidthStr::width(tok.as_str());
        if tok == " " && (used == 0 || (lines.len() > 1 && used == indent_w)) {
            continue;
        }
        if used + tw > w && used > indent_w {
            let (next_line, next_used) = start_indent();
            lines.push(next_line);
            used = next_used;
            if tok == " " {
                continue;
            }
        }
        if used + tw > w {
            // Hard-break very long words (URLs, paths) while preserving indent.
            let mut chunk = String::new();
            let mut cw = 0;
            for c in tok.chars() {
                let ccw = c.width().unwrap_or(0);
                if used + cw + ccw > w && (used + cw > indent_w) {
                    if !chunk.is_empty() {
                        lines
                            .last_mut()
                            .unwrap()
                            .push((std::mem::take(&mut chunk), st));
                    }
                    let (next_line, next_used) = start_indent();
                    lines.push(next_line);
                    used = next_used;
                    cw = 0;
                }
                chunk.push(c);
                cw += ccw;
            }
            if !chunk.is_empty() {
                lines.last_mut().unwrap().push((chunk, st));
                used += cw;
            }
            continue;
        }
        lines.last_mut().unwrap().push((tok, st));
        used += tw;
    }
    lines
}

/// Hard-wrap a code line to `w` columns.
fn chunk(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut out = vec![String::new()];
    let mut used = 0;
    for c in s.chars() {
        let c = if c == '\t' { ' ' } else { c };
        if c.is_control() {
            continue;
        }
        let cw = c.width().unwrap_or(0);
        if used + cw > w && used > 0 {
            out.push(String::new());
            used = 0;
        }
        out.last_mut().unwrap().push(c);
        used += cw;
    }
    out
}

/// Inline markdown: `code`, **bold**, *italic*.
fn inline_md(line: &str, base: Style, code: Style) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    let mut in_bold = false;
    let mut in_italic = false;
    let mut chars = line.chars().peekable();
    let style = |c: bool, b: bool, i: bool| {
        if c {
            code
        } else {
            let mut st = base;
            if b {
                st = st.add_modifier(Modifier::BOLD);
            }
            if i {
                st = st.add_modifier(Modifier::ITALIC);
            }
            st
        }
    };
    while let Some(c) = chars.next() {
        let c = if c == '\t' { ' ' } else { c };
        if c.is_control() {
            continue;
        }
        if c == '`' {
            if !cur.is_empty() {
                out.push((std::mem::take(&mut cur), style(in_code, in_bold, in_italic)));
            }
            in_code = !in_code;
        } else if c == '*' && !in_code {
            if chars.peek() == Some(&'*') {
                chars.next();
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), style(in_code, in_bold, in_italic)));
                }
                in_bold = !in_bold;
            } else {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), style(in_code, in_bold, in_italic)));
                }
                in_italic = !in_italic;
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push((cur, style(in_code, in_bold, in_italic)));
    }
    out
}

fn parse_ordered_list(trimmed: &str) -> Option<(&str, &str)> {
    let dot = trimmed.find(". ")?;
    if dot == 0 || dot > 4 {
        return None;
    }
    let digits = &trimmed[..dot];
    if digits.bytes().all(|b| b.is_ascii_digit()) {
        Some((&trimmed[..dot + 2], &trimmed[dot + 2..]))
    } else {
        None
    }
}

fn markdown(text: &str, w: usize, pal: &Palette, panel_bg: Color, rows: &mut Vec<Row>) {
    let base = Style::default().fg(pal.fg);
    let dim = Style::default().fg(pal.popup_dim);
    let code_st = Style::default().fg(pal.match_fg);
    let code_bg = mix(panel_bg, Color::Black, 0.35);
    let mut in_fence = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            for c in chunk(line, w.saturating_sub(1)) {
                rows.push(Row {
                    spans: vec![(format!(" {c}"), Style::default().fg(pal.fg))],
                    bg: Some(code_bg),
                    ..Default::default()
                });
            }
            continue;
        }
        if line.is_empty() {
            rows.push(Row::blank());
            continue;
        }
        let trimmed = line.trim_start();
        if (trimmed.starts_with("---") || trimmed.starts_with("***"))
            && trimmed.chars().all(|c| c == '-' || c == '*' || c == ' ')
        {
            rows.push(Row::text(
                "─".repeat(w.min(48)),
                Style::default().fg(pal.border),
            ));
            continue;
        }
        let (prefix, body, st, indent) = if let Some(h) = trimmed.strip_prefix('#') {
            (
                String::new(),
                h.trim_start_matches('#').trim(),
                bold(Style::default().fg(pal.accent)),
                "",
            )
        } else if let Some(b) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            ("• ".to_string(), b, base, "  ")
        } else if let Some((num, rest)) = parse_ordered_list(trimmed) {
            (num.to_string(), rest, base, "   ")
        } else if let Some(q) = trimmed.strip_prefix("> ").or_else(|| trimmed.strip_prefix('>')) {
            ("▎ ".to_string(), q.trim_start(), dim.add_modifier(Modifier::ITALIC), "  ")
        } else {
            (String::new(), line, base, "")
        };
        let mut segs = Vec::new();
        if !prefix.is_empty() {
            segs.push((prefix, Style::default().fg(pal.accent)));
        }
        segs.extend(inline_md(body, st, code_st));
        for l in wrap_styled(&segs, w, indent) {
            rows.push(Row {
                spans: l,
                ..Default::default()
            });
        }
    }
}

fn tool_icon(kind: &str) -> &'static str {
    match kind {
        "read" => "◇",
        "edit" => "✎",
        "delete" => "✗",
        "move" => "⇄",
        "search" => "⌕",
        "execute" => "▶",
        "think" => "∴",
        "fetch" => "⇣",
        _ => "•",
    }
}

fn verb(kind: &str) -> &'static str {
    match kind {
        "read" => "Read",
        "edit" => "Edit",
        "delete" => "Delete",
        "move" => "Move",
        "search" => "Search",
        "execute" => "Run",
        "fetch" => "Fetch",
        "think" => "Think",
        _ => "Tool",
    }
}

/// Changed lines of a diff snippet: returns up to `limit` changed lines and the total changed count.
fn diff_lines(old: Option<&str>, new: &str, limit: usize) -> (Vec<(char, String)>, usize) {
    let old = old.unwrap_or("");
    let d = similar::TextDiff::configure()
        .timeout(Duration::from_millis(20))
        .diff_lines(old, new);
    let mut out = Vec::with_capacity(limit.min(16));
    let mut total = 0usize;
    for change in d.iter_all_changes() {
        let sign = match change.tag() {
            similar::ChangeTag::Delete => '-',
            similar::ChangeTag::Insert => '+',
            similar::ChangeTag::Equal => continue,
        };
        total += 1;
        if out.len() < limit {
            out.push((
                sign,
                change
                    .value()
                    .trim_end_matches(['\n', '\r'])
                    .to_string(),
            ));
        }
    }
    (out, total)
}

/// Everything one entry's rendered rows depend on, hashed: the entry's
/// own content (including the fields that mutate while streaming — tool
/// status/text/diffs, a permission card's chosen option), its positional
/// context (previous entry kind for Agent spacing, live-tail status for
/// Thought, its index for Permission buttons), and the spinner frame for
/// running tools so the animation still advances. Any change rebuilds
/// that entry and everything after it; an unchanged prefix is reused
/// verbatim, so rows can never go stale.
fn entry_fingerprint(app: &App, i: usize, working: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let a = &app.agent;
    let e = &a.entries[i];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match e {
        Entry::User(t) => {
            0u8.hash(&mut hasher);
            t.hash(&mut hasher);
        }
        Entry::Agent(t) => {
            1u8.hash(&mut hasher);
            t.hash(&mut hasher);
            (i > 0 && matches!(a.entries[i - 1], Entry::User(_))).hash(&mut hasher);
        }
        Entry::Thought(t) => {
            2u8.hash(&mut hasher);
            t.hash(&mut hasher);
            (i + 1 == a.entries.len() && working).hash(&mut hasher);
        }
        Entry::Tool(t) => {
            3u8.hash(&mut hasher);
            t.title.hash(&mut hasher);
            t.kind.hash(&mut hasher);
            std::mem::discriminant(&t.status).hash(&mut hasher);
            t.text.hash(&mut hasher);
            for (p, l) in &t.locations {
                p.hash(&mut hasher);
                l.hash(&mut hasher);
            }
            for d in &t.diffs {
                d.path.hash(&mut hasher);
                d.old.hash(&mut hasher);
                d.new.hash(&mut hasher);
            }
            if matches!(t.status, ToolStatus::Pending | ToolStatus::Running) {
                spinner().hash(&mut hasher);
            }
        }
        Entry::Plan(items) => {
            4u8.hash(&mut hasher);
            for (c, s) in items {
                c.hash(&mut hasher);
                std::mem::discriminant(s).hash(&mut hasher);
            }
        }
        Entry::Permission(p) => {
            5u8.hash(&mut hasher);
            p.title.hash(&mut hasher);
            for o in &p.options {
                o.hash(&mut hasher);
            }
            p.chosen.hash(&mut hasher);
            i.hash(&mut hasher);
        }
        Entry::Notice { text, error } => {
            6u8.hash(&mut hasher);
            text.hash(&mut hasher);
            error.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// The frame-level inputs to every entry's rows: text width, the palette
/// colors the entry rendering uses, and the explorer root (tool titles
/// are relativized against it).
fn entry_rows_key(app: &App, w: usize, panel_bg: Color) -> u64 {
    use std::hash::{Hash, Hasher};
    let pal = &app.theme.palette;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    w.hash(&mut hasher);
    format!("{:?}", panel_bg).hash(&mut hasher);
    for c in [
        pal.popup_dim,
        pal.accent,
        pal.tab_active_fg,
        pal.fg,
        pal.success,
        pal.error,
        pal.warning,
        pal.diff_added,
        pal.diff_deleted,
        pal.accent_fg,
        pal.border,
        pal.match_fg,
        pal.logo[0],
    ] {
        format!("{:?}", c).hash(&mut hasher);
    }
    app.explorer.root.hash(&mut hasher);
    // AV-82 restyles entry rows (paper sheets/slips): toggling it
    // must rebuild every cached segment. AV-83 repaints sheet
    // headers the same way.
    app.preferences.avant.allows("AV-82").hash(&mut hasher);
    app.preferences.avant.allows("AV-83").hash(&mut hasher);
    hasher.finish()
}

/// Per-entry row segments from the previous frame, with the fingerprint
/// each segment was built from.
struct EntryRowsCache {
    key: u64,
    segments: Vec<(u64, Vec<Row>)>,
}

thread_local! {
    static ENTRY_ROWS_CACHE: std::cell::RefCell<Option<EntryRowsCache>> =
        const { std::cell::RefCell::new(None) };
}

/// The transcript's entry rows, reusing the previous frame's segments for
/// every entry whose fingerprint still matches and rebuilding only from
/// the first changed entry onward (while streaming, that is just the
/// tail). The header and trailer rows build_rows adds around the entries
/// are NOT cached — they carry the live working/elapsed state.
fn cached_entry_rows(app: &App, w: usize, panel_bg: Color, working: bool, dim: Style) -> Vec<Row> {
    let a = &app.agent;
    let key = entry_rows_key(app, w, panel_bg);
    ENTRY_ROWS_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        let cache = slot.get_or_insert_with(|| EntryRowsCache {
            key,
            segments: Vec::new(),
        });
        if cache.key != key {
            cache.key = key;
            cache.segments.clear();
        }
        cache.segments.truncate(a.entries.len());
        let mut valid = 0;
        while valid < a.entries.len()
            && cache
                .segments
                .get(valid)
                .is_some_and(|(f, _)| *f == entry_fingerprint(app, valid, working))
        {
            valid += 1;
        }
        cache.segments.truncate(valid);
        let last = a.entries.len().saturating_sub(1);
        for i in valid..a.entries.len() {
            let fp = entry_fingerprint(app, i, working);
            let seg = entry_rows(app, i, &a.entries[i], w, panel_bg, working, last, dim);
            cache.segments.push((fp, seg));
        }
        cache
            .segments
            .iter()
            .flat_map(|(_, seg)| seg.iter().cloned())
            .collect()
    })
}

/// Rows for one transcript entry. Extracted from build_rows so the
/// per-entry results can be cached (see cached_entry_rows): everything
/// an entry's rows depend on arrives as a parameter or through `app`.
#[allow(clippy::too_many_arguments)]
fn entry_rows(
    app: &App,
    i: usize,
    e: &Entry,
    w: usize,
    panel_bg: Color,
    working: bool,
    last: usize,
    dim: Style,
) -> Vec<Row> {
    let pal = &app.theme.palette;
    let a = &app.agent;
    // AV-82 Paper Post Couriers: paper-slip messages and ruled
    // sheet diffs (see crate::avant::paper_post).
    let paper_post = app.preferences.avant.allows("AV-82");
    // AV-83 Ultra Luxe Demoscene: plasma-painted sheet headers.
    let luxe = app.preferences.avant.allows("AV-83");
    let mut rows: Vec<Row> = Vec::new();
    match e {
        Entry::User(t) => {
            rows.push(Row::blank());
            let tint = mix(panel_bg, pal.accent, 0.12);
            // AV-82: the user's message enters as a paper slip —
            // an envelope glyph heads only the slip's first row.
            let mut slip_open = paper_post;
            for line in t.lines() {
                for l in wrap_text(line, w.saturating_sub(2)) {
                    let mut spans = Vec::with_capacity(3);
                    if slip_open {
                        spans.push((
                            "✉ ".into(),
                            bold(Style::default().fg(pal.accent)),
                        ));
                        slip_open = false;
                    }
                    spans.push(("▍ ".into(), Style::default().fg(pal.accent)));
                    spans.push((l, bold(Style::default().fg(pal.tab_active_fg))));
                    rows.push(Row {
                        spans,
                        bg: Some(tint),
                        ..Default::default()
                    });
                }
            }
            rows.push(Row::blank());
        }
        Entry::Agent(t) => {
            // Models often emit bare newlines around tool calls: skip those.
            let t = t.trim_matches('\n');
            if t.trim().is_empty() {
                return rows;
            }
            if i > 0 && !matches!(a.entries[i - 1], Entry::User(_)) {
                rows.push(Row::blank());
            }
            markdown(t, w, pal, panel_bg, &mut rows)
        }
        Entry::Thought(t) => {
            let st = Style::default()
                .fg(pal.popup_dim)
                .add_modifier(Modifier::ITALIC);
            let text = t.trim();
            if text.is_empty() {
                return rows;
            }
            if i == last && working {
                for l in wrap_text(&format!("∴ {text}"), w)
                    .into_iter()
                    .rev()
                    .take(3)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    rows.push(Row::text(l, st));
                }
            } else {
                let first = text.lines().next().unwrap_or("");
                rows.push(Row::text(ellipsize(&format!("∴ {first}"), w), st));
            }
        }
        Entry::Tool(t) => {
            let (mark, mark_st) = match t.status {
                ToolStatus::Pending | ToolStatus::Running => {
                    (spinner(), Style::default().fg(pal.accent))
                }
                ToolStatus::Done => ("✓", Style::default().fg(pal.success)),
                ToolStatus::Failed => ("✗", Style::default().fg(pal.error)),
            };
            let loc = t.locations.first().cloned();
            // Agents often use a raw path as the title: show "Edit src/x.rs"
            // relative to the project instead.
            let title = match (&loc, t.title.is_empty() || t.title.contains('/')) {
                (Some((p, _)), true) => {
                    let rel = p
                        .strip_prefix(&app.explorer.root)
                        .unwrap_or(p)
                        .display()
                        .to_string();
                    format!("{} {rel}", verb(&t.kind))
                }
                _ if t.title.is_empty() => verb(&t.kind).to_string(),
                _ => t.title.clone(),
            };
            let title = ellipsize(
                &format!("{} {title}", tool_icon(&t.kind)),
                w.saturating_sub(3),
            );
            rows.push(Row {
                spans: vec![
                    (format!("{mark} "), mark_st),
                    (title, Style::default().fg(pal.fg)),
                ],
                target: loc.map(|(p, l)| AgentTarget::OpenFile(p, l)),
                ..Default::default()
            });
            for d in &t.diffs {
                let shown = 12;
                let (lines, total_changed) = diff_lines(d.old.as_deref(), &d.new, shown);
                let target = Some(AgentTarget::OpenFile(d.path.clone(), None));
                // AV-82: the edit is filed on a ruled sheet —
                // punched header, red margin rule, alternating
                // ruled rows, stamped footer. Off: classic tinted rows.
                let rel = if paper_post {
                    d.path
                        .strip_prefix(&app.explorer.root)
                        .unwrap_or(&d.path)
                        .display()
                        .to_string()
                } else {
                    String::new()
                };
                if paper_post {
                    let header = crate::avant::paper_post::sheet_header(&rel, w);
                    // AV-83: plasma-painted header. Static phase
                    // (seeded by path) keeps cached entry rows stable.
                    let spans = if luxe {
                        let phase =
                            rel.bytes().fold(0.0f64, |a, b| a + f64::from(b) * 0.37);
                        luxe_spans(&header, phase, 0.0, 1.0)
                    } else {
                        vec![(header, Style::default().fg(pal.accent))]
                    };
                    rows.push(Row {
                        spans,
                        target: target.clone(),
                        ..Default::default()
                    });
                }
                let mut added = 0usize;
                let mut removed = 0usize;
                for (li, (sign, text)) in lines.iter().enumerate() {
                    if *sign == '-' {
                        removed += 1;
                    } else {
                        added += 1;
                    }
                    let sign_color = if *sign == '-' {
                        pal.diff_deleted
                    } else {
                        pal.diff_added
                    };
                    let (bg, fgc) = if *sign == '-' {
                        (
                            mix(panel_bg, pal.diff_deleted, 0.28),
                            mix(pal.fg, pal.diff_deleted, 0.3),
                        )
                    } else {
                        (mix(panel_bg, pal.diff_added, 0.28), pal.fg)
                    };
                    let avail = w.saturating_sub(if paper_post { 7 } else { 4 });
                    for (k, c) in chunk(text, avail).into_iter().enumerate() {
                        if paper_post {
                            let ruled = if li % 2 == 0 {
                                mix(panel_bg, pal.fg, 0.10)
                            } else {
                                mix(panel_bg, pal.fg, 0.045)
                            };
                            let spans = if k == 0 {
                                vec![
                                    (
                                        format!("{:>2} ", li + 1),
                                        Style::default().fg(pal.popup_dim),
                                    ),
                                    (
                                        crate::avant::paper_post::MARGIN_GLYPH.to_string(),
                                        Style::default().fg(pal.error),
                                    ),
                                    (
                                        format!(" {sign} "),
                                        bold(Style::default().fg(if *sign == '-' {
                                            pal.error
                                        } else {
                                            pal.success
                                        })),
                                    ),
                                    (c, Style::default().fg(mix(pal.fg, sign_color, 0.3))),
                                ]
                            } else {
                                vec![
                                    ("   ".into(), Style::default()),
                                    (
                                        crate::avant::paper_post::MARGIN_GLYPH.to_string(),
                                        Style::default().fg(pal.popup_dim),
                                    ),
                                    ("   ".into(), Style::default()),
                                    (c, Style::default().fg(mix(pal.fg, sign_color, 0.3))),
                                ]
                            };
                            rows.push(Row {
                                spans,
                                bg: Some(ruled),
                                target: target.clone(),
                                ..Default::default()
                            });
                        } else {
                            let s = if k == 0 {
                                format!("  {sign} {c}")
                            } else {
                                format!("    {c}")
                            };
                            rows.push(Row {
                                spans: vec![(s, Style::default().fg(fgc))],
                                bg: Some(bg),
                                target: target.clone(),
                                ..Default::default()
                            });
                        }
                    }
                }
                if paper_post {
                    rows.push(Row {
                        spans: vec![(
                            format!(
                                "{} · {}",
                                crate::avant::paper_post::sheet_footer(added, removed),
                                crate::avant::paper_post::sheet_stamp(&rel)
                            ),
                            Style::default()
                                .fg(pal.popup_dim)
                                .add_modifier(Modifier::ITALIC),
                        )],
                        target: target.clone(),
                        ..Default::default()
                    });
                }
                if total_changed > shown {
                    rows.push(Row::text(
                        format!("    … {} more changed lines", total_changed - shown),
                        dim,
                    ));
                }
            }
            if t.diffs.is_empty()
                && (!matches!(t.kind.as_str(), "read" | "edit")
                    || t.status == ToolStatus::Failed)
                && let Some(text) = &t.text
            {
                let line_st = if t.status == ToolStatus::Failed {
                    Style::default().fg(pal.error)
                } else {
                    dim
                };
                let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                for l in all.iter().take(4) {
                    rows.push(Row::text(ellipsize(&format!("  │ {l}"), w), line_st));
                }
                if all.len() > 4 {
                    rows.push(Row::text(
                        format!("  │ … {} more lines", all.len() - 4),
                        dim,
                    ));
                }
            }
        }
        Entry::Plan(items) => {
            rows.push(Row::text("Plan", bold(dim)));
            for (c, s) in items {
                let (m, st) = match s {
                    PlanStatus::Pending => ("○", Style::default().fg(pal.fg)),
                    PlanStatus::Running => ("◐", Style::default().fg(pal.accent)),
                    PlanStatus::Done => ("✓", Style::default().fg(pal.popup_dim)),
                };
                for (k, l) in wrap_text(c, w.saturating_sub(2)).into_iter().enumerate() {
                    let p = if k == 0 { format!("{m} ") } else { "  ".into() };
                    rows.push(Row {
                        spans: vec![(p, Style::default().fg(pal.accent)), (l, st)],
                        ..Default::default()
                    });
                }
            }
        }
        Entry::Permission(p) => {
            rows.push(Row::blank());
            let warn_bg = mix(panel_bg, pal.warning, 0.15);
            for l in wrap_text(&format!("⚠ Allow: {}?", p.title), w) {
                rows.push(Row {
                    spans: vec![(l, bold(Style::default().fg(pal.warning)))],
                    bg: Some(warn_bg),
                    ..Default::default()
                });
            }
            match &p.chosen {
                Some(c) => rows.push(Row::text(format!("  → {c}"), dim)),
                None => {
                    // Buttons, wrapped onto as many rows as needed.
                    let mut row = Row {
                        bg: Some(warn_bg),
                        ..Default::default()
                    };
                    let mut x = 0u16;
                    for (n, (id, label, kind)) in p.options.iter().enumerate() {
                        let text = ellipsize(&format!(" {} {label} ", n + 1), w);
                        let tw = width(&text);
                        if x + tw > w as u16 && x > 0 {
                            rows.push(std::mem::take(&mut row));
                            row.bg = Some(warn_bg);
                            x = 0;
                        }
                        let bg = if kind.starts_with("allow") {
                            mix(warn_bg, pal.success, 0.55)
                        } else {
                            mix(warn_bg, pal.error, 0.45)
                        };
                        row.spans.push((text, bold(fgbg(Color::White, bg))));
                        row.spans.push((" ".into(), Style::default()));
                        row.buttons
                            .push((x, tw, AgentTarget::Permission(i, id.clone())));
                        x += tw + 1;
                    }
                    rows.push(row);
                }
            }
            rows.push(Row::blank());
        }
        Entry::Notice { text, error } => {
            let st = if *error {
                Style::default().fg(pal.error)
            } else {
                dim
            };
            for l in wrap_text(&format!("! {text}"), w) {
                rows.push(Row::text(l, st));
            }
        }
    }
    rows
}


/// AV-81: is this tool card a delegated sub-agent at work?
fn is_delegate_card(t: &ToolCard) -> bool {
    t.title.to_ascii_lowercase().contains("delegate")
}

fn sub_label(t: &ToolCard) -> String {
    let title = t.title.trim();
    if title.is_empty() || title.eq_ignore_ascii_case("delegate_task") {
        "helper".to_string()
    } else {
        title.to_string()
    }
}

/// AV-81: derive the troupe snapshot from the transcript tail —
/// streaming state, the latest tool, plan progress, permission and
/// notice state, and every delegate card still on stage.
/// AV-81 health signals from overwatch records: terminal outcomes
/// counted; nearest active deadline fraction (0 = expired).
/// `agent: None` aggregates all records (lead deadline pressure);
/// `Some(name)` filters to one worker's records.
fn overwatch_health(
    records: &std::collections::VecDeque<crate::supervision::Record>,
    agent: Option<&str>,
) -> (u64, u64, Option<f64>) {
    use crate::supervision::Status as TaskStatus;
    let now = std::time::Instant::now();
    let mut successes = 0u64;
    let mut failures = 0u64;
    let mut frac: Option<f64> = None;
    for r in records {
        if agent.is_some_and(|n| r.agent != n) {
            continue;
        }
        match r.status {
            TaskStatus::Completed => successes += 1,
            TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::Cancelled => {
                failures += 1
            }
            _ => {}
        }
        if matches!(
            r.status,
            TaskStatus::Queued
                | TaskStatus::Running
                | TaskStatus::WaitingChild
                | TaskStatus::WaitingPermission
                | TaskStatus::Stalled
                | TaskStatus::Orphaned
        ) {
            let total = r.deadline.saturating_duration_since(r.started).as_secs_f64();
            if total > 0.0 {
                let f = (r.deadline.saturating_duration_since(now).as_secs_f64() / total)
                    .clamp(0.0, 1.0);
                frac = Some(frac.map_or(f, |b| b.min(f)));
            }
        }
    }
    (successes, failures, frac)
}

fn stage_snapshot(app: &App) -> crate::avant::faces::StageSnapshot {
    use crate::avant::faces::{HealthInputs, StageSnapshot, SubSnap, ToolSnap, ToolSnapState};
    let a = &app.agent;
    let working = a.is_working();
    let last_idx = a.entries.len().saturating_sub(1);
    let mut snap = StageSnapshot {
        working,
        failed: matches!(a.state, State::Failed(_)),
        awaiting_permission: a.pending_permission().is_some(),
        // System status events drive the lead's face too: the live
        // status line ("starting local server…", "still waiting for
        // first token…") classified into a held mood.
        system: crate::avant::faces::system_mood_for(
            matches!(a.state, State::Starting),
            a.status_text.as_deref().unwrap_or(""),
        ),
        ..StageSnapshot::default()
    };
    // Lead health outcomes: every finished command set counts.
    let mut lead_successes = 0u64;
    let mut lead_failures = 0u64;
    for (idx, entry) in a.entries.iter().enumerate() {
        match entry {
            Entry::Thought(t)
                if working && idx == last_idx && !t.trim().is_empty() =>
            {
                snap.thought_streaming = true;
            }
            Entry::Agent(t)
                if working && idx == last_idx && !t.trim().is_empty() =>
            {
                snap.message_streaming = true;
            }
            Entry::Tool(t) => {
                let state = match t.status {
                    ToolStatus::Pending => ToolSnapState::Pending,
                    ToolStatus::Running => ToolSnapState::Running,
                    ToolStatus::Done => ToolSnapState::Done,
                    ToolStatus::Failed => ToolSnapState::Failed,
                };
                if is_delegate_card(t) {
                    let name = sub_label(t);
                    let (mut succ, mut fail, frac) = overwatch_health(
                        &app.automation.overwatch.records,
                        Some(&name),
                    );
                    if succ + fail == 0 {
                        // No matching overwatch history: the card's
                        // own outcome is the only signal.
                        match state {
                            ToolSnapState::Done => succ = 1,
                            ToolSnapState::Failed => fail = 1,
                            _ => {}
                        }
                    }
                    snap.subagents.push(SubSnap {
                        id: t.id.clone(),
                        name,
                        state,
                        health: HealthInputs {
                            successes: succ,
                            failures: fail,
                            deadline_frac: frac,
                        },
                    });
                } else {
                    match t.status {
                        ToolStatus::Done => lead_successes += 1,
                        ToolStatus::Failed => lead_failures += 1,
                        _ => {}
                    }
                    snap.tool = Some(ToolSnap {
                        id: t.id.clone(),
                        kind: t.kind.clone(),
                        state,
                    });
                }
            }
            Entry::Plan(items) => {
                let done = items.iter().filter(|(_, s)| *s == PlanStatus::Done).count();
                let running = items.iter().position(|(_, s)| *s == PlanStatus::Running);
                snap.plan = Some((done, items.len(), running));
            }
            Entry::Notice { error, .. } => {
                snap.notice = Some((idx as u64 + 1, *error));
            }
            _ => {}
        }
    }
    // Lead deadline pressure: nearest active overwatch budget.
    let (_, _, lead_frac) = overwatch_health(&app.automation.overwatch.records, None);
    snap.lead_health = HealthInputs {
        successes: lead_successes,
        failures: lead_failures,
        deadline_frac: lead_frac,
    };
    // Keep the cast bounded: only the most recent delegations.
    if snap.subagents.len() > 6 {
        let drop = snap.subagents.len() - 6;
        snap.subagents.drain(..drop);
    }
    snap
}

/// AV-83: per-character plasma-gradient spans over `text`.
fn luxe_spans(text: &str, tick: f64, y: f64, dim: f64) -> Vec<(String, Style)> {
    text.chars()
        .enumerate()
        .map(|(x, c)| {
            let (r, g, b) = crate::avant::demoscene::dim_rgb(
                crate::avant::demoscene::plasma_color(x as f64, y, tick),
                dim,
            );
            (c.to_string(), Style::default().fg(Color::Rgb(r, g, b)))
        })
        .collect()
}

/// AV-83: per-character chrome-sheen spans over `text`.
fn chrome_spans(text: &str, tick: f64) -> Vec<(String, Style)> {
    text.chars()
        .enumerate()
        .map(|(x, c)| {
            let (r, g, b) = crate::avant::demoscene::chrome_color(tick, x);
            (c.to_string(), Style::default().fg(Color::Rgb(r, g, b)))
        })
        .collect()
}

/// Health band → panel colour: green healthy, amber degraded,
/// red failing. Applied to the health suffix span so it stays
/// visible even under the AV-83 luxe plasma layer.
fn health_band_style(band: crate::avant::faces::HealthBand, pal: &Palette) -> Style {
    match band {
        crate::avant::faces::HealthBand::Healthy => Style::default().fg(pal.success),
        crate::avant::faces::HealthBand::Degraded => Style::default().fg(pal.warning),
        crate::avant::faces::HealthBand::Failing => Style::default().fg(pal.error),
    }
}

/// Split a frame cue into (cue without health, ` · ♥.. %` marker)
/// when the health suffix is present at the end, so the panel can
/// colour just the suffix by band. No signal → `(cue, None)`.
fn split_health_cue(frame: &crate::avant::faces::Frame) -> (String, Option<String>) {
    let marker = format!(" · {}", frame.health.suffix());
    match frame.cue.strip_suffix(&marker) {
        Some(base) => (base.to_string(), Some(marker)),
        None => (frame.cue.clone(), None),
    }
}

/// AV-81: render one stage (lead + sub-agent frames) as panel rows.
/// AV-83 (`luxe`): a scrolling copper-bar header stamped with the
/// scene title, chrome faces, plasma cues, and a starfield trailing
/// the lead — the demo-scene luxe view of the system.
fn stage_rows(
    stage: &crate::avant::faces::Stage,
    w: usize,
    pal: &Palette,
    tick: f64,
    luxe: bool,
    plan: Option<(usize, usize, Option<usize>)>,
    activity: f64,
) -> Vec<Row> {
    use crate::avant::faces::Role;
    let mut rows = Vec::new();
    if luxe && w >= 16 {
        let title: Vec<char> = crate::avant::demoscene::LUXE_TITLE.chars().collect();
        let start = w.saturating_sub(title.len()) / 2;
        let mut spans = Vec::with_capacity(w);
        for x in 0..w {
            let (ch, (r, g, b)) = if x >= start && x < start + title.len() {
                (
                    title[x - start].to_string(),
                    crate::avant::demoscene::chrome_color(tick, x),
                )
            } else {
                (
                    "█".to_string(),
                    crate::avant::demoscene::copper_color(tick, x, 0),
                )
            };
            spans.push((ch, Style::default().fg(Color::Rgb(r, g, b))));
        }
        rows.push(Row {
            spans,
            ..Default::default()
        });
    }
    for frame in &stage.frames {
        let face_part = if frame.prop.is_empty() {
            format!("{} ", frame.face)
        } else {
            format!("{} {} ", frame.face, frame.prop)
        };
        let (face_st, rest_st, indent) = match frame.role {
            Role::Lead => (
                bold(Style::default().fg(pal.accent)),
                Style::default().fg(pal.fg),
                "",
            ),
            Role::Subagent => (
                Style::default().fg(pal.accent),
                Style::default().fg(pal.popup_dim),
                "  ",
            ),
        };
        // The health suffix gets its own span, tinted by band
        // (green/amber/red), so overall status reads at a glance
        // even under the luxe plasma layer. Reserve its width so
        // ellipsizing the cue never clips it away.
        let (cue_text, health_text) = split_health_cue(frame);
        let health_w = health_text
            .as_ref()
            .map_or(0, |s| UnicodeWidthStr::width(s.as_str()));
        let rest = ellipsize(
            &format!("{indent}{} · {}", frame.name, cue_text),
            w.saturating_sub(8).saturating_sub(health_w),
        );
        let health_span = health_text
            .map(|text| (text, health_band_style(frame.health.band, pal)));
        let spans = if luxe {
            let mut spans = chrome_spans(&face_part, tick);
            spans.extend(luxe_spans(&rest, tick, rows.len() as f64, 0.8));
            if let Some(span) = health_span {
                spans.push(span);
            }
            if frame.role == Role::Lead {
                let seed = frame
                    .name
                    .bytes()
                    .fold(7u64, |a, b| a.wrapping_mul(31).wrapping_add(u64::from(b)));
                spans.push((
                    crate::avant::demoscene::sparkle_suffix(
                        crate::avant::demoscene::sparkle_width(activity),
                        tick,
                        seed,
                    ),
                    Style::default().fg(pal.accent),
                ));
            }
            spans
        } else {
            let mut spans = vec![(face_part, face_st), (rest, rest_st)];
            if let Some(span) = health_span {
                spans.push(span);
            }
            spans
        };
        rows.push(Row {
            spans,
            ..Default::default()
        });
    }
    if stage.extra_subs > 0 {
        rows.push(Row::text(
            format!("  +{} more in the wings", stage.extra_subs),
            Style::default()
                .fg(pal.popup_dim)
                .add_modifier(Modifier::ITALIC),
        ));
    }
    // AV-81 telemetry readout: wall clock, cast size, the lead's
    // current expression, and the plan meter — the stage's vital
    // signs on one dim line under the cast.
    if w >= 32 {
        if let Some(lead) = stage.frames.first() {
            let cast = stage.frames.len() + stage.extra_subs;
            let secs = (tick as u64) % 86_400;
            let mut text = format!(
                "◈ {:02}:{:02}:{:02} · cast {cast} · {}: {}",
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60,
                lead.name,
                crate::avant::faces::expression_label(lead.expression),
            );
            if let Some((done, total, _)) = plan
                && total > 0
            {
                text.push_str(&format!(
                    " · plan {} {done}/{total}",
                    crate::avant::faces::plan_meter(done, total, 5)
                ));
            }
            rows.push(Row::text(
                ellipsize(&text, w),
                Style::default()
                    .fg(pal.popup_dim)
                    .add_modifier(Modifier::ITALIC),
            ));
        }
    }
    rows
}

/// Render the on-demand local inference report without putting it in the
/// cached transcript entries. Actions are separate rows when the panel is
/// too narrow for a single button strip.
fn diagnostic_rows(app: &App, w: usize, panel_bg: Color) -> Vec<Row> {
    let pal = &app.theme.palette;
    let mut rows = Vec::new();
    rows.push(Row::blank());
    if app.diagnostics_loading {
        rows.push(Row::text(
            format!("{} Diagnosing local ONNX server…", spinner()),
            Style::default().fg(pal.accent),
        ));
        rows.push(Row::text(
            "This only reads health, model, runtime, and recent log data.",
            Style::default().fg(pal.popup_dim),
        ));
        let label = ellipsize(" Hide ", w);
        let button_width = width(&label).min(w as u16);
        rows.push(Row {
            spans: vec![(label, fgbg(pal.fg, mix(panel_bg, pal.fg, 0.12)))],
            buttons: vec![(0, button_width, AgentTarget::DismissDiagnostics)],
            ..Default::default()
        });
        return rows;
    }
    let Some(report) = app.local_diagnostics.as_ref() else {
        return rows;
    };
    rows.push(Row::text(
        "Local ONNX diagnostics",
        bold(Style::default().fg(pal.accent)),
    ));
    for line in [
        format!("Endpoint: {}", report.endpoint),
        format!("Requested: {}", report.requested_model),
        format!(
            "Loaded: {}",
            report.loaded_model.as_deref().unwrap_or("unknown")
        ),
        format!("Health: {}", report.health_status),
    ] {
        for wrapped in wrap_text(&line, w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.fg)));
        }
    }
    if let Some(error) = report.server_error.as_deref() {
        for wrapped in wrap_text(&format!("Server error: {error}"), w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.error)));
        }
    }
    if let Some(runtime) = report.runtime.as_deref() {
        for wrapped in wrap_text(&format!("Runtime: {runtime}"), w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.popup_dim)));
        }
    }
    if !report.findings.is_empty() {
        rows.push(Row::text("Findings / next checks:", bold(Style::default().fg(pal.fg))));
        for finding in &report.findings {
            for wrapped in wrap_text(&format!("• {finding}"), w) {
                rows.push(Row::text(wrapped, Style::default().fg(pal.popup_dim)));
            }
        }
    }
    rows.push(Row::text(
        format!("Log: {}", report.log_path.display()),
        Style::default().fg(pal.popup_dim),
    ));
    if let Some(error) = report.log_error.as_deref() {
        for wrapped in wrap_text(&format!("Log read error: {error}"), w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.error)));
        }
    } else if !report.log_tail.is_empty() {
        rows.push(Row::text("Recent log (last 12 lines):", bold(Style::default().fg(pal.fg))));
        for line in report.log_tail.lines() {
            for wrapped in wrap_text(line, w) {
                rows.push(Row::text(wrapped, Style::default().fg(pal.popup_dim)));
            }
        }
    }

    // Keep every action usable on a narrow phone panel. Each button gets its
    // own explicit hit rectangle, just like the permission buttons.
    let actions = [
        (" Refresh ", AgentTarget::Diagnostics),
        (" Open log ", AgentTarget::OpenOnnxLog),
        (" Change model ", AgentTarget::DiagnosticsModel),
        (" Copy report ", AgentTarget::CopyDiagnostics),
        (" Hide ", AgentTarget::DismissDiagnostics),
    ];
    let mut row = Row {
        bg: Some(mix(panel_bg, pal.fg, 0.08)),
        ..Default::default()
    };
    let mut x = 0u16;
    for (label, target) in actions {
        let label = ellipsize(label, w);
        let button_width = width(&label).min(w as u16);
        if x > 0 && x.saturating_add(button_width) > w as u16 {
            rows.push(std::mem::take(&mut row));
            row.bg = Some(mix(panel_bg, pal.fg, 0.08));
            x = 0;
        }
        row.spans.push((
            label,
            fgbg(pal.fg, mix(panel_bg, pal.accent, 0.25)),
        ));
        row.spans.push((" ".into(), Style::default()));
        row.buttons.push((x, button_width, target));
        x = x.saturating_add(button_width).saturating_add(1);
    }
    if !row.spans.is_empty() {
        rows.push(row);
    }
    rows
}

/// AV-81 phone-width mini stage: the lead frame alone on one row
/// (12..24 cols), so narrow/phone panels keep a living face.
fn mini_stage_rows(
    stage: &crate::avant::faces::Stage,
    w: usize,
    pal: &Palette,
    tick: f64,
    luxe: bool,
) -> Vec<Row> {
    let Some(frame) = stage.frames.first() else {
        return Vec::new();
    };
    let face_part = if frame.prop.is_empty() {
        format!("{} ", frame.face)
    } else {
        format!("{} {} ", frame.face, frame.prop)
    };
    // Mini stage: compact percent-only health suffix (` 82%`),
    // tinted by band, so green/red status survives phone widths.
    let (cue_text, health_text) = split_health_cue(frame);
    let health_span = health_text.map(|_| {
        (
            format!(" {}%", frame.health.score),
            health_band_style(frame.health.band, pal),
        )
    });
    let health_w = health_span
        .as_ref()
        .map_or(0, |(s, _)| UnicodeWidthStr::width(s.as_str()));
    let rest = ellipsize(
        &format!("{} · {}", frame.name, cue_text),
        w.saturating_sub(10).saturating_sub(health_w),
    );
    let spans = if luxe {
        let mut spans = chrome_spans(&face_part, tick);
        spans.extend(luxe_spans(&rest, tick, 0.0, 0.8));
        if let Some(span) = health_span {
            spans.push(span);
        }
        spans
    } else {
        let mut spans = vec![
            (face_part, bold(Style::default().fg(pal.accent))),
            (rest, Style::default().fg(pal.fg)),
        ];
        if let Some(span) = health_span {
            spans.push(span);
        }
        spans
    };
    vec![Row {
        spans,
        ..Default::default()
    }]
}

/// Physical-object helpers for the whole-system scene below. Every
/// readout is a thing in the room — a jar on the shelf, a crate, a
/// tank level, a lever — never a line of prose: fill, colour,
/// cracks and motion carry the information.
fn scene_push(spans: &mut Vec<(String, Style)>, glyph: &str, n: usize, st: Style) {
    if n > 0 {
        spans.push((glyph.repeat(n), st));
    }
}

fn scene_meter(
    spans: &mut Vec<(String, Style)>,
    filled: usize,
    width: usize,
    fill_st: Style,
    empty_st: Style,
) {
    let f = filled.min(width);
    scene_push(spans, "▰", f, fill_st);
    scene_push(spans, "▱", width.saturating_sub(f), empty_st);
}




/// Log-scale cell count for large settings (steps, tokens, bytes):
/// each cell doubles the represented magnitude.
fn scene_log(mut n: u64, cap: usize) -> usize {
    let mut c = 0usize;
    while n > 0 && c < cap {
        c += 1;
        n >>= 1;
    }
    c
}

fn scene_frac_cells(num: u64, den: u64, width: usize) -> usize {
    if den == 0 || width == 0 {
        0
    } else {
        (((num * width as u64) + den / 2) / den).min(width as u64) as usize
    }
}

fn scene_pressure(ratio: f64, pal: &Palette) -> Style {
    if ratio < 0.70 {
        Style::default().fg(pal.success)
    } else if ratio < 0.90 {
        Style::default().fg(pal.warning)
    } else {
        Style::default().fg(pal.error)
    }
}



/// 3D worldspace helpers for the system scene. The panel is a
/// terminal grid, but the *world* is three-dimensional: objects
/// live at (x, y, z) in a room, the camera orbits it, and depth
/// decides size, detail and draw order. Vector lines (box-drawing
/// glyphs) draw the architecture; glyph sprites carry the state.
type V3 = [f32; 3];

fn v_sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn v_dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn v_cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn v_norm(a: V3) -> V3 {
    let l = v_dot(a, a).sqrt();
    if l < 1e-6 {
        [0.0, 1.0, 0.0]
    } else {
        [a[0] / l, a[1] / l, a[2] / l]
    }
}

struct WorldCam {
    pos: V3,
    right: V3,
    up: V3,
    fwd: V3,
    focal: f32,
}

fn world_camera(target: V3, yaw: f32, pitch: f32, dist: f32, w: usize) -> WorldCam {
    let (sy, cy) = (yaw.sin(), yaw.cos());
    let (sp, cp) = (pitch.sin(), pitch.cos());
    let off = [sy * cp, sp, cy * cp];
    let pos = [
        target[0] + off[0] * dist,
        target[1] + off[1] * dist,
        target[2] + off[2] * dist,
    ];
    let fwd = v_norm(v_sub(target, pos));
    let right = v_norm(v_cross(fwd, [0.0, 1.0, 0.0]));
    let up = v_cross(right, fwd);
    WorldCam {
        pos,
        right,
        up,
        fwd,
        focal: (w as f32) * 0.95,
    }
}

/// Perspective projection to viewport cells. Vertical scale is
/// halved because terminal cells are twice as tall as wide.
fn world_project(cam: &WorldCam, p: V3, w: usize, h: usize) -> Option<(i32, i32, f32)> {
    let rel = v_sub(p, cam.pos);
    let z = v_dot(rel, cam.fwd);
    if z < 0.8 {
        return None;
    }
    let x = v_dot(rel, cam.right);
    let y = v_dot(rel, cam.up);
    let sx = (w as f32) / 2.0 + (x / z) * cam.focal;
    let sy = (h as f32) / 2.0 - (y / z) * cam.focal * 0.5;
    Some((sx.round() as i32, sy.round() as i32, z))
}

struct Grid {
    w: usize,
    h: usize,
    cells: Vec<Vec<(char, Style)>>,
}

impl Grid {
    fn new(w: usize, h: usize, bg: Style) -> Self {
        Grid {
            w,
            h,
            cells: vec![vec![(' ', bg); w]; h],
        }
    }
    fn set(&mut self, x: i32, y: i32, ch: char, st: Style) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.cells[y as usize][x as usize] = (ch, st);
        }
    }
    fn line(&mut self, a: (i32, i32), b: (i32, i32), st: Style) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let ch = if dx == 0 {
            '│'
        } else if dy == 0 {
            '─'
        } else if (dx > 0) == (dy > 0) {
            '╲'
        } else {
            '╱'
        };
        let (adx, ady) = (dx.abs(), dy.abs());
        let (sx, sy) = (dx.signum(), dy.signum());
        let (mut x, mut y) = (a.0, a.1);
        let mut err = adx - ady;
        loop {
            self.set(x, y, ch, st);
            if x == b.0 && y == b.1 {
                break;
            }
            let e2 = 2 * err;
            if e2 > -ady {
                err -= ady;
                x += sx;
            }
            if e2 < adx {
                err += adx;
                y += sy;
            }
        }
    }
    /// Wireframe cuboid: 12 projected edges. Returns centre cell.
    #[allow(unused_must_use)]
    fn box3(
        &mut self,
        cam: &WorldCam,
        c: V3,
        s: V3,
        st: Style,
    ) -> Option<(i32, i32, f32)> {
        let centre = world_project(cam, c, self.w, self.h)?;
        let (x0, x1) = (c[0] - s[0] / 2.0, c[0] + s[0] / 2.0);
        let (y0, y1) = (c[1] - s[1] / 2.0, c[1] + s[1] / 2.0);
        let (z0, z1) = (c[2] - s[2] / 2.0, c[2] + s[2] / 2.0);
        let pts: [V3; 8] = [
            [x0, y0, z0],
            [x1, y0, z0],
            [x0, y1, z0],
            [x1, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x0, y1, z1],
            [x1, y1, z1],
        ];
        let proj: Vec<Option<(i32, i32, f32)>> =
            pts.iter().map(|p| world_project(cam, *p, self.w, self.h)).collect();
        let edges = [
            (0, 1), (0, 2), (0, 4), (1, 3), (1, 5), (2, 3), (2, 6), (3, 7), (4, 5), (4, 6),
            (5, 7), (6, 7),
        ];
        for (i, j) in edges {
            if let (Some(pa), Some(pb)) = (proj[i], proj[j]) {
                self.line((pa.0, pa.1), (pb.0, pb.1), st);
            }
        }
        Some(centre)
    }
}


/// One depth-sorted sprite draw: resolved pixels relative to the
/// anchor cell (dx right, dy up), painted back-to-front so nearer
/// objects occlude farther ones like a real 3D scene.
struct DrawJob {
    depth: f32,
    anchor: (i32, i32),
    top_dy: i32,
    px: Vec<(i32, i32, char, Style)>,
}

/// A floating nameplate: short ASCII label above its object.
struct SpriteLabel {
    depth: f32,
    x: i32,
    y: i32,
    text: String,
}

/// Nameplate background (also how the unit test tells label spans
/// from world glyphs: only label spans may carry letters/digits).
const LABEL_BG: Color = Color::Rgb(18, 20, 26);

/// Resolve a role-char sprite template into pixels. `role(ch, col,
/// row)` maps a template character to its final glyph/style, or
/// None for transparent. '.' and ' ' are always transparent.
fn sprite_pixels<F>(
    rows: &[&str],
    mut role: F,
) -> (usize, usize, Vec<(usize, usize, char, Style)>)
where
    F: FnMut(char, usize, usize) -> Option<(char, Style)>,
{
    let mut px = Vec::new();
    let mut w = 0usize;
    for (r, row) in rows.iter().enumerate() {
        let chars: Vec<char> = row.chars().collect();
        w = w.max(chars.len());
        for (c, ch) in chars.into_iter().enumerate() {
            if ch == '.' || ch == ' ' {
                continue;
            }
            if let Some((g, st)) = role(ch, c, r) {
                px.push((c, r, g, st));
            }
        }
    }
    (w, rows.len(), px)
}

/// Turn resolved sprite pixels into a draw job anchored at `feet`
/// (world position, sprite bottom-centre). Size follows perspective
/// (distance downsamples the sprite by pixel-skipping) but clamps
/// to `min_h` cells so distant objects stay readable. Returns the
/// job plus the anchor cell; the label row is
/// `anchor_y - job.top_dy - gap`.
#[allow(clippy::too_many_arguments)]
fn sprite_job(
    cam: &WorldCam,
    feet: V3,
    world_h: f32,
    min_h: i32,
    spr_w: usize,
    spr_h: usize,
    px: Vec<(usize, usize, char, Style)>,
    shadow: Option<Style>,
    vw: usize,
    vh: usize,
) -> Option<(DrawJob, i32, i32)> {
    let (ax, ay, depth) = world_project(cam, feet, vw, vh)?;
    let per_unit = cam.focal * 0.5 / depth.max(0.8);
    let desired = (world_h * per_unit).max(min_h as f32);
    let skip = ((spr_h as f32 / desired).round() as i32).clamp(1, 4);
    let mut cells: Vec<(i32, i32, char, Style)> = Vec::new();
    if let Some(sh_st) = shadow {
        let half_w = ((spr_w as i32) / 2).div_euclid(skip).max(1);
        for dx in -half_w..=half_w {
            cells.push((dx, 0, '▄', sh_st));
        }
        let inner = (half_w - 1).max(0);
        for dx in -inner..=inner {
            cells.push((dx, -1, '▄', sh_st));
        }
    }
    let half_w = spr_w as i32 / 2;
    for (c, r, g, st) in px {
        if (c as i32) % skip != 0 || (r as i32) % skip != 0 {
            continue;
        }
        let dx = (c as i32 - half_w).div_euclid(skip);
        let dy = ((spr_h - 1 - r) as i32).div_euclid(skip);
        cells.push((dx, dy, g, st));
    }
    let top_dy = ((spr_h - 1) as i32).div_euclid(skip);
    Some((
        DrawJob {
            depth,
            anchor: (ax, ay),
            top_dy,
            px: cells,
        },
        ax,
        ay,
    ))
}

/// A projected straight segment (shelf plank, rail) as a job with
/// absolute cells (anchor at the origin, dy negated).
fn segment_job(
    cam: &WorldCam,
    a: V3,
    b: V3,
    st: Style,
    ch: char,
    vw: usize,
    vh: usize,
) -> Option<DrawJob> {
    let (ax, ay, da) = world_project(cam, a, vw, vh)?;
    let (bx, by, db) = world_project(cam, b, vw, vh)?;
    let steps = (bx - ax).abs().max((by - ay).abs()).max(1);
    let mut cells = Vec::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = ax + ((bx - ax) as f32 * t).round() as i32;
        let y = ay + ((by - ay) as f32 * t).round() as i32;
        cells.push((x, -y, ch, st));
    }
    Some(DrawJob {
        depth: (da + db) / 2.0,
        anchor: (0, 0),
        top_dy: 0,
        px: cells,
    })
}

/// A filled screen-space rectangle behind a wall-mounted board,
/// from its four projected world corners.
fn backing_job(
    cam: &WorldCam,
    corners: [V3; 4],
    st: Style,
    vw: usize,
    vh: usize,
) -> Option<DrawJob> {
    let mut min_x = i32::MAX;
    let mut max_x = i32::MIN;
    let mut min_y = i32::MAX;
    let mut max_y = i32::MIN;
    let mut depth = 0.0f32;
    for c in corners {
        let (x, y, d) = world_project(cam, c, vw, vh)?;
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
        depth += d;
    }
    let mut cells = Vec::new();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            cells.push((x, -y, '█', st));
        }
    }
    Some(DrawJob {
        depth: depth / 4.0,
        anchor: (0, 0),
        top_dy: 0,
        px: cells,
    })
}

/// Nameplate text: ASCII only (grid cells are width-1), trimmed to
/// `max` glyphs.
fn label_text(raw: &str, max: usize) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Register a click/reticle target at a world position (only when
/// it projects inside the viewport).
fn push_reg(
    reg: &mut Vec<(i32, i32, f32, AgentTarget)>,
    cam: &WorldCam,
    p: V3,
    t: AgentTarget,
    w: usize,
    h: usize,
) {
    if let Some((sx, sy, d)) = world_project(cam, p, w, h)
        && sx >= 0
        && sy >= 0
        && (sx as usize) < w
        && (sy as usize) < h
    {
        reg.push((sx, sy, d, t));
    }
}

/// Cast figure template (11×14): hair, face with eye/mouth slots,
/// torso, arms (right hand is the prop slot), legs, boots.
const FIGURE_ROWS: [&str; 14] = [
    "..HHHHHHH..",
    ".HHHHHHHHH.",
    ".HSSSSSSSH.",
    ".SSSSSSSSS.",
    ".SSESSSESS.",
    ".SSSSSSSSS.",
    "..SSmmmSS..",
    "...TTTTT...",
    "..ATTTTTA..",
    "..ATTTTTP..",
    "..ATTTTTA..",
    "...LL.LL...",
    "...LL.LL...",
    "..BBB.BBB..",
];

/// Build a cast figure's pixels: face by state, torso colours by
/// role, an optional tool prop in the right hand, an optional
/// satchel at the left hip.
#[allow(clippy::too_many_arguments)]
fn figure_sprite(
    torso_st: Style,
    torso_dark: Style,
    eye_ch: char,
    mouth_ch: char,
    prop: Option<(char, Style)>,
    satchel: bool,
    skin_st: Style,
    hair_st: Style,
    dark_st: Style,
    pants_st: Style,
) -> (usize, usize, Vec<(usize, usize, char, Style)>) {
    let (w, h, mut px) = sprite_pixels(&FIGURE_ROWS, |ch, _c, _r| match ch {
        'H' => Some(('█', hair_st)),
        'S' => Some(('█', skin_st)),
        'E' => Some((eye_ch, dark_st)),
        'm' => Some((mouth_ch, dark_st)),
        'T' => Some(('█', torso_st)),
        'A' => Some(('█', torso_dark)),
        'P' => Some(prop.unwrap_or(('█', skin_st))),
        'L' => Some(('█', pants_st)),
        'B' => Some(('█', dark_st)),
        _ => None,
    });
    if satchel {
        let bag = Style::default().fg(Color::Rgb(150, 104, 58));
        let bag_dark = Style::default().fg(Color::Rgb(96, 66, 36));
        for (c, r, st) in [(1, 9, bag_dark), (2, 9, bag_dark), (1, 10, bag), (2, 10, bag)] {
            px.push((c, r, '█', st));
        }
    }
    (w, h, px)
}

/// Whole-system 3D world rendered as sprite art: the machine's
/// operation as a room you can orbit. Architecture is only shelf
/// planks and backing boards; every subsystem is a big shaded
/// block-character sprite at its world position — task jars on the
/// shelves, the plan blueprint, tool hooks, skill bottles, the
/// wall clock, the LSP antenna, the engine block with its
/// diagnostics orb, plugin machines, editor sheets, the config
/// lever board, terminal wells, tool crates, the hourglass, the
/// context tank, and the cast standing as figures with faces,
/// nameplates, hearts and a speech bubble while they work.
/// Returns rows plus the object nearest the centre reticle
/// (play-mode Enter operates it).
fn system_scene_rows(app: &App, w: usize, pal: &Palette) -> (Vec<Row>, Option<AgentTarget>) {
    use crate::avant::faces::{HealthBand, ToolSnapState};
    use crate::supervision::Status as TaskStatus;
    let tick = tick_secs();
    let a = &app.agent;
    let cfg = &a.options;
    let prefs = &app.preferences;
    let dim = Style::default().fg(pal.popup_dim);
    let fg = Style::default().fg(pal.fg);
    let accent = Style::default().fg(pal.accent);
    let ok = Style::default().fg(pal.success);
    let warn = Style::default().fg(pal.warning);
    let err = Style::default().fg(pal.error);
    let err_bold = bold(err);
    let gold = bold(Style::default().fg(Color::Rgb(255, 214, 64)));
    let wide = w >= 44;
    let med = w >= 28;
    let h: usize = if wide {
        24
    } else if med {
        18
    } else {
        13
    };
    let vw = w.max(4);

    // Transcript statistics (same pass as the old flat scene).
    let (mut t_done, mut t_fail, mut t_run, mut t_pend) = (0usize, 0usize, 0usize, 0usize);
    let (mut lead_succ, mut lead_fail) = (0u64, 0u64);
    let (mut delegates, mut diff_files) = (0usize, 0usize);
    let mut kind_done = [0usize; 9];
    let mut kind_fail = [0usize; 9];
    let mut plan_items: Vec<PlanStatus> = Vec::new();
    for e in &a.entries {
        match e {
            Entry::Plan(items) => {
                plan_items = items.iter().map(|(_, s)| s.clone()).collect();
            }
            Entry::Tool(t) => {
                diff_files += t.diffs.len();
                let delegate = is_delegate_card(t);
                if delegate {
                    delegates += 1;
                }
                let kidx = match t.kind.as_str() {
                    "read" => 0,
                    "edit" => 1,
                    "delete" => 2,
                    "move" => 3,
                    "search" => 4,
                    "execute" => 5,
                    "think" => 6,
                    "fetch" => 7,
                    _ => 8,
                };
                match t.status {
                    ToolStatus::Done => {
                        t_done += 1;
                        kind_done[kidx] += 1;
                        if !delegate {
                            lead_succ += 1;
                        }
                    }
                    ToolStatus::Failed => {
                        t_fail += 1;
                        kind_fail[kidx] += 1;
                        if !delegate {
                            lead_fail += 1;
                        }
                    }
                    ToolStatus::Running => t_run += 1,
                    ToolStatus::Pending => t_pend += 1,
                }
            }
            _ => {}
        }
    }
    let snap = stage_snapshot(app);
    let (_, _, lead_frac) = overwatch_health(&app.automation.overwatch.records, None);
    let health_inputs = crate::avant::faces::HealthInputs {
        successes: lead_succ,
        failures: lead_fail,
        deadline_frac: lead_frac,
    };
    let health = crate::avant::faces::agent_health(&health_inputs);
    let health_st = if health_inputs.has_signal() {
        health_band_style(health.band, pal)
    } else {
        dim
    };
    let (used, total) = a.usage.map_or((0, 0), |(u, t, _)| (u, t));
    let ratio = if total > 0 {
        used as f64 / total as f64
    } else {
        0.0
    };
    let sleeping = !a.is_working() && a.idle_for() >= Duration::from_secs(25);
    let failing = health.band == HealthBand::Failing;

    // ---- Sprite art layer -------------------------------------------
    // The world is still 3D (positions, orbit camera, depth), but the
    // architecture is gone: no wireframe room lines to alias into
    // noise. Every system is a big shaded block-character sprite at
    // its world position, painter-sorted back to front, grounded by
    // a contact shadow, with a nameplate label floating above it so
    // anything on screen identifies itself. Sprite size follows
    // perspective with a per-object minimum so distant objects stay
    // readable (game-style size clamping).
    let cam = world_camera(
        [0.0, 1.7, -1.2],
        app.world_yaw,
        app.world_pitch,
        app.world_dist,
        vw,
    );
    let mut grid = Grid::new(vw, h, Style::default());
    let mut reg: Vec<(i32, i32, f32, AgentTarget)> = Vec::new();
    let mut jobs: Vec<DrawJob> = Vec::new();
    let mut labels: Vec<SpriteLabel> = Vec::new();
    let pulse = ((tick * 1.5) as usize) % 2 == 0;

    let shadow_st = Style::default().fg(mix(pal.bg, Color::Black, 0.55));
    let wood = Style::default().fg(Color::Rgb(168, 118, 70));
    let wood_dark = Style::default().fg(Color::Rgb(104, 74, 42));
    let skin_st = Style::default().fg(Color::Rgb(238, 200, 168));
    let hair_st = Style::default().fg(Color::Rgb(78, 54, 38));
    let dark_st = Style::default().fg(Color::Rgb(30, 28, 34));
    let pants_st = Style::default().fg(Color::Rgb(54, 56, 68));
    let glass_st = Style::default().fg(Color::Rgb(168, 202, 218));
    let glass_dark = Style::default().fg(Color::Rgb(84, 96, 108));
    let metal_st = Style::default().fg(Color::Rgb(132, 140, 154));
    let metal_dark = Style::default().fg(Color::Rgb(72, 76, 88));
    let paper_st = Style::default().fg(Color::Rgb(230, 225, 210));
    let line_st = Style::default().fg(Color::Rgb(120, 128, 138));
    let screen_st = Style::default().fg(Color::Rgb(26, 32, 40));
    let sand_st = Style::default().fg(Color::Rgb(232, 197, 110));
    let gold_dark = Style::default().fg(Color::Rgb(176, 146, 44));
    let board_st = Style::default().fg(mix(pal.bg, pal.fg, 0.16));

    // Shelf planks the jars and bottles stand on (two rows: top edge
    // lit, face in shade), drawn as depth-sorted segment jobs.
    for (a, b) in [
        ([-6.2, 4.45, -8.55], [-0.2, 4.45, -8.55]),
        ([-6.2, 3.55, -8.55], [6.1, 3.55, -8.55]),
    ] {
        if let Some(job) = segment_job(&cam, a, b, wood, '▬', vw, h) {
            jobs.push(job);
        }
        let (a2, b2) = (
            [a[0], a[1] - 0.14, a[2]],
            [b[0], b[1] - 0.14, b[2]],
        );
        if let Some(job) = segment_job(&cam, a2, b2, wood_dark, '▬', vw, h) {
            jobs.push(job);
        }
    }
    // Tool-hook rail along the back wall.
    if let Some(job) = segment_job(
        &cam,
        [-6.4, 5.28, -8.85],
        [-0.8, 5.28, -8.85],
        metal_st,
        '▬',
        vw,
        h,
    ) {
        jobs.push(job);
    }
    // Hook backboard so the far row reads as one panel.
    if let Some(job) = backing_job(
        &cam,
        [
            [-6.5, 5.15, -8.95],
            [-0.7, 5.15, -8.95],
            [-0.7, 6.05, -8.95],
            [-6.5, 6.05, -8.95],
        ],
        board_st,
        vw,
        h,
    ) {
        jobs.push(job);
    }

    // Tool hooks: one big tool glyph per kind on the rail, outcome
    // pips beneath (green landed, red cracked).
    {
        let hooks: [&str; 9] = ["⌕", "✎", "✗", "⇄", "⌕", "▶", "∴", "⇣", "•"];
        let mut mid_anchor: Option<(i32, i32, i32)> = None;
        for (i, g) in hooks.iter().enumerate() {
            let x = -6.0 + i as f32 * 0.62;
            let done = kind_done[i];
            let fail = kind_fail[i];
            let total = done + fail;
            let (glyph, gst) = if total == 0 {
                (g.chars().next().unwrap_or('•'), dim)
            } else if fail == 0 {
                (g.chars().next().unwrap_or('•'), ok)
            } else if fail >= done {
                (g.chars().next().unwrap_or('•'), err)
            } else {
                (g.chars().next().unwrap_or('•'), warn)
            };
            let fail_m = fail.min(3);
            let done_m = done.min(3).saturating_sub(fail_m);
            let hrows: [&str; 5] = [".WWW.", "..X..", ".....", ".PPP.", ".WWW."];
            let (sw, shh, px) = sprite_pixels(&hrows, |ch, c, _r| match ch {
                'W' => Some(('█', metal_dark)),
                'X' => Some((glyph, gst)),
                'P' => {
                    let s = c.saturating_sub(1);
                    if s < fail_m {
                        Some(('✗', err))
                    } else if s < fail_m + done_m {
                        Some(('●', ok))
                    } else {
                        None
                    }
                }
                _ => None,
            });
            if let Some((job, ax, ay)) =
                sprite_job(&cam, [x, 5.3, -8.85], 0.85, 5, sw, shh, px, None, vw, h)
            {
                if i == 4 {
                    mid_anchor = Some((ax, ay, job.top_dy));
                }
                jobs.push(job);
            }
            if i == 0 {
                push_reg(
                    &mut reg,
                    &cam,
                    [-3.5, 5.55, -8.85],
                    AgentTarget::SceneInspect(format!(
                        "Tool wall: {t_done} calls landed clean · {t_fail} cracked · {t_run} running · {t_pend} queued · {delegates} delegate parcels"
                    )),
                    vw,
                    h,
                );
            }
        }
        if let Some((ax, ay, top)) = mid_anchor {
            labels.push(SpriteLabel {
                depth: 20.0,
                x: ax,
                y: ay - top - 2,
                text: label_text("TOOLS", 18),
            });
        }
    }

    // Plan blueprint: framed board, one pin per step.
    {
        let n = plan_items.len();
        let mut pin_at: Vec<(usize, char, Style)> = Vec::new();
        for (i, st) in plan_items.iter().enumerate() {
            let (g, sty) = match st {
                PlanStatus::Done => ('✓', ok),
                PlanStatus::Running => ('▸', warn),
                PlanStatus::Pending => ('○', dim),
            };
            let col = if n <= 1 {
                6
            } else {
                3 + (i * 6) / (n - 1)
            };
            pin_at.push((col, g, sty));
        }
        let brows: [&str; 8] = [
            ".WWWWWWWWWWW.",
            ".W.........W.",
            ".W.PPPPPPP.W.",
            ".W..LLL....W.",
            ".W.........W.",
            ".W....LL...W.",
            ".W.........W.",
            ".WWWWWWWWWWW.",
        ];
        let frame = mix(pal.accent, pal.bg, 0.35);
        let (sw, shh, px) = sprite_pixels(&brows, |ch, c, _r| match ch {
            'W' => Some(('▓', Style::default().fg(frame))),
            'L' => Some(('▬', line_st)),
            'P' => pin_at
                .iter()
                .find(|(pc, _, _)| *pc == c)
                .map(|(_, g, sty)| (*g, *sty)),
            _ => None,
        });
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [0.7, 3.45, -8.9], 1.7, 6, sw, shh, px, None, vw, h)
        {
            labels.push(SpriteLabel {
                depth: job.depth,
                x: ax,
                y: ay - job.top_dy - 2,
                text: label_text(
                    &if n == 0 {
                        "PLAN".to_string()
                    } else {
                        format!("PLAN {n}")
                    },
                    18,
                ),
            });
            jobs.push(job);
        }
        let (d, r, p) = (
            plan_items.iter().filter(|s| **s == PlanStatus::Done).count(),
            plan_items
                .iter()
                .filter(|s| **s == PlanStatus::Running)
                .count(),
            plan_items
                .iter()
                .filter(|s| **s == PlanStatus::Pending)
                .count(),
        );
        push_reg(
            &mut reg,
            &cam,
            [0.7, 4.25, -8.8],
            AgentTarget::SceneInspect(if plan_items.is_empty() {
                "Blueprint: no plan pinned yet".into()
            } else {
                format!("Blueprint plan: {d} done · {r} running · {p} queued")
            }),
            vw,
            h,
        );
    }

    // Skill bottles + MCP diamonds on the lower shelf.
    {
        let skills_on = app.skills.iter().filter(|x| x.enabled).count();
        let cap = 7usize;
        let brows: [&str; 5] = [".B.", ".B.", "BBB", "BLB", "BBB"];
        let mut first: Option<(i32, i32, i32)> = None;
        for i in 0..skills_on.min(cap) {
            let (sw, shh, px) = sprite_pixels(&brows, |ch, _c, _r| match ch {
                'B' => Some(('█', Style::default().fg(Color::Rgb(86, 178, 118)))),
                'L' => Some(('▓', Style::default().fg(Color::Rgb(150, 224, 178)))),
                _ => None,
            });
            if let Some((job, ax, ay)) = sprite_job(
                &cam,
                [3.0 + i as f32 * 0.42, 3.55, -8.85],
                0.9,
                5,
                sw,
                shh,
                px,
                Some(shadow_st),
                vw,
                h,
            ) {
                if i == 0 {
                    first = Some((ax, ay, job.top_dy));
                }
                jobs.push(job);
            }
        }
        for i in 0..a.mcp_servers.len().min(6) {
            let (sw, shh, px) = sprite_pixels(&["#"], |_, _, _| Some(('◆', accent)));
            if let Some((job, _, _)) = sprite_job(
                &cam,
                [3.0 + i as f32 * 0.5, 4.05, -8.85],
                0.5,
                3,
                sw,
                shh,
                px,
                None,
                vw,
                h,
            ) {
                jobs.push(job);
            }
        }
        if let Some((ax, ay, top)) = first {
            labels.push(SpriteLabel {
                depth: 20.0,
                x: ax + 4,
                y: ay - top - 3,
                text: label_text(
                    &format!("SKILLS {skills_on} · MCP {}", a.mcp_servers.len()),
                    22,
                ),
            });
        }
        push_reg(
            &mut reg,
            &cam,
            [3.4, 3.95, -8.85],
            AgentTarget::SceneInspect(format!(
                "Skill bottles: {} enabled · {} attached · {} MCP links",
                skills_on,
                cfg.skills.len(),
                a.mcp_servers.len()
            )),
            vw,
            h,
        );
    }

    // Overwatch jars on the shelves: status glyph in the glass,
    // liquid level by state, deadline sand along the base.
    {
        let cap = if wide { 12 } else if med { 9 } else { 6 };
        let now = std::time::Instant::now();
        let jrows: [&str; 8] = [
            "..WWW..",
            ".W...W.",
            ".WXXXW.",
            ".WLLLW.",
            ".WLLLW.",
            ".WLLLW.",
            ".WDDDW.",
            ".WWWWW.",
        ];
        for (i, r) in app.automation.overwatch.records.iter().take(cap).enumerate() {
            let (x, shelf_y) = if i < 6 {
                (-5.6 + i as f32 * 0.95, 4.45)
            } else {
                (-5.6 + (i - 6) as f32 * 0.95, 3.55)
            };
            let (g, st, liq_rows, liq_st, word): (char, Style, i32, Style, &str) =
                match r.status {
                    TaskStatus::Completed => ('✓', ok, 3, ok, "DONE"),
                    TaskStatus::Running => {
                        (if pulse { '▣' } else { '▢' }, accent, 2, accent, "RUNNING")
                    }
                    TaskStatus::Queued => ('▢', dim, 1, dim, "QUEUED"),
                    TaskStatus::WaitingChild => ('◐', warn, 2, warn, "WAITING"),
                    TaskStatus::WaitingPermission => ('!', warn, 2, warn, "WAITING"),
                    TaskStatus::Failed => ('✗', err, 2, err, "FAILED"),
                    TaskStatus::TimedOut => ('✗', err, 2, err, "TIMEOUT"),
                    TaskStatus::Cancelled => ('⊘', dim, 1, dim, "CANCELLED"),
                    TaskStatus::Stalled => ('✕', err_bold, 2, err, "STALLED"),
                    TaskStatus::Orphaned => ('✕', err_bold, 2, err, "STALLED"),
                };
            let total_t = r.deadline.saturating_duration_since(r.started).as_secs_f64();
            let frac = if total_t > 0.0 {
                (r.deadline.saturating_duration_since(now).as_secs_f64() / total_t)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let sand_st = if matches!(
                r.status,
                TaskStatus::Completed
            ) {
                ok
            } else if frac > 0.66 {
                ok
            } else if frac > 0.33 {
                warn
            } else {
                err
            };
            let (sw, shh, px) = sprite_pixels(&jrows, |ch, c, row| match ch {
                'W' => {
                    if row == 0 || row == 7 {
                        Some(('█', glass_dark))
                    } else if c == 1 {
                        Some(('▌', glass_st))
                    } else if c == 5 {
                        Some(('▐', glass_st))
                    } else {
                        Some(('█', glass_dark))
                    }
                }
                'X' => {
                    if c == 3 {
                        Some((g, st))
                    } else {
                        None
                    }
                }
                'L' => {
                    if (5 - row as i32) < liq_rows {
                        Some(('█', liq_st))
                    } else {
                        None
                    }
                }
                'D' => Some(('█', sand_st)),
                _ => None,
            });
            let feet: V3 = [x, shelf_y, -8.55];
            if let Some((job, ax, ay)) =
                sprite_job(&cam, feet, 1.7, 6, sw, shh, px, Some(shadow_st), vw, h)
            {
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax,
                    y: ay - job.top_dy - 2,
                    text: label_text(&format!("TASK · {word}"), 18),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [x, shelf_y + 0.45, -8.55],
                AgentTarget::SceneTask(r.task_id),
                vw,
                h,
            );
        }
    }

    // Wall clock (turn time) — the centre glyph cycles while working.
    {
        let turn_secs = a.turn_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let (cg, cs) = if sleeping {
            ('☾', dim)
        } else if a.is_working() {
            (['◷', '◶', '◴', '◵'][(turn_secs % 4) as usize], accent)
        } else {
            ('◷', fg)
        };
        let crows: [&str; 7] = [
            "..WWWWW..",
            ".W.....W.",
            "W.......W",
            "W...C...W",
            "W.......W",
            ".W.....W.",
            "..WWWWW..",
        ];
        let (sw, shh, px) = sprite_pixels(&crows, |ch, _c, _r| match ch {
            'W' => Some(('█', metal_st)),
            'C' => Some((cg, cs)),
            _ => None,
        });
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [-0.4, 4.9, -8.9], 1.15, 5, sw, shh, px, None, vw, h)
        {
            labels.push(SpriteLabel {
                depth: job.depth,
                x: ax,
                y: ay - job.top_dy - 2,
                text: label_text(
                    &if sleeping {
                        "ASLEEP".to_string()
                    } else {
                        format!("TURN {turn_secs}s")
                    },
                    18,
                ),
            });
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [-0.4, 5.35, -8.9],
            AgentTarget::SceneInspect(format!(
                "Turn clock: {}s elapsed (stall fuse {}s) · idle {}s{}",
                turn_secs,
                a.stall_after.as_secs(),
                a.idle_for().as_secs(),
                if sleeping { " · asleep" } else { "" }
            )),
            vw,
            h,
        );
    }

    // LSP antenna tower: mast and crossbar, blinking tip, server
    // box at the base with client lamp and diagnostic ticks.
    {
        let clients = app.lsp.client_count();
        let (lerr, lwarn) = app.lsp.error_warning_counts();
        let tip_g = if pulse { '●' } else { '○' };
        let lrows: [&str; 17] = [
            "....X....",
            "....T....",
            "....T....",
            ".TTTTTTT.",
            "....T....",
            "....T....",
            "....T....",
            "....T....",
            "....T....",
            "....T....",
            "....T....",
            "....T....",
            "....T....",
            "...TTT...",
            "..TTTTT..",
            ".BBBBBBB.",
            ".BBBBBBB.",
        ];
        let (sw, shh, mut px) = sprite_pixels(&lrows, |ch, _c, row| match ch {
            'X' => Some((tip_g, accent)),
            'T' => {
                if row == 3 {
                    Some(('─', accent))
                } else {
                    Some(('│', accent))
                }
            }
            'B' => Some(('█', metal_dark)),
            _ => None,
        });
        // Client lamp + error/warning ticks on the base box face.
        px.push((
            4,
            15,
            if clients > 0 { '●' } else { '○' },
            if clients > 0 { accent } else { dim },
        ));
        for k in 0..lerr.min(2) {
            px.push((2 + k, 16, '▮', err));
        }
        for k in 0..lwarn.min(2) {
            px.push((6 + k, 16, '▮', warn));
        }
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [6.15, 0.0, -7.9], 5.6, 12, sw, shh, px, Some(shadow_st), vw, h)
        {
            labels.push(SpriteLabel {
                depth: job.depth,
                x: ax,
                y: ay - job.top_dy - 2,
                text: label_text(&format!("LSP · {clients} CL"), 18),
            });
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [6.15, 0.45, -7.9],
            AgentTarget::SceneInspect(format!(
                "Language servers: {clients} live · {lerr} errors · {lwarn} warnings · {} unavailable",
                app.lsp.unavailable_count()
            )),
            vw,
            h,
        );
    }

    // Engine block (back-right floor) with execution-provider rods;
    // the diagnostics orb floats above it either way.
    {
        let nprov = cfg.onnx.execution_providers.len().min(4);
        let erows: [&str; 10] = [
            "..R.R.R.R..",
            ".MMMMMMMMM.",
            ".MLLLLLLLM.",
            ".MMMMMMMMM.",
            ".MMvMMvMMM.",
            ".MMMMMMMMM.",
            ".MMMMXMMMM.",
            ".MMMMMMMMM.",
            ".MMMMMMMMM.",
            "..M.....M..",
        ];
        let (sw, shh, px) = sprite_pixels(&erows, |ch, c, _r| match ch {
            'R' => {
                let idx = (c as i32 - 2) / 2;
                if idx >= 0 && (idx as usize) < nprov {
                    Some(('█', accent))
                } else {
                    None
                }
            }
            'M' => Some(('█', metal_dark)),
            'L' => Some(('█', metal_st)),
            'v' => Some(('▬', dark_st)),
            'X' => Some(('◈', accent)),
            _ => None,
        });
        let mut orb_top: Option<(i32, i32, i32, f32)> = None;
        let (dg, ds) = if app.diagnostics_loading {
            (spinner().chars().next().unwrap_or('◐'), warn)
        } else if let Some(rep) = &app.local_diagnostics {
            if rep.server_error.is_some() {
                ('✕', err)
            } else if rep.loaded_model.is_some() {
                ('●', ok)
            } else {
                ('◐', warn)
            }
        } else {
            ('○', dim)
        };
        let orows: [&str; 3] = [".O.", "OCO", ".O."];
        let (ow, oh, opx) = sprite_pixels(&orows, |ch, _c, _r| match ch {
            'O' => Some(('█', metal_st)),
            'C' => Some((dg, ds)),
            _ => None,
        });
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [5.0, 2.9, -6.1], 1.1, 4, ow, oh, opx, None, vw, h)
        {
            orb_top = Some((ax, ay, job.top_dy, job.depth));
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [5.0, 3.3, -6.1],
            AgentTarget::Diagnostics,
            vw,
            h,
        );
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [5.0, 0.0, -6.1], 2.6, 8, sw, shh, px, Some(shadow_st), vw, h)
        {
            let (lx, ly, ltop, ldepth) = match orb_top {
                Some((ox, oy, ot, od)) => (ox, oy - ot - 2, ot, od),
                None => (ax, ay - job.top_dy - 2, job.top_dy, job.depth),
            };
            let _ = ltop;
            labels.push(SpriteLabel {
                depth: ldepth,
                x: lx,
                y: ly,
                text: label_text("ENGINE", 18),
            });
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [5.0, 1.1, -5.3],
            AgentTarget::SceneInspect(format!(
                "Engine: {} · {} execution providers · precision {} · {}×{} threads",
                if cfg.uses_local() {
                    "local ONNX"
                } else if cfg.uses_custom() {
                    "custom endpoint"
                } else {
                    "inherited"
                },
                cfg.onnx.execution_providers.len(),
                cfg.onnx.precision,
                cfg.onnx.intra_threads,
                cfg.onnx.inter_threads
            )),
            vw,
            h,
        );
    }

    // Plugin machines along the left wall — names on the plates.
    {
        let active: Vec<(usize, &crate::plugin::Plugin)> = app.plugins.active().collect();
        let cap = if wide { 7 } else if med { 5 } else { 4 };
        let prows: [&str; 11] = [
            ".MMMMMMM.",
            ".MSSSSSM.",
            ".MSXXXSM.",
            ".MSSSSSM.",
            ".MMMMMMM.",
            ".MvMvMvM.",
            ".MMMMMMM.",
            ".MMMMMMM.",
            ".MMMMMMM.",
            "..M...M..",
            ".MMMMMMM.",
        ];
        for (i, (pi, p)) in active.iter().take(cap).enumerate() {
            let broken = p.problem.is_some() || app.plugins.start_errors.contains_key(pi);
            let (lg, ls, word): (char, Style, &str) = if broken {
                ('✕', err, "ERROR")
            } else if app.plugins.busy_plugin(*pi) {
                ('◐', warn, "BUSY")
            } else if app.plugins.running_plugin(*pi) {
                ('●', ok, "RUNNING")
            } else {
                ('○', dim, "STOPPED")
            };
            let (sw, shh, px) = sprite_pixels(&prows, |ch, c, row| match ch {
                'M' => {
                    if row == 0 || c == 1 || c == 7 {
                        Some(('█', metal_st))
                    } else {
                        Some(('█', metal_dark))
                    }
                }
                'S' => Some(('█', screen_st)),
                'X' => {
                    if c == 4 {
                        Some((lg, ls))
                    } else {
                        None
                    }
                }
                'v' => Some(('▬', dark_st)),
                _ => None,
            });
            let z = -5.0 + i as f32 * 1.55;
            if let Some((job, ax, ay)) =
                sprite_job(&cam, [-6.3, 0.0, z], 2.2, 9, sw, shh, px, Some(shadow_st), vw, h)
            {
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax,
                    y: ay - job.top_dy - 2,
                    text: label_text(&format!("{} · {word}", p.name), 22),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [-6.3, 0.75, z],
                AgentTarget::ScenePlugin(*pi),
                vw,
                h,
            );
        }
    }

    // Editor sheets along the right wall.
    {
        let cap = 6usize;
        let erows: [&str; 10] = [
            ".PPPPPP.",
            "PPPPPPPP",
            "PPPPPPPP",
            "PLLLLLLP",
            "PLLLLLLP",
            "PLLLLLLX",
            "PLLLLLLP",
            "PLLLLLLP",
            "PPPPPPPP",
            "PPPPPPPP",
        ];
        for (i, ed) in app.editors.iter().enumerate().take(cap) {
            let active_ed = i == app.active;
            let dirty = ed.doc.is_dirty();
            let (sw, shh, px) = sprite_pixels(&erows, |ch, c, row| match ch {
                'P' => {
                    if active_ed && (c == 0 || c == 7 || row == 0 || row == 9) {
                        Some(('█', accent))
                    } else {
                        Some(('█', paper_st))
                    }
                }
                'L' => Some(('▬', line_st)),
                'X' => {
                    if dirty && !active_ed {
                        Some(('●', warn))
                    } else if active_ed {
                        Some(('◆', accent))
                    } else {
                        Some(('○', dim))
                    }
                }
                _ => None,
            });
            let z = -3.4 + i as f32 * 1.35;
            let base_name = ed
                .doc
                .name()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("editor")
                .to_string();
            if let Some((job, ax, ay)) =
                sprite_job(&cam, [6.35, 0.0, z], 2.4, 9, sw, shh, px, Some(shadow_st), vw, h)
            {
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax,
                    y: ay - job.top_dy - 2,
                    text: label_text(
                        &if dirty && !active_ed {
                            format!("{base_name} *")
                        } else {
                            base_name.clone()
                        },
                        22,
                    ),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [6.35, 0.8, z],
                AgentTarget::SceneEditor(i),
                vw,
                h,
            );
        }
    }

    // Config lever board on the right wall: backing panel, five
    // toggle levers with micro-labels, the policy valve, and the two
    // suite master switches.
    {
        if let Some(job) = backing_job(
            &cam,
            [
                [6.85, 0.8, -1.4],
                [6.85, 0.8, 3.8],
                [6.85, 4.6, 3.8],
                [6.85, 4.6, -1.4],
            ],
            board_st,
            vw,
            h,
        ) {
            jobs.push(job);
        }
        let trows: [&str; 6] = ["..T..", "..T..", "..X..", "..T..", "..X..", "....."];
        let levers: [(SceneControl, bool, Style, &str); 5] = [
            (SceneControl::ReadOnly, cfg.read_only, warn, "READONLY"),
            (SceneControl::SubAgents, cfg.sub_agents, accent, "SUBAGENTS"),
            (SceneControl::PluginTools, cfg.plugins, accent, "PLUGINS"),
            (SceneControl::GeneratedTools, cfg.generated_tools, fg, "GENITEMS"),
            (SceneControl::AutoContext, cfg.auto_context, fg, "AUTOCONTEXT"),
        ];
        for (i, (c, on, on_st, tag)) in levers.iter().enumerate() {
            let (sw, shh, px) = sprite_pixels(&trows, |ch, _c, row| match ch {
                'T' => Some(('│', metal_st)),
                'X' => {
                    if row == 2 && *on {
                        Some(('●', *on_st))
                    } else if row == 4 && !*on {
                        Some(('○', dim))
                    } else {
                        None
                    }
                }
                _ => None,
            });
            let z = -0.6 + i as f32 * 0.9;
            let feet: V3 = [6.6, 3.55, z];
            if let Some((job, ax, ay)) =
                sprite_job(&cam, feet, 1.15, 5, sw, shh, px, None, vw, h)
            {
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax + 6,
                    y: ay - 3,
                    text: label_text(tag, 14),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [6.6, 3.85, z],
                AgentTarget::SceneToggle(*c),
                vw,
                h,
            );
        }
        // Command-policy valve: a spoked wheel whose centre glyph is
        // the current policy.
        let (pg, pst) = match cfg.commands {
            crate::config::CommandPolicy::Deny => ('✕', err),
            crate::config::CommandPolicy::Ask => ('?', warn),
            crate::config::CommandPolicy::RiskAssessed => ('◐', warn),
            crate::config::CommandPolicy::Allow => ('●', ok),
        };
        let vrows: [&str; 5] = [".XXXXX.", "XX...XX", "X..C..X", "XX...XX", ".XXXXX."];
        let (sw, shh, px) = sprite_pixels(&vrows, |ch, _c, _r| match ch {
            'X' => Some(('▓', pst)),
            'C' => Some((pg, bold(pst))),
            _ => None,
        });
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [6.6, 2.0, 1.2], 1.15, 5, sw, shh, px, None, vw, h)
        {
            labels.push(SpriteLabel {
                depth: job.depth,
                x: ax + 6,
                y: ay - 2,
                text: label_text("POLICY", 14),
            });
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [6.6, 2.3, 1.2],
            AgentTarget::ScenePolicy,
            vw,
            h,
        );
        // Suite master switches along the board's lower edge.
        for (i, (c, on, tag)) in [
            (SceneControl::AvantSuite, prefs.avant.enabled, "AVANT"),
            (SceneControl::Ludicrous, prefs.ludicrous.enabled, "LUDICROUS"),
        ]
        .iter()
        .enumerate()
        {
            let (sw, shh, px) = sprite_pixels(&trows, |ch, _c, row| match ch {
                'T' => Some(('│', metal_st)),
                'X' => {
                    if row == 2 && *on {
                        Some(('●', accent))
                    } else if row == 4 && !*on {
                        Some(('○', dim))
                    } else {
                        None
                    }
                }
                _ => None,
            });
            let z = 0.4 + i as f32 * 1.6;
            if let Some((job, ax, ay)) =
                sprite_job(&cam, [6.6, 0.95, z], 1.15, 5, sw, shh, px, None, vw, h)
            {
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax + 7,
                    y: ay - 3,
                    text: label_text(tag, 14),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [6.6, 1.25, z],
                AgentTarget::SceneToggle(*c),
                vw,
                h,
            );
        }
    }

    // Terminal wells: liquid-filled basins; the prompt glyph is
    // bright when focused, a play mark while the shell runs.
    {
        let cap = 6usize;
        let wrows: [&str; 6] = [
            ".MMMMMMM.",
            "MFFFFFFFM",
            "MFFFFFFFM",
            "MFFFXFFFM",
            "MFFFFFFFM",
            ".MMMMMMM.",
        ];
        for (i, t) in app.terminals.iter().take(cap).enumerate() {
            let (fill_rows, pg, pst) = if t.focused {
                (4, '❯', accent)
            } else if t.shell.is_some() {
                (2, '▸', fg)
            } else {
                (1, '○', dim)
            };
            let (sw, shh, px) = sprite_pixels(&wrows, |ch, c, row| match ch {
                'M' => {
                    if c == 0 || c == 8 || row == 0 || row == 5 {
                        Some(('█', metal_st))
                    } else {
                        Some(('█', metal_dark))
                    }
                }
                'F' => {
                    if (4 - row as i32) < fill_rows {
                        Some(('█', pst))
                    } else {
                        None
                    }
                }
                'X' => Some((pg, pst)),
                _ => None,
            });
            let x = 3.1 + (i % 3) as f32 * 1.35;
            let z = -2.8 + (i / 3) as f32 * 1.7;
            if let Some((job, ax, ay)) =
                sprite_job(&cam, [x, 0.0, z], 1.15, 5, sw, shh, px, Some(shadow_st), vw, h)
            {
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax,
                    y: ay - job.top_dy - 2,
                    text: label_text(&t.title, 18),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [x, 0.3, z],
                AgentTarget::SceneTerminal(t.id),
                vw,
                h,
            );
        }
    }

    // Helper figures with satchels; extra cast as dim marker dots.
    {
        let spots: [V3; 3] = [
            [-3.3, 0.0, -0.6],
            [3.2, 0.0, -1.0],
            [-1.9, 0.0, -3.4],
        ];
        for (i, sub) in snap.subagents.iter().take(3).enumerate() {
            let base = spots[i];
            let sh = crate::avant::faces::agent_health(&sub.health);
            let (torso_st, torso_dark, word): (Style, Style, &str) = match sub.state {
                ToolSnapState::Pending => (dim, dim, "QUEUED"),
                ToolSnapState::Running => (accent, accent, "RUNNING"),
                ToolSnapState::Done => (ok, ok, "DONE"),
                ToolSnapState::Failed => (err, err, "FAILED"),
            };
            let eye_ch = match sub.state {
                ToolSnapState::Failed => '✕',
                ToolSnapState::Pending => '▬',
                _ => '█',
            };
            let (sw, shh, px) = figure_sprite(
                torso_st,
                torso_dark,
                eye_ch,
                '▬',
                None,
                true,
                skin_st,
                hair_st,
                dark_st,
                pants_st,
            );
            let (heart_ch, heart_st) = if sub.health.has_signal() {
                (
                    if sh.band != HealthBand::Failing {
                        '♥'
                    } else {
                        '♡'
                    },
                    health_band_style(sh.band, pal),
                )
            } else {
                ('♡', dim)
            };
            if let Some((mut job, ax, ay)) =
                sprite_job(&cam, base, 3.2, 10, sw, shh, px, Some(shadow_st), vw, h)
            {
                job.px.push((0, job.top_dy + 2, heart_ch, heart_st));
                labels.push(SpriteLabel {
                    depth: job.depth,
                    x: ax,
                    y: ay - job.top_dy - 4,
                    text: label_text(&format!("{} · {word}", sub.name), 22),
                });
                jobs.push(job);
            }
            push_reg(
                &mut reg,
                &cam,
                [base[0] - 0.58, base[1] + 0.9, base[2]],
                AgentTarget::SceneInspect(format!(
                    "{}: {} · health {}% ({}){}",
                    sub.name,
                    word.to_ascii_lowercase(),
                    sh.score,
                    sh.label(),
                    if sub.health.has_signal() {
                        ""
                    } else {
                        " · no signal yet"
                    }
                )),
                vw,
                h,
            );
        }
        let extra = snap.subagents.len().saturating_sub(3);
        for k in 0..extra.min(3) {
            let (sw, shh, px) = sprite_pixels(&["#"], |_, _, _| Some(('●', dim)));
            if let Some((job, _, _)) = sprite_job(
                &cam,
                [-4.8 + k as f32 * 0.7, 0.0, -2.2],
                0.6,
                3,
                sw,
                shh,
                px,
                None,
                vw,
                h,
            ) {
                jobs.push(job);
            }
        }
    }

    // Tool crates stacked on the left floor.
    {
        let crate_st = if t_fail > t_done && t_fail > 0 {
            err
        } else if t_pend + t_run > 0 && t_done == 0 {
            warn
        } else if t_done > 0 {
            ok
        } else {
            dim
        };
        let face_g = if t_fail > t_done && t_fail > 0 {
            '✗'
        } else if t_done > 0 {
            '✓'
        } else {
            '▣'
        };
        let crows: [&str; 5] = [
            ".CCCCCCC.",
            "CcCCCCCcC",
            "CCXXXXXCC",
            "CcCCCCCcC",
            ".CCCCCCC.",
        ];
        let spots: [V3; 3] = [
            [-4.2, 0.0, 2.6],
            [-2.9, 0.0, 3.1],
            [-3.55, 0.7, 2.85],
        ];
        let mut stack_top: Option<(i32, i32, i32, f32)> = None;
        for (i, cpos) in spots.iter().enumerate() {
            let front = i == 0;
            let (sw, shh, px) = sprite_pixels(&crows, |ch, cc, _r| match ch {
                'C' => Some(('█', wood)),
                'c' => Some(('▬', wood_dark)),
                'X' => {
                    if front && cc == 4 {
                        Some((face_g, crate_st))
                    } else {
                        Some(('█', wood))
                    }
                }
                _ => None,
            });
            if let Some((job, ax, ay)) =
                sprite_job(&cam, *cpos, 1.3, 5, sw, shh, px, Some(shadow_st), vw, h)
            {
                if i == 2 {
                    stack_top = Some((ax, ay, job.top_dy, job.depth));
                }
                jobs.push(job);
            }
        }
        if let Some((ax, ay, top, depth)) = stack_top {
            labels.push(SpriteLabel {
                depth,
                x: ax,
                y: ay - top - 2,
                text: label_text("TOOL CRATES", 18),
            });
        }
        push_reg(
            &mut reg,
            &cam,
            spots[0],
            AgentTarget::SceneInspect(format!(
                "Tool crates: {t_done} landed · {t_fail} cracked · {t_run} running · {t_pend} queued · {diff_files} diff sheets · {delegates} delegate parcels"
            )),
            vw,
            h,
        );
    }

    // Hourglass: the nearest delegation deadline, draining.
    {
        let cx = 1.9f32;
        let cz = 0.7f32;
        let f = lead_frac.unwrap_or(1.0).clamp(0.0, 1.0);
        let sand_col = if lead_frac.is_none() {
            dim
        } else if f > 0.5 {
            ok
        } else if f > 0.2 {
            warn
        } else {
            err
        };
        let hrows: [&str; 10] = [
            ".WWWWW.",
            "W.....W",
            "W.SSS.W",
            "W..S..W",
            "W..S..W",
            "W..S..W",
            "W..s..W",
            "W.sss.W",
            "W.sss.W",
            ".WWWWW.",
        ];
        let (sw, shh, px) = sprite_pixels(&hrows, |ch, _c, row| match ch {
            'W' => Some(('█', metal_st)),
            'S' => {
                // Top bulb empties from the neck upward as f drains.
                let depth_from_neck = (4 - row as i32).max(0) as f64;
                if lead_frac.is_some() && depth_from_neck < f * 3.0 + 0.5 {
                    Some(('█', sand_col))
                } else if lead_frac.is_none() && row == 2 {
                    Some(('█', dim))
                } else {
                    None
                }
            }
            's' => {
                let rise = (row as i32 - 6).max(0) as f64;
                if lead_frac.is_some() && rise < (1.0 - f) * 3.0 + 0.5 {
                    Some(('█', sand_col))
                } else {
                    None
                }
            }
            _ => None,
        });
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [cx, 0.0, cz], 2.2, 8, sw, shh, px, Some(shadow_st), vw, h)
        {
            labels.push(SpriteLabel {
                depth: job.depth,
                x: ax,
                y: ay - job.top_dy - 2,
                text: label_text(
                    &match lead_frac {
                        Some(fr) => format!(
                            "DEADLINE {}%",
                            (fr.clamp(0.0, 1.0) * 100.0).round() as u64
                        ),
                        None => "NO DEADLINE".to_string(),
                    },
                    18,
                ),
            });
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [cx, 0.85, cz],
            AgentTarget::SceneInspect(match lead_frac {
                Some(fr) => format!(
                    "Hourglass: nearest task budget {}% left — sand drains as time runs out",
                    (fr.clamp(0.0, 1.0) * 100.0).round() as u64
                ),
                None => "Hourglass: no delegation deadline being tracked".into(),
            }),
            vw,
            h,
        );
    }

    // Context tank: glass tower whose fill level is the context
    // window; the model orb floats over it; cost coins stack beside.
    {
        let filled = scene_frac_cells(used, total, 9);
        let fill_st = scene_pressure(ratio, pal);
        let fill_rows = (filled as f32 * 11.0 / 9.0).round() as i32;
        let trows: [&str; 13] = [
            ".WWWWWWW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WFFFFFW.",
            ".WWWWWWW.",
        ];
        let (sw, shh, px) = sprite_pixels(&trows, |ch, c, row| match ch {
            'W' => {
                if row == 0 || row == 12 {
                    Some(('█', glass_dark))
                } else if c == 1 {
                    Some(('▌', glass_st))
                } else if c == 7 {
                    Some(('▐', glass_st))
                } else {
                    Some(('█', glass_dark))
                }
            }
            'F' => {
                let from_bottom = 11 - row as i32;
                if from_bottom < fill_rows {
                    Some(('█', fill_st))
                } else {
                    None
                }
            }
            _ => None,
        });
        let mut orb_top: Option<(i32, i32, i32, f32)> = None;
        let orows: [&str; 3] = [".O.", "OCO", ".O."];
        let (ow, oh, opx) = sprite_pixels(&orows, |ch, _c, _r| match ch {
            'O' => Some(('█', metal_st)),
            'C' => Some(('◈', accent)),
            _ => None,
        });
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [4.6, 4.75, 2.3], 1.2, 4, ow, oh, opx, None, vw, h)
        {
            orb_top = Some((ax, ay, job.top_dy, job.depth));
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [4.6, 5.15, 2.3],
            AgentTarget::Model,
            vw,
            h,
        );
        if let Some((job, ax, ay)) =
            sprite_job(&cam, [4.6, 0.0, 2.3], 4.5, 11, sw, shh, px, Some(shadow_st), vw, h)
        {
            let (lx, ly, ldepth) = match orb_top {
                Some((ox, oy, ot, od)) => (ox, oy - ot - 2, od),
                None => (ax, ay - job.top_dy - 2, job.depth),
            };
            labels.push(SpriteLabel {
                depth: ldepth,
                x: lx,
                y: ly,
                text: label_text(
                    &format!(
                        "CONTEXT {}%",
                        (ratio.clamp(0.0, 1.0) * 100.0).round() as u64
                    ),
                    18,
                ),
            });
            jobs.push(job);
        }
        push_reg(
            &mut reg,
            &cam,
            [4.6, 2.25, 2.95],
            AgentTarget::SceneInspect(if total > 0 {
                format!(
                    "Context tank: {used} of {total} tokens used ({}% full)",
                    (ratio * 100.0).round() as u64
                )
            } else {
                "Context tank: no usage reported yet".into()
            }),
            vw,
            h,
        );
        match a.usage {
            None => {
                let (sw, shh, px) = sprite_pixels(&["#"], |_, _, _| Some(('○', dim)));
                if let Some((job, _, _)) = sprite_job(
                    &cam,
                    [3.55, 0.0, 3.0],
                    0.6,
                    3,
                    sw,
                    shh,
                    px,
                    None,
                    vw,
                    h,
                ) {
                    jobs.push(job);
                }
            }
            Some((_, _, cost)) if cost == 0.0 => {
                let (sw, shh, px) = sprite_pixels(&["#"], |_, _, _| Some(('●', ok)));
                if let Some((job, _, _)) = sprite_job(
                    &cam,
                    [3.55, 0.0, 3.0],
                    0.6,
                    3,
                    sw,
                    shh,
                    px,
                    None,
                    vw,
                    h,
                ) {
                    jobs.push(job);
                }
            }
            Some((_, _, cost)) => {
                let n = scene_log((cost * 100.0) as u64, 5);
                for k in 0..n {
                    let (sw, shh, px) =
                        sprite_pixels(&["#"], |_, _, _| Some(('●', warn)));
                    if let Some((job, _, _)) = sprite_job(
                        &cam,
                        [3.55, k as f32 * 0.22, 3.0],
                        0.6,
                        3,
                        sw,
                        shh,
                        px,
                        None,
                        vw,
                        h,
                    ) {
                        jobs.push(job);
                    }
                }
            }
        }
    }

    // The lead figure, centre stage: face, posture, prop in hand,
    // health hearts overhead, a speech bubble while it works, and
    // sweat when the sand runs low. Its nameplate carries the
    // current activity word — thinking, speaking, working.
    {
        let base: V3 = [0.0, 0.0, 1.6];
        let tool_running =
            matches!(snap.tool.as_ref().map(|t| t.state), Some(ToolSnapState::Running));
        let (eye_ch, torso_st, word): (char, Style, &str) =
            if matches!(a.state, State::Failed(_)) {
                ('✕', err, "FAILED")
            } else if sleeping {
                ('▬', dim, "ASLEEP")
            } else if failing {
                ('◒', err, "STRUGGLING")
            } else if snap.awaiting_permission {
                ('◎', warn, "NEEDS YOU")
            } else if tool_running {
                ('█', accent, "WORKING")
            } else if snap.thought_streaming {
                ('█', fg, "THINKING")
            } else if snap.message_streaming {
                ('█', fg, "SPEAKING")
            } else if snap.working {
                ('█', accent, "WORKING")
            } else if snap.system.is_some() {
                ('█', fg, "BUSY")
            } else {
                ('█', fg, "IDLE")
            };
        let torso_dark = if sleeping {
            dim
        } else {
            torso_st
        };
        let prop: Option<(char, Style)> = match &snap.tool {
            Some(t) => {
                let g = match t.kind.as_str() {
                    "read" | "search" => '⌕',
                    "edit" => '✎',
                    "delete" => '✗',
                    "move" => '⇄',
                    "execute" => '▶',
                    "think" => '∴',
                    "fetch" => '⇣',
                    _ => '•',
                };
                let st = match t.state {
                    ToolSnapState::Running => accent,
                    ToolSnapState::Done => ok,
                    ToolSnapState::Failed => err,
                    ToolSnapState::Pending => dim,
                };
                Some((g, st))
            }
            None => {
                if snap.plan.is_some() {
                    Some(('▤', accent))
                } else {
                    None
                }
            }
        };
        let mouth_ch = if sleeping { '▸' } else { '▬' };
        let (sw, shh, px) = figure_sprite(
            torso_st,
            torso_dark,
            eye_ch,
            mouth_ch,
            prop,
            false,
            skin_st,
            hair_st,
            dark_st,
            pants_st,
        );
        // Life signs appended above the head: health hearts and,
        // when the nearest deadline runs low, sweat drops.
        if let Some((mut job, ax, ay)) =
            sprite_job(&cam, base, 3.2, 11, sw, shh, px, Some(shadow_st), vw, h)
        {
            let top_dy = job.top_dy;
            for (i, ch) in health.glyphs().chars().enumerate() {
                let st = if ch == '♥' { health_st } else { dim };
                job.px.push(((i as i32) - 1, top_dy + 2, ch, st));
            }
            if sleeping {
                let ph = ((tick * 1.5) as usize) % 2;
                job.px.push((4, top_dy + 4 + ph as i32, 'z', dim));
                job.px.push((6, top_dy + 6 - ph as i32, 'z', dim));
            }
            if let Some(f) = lead_frac {
                let (n, st) = if f < 0.2 {
                    (2, err)
                } else if f < 0.5 {
                    (1, warn)
                } else {
                    (0, warn)
                };
                for k in 0..n {
                    job.px.push((5 + k, top_dy - 2 - k, '⋮', st));
                }
            }
            labels.push(SpriteLabel {
                depth: job.depth,
                x: ax,
                y: ay - top_dy - 4,
                text: label_text(&format!("{} · {word}", a.name()), 26),
            });
            jobs.push(job);
        }
        // Speech bubble: pulsing dots while thinking, text lines
        // while speaking, the tool glyph while a tool runs.
        let bubble_kind: Option<u8> = if tool_running {
            Some(2)
        } else if snap.thought_streaming {
            Some(0)
        } else if snap.message_streaming {
            Some(1)
        } else {
            None
        };
        if let Some(kind) = bubble_kind {
            let dots = 1 + ((tick * 1.5) as usize) % 3;
            let (brow_g, brow_st) = prop.unwrap_or(('•', accent));
            let brows: [&str; 5] = [
                ".BBBBBBB.",
                "B.......B",
                "B.XXXXXB.",
                "B.......B",
                "..BB.....",
            ];
            let bubble_st = Style::default().fg(mix(pal.fg, pal.bg, 0.25));
            let (sw, shh, px) = sprite_pixels(&brows, |ch, c, _r| match ch {
                'B' => Some(('▓', bubble_st)),
                'X' => match kind {
                    0 => {
                        if c >= 2 && (c - 2) < dots {
                            Some(('●', accent))
                        } else {
                            None
                        }
                    }
                    1 => Some(('▬', fg)),
                    _ => {
                        if c == 4 {
                            Some((brow_g, brow_st))
                        } else {
                            None
                        }
                    }
                },
                _ => None,
            });
            if let Some((job, _, _)) = sprite_job(
                &cam,
                [1.35, 3.15, 1.6],
                1.5,
                5,
                sw,
                shh,
                px,
                None,
                vw,
                h,
            ) {
                jobs.push(job);
            }
        }
        push_reg(
            &mut reg,
            &cam,
            [0.0, 2.3, 1.6],
            AgentTarget::SceneInspect(format!(
                "Lead health {}% ({}) — {} landed · {} failed · nearest deadline {}",
                health.score,
                health.label(),
                lead_succ,
                lead_fail,
                match lead_frac {
                    Some(f) => format!("{}% left", (f.clamp(0.0, 1.0) * 100.0).round() as u64),
                    None => "not tracked".into(),
                }
            )),
            vw,
            h,
        );
    }

    // Courier sprite: a gold envelope perpetually travelling the
    // path from the post (back-left) to the lead, trail behind it.
    {
        let phase = ((tick * 0.12) % 1.0) as f32;
        let from: V3 = [-5.8, 0.3, -6.5];
        let to: V3 = [0.0, 1.0, 1.6];
        let lerp = |t: f32| -> V3 {
            [
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t + (t * 3.14159).sin() * 0.35,
                from[2] + (to[2] - from[2]) * t,
            ]
        };
        for back in [0.05f32, 0.1] {
            if phase > back {
                let (sw, shh, px) =
                    sprite_pixels(&["#"], |_, _, _| Some(('·', dim)));
                if let Some((job, _, _)) = sprite_job(
                    &cam,
                    lerp(phase - back),
                    0.5,
                    3,
                    sw,
                    shh,
                    px,
                    None,
                    vw,
                    h,
                ) {
                    jobs.push(job);
                }
            }
        }
        let pos = lerp(phase);
        let erows: [&str; 4] = [".EEEEE.", "EFEFEFE", "EEEEEEE", ".EEEEE."];
        let (sw, shh, px) = sprite_pixels(&erows, |ch, _c, _r| match ch {
            'E' => Some(('█', gold)),
            'F' => Some(('▓', gold_dark)),
            _ => None,
        });
        if let Some((job, _, _)) =
            sprite_job(&cam, pos, 1.1, 4, sw, shh, px, None, vw, h)
        {
            jobs.push(job);
        }
        if snap.subagents.iter().any(|s| s.state == ToolSnapState::Running) {
            push_reg(
                &mut reg,
                &cam,
                pos,
                AgentTarget::SceneInspect(
                    "Courier: a delegated parcel is travelling to the lead".into(),
                ),
                vw,
                h,
            );
        }
    }

    // Paint back-to-front, then nameplates (near plates win).
    jobs.sort_by(|x, y| {
        y.depth
            .partial_cmp(&x.depth)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for job in &jobs {
        for (dx, dy, g, st) in &job.px {
            grid.set(job.anchor.0 + dx, job.anchor.1 - dy, *g, *st);
        }
    }
    labels.sort_by(|x, y| {
        y.depth
            .partial_cmp(&x.depth)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let label_st = Style::default()
        .fg(pal.fg)
        .bg(LABEL_BG)
        .add_modifier(Modifier::BOLD);
    for lab in &labels {
        let half = (lab.text.chars().count() as i32) / 2;
        for (i, ch) in lab.text.chars().enumerate() {
            grid.set(lab.x - half + i as i32, lab.y, ch, label_st);
        }
    }

    // Reticle: the operable object nearest screen centre.
    let (cx, cy) = ((vw / 2) as i32, (h / 2) as i32);
    let mut reticle: Option<AgentTarget> = None;
    let mut best_d = i32::MAX;
    let mut best_xy = (cx, cy);
    for (sx, sy, _d, t) in &reg {
        let dx = sx - cx;
        let dy2 = (sy - cy) * 2;
        let dist2 = dx * dx + dy2 * dy2;
        if dist2 < best_d {
            best_d = dist2;
            best_xy = (*sx, *sy);
            reticle = Some(t.clone());
        }
    }
    {
        let (bx, by) = best_xy;
        grid.set(bx, by, '+', gold);
        grid.set(bx - 1, by - 1, '┌', gold);
        grid.set(bx + 1, by - 1, '┐', gold);
        grid.set(bx - 1, by + 1, '└', gold);
        grid.set(bx + 1, by + 1, '┘', gold);
    }

    // Viewport rows: frame, detail strip, the 3D grid, pulse base.
    let mut rows: Vec<Row> = Vec::new();
    rows.push(Row {
        spans: vec![
            ("┌".into(), accent),
            ("─".repeat(vw.saturating_sub(2)), dim),
            ("┐".into(), accent),
        ],
        ..Default::default()
    });
    {
        let detail = app.scene_detail.clone().unwrap_or_else(|| {
            "click an object — or Ctrl+G: ←→ orbit · ↑↓ tilt · +− zoom · Enter operates centre"
                .to_string()
        });
        rows.push(Row::text(
            ellipsize(&format!("⌕ {detail}"), vw.saturating_sub(2)),
            Style::default().fg(pal.accent).add_modifier(Modifier::ITALIC),
        ));
    }
    for y in 0..h {
        let mut spans: Vec<(String, Style)> = Vec::new();
        let mut cur = String::new();
        let mut cur_st: Option<Style> = None;
        for (ch, st) in &grid.cells[y] {
            match cur_st {
                Some(s) if s == *st => cur.push(*ch),
                _ => {
                    if !cur.is_empty() {
                        spans.push((std::mem::take(&mut cur), cur_st.unwrap()));
                    }
                    cur_st = Some(*st);
                    cur.push(*ch);
                }
            }
        }
        if !cur.is_empty() {
            spans.push((cur, cur_st.unwrap_or_default()));
        }
        let buttons: Vec<(u16, u16, AgentTarget)> = reg
            .iter()
            .filter(|(sx, sy, _, _)| *sy == y as i32 && *sx >= 0 && (*sx as usize) < vw)
            .map(|(sx, _, _, t)| (*sx as u16, 1, t.clone()))
            .collect();
        rows.push(Row {
            spans,
            buttons,
            ..Default::default()
        });
    }
    {
        let inner_w = vw.saturating_sub(2);
        let pos = if inner_w > 0 {
            ((tick * 6.0) as usize) % inner_w
        } else {
            0
        };
        let bright = 3usize.min(inner_w.saturating_sub(pos));
        let mut s: Vec<(String, Style)> = vec![("└".into(), accent)];
        scene_push(&mut s, "─", pos, dim);
        scene_push(&mut s, "━", bright, accent);
        scene_push(&mut s, "─", inner_w - pos - bright, dim);
        s.push(("┘".into(), accent));
        rows.push(Row {
            spans: s,
            ..Default::default()
        });
    }
    (rows, reticle)
}
fn build_rows(app: &mut App, w: usize, panel_bg: Color) -> Vec<Row> {
    let pal = &app.theme.palette;
    // AV-81 Agent Face Theatre: sync the troupe from the transcript
    // snapshot before the immutable borrows below. The rows are
    // owned and join the transcript after the state banners.
    // Sync at any width so troupe transitions (celebrations,
    // worries) stay correct across resizes; only the rendering
    // narrows — full stage ≥24 cols, phone-width mini stage ≥12.
    let (stage_rows, stage_has_entries) = if app.preferences.avant.allows("AV-81")
        && !matches!(app.agent.state, State::NoAgent | State::Failed(_))
    {
        let snap = stage_snapshot(app);
        let has_entries = !app.agent.entries.is_empty();
        app.agent.faces.set_lead_name(app.agent.name());
        let tick = tick_secs();
        let stage = app.agent.faces.sync(&snap, tick);
        let luxe = app.preferences.avant.allows("AV-83");
        let activity = if snap.working { 1.0 } else { 0.25 };
        let rows = if w >= 24 {
            stage_rows(&stage, w, pal, tick, luxe, snap.plan, activity)
        } else if w >= 12 {
            mini_stage_rows(&stage, w, pal, tick, luxe)
        } else {
            Vec::new()
        };
        (rows, has_entries)
    } else {
        (Vec::new(), false)
    };
    let a = &app.agent;
    let working = a.is_working() || app.automation.busy();
    let dim = Style::default().fg(pal.popup_dim);
    let mut rows: Vec<Row> = Vec::new();
    let name = a.name();
    let show_diagnostics = app.diagnostics_loading || app.local_diagnostics.is_some();
    // These two states otherwise return before the transcript footer. Keep
    // diagnostics available even before an agent/session has been started.
    if show_diagnostics
        && (matches!(a.state, State::NoAgent)
            || (a.entries.is_empty() && !matches!(a.state, State::Failed(_))))
    {
        return diagnostic_rows(&*app, w, panel_bg);
    }

    match &a.state {
        State::NoAgent => {
            rows.push(Row::blank());
            rows.push(Row::text(
                "✦ No AI agent is selected",
                bold(Style::default().fg(pal.logo[0])),
            ));
            rows.push(Row::blank());
            for line in wrap_text(
                "Select the built-in agent in AI settings; no external agent installation is needed.",
                w,
            ) {
                rows.push(Row::text(line, dim));
            }
            rows.push(Row::blank());
            let label = " ⚙ AI settings ";
            rows.push(Row {
                spans: vec![(label.into(), bold(fgbg(pal.accent_fg, pal.accent)))],
                buttons: vec![(0, width(label), AgentTarget::Settings)],
                ..Default::default()
            });
            { let (scene_rows, reticle) = system_scene_rows(app, w, pal); app.layout.scene_reticle = reticle; rows.extend(scene_rows); }
            return rows;
        }
        State::Failed(msg) => {
            rows.push(Row::blank());
            for line in msg.lines() {
                for l in wrap_text(line, w) {
                    rows.push(Row::text(l, Style::default().fg(pal.error)));
                }
            }
            rows.push(Row::blank());
            let retry_label = " ⟳ Retry ";
            let settings_label = " ⚙ AI settings ";
            let rw = width(retry_label);
            let sw = width(settings_label);
            let mut buttons = vec![(0, rw, AgentTarget::Retry)];
            let mut spans = vec![(retry_label.into(), bold(fgbg(pal.accent_fg, pal.accent)))];
            if (rw + 1 + sw) as usize <= w {
                spans.push((" ".into(), Style::default()));
                spans.push((
                    settings_label.into(),
                    fgbg(pal.fg, mix(panel_bg, pal.fg, 0.12)),
                ));
                buttons.push((rw + 1, sw, AgentTarget::Settings));
            }
            rows.push(Row {
                spans,
                buttons,
                ..Default::default()
            });
            if !a.entries.is_empty() {
                rows.push(Row::blank());
            }
        }
        _ => {}
    }

    let mut presentation_shown = !stage_rows.is_empty();
    if !stage_rows.is_empty() {
        rows.extend(stage_rows);
        if stage_has_entries {
            rows.push(Row::blank());
        }
    }

    // AV-81 overwatch strip: live supervision counts under the
    // stage, so queued/running/stalled workers stay visible even
    // when they have no delegate card in the transcript. (Overwatch
    // notices already flow through Entry::Notice → worried/alert
    // faces; this strip makes the standing counts legible.)
    if presentation_shown {
        use crate::supervision::Status as TaskStatus;
        let mut running = 0usize;
        let mut queued = 0usize;
        let mut waiting = 0usize;
        let mut troubled = 0usize;
        for r in &app.automation.overwatch.records {
            match r.status {
                TaskStatus::Running => running += 1,
                TaskStatus::Queued => queued += 1,
                TaskStatus::WaitingChild | TaskStatus::WaitingPermission => waiting += 1,
                TaskStatus::Stalled | TaskStatus::Orphaned => troubled += 1,
                _ => {}
            }
        }
        if running + queued + waiting + troubled > 0 {
            let mut parts: Vec<String> = vec![format!("{running} running")];
            if queued > 0 {
                parts.push(format!("{queued} queued"));
            }
            if waiting > 0 {
                parts.push(format!("{waiting} waiting"));
            }
            if troubled > 0 {
                parts.push(format!("{troubled} troubled"));
            }
            let st = if troubled > 0 {
                Style::default().fg(pal.error)
            } else {
                Style::default().fg(pal.popup_dim)
            };
            rows.push(Row::text(
                ellipsize(&format!("◎ overwatch · {}", parts.join(" · ")), w),
                st,
            ));
            // AV-81 overwatch detail: the liveliest few live tasks,
            // troubled first, with elapsed/budget seconds.
            if w >= 24 {
                let rank = |s: TaskStatus| -> u8 {
                    match s {
                        TaskStatus::Stalled | TaskStatus::Orphaned => 0,
                        TaskStatus::Running => 1,
                        TaskStatus::Queued => 2,
                        TaskStatus::WaitingChild | TaskStatus::WaitingPermission => 3,
                        _ => 4,
                    }
                };
                let mut live: Vec<&crate::supervision::Record> = app
                    .automation
                    .overwatch
                    .records
                    .iter()
                    .filter(|r| rank(r.status) < 4)
                    .collect();
                live.sort_by_key(|r| rank(r.status));
                let total_live = live.len();
                for r in live.iter().take(3) {
                    let status = match r.status {
                        TaskStatus::Running => "running",
                        TaskStatus::Queued => "queued",
                        TaskStatus::WaitingChild => "waiting child",
                        TaskStatus::WaitingPermission => "waiting permission",
                        TaskStatus::Stalled => "STALLED",
                        TaskStatus::Orphaned => "ORPHANED",
                        _ => "?",
                    };
                    let remaining = r
                        .deadline
                        .saturating_duration_since(std::time::Instant::now())
                        .as_secs();
                    let line = format!(
                        "  #{} {status} · {} · {}s · {}s left",
                        r.task_id,
                        ellipsize(&r.agent, 18),
                        r.elapsed_seconds,
                        remaining,
                    );
                    let st = if rank(r.status) == 0 {
                        Style::default().fg(pal.error)
                    } else {
                        Style::default().fg(pal.popup_dim)
                    };
                    rows.push(Row::text(ellipsize(&line, w), st));
                }
                if total_live > 3 {
                    rows.push(Row::text(
                        format!("  +{} more overwatch tasks", total_live - 3),
                        Style::default()
                            .fg(pal.popup_dim)
                            .add_modifier(Modifier::ITALIC),
                    ));
                }
            }
        }
    }

    // AV-81 status ticker: recent system status events marquee
    // under the stage — Waiting/Stalled/Switching history stays
    // legible next to the faces reacting to it.
    if presentation_shown {
        let history: Vec<String> = a.status_history.iter().cloned().collect();
        if let Some(line) = crate::avant::faces::ticker_line(&history, tick_secs(), w)
            && !line.trim().is_empty()
        {
            rows.push(Row::text(
                ellipsize(&format!("◍ {line}"), w),
                Style::default().fg(pal.popup_dim),
            ));
        }
    }

    // AV-82 Paper Post Couriers: the user's paper travels from the
    // post through each delegated sub-agent to the lead; a running
    // courier animates the envelope along the route. Built fresh
    // every frame (it moves with the tick); no couriers, no route.
    if app.preferences.avant.allows("AV-82")
        && w >= 24
        && !matches!(a.state, State::NoAgent | State::Failed(_))
    {
        let couriers: Vec<crate::avant::paper_post::CourierSnap> = a
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Tool(t) if is_delegate_card(t) => {
                    Some(crate::avant::paper_post::CourierSnap {
                        name: sub_label(t),
                        carrying: t.status == ToolStatus::Running,
                    })
                }
                _ => None,
            })
            .collect();
        if let Some(route) =
            crate::avant::paper_post::courier_route("post", &couriers, &name, tick_secs())
        {
            let carrying = couriers.iter().any(|c| c.carrying);
            let st = if carrying {
                Style::default().fg(pal.accent)
            } else {
                Style::default().fg(pal.popup_dim)
            };
            let route_text = ellipsize(&route, w);
            // AV-83: plasma route with a gold envelope in transit.
            let spans = if app.preferences.avant.allows("AV-83") {
                let tick = tick_secs();
                // Vectorball trail: a dotted wake fading behind the
                // envelope over the cells it just crossed.
                let env_x = route_text
                    .chars()
                    .position(|c| c == crate::avant::paper_post::ENVELOPE);
                route_text
                    .chars()
                    .enumerate()
                    .map(|(x, c)| {
                        if c == crate::avant::paper_post::ENVELOPE {
                            (
                                c.to_string(),
                                bold(Style::default().fg(Color::Rgb(255, 214, 64))),
                            )
                        } else if let Some(ex) = env_x
                            && ex > x
                            && ex - x <= 2
                            && c == '─'
                        {
                            let (r, g, b) = crate::avant::demoscene::dim_rgb(
                                crate::avant::demoscene::plasma_color(x as f64, 3.0, tick),
                                0.45,
                            );
                            (
                                crate::avant::demoscene::trail_glyph(ex - x).to_string(),
                                Style::default().fg(Color::Rgb(r, g, b)),
                            )
                        } else {
                            let (r, g, b) = crate::avant::demoscene::dim_rgb(
                                crate::avant::demoscene::plasma_color(x as f64, 3.0, tick),
                                0.85,
                            );
                            (c.to_string(), Style::default().fg(Color::Rgb(r, g, b)))
                        }
                    })
                    .collect()
            } else {
                vec![(route_text, st)]
            };
            rows.push(Row {
                spans,
                ..Default::default()
            });
            presentation_shown = true;
            // AV-82 instrumentation: current leg + satchel states
            // under the route (or the delivered stamp).
            if w >= 32
                && let Some(detail) =
                    crate::avant::paper_post::route_detail(&couriers, &name, tick_secs())
            {
                rows.push(Row::text(
                    ellipsize(&detail, w),
                    Style::default().fg(pal.popup_dim),
                ));
            }
        }
    }

    // AV-83 raster divider: a copper gradient rule closing the
    // presentation stack (diamond-hearted) above the transcript.
    if presentation_shown && w >= 16 && app.preferences.avant.allows("AV-83") {
        let tick = tick_secs();
        let mid = w / 2;
        let spans: Vec<(String, Style)> = (0..w)
            .map(|x| {
                if x == mid {
                    let (r, g, b) = crate::avant::demoscene::chrome_color(tick, x);
                    ("◆".to_string(), Style::default().fg(Color::Rgb(r, g, b)))
                } else {
                    let (r, g, b) = crate::avant::demoscene::copper_color(tick, x, 0);
                    ("─".to_string(), Style::default().fg(Color::Rgb(r, g, b)))
                }
            })
            .collect();
        rows.push(Row {
            spans,
            ..Default::default()
        });
    }

    // AV-83 readout strip: the scene's vital signs — part name,
    // frame counter, and tick clock under the raster rule.
    if presentation_shown && w >= 32 && app.preferences.avant.allows("AV-83") {
        let tick = tick_secs();
        let secs = (tick as u64) % 86_400;
        let text = format!(
            "◈ {:02}:{:02}:{:02} · frame {:07} · palette {} · tick {:.1}s",
            secs / 3600,
            (secs % 3600) / 60,
            secs % 60,
            crate::avant::demoscene::frame_counter(tick),
            crate::avant::demoscene::palette_name(tick),
            tick % 3600.0,
        );
        rows.push(Row::text(
            ellipsize(&text, w),
            Style::default()
                .fg(pal.popup_dim)
                .add_modifier(Modifier::ITALIC),
        ));
    }

    if a.entries.is_empty() && !matches!(a.state, State::Failed(_)) {
        rows.push(Row::blank());
        rows.push(Row::text(
            format!("✦ Ask {name} anything about your code."),
            bold(Style::default().fg(pal.fg)),
        ));
        rows.push(Row::blank());
        let desc = if a.options.read_only {
            "It can inspect and analyze your project. It cannot edit, create files, run commands or start software while read-only."
        } else if a.spec.as_ref().is_some_and(|s| s.builtin) {
            "It can read and edit your project, create folders and whole programs, and find and run software on this machine. Its edits show up in the editor with change bars, and Ctrl+Z (↶) undoes them."
        } else {
            "It can read and edit your project. Its edits show up in the editor with change bars, and Ctrl+Z (↶) undoes them."
        };
        for l in wrap_text(desc, w) {
            rows.push(Row::text(l, dim));
        }
        if a.spec.as_ref().is_some_and(|s| s.builtin) {
            rows.push(Row::blank());
            let privacy = if a.options.uses_local() {
                "On-device ONNX inference: prompts and project content stay on this machine; no key and no network."
            } else {
                "Prompts and project content are sent to the configured model provider; avoid sharing secrets."
            };
            for l in wrap_text(privacy, w) {
                rows.push(Row::text(l, dim));
            }
        }
        rows.push(Row::blank());
        let file = app
            .editor()
            .and_then(|e| e.doc.path.as_ref().map(|_| e.doc.name()));
        let suggestions: Vec<String> = match file {
            Some(f) => vec![
                format!("Explain what {f} does"),
                format!("Find bugs in {f}"),
                format!("Write tests for {f}"),
                "Summarize this project".into(),
            ],
            None => vec![
                "Summarize this project".into(),
                "What should I work on next?".into(),
            ],
        };
        for s in suggestions {
            let label = ellipsize(&format!(" › {s} "), w);
            let lw = width(&label).min(w as u16);
            rows.push(Row {
                spans: vec![(label, fgbg(pal.fg, mix(panel_bg, pal.fg, 0.08)))],
                buttons: vec![(0, lw, AgentTarget::Suggest(s))],
                ..Default::default()
            });
            rows.push(Row::blank());
        }
        if a.state == State::Starting {
            rows.push(Row::text(
                format!("{} Starting {name}…", spinner()),
                Style::default().fg(pal.accent),
            ));
        }
        { let (scene_rows, reticle) = system_scene_rows(app, w, pal); app.layout.scene_reticle = reticle; rows.extend(scene_rows); }
        return rows;
    }

    rows.append(&mut cached_entry_rows(app, w, panel_bg, working, dim));
    if working && !a.entries.is_empty() {
        let secs = a.turn_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        rows.push(Row::blank());
        let status_line = match a.status_text.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(detail) => format!("{} {name} is working · {detail} ({secs}s)", spinner()),
            None => format!("{} {name} is working… {secs}s", spinner()),
        };
        for l in wrap_text(&status_line, w) {
            rows.push(Row::text(l, Style::default().fg(pal.accent)));
        }
    } else if let Some((used, _, cost)) = a.usage {
        let price = if cost == 0.0 {
            "free".to_string()
        } else {
            format!("${cost:.4}")
        };
        let k = if used >= 1000 {
            format!("{:.1}k", used as f64 / 1000.0)
        } else {
            used.to_string()
        };
        rows.push(Row::text(format!("— {price} · {k} tokens in context"), dim));
    }
    // Whole-system physical scene: every subsystem as objects in
    // the room (jars, crates, tanks, levers), glyphs only.
    { let (scene_rows, reticle) = system_scene_rows(app, w, pal); app.layout.scene_reticle = reticle; rows.extend(scene_rows); }
    if show_diagnostics {
        rows.extend(diagnostic_rows(&*app, w, panel_bg));
    }
    rows
}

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
    app.layout
        .agent_targets
        .push((Rect::new(rx, inner.y, width(" ⚙ "), 1), AgentTarget::Settings));
    let rx = rx + width(" ⚙ ");
    put(buf, rx, inner.y, " 📋 ", fgbg(pal.fg, head_bg), head.right());
    app.layout
        .agent_targets
        .push((Rect::new(rx, inner.y, width(" 📋 "), 1), AgentTarget::CopyAll));
    let rx = rx + width(" 📋 ");
    let rx = if diagnostics_in_header {
        put(buf, rx, inner.y, " 🔍 ", fgbg(pal.fg, head_bg), head.right());
        app.layout
            .agent_targets
            .push((Rect::new(rx, inner.y, width(" 🔍 "), 1), AgentTarget::Diagnostics));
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
    app.layout
        .agent_targets
        .push((Rect::new(rx, inner.y, width(" + New "), 1), AgentTarget::NewChat));
    let rx = rx + width(" + New ");
    let expand_glyph = if app.agent_expanded { "⤡" } else { "⤢" };
    let expand_label = format!(" {expand_glyph} ");
    put(buf, rx, inner.y, &expand_label, fgbg(pal.fg, head_bg), head.right());
    app.layout
        .agent_targets
        .push((Rect::new(rx, inner.y, width(&expand_label), 1), AgentTarget::Expand));
    let rx = rx + width(&expand_label);
    put(
        buf,
        rx,
        inner.y,
        " ✕ ",
        fgbg(pal.fg, head_bg),
        head.right(),
    );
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
        .map(|r| r.spans.iter().map(|(s, _)| s.as_str()).collect::<String>().trim_end().to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_text_slices_columns_across_rows() {
        let rows = vec![
            Row::text("abcdefghijkl", Style::default()),
            Row::blank(),
            Row::text("hijklm", Style::default()),
        ];
        let sel = AgentSelection { start: (0, 4), end: (2, 3) };
        assert_eq!(selection_text(&rows, sel, 10), "efghij\n\nhij");

        let sel = AgentSelection { start: (2, 2), end: (2, 4) };
        assert_eq!(selection_text(&rows, sel, 10), "jk");

        // Backwards drags select the same text.
        let sel = AgentSelection { start: (2, 1), end: (0, 2) };
        assert_eq!(selection_text(&rows, sel, 10), "cdefghij\n\nh");
    }

    #[test]
    fn wrap_styled_preserves_indent_across_long_hard_broken_tokens() {
        let segs = vec![
            ("• ".to_string(), Style::default()),
            (
                "[https://example.invalid/v1/chat/completions](https://example.invalid/v1/chat/completions)".to_string(),
                Style::default(),
            ),
        ];
        let wrapped = wrap_styled(&segs, 20, "  ");
        assert!(wrapped.len() >= 3);
        for (idx, line) in wrapped.iter().enumerate() {
            let line_width: usize = line
                .iter()
                .map(|(s, _)| UnicodeWidthStr::width(s.as_str()))
                .sum();
            assert!(line_width <= 20, "line {idx} exceeded width: {line_width}");
            if idx > 0 {
                assert_eq!(line[0].0, "  ", "continuation line {idx} lost indent");
            }
        }
    }

    #[test]
    fn inline_md_parses_code_bold_and_italic_and_normalizes_tabs() {
        let base = Style::default();
        let code = Style::default().fg(Color::Cyan);
        let spans = inline_md("use `foo\tbar`, **bold**, and *italic*", base, code);
        assert!(spans.iter().any(|(s, st)| s == "foo bar" && *st == code));
        assert!(
            spans
                .iter()
                .any(|(s, st)| s == "bold" && st.add_modifier == Modifier::BOLD)
        );
        assert!(
            spans
                .iter()
                .any(|(s, st)| s == "italic" && st.add_modifier == Modifier::ITALIC)
        );
    }

    #[test]
    fn system_scene_is_physical_and_fits_every_width() {
        let root = std::env::temp_dir().join(format!("termed-scene-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let app = App::new(root.clone(), vec![], "Visual Studio Dark", false);
        for w in [12usize, 24, 28, 44, 80, 140] {
            let (rows, _reticle) = system_scene_rows(&app, w, &app.theme.palette);
            assert!(!rows.is_empty(), "scene empty at width {w}");
            assert!(
                rows[0].spans[0].0.starts_with('┌'),
                "3D viewport frame missing at width {w}"
            );
            for (ri, row) in rows.iter().enumerate() {
                let text: String = row.spans.iter().map(|(s, _)| s.as_str()).collect();
                let width: usize = row
                    .spans
                    .iter()
                    .map(|(s, _)| UnicodeWidthStr::width(s.as_str()))
                    .sum();
                assert!(width <= w, "row width {width} > {w}: {text:?}");
                // Objectified, never textual: letters/digits may
                // appear only in nameplate spans (the LABEL_BG
                // plate style) and the detail strip (row 1) — the
                // 3D world itself is glyphs and fill.
                if ri != 1 {
                    let label_st = Style::default()
                        .fg(app.theme.palette.fg)
                        .bg(LABEL_BG)
                        .add_modifier(Modifier::BOLD);
                    for (span_text, span_st) in &row.spans {
                        if span_text.chars().any(|c| c.is_alphanumeric()) {
                            assert_eq!(
                                *span_st, label_st,
                                "non-label span carries text at width {w}: {span_text:?}"
                            );
                        }
                    }
                }
            }
        }
        // Elaborate at width: frame + detail + 24-row 3D
        // viewport + scanning base = 27 rows.
        assert!(
            system_scene_rows(&app, 140, &app.theme.palette).0.len() >= 27,
            "wide scene should have at least 27 physical rows"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
