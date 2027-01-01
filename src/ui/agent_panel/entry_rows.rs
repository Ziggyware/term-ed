use super::*;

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
            user_turn_ordinal(&a.entries, i).hash(&mut hasher);
        }
        Entry::Agent(t) => {
            1u8.hash(&mut hasher);
            t.hash(&mut hasher);
            (i > 0 && matches!(a.entries[i - 1], Entry::User(_))).hash(&mut hasher);
            (i + 1 == a.entries.len() && working).hash(&mut hasher);
            a.entries[i + 1..]
                .iter()
                .any(|e| matches!(e, Entry::User(_)))
                .hash(&mut hasher);
            agent_repeat_pos(&a.entries, i).hash(&mut hasher);
        }
        Entry::Thought(t) => {
            2u8.hash(&mut hasher);
            t.hash(&mut hasher);
            (i + 1 == a.entries.len() && working).hash(&mut hasher);
            thought_span(&a.entries, i).hash(&mut hasher);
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
            let prev_tool = i > 0 && matches!(a.entries[i - 1], Entry::Tool(_));
            let next_tool = matches!(a.entries.get(i + 1), Some(Entry::Tool(_)));
            prev_tool.hash(&mut hasher);
            next_tool.hash(&mut hasher);
            if is_delegate_card(t) {
                delegate_lane(&a.entries, i).hash(&mut hasher);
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
            notice_run(&a.entries, i).hash(&mut hasher);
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
        pal.logo[1],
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
pub(super) fn cached_entry_rows(app: &App, w: usize, panel_bg: Color, working: bool, dim: Style) -> Vec<Row> {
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

/// Chat visualization totals over the transcript: user turns,
/// tool cards by outcome, distinct files touched, and the
/// added/removed line counts across every diff.
#[derive(Default)]
struct TurnTotals {
    pub(super) turns: usize,
    pub(super) tools: usize,
    pub(super) done: usize,
    pub(super) failed: usize,
    pub(super) running: usize,
    pub(super) files: usize,
    pub(super) added: usize,
    pub(super) removed: usize,
}

pub(super) fn turn_totals(entries: &[Entry]) -> TurnTotals {
    let mut totals = TurnTotals::default();
    let mut seen: Vec<String> = Vec::new();
    for e in entries {
        match e {
            Entry::User(_) => totals.turns += 1,
            Entry::Tool(t) => {
                totals.tools += 1;
                match t.status {
                    ToolStatus::Done => totals.done += 1,
                    ToolStatus::Failed => totals.failed += 1,
                    ToolStatus::Pending | ToolStatus::Running => totals.running += 1,
                }
                for d in &t.diffs {
                    let key = d.path.display().to_string();
                    if !seen.contains(&key) {
                        seen.push(key);
                    }
                    totals.added += d.new.lines().count();
                    totals.removed += d.old.as_deref().map_or(0, |o| o.lines().count());
                }
            }
            _ => {}
        }
    }
    totals.files = seen.len();
    totals
}

/// AI policy strip: autonomy/verification/budget presets plus live
/// MCP/A2A counts — the TUI twin of the desktop AI/MCP/A2A panels,
/// from the same `agent.ai` config and hub/roster state the session
/// snapshot carries. Hidden on narrow panels.
pub(super) fn ai_policy_row(app: &App, w: usize, pal: &Palette) -> Option<Row> {
    if w < 40 {
        return None;
    }
    let ai = &app.preferences.agent.ai;
    let mcp_on = app
        .mcp_hub_view
        .servers
        .iter()
        .filter(|srv| srv.enabled && ai.mcp.server_enabled(&srv.name))
        .count();
    let text = format!(
        "✧ {} · MCP {}/{} servers · A2A {} active task(s)",
        ai.summary_line(),
        mcp_on,
        app.mcp_hub_view.servers.len(),
        app.agent_roster.active_count(),
    );
    Some(Row::text(
        ellipsize(&text, w),
        Style::default().fg(pal.popup_dim),
    ))
}

/// Footer line under the transcript. While working it extends
/// the live status line with elapsed seconds, the running tool
/// count and plan progress; when idle it folds the usage/cost
/// readout together with the session totals.
pub(super) fn tx_status_line(app: &App, w: usize, working: bool) -> Option<Row> {
    let pal = &app.theme.palette;
    let a = &app.agent;
    let totals = turn_totals(&a.entries);
    if working {
        let name = a.name();
        let secs = a.turn_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let mut parts = vec![format!("{secs}s elapsed")];
        if totals.tools > 0 {
            parts.push(format!("{} tools", totals.tools));
        }
        if totals.running >= 2 {
            parts.push(format!("⧉ {} in parallel", totals.running));
        }
        for e in a.entries.iter().rev() {
            if let Entry::Plan(items) = e {
                if !items.is_empty() {
                    let done = items.iter().filter(|(_, s)| *s == PlanStatus::Done).count();
                    let meter = crate::avant::faces::plan_meter(done, items.len(), 5);
                    parts.push(format!("plan {done}/{} {meter}", items.len()));
                }
                break;
            }
        }
        // Steady ● anchor: the status line above carries the
        // spinner; this line stays still so the eye can rest.
        let text = format!("● {name} · {}", parts.join(" · "));
        Some(Row::text(
            ellipsize(&text, w),
            Style::default().fg(pal.accent),
        ))
    } else {
        let mut parts: Vec<String> = Vec::new();
        if let Some((used, _, cost)) = a.usage {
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
            parts.push(format!("{price} · {k} tokens in context"));
        }
        if totals.tools > 0 {
            let mut s = format!("{} tools", totals.tools);
            if totals.done > 0 {
                s.push_str(&format!(" · {}✓", totals.done));
            }
            if totals.failed > 0 {
                s.push_str(&format!(" {}✗", totals.failed));
            }
            parts.push(s);
        }
        if totals.running > 0 {
            parts.push(format!("⧉ {} running", totals.running));
        }
        if totals.files > 0 {
            parts.push(format!("{} files", totals.files));
        }
        if totals.added + totals.removed > 0 {
            parts.push(format!("+{} −{}", totals.added, totals.removed));
        }
        if parts.is_empty() {
            return None;
        }
        Some(Row::text(
            ellipsize(&format!("— {}", parts.join(" · ")), w),
            Style::default().fg(pal.popup_dim),
        ))
    }
}

/// Session strip above the transcript (shown when the AV-81
/// stage is off): who you're talking to and what the whole
/// conversation adds up to, in one line.
pub(super) fn tx_session_row(app: &App, w: usize, pal: &Palette) -> Option<Row> {
    let a = &app.agent;
    if a.entries.is_empty() {
        return None;
    }
    let t = turn_totals(&a.entries);
    let mut parts = vec![format!("✦ {}", a.name())];
    if t.turns > 0 {
        parts.push(format!("{} turns", t.turns));
    }
    if t.tools > 0 {
        parts.push(format!("{} tools", t.tools));
    }
    if t.running > 0 {
        parts.push(format!("⧉ {} running", t.running));
    }
    if t.files > 0 {
        parts.push(format!("{} files", t.files));
    }
    if t.added + t.removed > 0 {
        parts.push(format!("+{} −{}", t.added, t.removed));
    }
    if let Some(spark) = turn_sparkline(&a.entries) {
        parts.push(spark);
    }
    // Auto-discovered workspace configuration (cached scan: the
    // filesystem is touched once per workspace root, not per frame).
    let disc = crate::autodiscover::cached(&app.explorer.root);
    if !disc.profile.is_empty() {
        parts.push(disc.profile.join("+"));
    }
    if !disc.mcp_servers.is_empty() {
        parts.push(format!("⚙ {} MCP", disc.mcp_servers.len()));
    }
    if !disc.env_keys.is_empty() {
        parts.push(format!(".env {}", disc.env_keys.len()));
    }
    // Context pressure: real provider usage when reported, else a
    // chars/4 estimate against a 128K window.
    let (used_est, total_win) = match a.usage {
        Some((used, total, _)) if total > 0 => (used, total),
        _ => {
            let chars: usize = a
                .entries
                .iter()
                .map(|e| match e {
                    Entry::User(t) | Entry::Agent(t) | Entry::Thought(t) => t.chars().count(),
                    _ => 0,
                })
                .sum();
            ((chars / 4) as u64, 128_000u64)
        }
    };
    if used_est > 0 {
        let pct = ((used_est * 100) / total_win.max(1)).min(100) as usize;
        let filled = (pct * 8 / 100).min(8);
        let bar = format!("{}{}", "▓".repeat(filled), "░".repeat(8 - filled));
        parts.push(format!("ctx {bar} {pct}%"));
    }
    // Parallel supervision stays visible even with the AV-81
    // stage off: live overwatch tasks, whatever their state.
    {
        use crate::supervision::Status as TaskStatus;
        let live = app
            .automation
            .overwatch
            .records
            .iter()
            .filter(|r| {
                matches!(
                    r.status,
                    TaskStatus::Queued
                        | TaskStatus::Running
                        | TaskStatus::WaitingChild
                        | TaskStatus::WaitingPermission
                        | TaskStatus::Stalled
                        | TaskStatus::Orphaned
                )
            })
            .count();
        if live > 0 {
            parts.push(format!("◎ {live} live"));
        }
    }
    Some(Row::text(
        ellipsize(&parts.join(" · "), w),
        Style::default().fg(pal.accent),
    ))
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
            let mut first_row = true;
            let turn_no = user_turn_ordinal(&a.entries, i);
            let wrap_w = if paper_post {
                w.saturating_sub(2)
            } else {
                w.saturating_sub(7)
            };
            for line in t.lines() {
                let expanded = expand_icons_str(line);
                for l in wrap_text(&expanded, wrap_w) {
                    let mut spans = Vec::with_capacity(4);
                    let is_first = first_row;
                    if slip_open {
                        spans.push(("✉ ".into(), bold(Style::default().fg(pal.accent))));
                        slip_open = false;
                    } else if is_first {
                        spans.push((format!("{turn_no:02} "), Style::default().fg(pal.popup_dim)));
                        spans.push(("› ".into(), bold(Style::default().fg(pal.accent))));
                    }
                    first_row = false;
                    let bar_st = if is_first {
                        Style::default().fg(pal.accent)
                    } else {
                        Style::default().fg(pal.popup_dim)
                    };
                    spans.push(("▍ ".into(), bar_st));
                    spans.push((l, bold(Style::default().fg(pal.tab_active_fg))));
                    let spans = swatch_spans(&spans);
                    let (spans, buttons) = linkify_spans(&spans, &app.explorer.root, pal);
                    rows.push(Row {
                        spans,
                        bg: Some(tint),
                        buttons,
                        ..Default::default()
                    });
                }
            }
            // Copy chip: grab this whole message in one click.
            if let Some(last_row) = rows.iter_mut().rev().find(|r| !r.spans.is_empty()) {
                let x: u16 = last_row.spans.iter().map(|(t, _)| width(t)).sum();
                last_row
                    .spans
                    .push((" ⧉".into(), Style::default().fg(pal.accent)));
                last_row
                    .buttons
                    .push((x + 1, 1, AgentTarget::CopyText(t.clone())));
            }
            rows.push(Row::blank());
        }
        Entry::Agent(t) => {
            // Models often emit bare newlines around tool calls: skip those.
            let t = t.trim_matches('\n');
            if t.trim().is_empty() {
                return rows;
            }
            // Verbatim repeats (retry echoes) collapse to one line;
            // the first occurrence already rendered in full.
            let repeat_pos = agent_repeat_pos(&a.entries, i);
            if repeat_pos > 1 {
                rows.push(Row::text(format!("↻ repeated reply ×{repeat_pos}"), dim));
                return rows;
            }
            if i > 0 && !matches!(a.entries[i - 1], Entry::User(_)) {
                rows.push(Row::blank());
            }
            markdown(t, w, pal, panel_bg, &app.explorer.root, &mut rows);
            // Recency fade: once a newer user turn exists, this
            // reply dims toward the chrome so the live edge reads
            // brighter than history.
            if a.entries[i + 1..]
                .iter()
                .any(|e| matches!(e, Entry::User(_)))
            {
                for row in rows.iter_mut() {
                    for (_, s) in row.spans.iter_mut() {
                        if let Some(fg) = s.fg {
                            s.fg = Some(mix(fg, pal.popup_dim, 0.45));
                        }
                    }
                }
            }
            // Streaming caret while the reply is still arriving.
            if i == last
                && working
                && let Some(last_row) = rows.last_mut()
                && !last_row.spans.is_empty()
            {
                last_row
                    .spans
                    .push((" ▌".into(), Style::default().fg(pal.accent)));
            }
        }
        Entry::Thought(t) => {
            let st = Style::default()
                .fg(pal.popup_dim)
                .add_modifier(Modifier::ITALIC);
            let expanded = expand_icons_str(t.trim());
            let text = expanded.trim();
            if text.is_empty() {
                return rows;
            }
            if i == last && working {
                let shown: Vec<String> = wrap_text(&format!("∴ {text}"), w.saturating_sub(2))
                    .into_iter()
                    .rev()
                    .take(3)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                for (k, l) in shown.into_iter().enumerate() {
                    let line = if k == 0 { l } else { format!("· {l}") };
                    let sp = swatch_spans(&[(line, st)]);
                    let (sp, buttons) = linkify_spans(&sp, &app.explorer.root, pal);
                    rows.push(Row {
                        spans: sp,
                        buttons,
                        ..Default::default()
                    });
                }
            } else {
                // A run of consecutive thoughts folds into its
                // first card, badged with the run length; the rest
                // of the run renders nothing.
                let (pos, len) = thought_span(&a.entries, i);
                if len > 1 && pos > 1 {
                    return rows;
                }
                let first = text.lines().next().unwrap_or("");
                let extra = text.lines().count().saturating_sub(1);
                let mut label = format!("∴ {first}");
                if len > 1 {
                    label.push_str(&format!(" ×{len}"));
                }
                if extra > 0 {
                    label.push_str(&format!(" … +{extra} more lines"));
                }
                let sp = swatch_spans(&[(ellipsize(&label, w), st)]);
                let (sp, buttons) = linkify_spans(&sp, &app.explorer.root, pal);
                rows.push(Row {
                    spans: sp,
                    buttons,
                    ..Default::default()
                });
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
                w.saturating_sub(if is_delegate_card(t) { 12 } else { 3 }),
            );
            let status_word = match t.status {
                ToolStatus::Pending => "pending",
                ToolStatus::Running => "running",
                ToolStatus::Done => "done",
                ToolStatus::Failed => "failed",
            };
            let status_st = match t.status {
                ToolStatus::Failed => Style::default().fg(pal.error),
                ToolStatus::Running => Style::default().fg(pal.accent),
                _ => Style::default().fg(pal.popup_dim),
            };
            // Parallelism cues: a ┆ rail when this card sits in a
            // run of adjacent tool cards, a ∥ lane tag (with a
            // trailing ∥ bookend) on delegate cards, and a ⧉ size
            // tag closing a batch. All neighbor-derived state is
            // in the fingerprint, so cached rows stay correct.
            let prev_tool = i > 0 && matches!(a.entries[i - 1], Entry::Tool(_));
            let next_tool = matches!(a.entries.get(i + 1), Some(Entry::Tool(_)));
            let in_batch = prev_tool || next_tool;
            let delegate = is_delegate_card(t);
            let lane = if delegate {
                delegate_lane(&a.entries, i)
            } else {
                0
            };
            let batch_tag = if in_batch && !next_tool {
                let mut len = 1usize;
                let mut j = i;
                while j > 0 && matches!(a.entries[j - 1], Entry::Tool(_)) {
                    len += 1;
                    j -= 1;
                }
                (len >= 2).then_some(len)
            } else {
                None
            };
            let mut title_spans: Vec<(String, Style)> = Vec::with_capacity(6);
            if in_batch {
                title_spans.push(("┆ ".into(), Style::default().fg(pal.popup_dim)));
            }
            title_spans.push((format!("{mark} "), mark_st));
            if delegate {
                title_spans.push((format!("∥{lane} "), Style::default().fg(pal.accent)));
            }
            title_spans.push((title, Style::default().fg(pal.fg)));
            title_spans.push((format!(" · {status_word}"), status_st));
            if delegate {
                title_spans.push((" ∥".into(), Style::default().fg(pal.popup_dim)));
            }
            if let Some(len) = batch_tag {
                title_spans.push((format!(" ⧉{len}"), Style::default().fg(pal.popup_dim)));
            }
            rows.push(Row {
                spans: title_spans,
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
                let rel = d
                    .path
                    .strip_prefix(&app.explorer.root)
                    .unwrap_or(&d.path)
                    .display()
                    .to_string();
                if paper_post {
                    let header = crate::avant::paper_post::sheet_header(&rel, w);
                    // AV-83: plasma-painted header. Static phase
                    // (seeded by path) keeps cached entry rows stable.
                    let spans = if luxe {
                        let phase = rel.bytes().fold(0.0f64, |a, b| a + f64::from(b) * 0.37);
                        luxe_spans(&header, phase, 0.0, 1.0)
                    } else {
                        vec![(header, Style::default().fg(pal.accent))]
                    };
                    rows.push(Row {
                        spans,
                        target: target.clone(),
                        ..Default::default()
                    });
                } else {
                    // Classic mode has no sheet header: name the
                    // file and its change size instead.
                    let add = d.new.lines().count();
                    let rem = d.old.as_deref().map_or(0, |o| o.lines().count());
                    rows.push(Row {
                        spans: vec![(
                            format!("  {rel} +{add:>3} −{rem:>3}"),
                            Style::default().fg(pal.popup_dim),
                        )],
                        target: target.clone(),
                        ..Default::default()
                    });
                }
                let mut added = 0usize;
                let mut removed = 0usize;
                for (li, (sign, text, marks)) in lines.iter().enumerate() {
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
                    if !paper_post {
                        // Classic rows carry word-level marks: the
                        // changed words stand out bold and tinted
                        // toward the sign color.
                        let body = marked_spans(text, marks, Style::default().fg(fgc), pal, *sign);
                        let wrapped = hard_wrap_spans(&body, w.saturating_sub(5));
                        for (k, wsp) in wrapped.into_iter().enumerate() {
                            let pfx = if k == 0 {
                                format!("{:>2} {sign} ", li + 1)
                            } else {
                                format!("{:>2}  ", li + 1)
                            };
                            let mut spans = vec![(pfx, Style::default().fg(fgc))];
                            spans.extend(wsp);
                            rows.push(Row {
                                spans,
                                bg: Some(bg),
                                target: target.clone(),
                                ..Default::default()
                            });
                        }
                        continue;
                    }
                    let avail = w.saturating_sub(if paper_post { 7 } else { 5 });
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
                                format!("{:>2} {sign} {c}", li + 1)
                            } else {
                                format!("{:>2}  {c}", li + 1)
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
            if !t.diffs.is_empty() {
                let mut paths: Vec<String> = Vec::new();
                let (mut add, mut rem) = (0usize, 0usize);
                for d in &t.diffs {
                    let rel = d
                        .path
                        .strip_prefix(&app.explorer.root)
                        .unwrap_or(&d.path)
                        .display()
                        .to_string();
                    if !paths.contains(&rel) {
                        paths.push(rel);
                    }
                    add += d.new.lines().count();
                    rem += d.old.as_deref().map_or(0, |o| o.lines().count());
                }
                paths.sort();
                let names = paths.join(", ");
                let mut label = format!("  ↳ {names} · +{add:>3} −{rem:>3}");
                // Semantic touch: name the declarations this edit
                // introduced or rewrote.
                let mut decls: Vec<String> = Vec::new();
                for d in &t.diffs {
                    for l in d.new.lines() {
                        if let Some(nm) = decl_name(l)
                            && !decls.contains(&nm)
                        {
                            decls.push(nm);
                        }
                    }
                }
                if !decls.is_empty() {
                    let show = decls.len().min(3);
                    label.push_str(&format!(" · {}", decls[..show].join(", ")));
                    if decls.len() > 3 {
                        label.push_str(&format!(" +{}", decls.len() - 3));
                    }
                }
                rows.push(Row::text(ellipsize(&label, w), dim));
            }
            if t.diffs.is_empty()
                && (!matches!(t.kind.as_str(), "read" | "edit") || t.status == ToolStatus::Failed)
                && let Some(text) = &t.text
            {
                let line_st = if t.status == ToolStatus::Failed {
                    Style::default().fg(pal.error)
                } else {
                    dim
                };
                let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                // Runs of identical lines (progress spinners,
                // repeated warnings) collapse to one ×n line.
                let mut collapsed: Vec<(String, usize)> = Vec::new();
                for l in &all {
                    match collapsed.last_mut() {
                        Some((prev, n)) if prev.as_str() == *l => *n += 1,
                        _ => collapsed.push(((*l).to_string(), 1)),
                    }
                }
                let mut shown: Vec<(String, usize)> = collapsed.iter().take(4).cloned().collect();
                // Pin the first unseen error line into view (marked
                // with a warning glyph) instead of burying it below
                // the preview fold.
                let mut pinned: Option<usize> = None;
                if let Some(line) = collapsed
                    .iter()
                    .skip(4)
                    .find(|(l, _)| l.to_ascii_lowercase().contains("error"))
                {
                    let at = 1usize.min(shown.len());
                    shown.insert(at, line.clone());
                    pinned = Some(at);
                }
                for (si, (l, n)) in shown.iter().enumerate() {
                    let st = if l.to_ascii_lowercase().contains("error") {
                        Style::default().fg(pal.error)
                    } else {
                        line_st
                    };
                    let pin = if pinned == Some(si) { "⚠ " } else { "" };
                    let body = if *n > 1 {
                        format!("  │ {pin}{l} ×{n}")
                    } else {
                        format!("  │ {pin}{l}")
                    };
                    // Chat wrapping: long tool lines wrap to panel
                    // width (continuations indented) instead of
                    // ellipsizing/clipping.
                    for (k, wl) in wrap_text(&body, w).into_iter().enumerate() {
                        let wl = if k == 0 { wl } else { format!("  │ {wl}") };
                        let sp = swatch_spans(&[(wl, st)]);
                        let (sp, buttons) = linkify_spans(&sp, &app.explorer.root, pal);
                        rows.push(Row {
                            spans: sp,
                            buttons,
                            ..Default::default()
                        });
                    }
                }
                let more = collapsed
                    .len()
                    .saturating_sub(if pinned.is_some() { 5 } else { 4 });
                if more > 0 {
                    rows.push(Row::text(format!("  │ … {more} more lines"), dim));
                }
            }
        }
        Entry::Plan(items) => {
            let done = items.iter().filter(|(_, s)| *s == PlanStatus::Done).count();
            let running_n = items
                .iter()
                .filter(|(_, s)| *s == PlanStatus::Running)
                .count();
            let pct = if items.is_empty() {
                0
            } else {
                done * 100 / items.len()
            };
            let meter = crate::avant::faces::plan_meter(done, items.len(), 5);
            let mut head = format!("Plan {done}/{} · {pct:>3}% {meter}", items.len());
            let pending_n = items
                .iter()
                .filter(|(_, s)| *s == PlanStatus::Pending)
                .count();
            if pending_n > 0 {
                head.push_str(&format!(" · {pending_n} left"));
            }
            if let Some((cur, _)) = items.iter().find(|(_, s)| *s == PlanStatus::Running) {
                head.push_str(&format!(" ▶ {}", ellipsize(cur, 24)));
            }
            if running_n > 1 {
                head.push_str(&format!(" ⧉×{running_n}"));
            }
            rows.push(Row::text(ellipsize(&head, w), bold(dim)));
            for (c, s) in items {
                let (m, st) = match s {
                    PlanStatus::Pending => ("○", Style::default().fg(pal.fg)),
                    PlanStatus::Running => ("◐", Style::default().fg(pal.accent)),
                    PlanStatus::Done => ("✓", Style::default().fg(pal.popup_dim)),
                };
                let expanded = expand_icons_str(c);
                for (k, l) in wrap_text(&expanded, w.saturating_sub(2))
                    .into_iter()
                    .enumerate()
                {
                    let p = if k == 0 { format!("{m} ") } else { "  ".into() };
                    let pst = if k == 0 { st } else { Style::default() };
                    rows.push(Row {
                        spans: vec![(p, pst), (l, st)],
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
                Some(c) => {
                    let label = p
                        .options
                        .iter()
                        .find(|(id, _, _)| id == c)
                        .map(|(_, label, _)| label.clone())
                        .unwrap_or_else(|| c.clone());
                    rows.push(Row::text(format!("  → {label}"), dim));
                }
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
            let (glyph, st) = if *error {
                ("✗ ", Style::default().fg(pal.error))
            } else {
                ("ℹ ", Style::default().fg(pal.popup_dim))
            };
            let bg = if *error {
                Some(mix(panel_bg, pal.error, 0.12))
            } else {
                None
            };
            let run = notice_run(&a.entries, i);
            let body = if run > 1 {
                format!("{text} ×{run}")
            } else {
                text.clone()
            };
            let body = expand_icons_str(&body);
            for (k, l) in wrap_text(&body, w.saturating_sub(2))
                .into_iter()
                .enumerate()
            {
                let line = if k == 0 {
                    format!("{glyph}{l}")
                } else {
                    format!("  {l}")
                };
                let sp = swatch_spans(&[(line, st)]);
                let (sp, buttons) = linkify_spans(&sp, &app.explorer.root, pal);
                rows.push(Row {
                    spans: sp,
                    bg,
                    target: None,
                    buttons,
                });
            }
        }
    }
    rows
}
