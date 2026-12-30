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

/// Proportional segmented bar over `parts` (count, style) pairs.
fn scene_stacked(
    spans: &mut Vec<(String, Style)>,
    parts: &[(usize, Style)],
    width: usize,
    empty_st: Style,
) {
    let total: usize = parts.iter().map(|(n, _)| *n).sum();
    if total == 0 || width == 0 {
        scene_meter(spans, 0, width, empty_st, empty_st);
        return;
    }
    let mut prev = 0usize;
    let mut acc = 0usize;
    for (i, (count, st)) in parts.iter().enumerate() {
        acc += *count;
        let upto = if i + 1 == parts.len() {
            width
        } else {
            ((acc * width + total / 2) / total).min(width)
        }
        .max(prev);
        scene_push(spans, "▰", upto - prev, *st);
        prev = upto;
    }
}

/// Repeated physical cells for a count, capped with an ellipsis
/// stud when the real pile is bigger than the shelf.
fn scene_cells(
    spans: &mut Vec<(String, Style)>,
    count: usize,
    cap: usize,
    glyph: &str,
    st: Style,
    empty_st: Style,
) {
    if count == 0 {
        spans.push(("○".into(), empty_st));
        return;
    }
    scene_push(spans, glyph, count.min(cap), st);
    if count > cap {
        spans.push(("…".into(), empty_st));
    }
}

fn scene_toggle(spans: &mut Vec<(String, Style)>, on: bool, on_st: Style, off_st: Style) {
    spans.push((if on { "●".into() } else { "○".into() }, if on { on_st } else { off_st }));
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

fn scene_fit(spans: Vec<(String, Style)>, w: usize) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mut used = 0usize;
    for (s, st) in spans {
        if used >= w {
            break;
        }
        let mut cur = String::new();
        for ch in s.chars() {
            let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
            if used + cw > w {
                break;
            }
            cur.push(ch);
            used += cw;
        }
        if !cur.is_empty() {
            out.push((cur, st));
        }
    }
    out
}

/// Whole-system scene: the operating state of every subsystem as
/// physical objects arranged around the cast — task jars on the
/// overwatch shelf, crates for tool outcomes, a draining context
/// tank, plugin machines with status lamps, editor sheets, terminal
/// wells, policy levers and inference hardware. Glyphs only; no
/// text blocks, no digits.
fn system_scene_rows(app: &App, w: usize, pal: &Palette) -> Vec<Row> {
    if w < 12 {
        return Vec::new();
    }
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
    let wide = w >= 44;
    let med = w >= 28;
    let bar_w = if wide { 16 } else if med { 12 } else { 7 };
    let pulse = ((tick * 1.5) as usize) % 2 == 0;

    // One pass over the transcript: flow, tool outcomes, diffs,
    // the latest plan, permissions and notices — the raw material
    // the scene is built from.
    let (mut users, mut agents, mut thoughts) = (0usize, 0usize, 0usize);
    let (mut notices, mut notice_err) = (0usize, 0usize);
    let (mut perms, mut perm_done, mut perm_options) = (0usize, 0usize, 0usize);
    let (mut t_done, mut t_fail, mut t_run, mut t_pend) = (0usize, 0usize, 0usize, 0usize);
    let (mut lead_succ, mut lead_fail) = (0u64, 0u64);
    let (mut delegates, mut diff_files, mut locations) = (0usize, 0usize, 0usize);
    // Tool rack by kind (read/edit/delete/move/search/execute/think/fetch/other)
    // and diff sheet volume (added/removed bytes, log-scaled on stage).
    let mut kind_done = [0usize; 9];
    let mut kind_fail = [0usize; 9];
    let (mut diff_add, mut diff_del) = (0usize, 0usize);
    let mut last_err_idx: Option<usize> = None;
    let mut plan = (0usize, 0usize, 0usize); // done, running, pending (latest plan)
    let mut plan_items: Vec<PlanStatus> = Vec::new();
    let mut have_plan = false;
    for (idx, e) in a.entries.iter().enumerate() {
        match e {
            Entry::User(_) => users += 1,
            Entry::Agent(_) => agents += 1,
            Entry::Thought(_) => thoughts += 1,
            Entry::Notice { error, .. } => {
                notices += 1;
                if *error {
                    notice_err += 1;
                    last_err_idx = Some(idx);
                }
            }
            Entry::Permission(p) => {
                perms += 1;
                perm_options += p.options.len();
                if p.chosen.is_some() {
                    perm_done += 1;
                }
            }
            Entry::Plan(items) => {
                have_plan = true;
                plan = (0, 0, 0);
                plan_items = items.iter().map(|(_, s)| s.clone()).collect();
                for (_, s) in items {
                    match s {
                        PlanStatus::Done => plan.0 += 1,
                        PlanStatus::Running => plan.1 += 1,
                        PlanStatus::Pending => plan.2 += 1,
                    }
                }
            }
            Entry::Tool(t) => {
                diff_files += t.diffs.len();
                locations += t.locations.len();
                for d in &t.diffs {
                    diff_add += d.new.len();
                    if let Some(old) = &d.old {
                        diff_del += old.len();
                    }
                }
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
        }
    }
    let snap = stage_snapshot(app);
    let recent_err = last_err_idx.is_some_and(|i| i + 5 >= a.entries.len());
    let (_, _, lead_frac) = overwatch_health(&app.automation.overwatch.records, None);
    let health_inputs = crate::avant::faces::HealthInputs {
        successes: lead_succ,
        failures: lead_fail,
        deadline_frac: lead_frac,
    };
    let health = crate::avant::faces::agent_health(&health_inputs);
    let health_hearts = if health_inputs.has_signal() {
        (health.glyphs().to_string(), health_band_style(health.band, pal))
    } else {
        ("♡♡♡".to_string(), dim)
    };

    let mut rows: Vec<Row> = Vec::new();
    let mut push = |spans: Vec<(String, Style)>| {
        rows.push(Row {
            spans: scene_fit(spans, w),
            ..Default::default()
        });
    };

    // Physical bodies: the cast as little figures standing in the
    // room — hearts over heads tinted by health, heads bowed or
    // sweating under deadline pressure, torsos slumped when
    // failing, arms holding the current tool, satchels on the
    // helpers, feet shuffling while work runs, long shadows as
    // the budget drains. Extra sub-agents wait as dim shadows.
    {
        use crate::avant::faces::{HealthBand, SystemMood, ToolSnapState};
        let sleeping = !a.is_working() && a.idle_for() >= Duration::from_secs(25);
        let failing = health.band == HealthBand::Failing;
        let tool_running =
            matches!(snap.tool.as_ref().map(|t| t.state), Some(ToolSnapState::Running));
        let (mut head_g, mut head_st): (&str, Style) = ("●", fg);
        if matches!(a.state, State::Failed(_)) {
            head_g = "✕";
            head_st = err_bold;
        } else if sleeping {
            head_g = "☾";
            head_st = dim;
        } else if failing {
            head_g = "◒";
            head_st = err;
        } else if snap.awaiting_permission {
            head_g = "◎";
            head_st = warn;
        } else {
            match snap.system {
                Some(SystemMood::Stalled) => {
                    head_g = "✕";
                    head_st = err_bold;
                }
                Some(SystemMood::Starting) | Some(SystemMood::Switching) => {
                    head_g = "◐";
                    head_st = warn;
                }
                Some(SystemMood::Busy) => {
                    head_g = spinner();
                    head_st = fg;
                }
                Some(SystemMood::Waiting) => {
                    head_g = "◌";
                    head_st = dim;
                }
                None => {
                    if tool_running {
                        head_g = "◉";
                        head_st = accent;
                    } else if snap.thought_streaming {
                        head_g = "◌";
                        head_st = fg;
                    } else if snap.message_streaming {
                        head_g = "●";
                        head_st = fg;
                    } else if snap.working {
                        head_g = spinner();
                        head_st = accent;
                    }
                }
            }
        }
        let (torso_s, torso_st): (&str, Style) = if sleeping {
            ("╲╱", dim)
        } else if failing {
            ("╲╱", err)
        } else if tool_running {
            ("╱│", accent)
        } else if snap.plan.is_some_and(|(d, t, _)| t > 0 && d == t) {
            ("││", ok)
        } else {
            ("││", fg)
        };
        let arm_l: &str = if sleeping || failing {
            "╲"
        } else if snap.working {
            "╱"
        } else {
            "│"
        };
        let (prop_g, prop_st): (&str, Style) = match &snap.tool {
            Some(t) => {
                let g = match t.kind.as_str() {
                    "read" | "search" => "⌕",
                    "edit" => "✎",
                    "delete" => "✗",
                    "move" => "⇄",
                    "execute" => "▶",
                    "think" => "∴",
                    "fetch" => "⇣",
                    _ => "•",
                };
                let st = match t.state {
                    ToolSnapState::Running => accent,
                    ToolSnapState::Done => ok,
                    ToolSnapState::Failed => err,
                    ToolSnapState::Pending => dim,
                };
                (g, st)
            }
            None => {
                if snap.plan.is_some() {
                    ("▤", accent)
                } else {
                    ("·", dim)
                }
            }
        };
        let drops: &str = match lead_frac {
            Some(f) if f < 0.2 => "⋮⋮",
            Some(f) if f < 0.5 => "⋮",
            _ => "",
        };
        let drop_st = if lead_frac.is_some_and(|f| f < 0.2) { err } else { warn };
        let shadow_n = lead_frac
            .map(|f| ((1.0 - f.clamp(0.0, 1.0)) * 3.0).round() as usize)
            .unwrap_or(0);
        let feet_s: &str = if failing {
            "┬┬"
        } else if tool_running {
            if pulse { "┴╱" } else { "╱┴" }
        } else {
            "┴┴"
        };
        let feet_st = if failing {
            err
        } else if tool_running {
            accent
        } else {
            fg
        };

        let mut body: [Vec<(String, Style)>; 4] =
            [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let pad = |used: usize, slot: usize| " ".repeat(slot.saturating_sub(used));
        // Lead figure (7 cells wide).
        body[0].push((health_hearts.0.clone(), health_hearts.1));
        body[0].push((pad(3, 7), dim));
        body[1].push((head_g.into(), head_st));
        if !drops.is_empty() {
            body[1].push((drops.to_string(), drop_st));
        }
        body[1].push((
            pad(head_g.chars().count() + drops.chars().count(), 7),
            dim,
        ));
        body[2].push((arm_l.into(), torso_st));
        body[2].push((torso_s.into(), torso_st));
        body[2].push((prop_g.into(), prop_st));
        body[2].push((pad(4, 7), dim));
        body[3].push((feet_s.into(), feet_st));
        if shadow_n > 0 {
            body[3].push(("─".repeat(shadow_n), dim));
        }
        body[3].push((pad(2 + shadow_n, 7), dim));
        // Helper figures (5 cells each): satchel in hand.
        for sub in snap.subagents.iter().take(3) {
            for r in body.iter_mut() {
                r.push((" ".into(), dim));
            }
            let sh = crate::avant::faces::agent_health(&sub.health);
            let bonded = sub.health.has_signal();
            let (heart_g, heart_st): (&str, Style) = if bonded {
                (
                    if sh.band == HealthBand::Failing { "♡" } else { "♥" },
                    health_band_style(sh.band, pal),
                )
            } else {
                ("♡", dim)
            };
            body[0].push((heart_g.into(), heart_st));
            body[0].push((pad(1, 5), dim));
            let (shead_g, shead_st): (&str, Style) = match sub.state {
                ToolSnapState::Pending => ("○", dim),
                ToolSnapState::Running => (if pulse { "◉" } else { "●" }, accent),
                ToolSnapState::Done => ("●", ok),
                ToolSnapState::Failed => ("✕", err),
            };
            body[1].push((shead_g.into(), shead_st));
            body[1].push((pad(1, 5), dim));
            let (sarm, storso, sprop, sst): (&str, &str, &str, Style) = match sub.state {
                ToolSnapState::Pending => ("│", "│·", "▢", dim),
                ToolSnapState::Running => ("╱", "╱│", "▣", accent),
                ToolSnapState::Done => ("│", "││", "✓", ok),
                ToolSnapState::Failed => ("╲", "╲╱", "✗", err),
            };
            body[2].push((sarm.into(), sst));
            body[2].push((storso.into(), sst));
            body[2].push((sprop.into(), sst));
            body[2].push((pad(4, 5), dim));
            let (sfeet_g, sfeet_st): (&str, Style) = match sub.state {
                ToolSnapState::Running => (if pulse { "┴╱" } else { "╱┴" }, accent),
                ToolSnapState::Done => ("┴┴", ok),
                ToolSnapState::Failed => ("┬┬", err),
                ToolSnapState::Pending => ("┴┴", dim),
            };
            body[3].push((sfeet_g.into(), sfeet_st));
            body[3].push((pad(2, 5), dim));
        }
        let extra_subs = snap.subagents.len().saturating_sub(3);
        if extra_subs > 0 {
            body[3].push(("○".repeat(extra_subs.min(4)), dim));
        }
        let prefixes = ["✦ ", "  ", "  ", "  "];
        for (i, row) in body.into_iter().enumerate() {
            let mut s: Vec<(String, Style)> =
                vec![(prefixes[i].into(), if i == 0 { bold(accent) } else { dim })];
            s.extend(row);
            push(s);
        }
    }

    // ✦ The lead's body: state lamp, process heartbeat, permission
    // bell, queued letter, session ring, silent-model cracks;
    // then the transcript flow behind them.
    {
        let mut s: Vec<(String, Style)> = vec![("✦ ".into(), bold(accent))];
        let (g, st) = match &a.state {
            State::Idle => ("○", dim),
            State::NoAgent => ("⊘", dim),
            State::Starting => (spinner(), accent),
            State::Ready => ("●", fg),
            State::Working => (spinner(), accent),
            State::Failed(_) => ("✕", err_bold),
        };
        s.push((g.into(), st));
        s.push((" ".into(), dim));
        s.push(health_hearts);
        s.push((" ".into(), dim));
        scene_toggle(&mut s, a.running(), accent, dim);
        if a.pending_permission().is_some() {
            s.push(("!".into(), err_bold));
        } else {
            s.push(("·".into(), dim));
        }
        s.push((
            if a.queued_prompt_pending() { "▣" } else { "▱" }.into(),
            if a.queued_prompt_pending() { warn } else { dim },
        ));
        scene_toggle(
            &mut s,
            a.session_id().is_some_and(|x| !x.is_empty()),
            ok,
            dim,
        );
        scene_cells(&mut s, a.busy_model_count(), 4, "✕", err, dim);
        scene_cells(&mut s, a.pending_request_count(), 4, "▮", warn, dim);
        scene_meter(&mut s, scene_log(a.turn_update_count() as u64, 4), 4, accent, dim);
        scene_cells(&mut s, a.local_event_count(), 4, "▣", accent, dim);
        if med {
            s.push((" ".into(), dim));
            scene_cells(&mut s, users, 3, "◆", fg, dim);
            scene_cells(&mut s, agents, 3, "●", accent, dim);
            scene_cells(&mut s, thoughts, 3, "◌", dim, dim);
            scene_cells(&mut s, notices, 3, "▤", fg, dim);
            scene_cells(&mut s, notice_err, 3, "✕", err, dim);
            scene_cells(&mut s, perm_done, 3, "✓", ok, dim);
            if perms > 0 {
                scene_cells(&mut s, perm_options, 3, "▮", fg, dim);
            }
            if perms > perm_done {
                s.push(("!".into(), err));
            }
        }
        push(s);
    }

    // ◈ Context tank + inference heart: tank level drains green →
    // amber → red as the window fills; cost coin, model lamp,
    // provider orb, loaded-model lamp, diagnostics signal lamp.
    {
        let mut s: Vec<(String, Style)> = vec![("◈ ".into(), bold(accent))];
        let (used, total) = a.usage.map_or((0, 0), |(u, t, _)| (u, t));
        let ratio = if total > 0 { used as f64 / total as f64 } else { 0.0 };
        scene_meter(
            &mut s,
            scene_frac_cells(used, total, bar_w),
            bar_w,
            scene_pressure(ratio, pal),
            dim,
        );
        s.push((" ".into(), dim));
        match a.usage {
            None => s.push(("○".into(), dim)),
            Some((_, _, cost)) if cost == 0.0 => s.push(("●".into(), ok)),
            Some(_) => s.push(("◆".into(), warn)),
        }
        scene_toggle(&mut s, a.model.is_some(), fg, dim);
        scene_cells(&mut s, a.models.len(), 3, "●", fg, dim);
        scene_cells(&mut s, a.available.len(), 3, "◆", accent, dim);
        s.push((
            if cfg.uses_local() {
                "◈"
            } else if cfg.uses_custom() {
                "◎"
            } else {
                "○"
            }
            .into(),
            if cfg.uses_local() {
                ok
            } else if cfg.uses_custom() {
                warn
            } else {
                dim
            },
        ));
        scene_toggle(&mut s, a.local_inference.is_some(), accent, dim);
        if app.diagnostics_loading {
            s.push((spinner(), warn));
        } else if let Some(rep) = &app.local_diagnostics {
            let (g, st) = if rep.server_error.is_some() {
                ("✕", err)
            } else if rep.loaded_model.is_some() {
                ("●", ok)
            } else {
                ("◐", warn)
            };
            s.push((g.into(), st));
            scene_cells(&mut s, rep.findings.len(), 3, "▮", warn, dim);
        } else {
            s.push(("○".into(), dim));
        }
        if med {
            scene_toggle(&mut s, a.auth_hint.is_some(), warn, dim);
            scene_toggle(&mut s, a.embedded_context, fg, dim);
            scene_toggle(&mut s, !cfg.skills.is_empty(), accent, dim);
            scene_toggle(&mut s, !a.skill_context.is_empty(), ok, dim);
            // Attached-context paperclip and the typed-letter tray.
            scene_toggle(&mut s, app.agent_context_label().is_some(), accent, dim);
            scene_meter(&mut s, scene_log(a.input.len() as u64, 3), 3, fg, dim);
        }
        push(s);
    }

    // ◷ Turn clock + weather: the wall clock hand sweeps with the
    // turn, a candle meter burns toward the stall fuse, frost
    // creeps in while idle, coins stack with session cost, and
    // the system mood hangs overhead (☀ clear, ◐ warming up,
    // ⇄ switching, ◌ waiting, ✕ storming stalled) with recent
    // status events as raindrops and a ringing alarm bell.
    {
        use crate::avant::faces::SystemMood;
        let mut s: Vec<(String, Style)> = vec![("◷ ".into(), bold(accent))];
        let turn_secs = a.turn_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let stall_secs = a.stall_after.as_secs().max(1);
        let working_now = a.is_working();
        let clock_g = ["◷", "◶", "◴", "◵"][(turn_secs % 4) as usize];
        s.push((
            if working_now { clock_g } else { "◷" }.into(),
            if working_now { accent } else { fg },
        ));
        let stall_ratio = turn_secs as f64 / stall_secs as f64;
        scene_meter(
            &mut s,
            if working_now {
                scene_frac_cells(turn_secs, stall_secs, 6)
            } else {
                0
            },
            6,
            scene_pressure(stall_ratio, pal),
            dim,
        );
        s.push((" ".into(), dim));
        let idle_secs = a.idle_for().as_secs();
        let asleep = !working_now && idle_secs >= 25;
        scene_meter(
            &mut s,
            if working_now {
                0
            } else {
                scene_frac_cells(idle_secs, 25, 6)
            },
            6,
            if asleep { accent } else { dim },
            dim,
        );
        s.push((" ".into(), dim));
        match a.usage {
            None => s.push(("○".into(), dim)),
            Some((_, _, cost)) if cost == 0.0 => s.push(("●".into(), ok)),
            Some((_, _, cost)) => {
                scene_meter(
                    &mut s,
                    scene_log((cost * 100.0) as u64, 5),
                    5,
                    warn,
                    dim,
                );
            }
        }
        s.push((" ".into(), dim));
        match snap.system {
            Some(SystemMood::Stalled) => {
                s.push(("✕".into(), err_bold));
                scene_cells(&mut s, a.status_history.len(), 3, "▮", err, dim);
            }
            Some(SystemMood::Starting) => s.push(("◐".into(), accent)),
            Some(SystemMood::Switching) => s.push(("⇄".into(), warn)),
            Some(SystemMood::Waiting) => s.push(("◌".into(), dim)),
            Some(SystemMood::Busy) => s.push((spinner().into(), fg)),
            None => s.push(("☀".into(), ok)),
        }
        scene_cells(&mut s, a.status_history.len(), 4, "●", fg, dim);
        s.push((
            if recent_err { "◉" } else { "○" }.into(),
            if recent_err { err_bold } else { dim },
        ));
        push(s);
    }

    // ▦ Tool crates + plan blueprint: landed crates green, cracked
    // red, running crates rattling amber; delegate satchels, diff
    // sheets and locations stacked beside them.
    {
        let mut s: Vec<(String, Style)> = vec![("▦ ".into(), bold(accent))];
        scene_stacked(
            &mut s,
            &[(t_done, ok), (t_run, warn), (t_pend, dim), (t_fail, err)],
            bar_w,
            dim,
        );
        s.push((" ".into(), dim));
        scene_cells(&mut s, delegates, 4, "▣", accent, dim);
        scene_cells(&mut s, diff_files, 4, "▤", fg, dim);
        scene_meter(&mut s, scene_log(locations as u64, 4), 4, fg, dim);
        if wide {
            // Tool rack: one hooked tool per kind, tinted by its
            // own outcome history (green clean, amber bruised,
            // red mostly broken, hollow never used).
            s.push((" ".into(), dim));
            let rack: [&str; 9] = ["⌕", "✎", "✗", "⇄", "⌕", "▶", "∴", "⇣", "•"];
            for (i, g) in rack.iter().enumerate() {
                let total = kind_done[i] + kind_fail[i];
                if total == 0 {
                    s.push(("▱".into(), dim));
                } else {
                    let st = if kind_fail[i] == 0 {
                        ok
                    } else if kind_fail[i] >= kind_done[i] {
                        err
                    } else {
                        warn
                    };
                    s.push((g.repeat(total.min(2)), st));
                }
            }
        }
        if med {
            // Diff sheet stacks: green added volume, red removed.
            s.push((" ".into(), dim));
            scene_meter(&mut s, scene_log(diff_add as u64, 3), 3, ok, dim);
            scene_meter(&mut s, scene_log(diff_del as u64, 3), 3, err, dim);
            s.push((" ".into(), dim));
            if have_plan && wide && !plan_items.is_empty() && plan_items.len() <= 14 {
                // Blueprint pins, one per step.
                for st in &plan_items {
                    let (g, sty) = match st {
                        PlanStatus::Done => ("✓", ok),
                        PlanStatus::Running => ("▸", warn),
                        PlanStatus::Pending => ("○", dim),
                    };
                    s.push((g.into(), sty));
                }
            } else if have_plan {
                scene_stacked(
                    &mut s,
                    &[(plan.0, ok), (plan.1, warn), (plan.2, dim)],
                    (bar_w / 2).max(4),
                    dim,
                );
            } else {
                scene_meter(&mut s, 0, (bar_w / 2).max(4), dim, dim);
            }
        }
        push(s);
    }

    // ◎ Overwatch shelf: one jar per supervised task (green ✓
    // landed, rattling ▣ running, hollow ▢ queued, ◐ waiting,
    // ✕ troubled), the deadline sand timer draining beside them,
    // and the automation bench counts underneath.
    {
        use crate::supervision::Status as TaskStatus;
        let (mut q, mut run, mut wait, mut done, mut fail, mut trouble) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        for r in &app.automation.overwatch.records {
            match r.status {
                TaskStatus::Queued => q += 1,
                TaskStatus::Running => run += 1,
                TaskStatus::WaitingChild | TaskStatus::WaitingPermission => wait += 1,
                TaskStatus::Completed => done += 1,
                TaskStatus::Failed | TaskStatus::TimedOut | TaskStatus::Cancelled => fail += 1,
                TaskStatus::Stalled | TaskStatus::Orphaned => trouble += 1,
            }
        }
        let mut s: Vec<(String, Style)> = vec![("◎ ".into(), bold(accent))];
        if med {
            let cap = 12usize;
            for (i, r) in app.automation.overwatch.records.iter().take(cap).enumerate() {
                let (g, st) = match r.status {
                    TaskStatus::Completed => ("✓", ok),
                    TaskStatus::Running => {
                        (if (pulse ^ (i % 2 == 0)) { "▣" } else { "▢" }, accent)
                    }
                    TaskStatus::Queued => ("▢", dim),
                    TaskStatus::WaitingChild => ("◐", warn),
                    TaskStatus::WaitingPermission => ("!", warn),
                    TaskStatus::Failed | TaskStatus::TimedOut => ("✗", err),
                    TaskStatus::Cancelled => ("⊘", dim),
                    TaskStatus::Stalled | TaskStatus::Orphaned => ("✕", err_bold),
                };
                s.push((g.into(), st));
            }
            if app.automation.overwatch.records.len() > cap {
                s.push(("…".into(), dim));
            }
            if app.automation.overwatch.records.is_empty() {
                s.push(("○".into(), dim));
            }
        } else {
            scene_stacked(
                &mut s,
                &[(done, ok), (run, accent), (q, dim), (wait, warn), (fail, err), (trouble, err_bold)],
                bar_w,
                dim,
            );
        }
        s.push((" ".into(), dim));
        match lead_frac {
            Some(f) => {
                let f = f.clamp(0.0, 1.0);
                let st = if f > 0.5 {
                    ok
                } else if f > 0.2 {
                    warn
                } else {
                    err
                };
                scene_meter(&mut s, (f * 8.0).round() as usize, 8, st, dim);
            }
            None => scene_meter(&mut s, 0, 8, dim, dim),
        }
        if med {
            s.push((" ".into(), dim));
            scene_cells(&mut s, app.automation.running_task_count(), 3, "▣", accent, dim);
            scene_cells(&mut s, app.automation.queued_task_count(), 3, "▢", dim, dim);
            scene_cells(&mut s, app.automation.pending_plugin_call_count(), 3, "◐", warn, dim);
            scene_cells(&mut s, app.automation.pending_permission_count(), 3, "✕", err, dim);
            scene_meter(
                &mut s,
                scene_log(app.automation.delegations as u64, 4),
                4,
                ok,
                dim,
            );
            scene_toggle(&mut s, app.automation.bridge_active(), accent, dim);
            scene_meter(
                &mut s,
                scene_log(app.automation.scratchpad_entry_count() as u64, 3),
                3,
                fg,
                dim,
            );
        }
        push(s);
    }

    // Shelf under-row: each jar's fill level (its deadline sand,
    // drained by elapsed time) with depth studs — how many ▮
    // before the fill, the deeper in the delegation tree it sits —
    // then crate stacks summarising the tree by depth.
    if med && !app.automation.overwatch.records.is_empty() {
        use crate::supervision::Status as TaskStatus;
        let now = std::time::Instant::now();
        let mut s: Vec<(String, Style)> = vec![("  ".into(), dim)];
        let cap = 10usize;
        for r in app.automation.overwatch.records.iter().take(cap) {
            let d = r.depth.min(3);
            if d == 0 {
                s.push(("·".into(), dim));
            } else {
                scene_push(&mut s, "▮", d, accent);
            }
            let total = r.deadline.saturating_duration_since(r.started).as_secs_f64();
            let frac = if total > 0.0 {
                (r.deadline.saturating_duration_since(now).as_secs_f64() / total).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (g, st): (&str, Style) = match r.status {
                TaskStatus::Completed => ("▰", ok),
                TaskStatus::Failed
                | TaskStatus::TimedOut
                | TaskStatus::Cancelled
                | TaskStatus::Stalled
                | TaskStatus::Orphaned => ("▱", err),
                _ => {
                    if frac > 0.66 {
                        ("▰", ok)
                    } else if frac > 0.33 {
                        ("◐", warn)
                    } else {
                        ("▱", err)
                    }
                }
            };
            s.push((g.into(), st));
            s.push((" ".into(), dim));
        }
        if app.automation.overwatch.records.len() > cap {
            s.push(("…".into(), dim));
        }
        s.push((" ".into(), dim));
        for depth in 0..4usize {
            let c = app
                .automation
                .overwatch
                .records
                .iter()
                .filter(|r| r.depth == depth)
                .count();
            let (g, st): (&str, Style) = match depth {
                0 => ("▢", dim),
                1 => ("▣", fg),
                2 => ("▣", accent),
                _ => ("▣", warn),
            };
            if c == 0 {
                s.push(("○".into(), dim));
            } else {
                scene_push(&mut s, g, c.min(3), st);
                if c > 3 {
                    s.push(("…".into(), dim));
                }
            }
        }
        push(s);
    }

    // ▣ Extension machines: one plugin machine per active plugin
    // (lamp green running, amber ◐ busy, hollow idle, ✕ broken),
    // the LSP antenna with its client rods and diagnostic cracks,
    // then skill bottles, MCP links and sub-agent minions.
    {
        let mut s: Vec<(String, Style)> = vec![("▣ ".into(), bold(accent))];
        let active: Vec<(usize, &crate::plugin::Plugin)> = app.plugins.active().collect();
        let cap = if wide { 12 } else if med { 8 } else { 4 };
        for (pi, p) in active.iter().take(cap) {
            let broken = p.problem.is_some() || app.plugins.start_errors.contains_key(pi);
            let (g, st) = if broken {
                ("✕", err)
            } else if app.plugins.busy_plugin(*pi) {
                ("◐", warn)
            } else if app.plugins.running_plugin(*pi) {
                ("●", ok)
            } else {
                ("○", dim)
            };
            s.push((g.into(), st));
        }
        if active.len() > cap {
            s.push(("…".into(), dim));
        }
        if active.is_empty() {
            s.push(("○".into(), dim));
        }
        if app.plugins.problem_plugin_count() > 0 {
            scene_cells(&mut s, app.plugins.problem_plugin_count(), 3, "✕", err, dim);
        }
        if !app.plugins.start_errors.is_empty() {
            scene_cells(&mut s, app.plugins.start_errors.len(), 3, "✕", err, dim);
        }
        if app.plugins.pending_request_count() > 0 {
            scene_cells(&mut s, app.plugins.pending_request_count(), 3, "▮", warn, dim);
        }
        s.push((" ".into(), dim));
        // LSP antenna.
        scene_cells(&mut s, app.lsp.client_count(), 4, "●", accent, dim);
        if app.lsp.unavailable_count() > 0 {
            scene_cells(&mut s, app.lsp.unavailable_count(), 3, "✕", err, dim);
        }
        if app.lsp.pending_request_count() > 0 {
            scene_cells(&mut s, app.lsp.pending_request_count(), 3, "▮", warn, dim);
        }
        let (lerr, lwarn) = app.lsp.error_warning_counts();
        if lerr > 0 {
            scene_cells(&mut s, lerr, 3, "▮", err, dim);
        }
        if lwarn > 0 {
            scene_cells(&mut s, lwarn, 3, "▮", warn, dim);
        }
        if med {
            if !app.lsp.inlay.is_empty() {
                scene_cells(&mut s, app.lsp.inlay.len(), 3, "●", fg, dim);
            }
            if !app.lsp.semantic.is_empty() {
                scene_cells(&mut s, app.lsp.semantic.len(), 3, "◆", fg, dim);
            }
            s.push((" ".into(), dim));
            // Skill bottles, MCP links, sub-agent minions.
            let skills_on = app.skills.iter().filter(|x| x.enabled).count();
            scene_cells(&mut s, skills_on, 4, "●", ok, dim);
            scene_cells(&mut s, cfg.skills.len(), 4, "●", accent, dim);
            if !prefs.disabled_skills.is_empty() {
                scene_cells(&mut s, prefs.disabled_skills.len(), 3, "○", dim, dim);
            }
            scene_cells(&mut s, a.mcp_servers.len(), 4, "◆", accent, dim);
            let profiles_on = prefs.sub_agents.iter().filter(|x| x.enabled).count();
            scene_cells(&mut s, profiles_on, 4, "●", fg, dim);
        }
        push(s);
    }

    // ⌂ Workspace bench: git marker, explorer errors, focus
    // totem, dialog/find/search lamps, the open editor sheets
    // (◆ active, ● dog-eared dirty) with the caret's depth gauge,
    // and the terminal wells with their levels.
    {
        let mut s: Vec<(String, Style)> = vec![("⌂ ".into(), bold(accent))];
        s.push((
            if app.git_branch.is_some() { "◆" } else { "○" }.into(),
            if app.git_branch.is_some() { accent } else { dim },
        ));
        if !app.explorer.errors.is_empty() {
            scene_cells(&mut s, app.explorer.errors.len(), 3, "✕", err, dim);
        }
        scene_meter(
            &mut s,
            scene_log(app.explorer.entries.len() as u64, 4),
            4,
            fg,
            dim,
        );
        if med && !app.explorer.expanded.is_empty() {
            scene_cells(&mut s, app.explorer.expanded.len(), 3, "▦", fg, dim);
        }
        let (fglyph, fst) = match app.focus {
            Focus::Editor => ("▣", accent),
            Focus::Explorer => ("⌂", accent),
            Focus::Find => ("⌕", accent),
            Focus::Search => ("⌖", accent),
            Focus::Agent => ("✦", accent),
            Focus::Terminal => ("▤", accent),
            Focus::Palette => ("☰", accent),
        };
        s.push((fglyph.into(), fst));
        s.push((
            if app.dialog.is_some() { "⊞" } else { "○" }.into(),
            if app.dialog.is_some() { warn } else { dim },
        ));
        s.push((
            if app.find.visible { "⌕" } else { "○" }.into(),
            if app.find.visible { accent } else { dim },
        ));
        s.push((
            if app.search.visible { "⌖" } else { "○" }.into(),
            if app.search.visible { accent } else { dim },
        ));
        s.push((" ".into(), dim));
        let cap = 6usize;
        for (i, ed) in app.editors.iter().enumerate().take(cap) {
            let (g, st) = if i == app.active {
                ("◆", accent)
            } else if ed.doc.is_dirty() {
                ("●", warn)
            } else {
                ("○", dim)
            };
            s.push((g.into(), st));
        }
        if app.editors.len() > cap {
            s.push(("…".into(), dim));
        }
        if let Some(ed) = app.editor() {
            let (line, _) = ed.doc.pos(ed.sel.head);
            let total = ed.doc.len_lines().max(1) as u64;
            s.push((" ".into(), dim));
            scene_meter(&mut s, scene_frac_cells(line as u64, total, 8), 8, accent, dim);
            if ed.sel.anchor != ed.sel.head {
                s.push(("■".into(), warn));
            }
            if ed.doc.is_dirty() {
                s.push(("●".into(), warn));
            }
            if med {
                // Sheet wear (edit count) and the viewport window:
                // a dim gauge tracking where the visible page sits.
                scene_meter(&mut s, scene_log(ed.doc.version, 3), 3, dim, dim);
                if ed.scroll_line > 0 {
                    scene_meter(
                        &mut s,
                        scene_frac_cells(ed.scroll_line as u64, total, 6),
                        6,
                        dim,
                        dim,
                    );
                }
            }
        }
        if med {
            s.push((" ".into(), dim));
            for t in app.terminals.iter().take(cap) {
                let (g, st) = if t.focused {
                    ("◆", accent)
                } else if t.shell.is_some() {
                    ("●", fg)
                } else {
                    ("○", dim)
                };
                s.push((g.into(), st));
            }
            if app.terminals.len() > cap {
                s.push(("…".into(), dim));
            }
            scene_toggle(&mut s, app.terminal_focused, accent, dim);
            // Scrollback liquid level across all terminal wells.
            let term_lines: usize = app.terminals.iter().map(|t| t.lines.len()).sum();
            scene_meter(&mut s, scene_log(term_lines as u64, 4), 4, fg, dim);
            if !app.closed_tabs.is_empty() {
                scene_meter(
                    &mut s,
                    scene_log(app.closed_tabs.len() as u64, 3),
                    3,
                    dim,
                    dim,
                );
            }
        }
        push(s);
    }

    // ⌘ Control levers: the read-only gate, command-policy valve,
    // feature switches, and limit ropes whose knotted length is
    // log-scaled — a physical panel, not a settings dump.
    {
        let mut s: Vec<(String, Style)> = vec![("⌘ ".into(), bold(accent))];
        s.push((
            if cfg.read_only { "⊘" } else { "●" }.into(),
            if cfg.read_only { warn } else { ok },
        ));
        let (pg, pst) = match cfg.commands {
            crate::config::CommandPolicy::Deny => ("✕", err),
            crate::config::CommandPolicy::Ask => ("?", warn),
            crate::config::CommandPolicy::RiskAssessed => ("◐", warn),
            crate::config::CommandPolicy::Allow => ("●", ok),
        };
        s.push((pg.into(), pst));
        scene_toggle(&mut s, cfg.sub_agents, accent, dim);
        scene_toggle(&mut s, cfg.plugins, accent, dim);
        scene_toggle(&mut s, cfg.generated_tools, fg, dim);
        scene_toggle(&mut s, cfg.auto_context, fg, dim);
        if med {
            s.push((" ".into(), dim));
            scene_meter(&mut s, scene_log(cfg.max_steps as u64, 4), 4, fg, dim);
            scene_meter(&mut s, scene_log(cfg.max_output_tokens as u64, 3), 3, fg, dim);
            scene_meter(&mut s, scene_log(cfg.task_timeout_secs, 3), 3, warn, dim);
            scene_meter(&mut s, scene_log(cfg.stall_timeout_secs, 3), 3, warn, dim);
            scene_cells(&mut s, cfg.max_concurrent_tasks, 4, "▮", accent, dim);
            scene_cells(&mut s, cfg.max_agent_depth, 3, "▮", fg, dim);
            scene_meter(&mut s, scene_log(cfg.max_delegations as u64, 3), 3, fg, dim);
        }
        if wide {
            s.push((" ".into(), dim));
            scene_toggle(&mut s, prefs.avant.enabled, accent, dim);
            if !prefs.avant.disabled.is_empty() {
                scene_cells(&mut s, prefs.avant.disabled.len(), 3, "✕", err, dim);
            }
            scene_toggle(&mut s, prefs.ludicrous.enabled, accent, dim);
            let (rg, rst) = match prefs.ludicrous.routing.as_str() {
                "local-first" => ("◆", ok),
                "balanced" => ("◆", warn),
                "quality-first" => ("◆", accent),
                _ => ("○", dim),
            };
            s.push((rg.into(), rst));
            scene_toggle(&mut s, prefs.agui_port.is_some(), accent, dim);
            if a.agui.subscriber_count() > 0 {
                scene_cells(&mut s, a.agui.subscriber_count(), 3, "●", fg, dim);
            }
            scene_toggle(&mut s, app.compact, fg, dim);
            scene_toggle(&mut s, app.agent_expanded, accent, dim);
            scene_toggle(&mut s, app.show_sidebar, fg, dim);
            let (gg, gst) = match app.graphics.protocol {
                crate::graphics::Protocol::Kitty | crate::graphics::Protocol::ITerm2 => {
                    ("◆", accent)
                }
                _ => ("●", fg),
            };
            s.push((gg.into(), gst));
            s.push((
                if app.graphics.pending.is_some() { "◐" } else { "○" }.into(),
                if app.graphics.pending.is_some() { warn } else { dim },
            ));
        }
        push(s);
    }

    // ◈ Engine block (wide): execution-provider rods, thread
    // spools, cache/warmup switches, precision steps and the
    // retrieval plant — the inference machine's physical layout.
    if wide {
        let mut s: Vec<(String, Style)> = vec![("◈ ".into(), bold(accent))];
        if cfg.onnx.execution_providers.is_empty() {
            s.push(("◆".into(), accent));
        } else {
            scene_cells(&mut s, cfg.onnx.execution_providers.len(), 4, "▮", accent, dim);
        }
        scene_meter(&mut s, scene_log(cfg.onnx.intra_threads as u64, 3), 3, fg, dim);
        scene_meter(&mut s, scene_log(cfg.onnx.inter_threads as u64, 3), 3, fg, dim);
        let precision = cfg.onnx.precision.to_ascii_lowercase();
        let p_cells = if precision.contains("fp32") {
            4
        } else if precision.contains("fp16") {
            3
        } else if precision.contains("q8") {
            2
        } else if precision.contains("q4") {
            1
        } else {
            0
        };
        scene_meter(&mut s, p_cells, 4, accent, dim);
        s.push((" ".into(), dim));
        scene_toggle(&mut s, cfg.onnx.warmup, fg, dim);
        scene_toggle(&mut s, cfg.onnx.prefix_cache, accent, dim);
        scene_toggle(&mut s, cfg.onnx.optimized_cache, fg, dim);
        scene_toggle(&mut s, cfg.onnx.ep_context_cache, fg, dim);
        scene_toggle(&mut s, cfg.onnx.cpu_arena, fg, dim);
        scene_toggle(&mut s, cfg.onnx.prepacking, fg, dim);
        scene_toggle(&mut s, cfg.onnx.memory_pattern, fg, dim);
        scene_toggle(&mut s, cfg.onnx.deterministic, warn, dim);
        scene_meter(&mut s, scene_log(cfg.onnx.context_length as u64, 4), 4, accent, dim);
        scene_meter(&mut s, scene_log(cfg.onnx.chunked_prefill_tokens as u64, 3), 3, fg, dim);
        scene_meter(&mut s, scene_log(cfg.onnx.prefix_cache_entries as u64, 3), 3, fg, dim);
        s.push((" ".into(), dim));
        scene_toggle(&mut s, cfg.retrieval.hybrid, fg, dim);
        scene_toggle(&mut s, cfg.retrieval.persist_index, fg, dim);
        scene_toggle(&mut s, cfg.retrieval.agent_context, accent, dim);
        scene_toggle(&mut s, !cfg.embedding_model.trim().is_empty(), accent, dim);
        scene_toggle(&mut s, !cfg.endpoint.trim().is_empty(), warn, dim);
        scene_toggle(&mut s, !cfg.api_key_env.trim().is_empty(), warn, dim);
        scene_toggle(&mut s, !cfg.shell_command.trim().is_empty(), fg, dim);
        scene_toggle(&mut s, !cfg.python_command.trim().is_empty(), fg, dim);
        scene_toggle(&mut s, !cfg.jev_url.trim().is_empty(), accent, dim);
        push(s);
    }

    // ◎ Sampling dials (very wide): each dial's needle is a small
    // segmented gauge — temperature, top-p, min-p, the three
    // penalties — with top-k, speculative-chunk and embedding
    // lengths as log-scaled rods, and seed/draft/reranker lamps.
    if w >= 64 {
        let onx = &cfg.onnx;
        let mut s: Vec<(String, Style)> = vec![("◎ ".into(), bold(accent))];
        let dial = |s: &mut Vec<(String, Style)>, v: f32, max: f32, width: usize, st: Style| {
            let frac = if max > 0.0 { (v / max).clamp(0.0, 1.0) } else { 0.0 };
            scene_meter(s, (frac * width as f32).round() as usize, width, st, dim);
        };
        dial(&mut s, onx.temperature, 2.0, 4, fg);
        s.push((" ".into(), dim));
        dial(&mut s, onx.top_p, 1.0, 4, fg);
        s.push((" ".into(), dim));
        dial(&mut s, onx.min_p, 0.2, 3, fg);
        s.push((" ".into(), dim));
        dial(&mut s, (onx.repetition_penalty - 1.0).max(0.0), 1.0, 3, warn);
        s.push((" ".into(), dim));
        dial(&mut s, onx.frequency_penalty.abs(), 1.0, 3, warn);
        s.push((" ".into(), dim));
        dial(&mut s, onx.presence_penalty.abs(), 1.0, 3, warn);
        s.push((" ".into(), dim));
        scene_meter(&mut s, scene_log(onx.top_k as u64, 3), 3, fg, dim);
        scene_meter(&mut s, scene_log(onx.speculative_tokens as u64, 3), 3, accent, dim);
        scene_toggle(&mut s, onx.seed.is_some(), accent, dim);
        scene_toggle(&mut s, !onx.draft_model.trim().is_empty(), accent, dim);
        scene_toggle(&mut s, !onx.rerank_model.trim().is_empty(), warn, dim);
        s.push((" ".into(), dim));
        scene_meter(&mut s, scene_log(onx.embedding_dimensions as u64, 4), 4, fg, dim);
        scene_meter(&mut s, scene_log(onx.embedding_batch_tokens as u64, 3), 3, fg, dim);
        scene_meter(&mut s, scene_log(onx.embedding_max_length as u64, 3), 3, fg, dim);
        scene_toggle(
            &mut s,
            !(onx.embedding_pooling.trim().is_empty()
                || onx.embedding_pooling.trim() == "auto"),
            fg,
            dim,
        );
        scene_toggle(&mut s, onx.embedding_query_prefix.is_some(), fg, dim);
        scene_toggle(&mut s, onx.embedding_passage_prefix.is_some(), fg, dim);
        push(s);
    }

    rows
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
            rows.extend(system_scene_rows(app, w, pal));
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
        rows.extend(system_scene_rows(app, w, pal));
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
    rows.extend(system_scene_rows(app, w, pal));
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
            let rows = system_scene_rows(&app, w, &app.theme.palette);
            assert!(!rows.is_empty(), "scene empty at width {w}");
            for row in &rows {
                let text: String = row.spans.iter().map(|(s, _)| s.as_str()).collect();
                let width: usize = row
                    .spans
                    .iter()
                    .map(|(s, _)| UnicodeWidthStr::width(s.as_str()))
                    .sum();
                assert!(width <= w, "row width {width} > {w}: {text:?}");
                // Objectified, never textual: no letters or digits,
                // only glyphs whose fill/colour/motion inform.
                assert!(
                    !text.chars().any(|c| c.is_alphanumeric()),
                    "scene row carries text at width {w}: {text:?}"
                );
            }
        }
        // Elaborate at width: bodies (4) + core/context/weather/
        // tools/overwatch/extensions/workspace/config/engine/
        // sampling dials.
        assert!(
            system_scene_rows(&app, 140, &app.theme.palette).len() >= 14,
            "wide scene should have at least 14 physical rows"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}