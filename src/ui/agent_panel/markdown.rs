use super::*;

/// (position, length) of entry `i` within its consecutive-Thought run.
pub(super) fn thought_span(entries: &[Entry], i: usize) -> (usize, usize) {
    let is_thought = |e: &Entry| matches!(e, Entry::Thought(_));
    if !is_thought(&entries[i]) {
        return (1, 1);
    }
    let mut pos = 1usize;
    let mut j = i;
    while j > 0 && is_thought(&entries[j - 1]) {
        pos += 1;
        j -= 1;
    }
    let mut len = pos;
    let mut k = i;
    while k + 1 < entries.len() && is_thought(&entries[k + 1]) {
        len += 1;
        k += 1;
    }
    (pos, len)
}

/// Position of entry `i` within a run of identical consecutive
/// agent messages (1 = first). Models sometimes repeat a reply
/// verbatim after a retry; repeats collapse to one line.
pub(super) fn agent_repeat_pos(entries: &[Entry], i: usize) -> usize {
    let cur = match &entries[i] {
        Entry::Agent(t) => t.trim_matches('\n'),
        _ => return 1,
    };
    let mut pos = 1usize;
    let mut j = i;
    while j > 0 {
        match &entries[j - 1] {
            Entry::Agent(p) if p.trim_matches('\n') == cur => {
                pos += 1;
                j -= 1;
            }
            _ => break,
        }
    }
    pos
}

/// Tiny block sparkline of the last user-turn lengths (sqrt-scaled),
/// for the session strip. None until there are enough turns.
pub(super) fn turn_sparkline(entries: &[Entry]) -> Option<String> {
    let lens: Vec<f64> = entries
        .iter()
        .filter_map(|e| match e {
            Entry::User(t) => Some((t.chars().count() as f64).sqrt()),
            _ => None,
        })
        .collect();
    if lens.len() < 4 {
        return None;
    }
    let tail = &lens[lens.len().saturating_sub(12)..];
    let (mut lo, mut hi) = (f64::MAX, 0.0f64);
    for v in tail {
        if *v < lo {
            lo = *v;
        }
        if *v > hi {
            hi = *v;
        }
    }
    const BLOCKS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let mut s = String::new();
    for v in tail {
        let t = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
        let idx = ((t * 7.0).round() as usize).min(7);
        s.push_str(BLOCKS[idx]);
    }
    Some(s)
}

/// Inline markdown: `code`, **bold**, *italic*. Links render
/// as their label only, underlined — the URL stays out of the way.
pub(super) fn inline_md(line: &str, base: Style, code: Style) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_code = false;
    let mut in_bold = false;
    let mut in_italic = false;
    let chars: Vec<char> = line.chars().collect();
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
    let mut idx = 0usize;
    while idx < chars.len() {
        let c = chars[idx];
        idx += 1;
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
            if idx < chars.len() && chars[idx] == '*' {
                idx += 1;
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
        } else if c == '[' && !in_code {
            // Try `[label](url)`: scan ahead without committing;
            // on failure the bracket stays literal text.
            let mut j = idx;
            let mut label = String::new();
            let mut closed = false;
            while j < chars.len() {
                if chars[j] == ']' {
                    closed = true;
                    break;
                }
                if chars[j] == '[' {
                    break;
                }
                label.push(chars[j]);
                j += 1;
            }
            let mut linked = false;
            if closed && j + 1 < chars.len() && chars[j + 1] == '(' {
                let mut k = j + 2;
                while k < chars.len() && chars[k] != ')' {
                    k += 1;
                }
                if k < chars.len() {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), style(in_code, in_bold, in_italic)));
                    }
                    let link_st =
                        style(false, in_bold, in_italic).add_modifier(Modifier::UNDERLINED);
                    out.push((expand_icons_str(&label), link_st));
                    let url: String = chars[j + 2..k].iter().collect();
                    if let Some(host) = url_host(&url) {
                        out.push((
                            format!(" ↗{host}"),
                            style(false, in_bold, in_italic).add_modifier(Modifier::DIM),
                        ));
                    }
                    idx = k + 1;
                    linked = true;
                }
            }
            if !linked {
                cur.push(c);
            }
        } else if (c == '$' || c == '\\') && !in_code {
            // Icon: dollar-name-dollar or bare backslash-name (see icon_glyph).
            // Unknown names and stray $/\ stay literal.
            if let Some((glyph, len)) = icon_at(&chars, idx - 1) {
                if !cur.is_empty() {
                    out.push((std::mem::take(&mut cur), style(in_code, in_bold, in_italic)));
                }
                out.push((glyph.to_string(), style(false, in_bold, in_italic)));
                idx += len - 1;
            } else {
                cur.push(c);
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

/// Split a markdown table row (`| a | b |`) into trimmed cells.
pub(super) fn table_cells(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    if !t.starts_with('|') || !t.ends_with('|') || t.matches('|').count() < 2 {
        return None;
    }
    Some(
        t.trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_string())
            .collect(),
    )
}

/// A markdown table separator row (`|---|---|`): consumed by the
/// table renderer instead of shown as data.
pub(super) fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|')
        && t.ends_with('|')
        && t.len() > 2
        && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Justify table columns: pad every cell to its column width and
/// join with ` │ `, shrinking the widest columns until each row
/// fits `w` cells.
pub(super) fn align_table(rows: &[Vec<String>], w: usize) -> Vec<String> {
    if rows.is_empty() {
        return Vec::new();
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let mut widths = vec![0usize; cols];
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            widths[i] = widths[i].max(usize::from(width(c)));
        }
    }
    loop {
        let total: usize = widths.iter().sum::<usize>() + 3 * cols.saturating_sub(1) + 2;
        if total <= w || widths.iter().all(|&x| x <= 3) {
            break;
        }
        let widest = widths
            .iter()
            .enumerate()
            .max_by_key(|&(_, &x)| x)
            .map(|(i, _)| i)
            .unwrap_or(0);
        widths[widest] = widths[widest].saturating_sub(1);
    }
    // Columns whose data cells are all numeric right-align, so
    // magnitudes line up digit-to-digit (header row 0 excluded).
    let numeric_col: Vec<bool> = (0..cols)
        .map(|ci| {
            rows.iter().skip(1).all(|r| {
                let c = r.get(ci).map(|s| s.trim()).unwrap_or("");
                !c.is_empty()
                    && c.bytes().all(|b| {
                        b.is_ascii_digit() || matches!(b, b'.' | b',' | b'%' | b'-' | b'+' | b'$')
                    })
            })
        })
        .collect();
    rows.iter()
        .enumerate()
        .map(|(ri, r)| {
            let cells: Vec<String> = (0..cols)
                .map(|i| {
                    let c = r.get(i).map(|s| s.as_str()).unwrap_or("");
                    let s = ellipsize(c, widths[i]);
                    let cw = usize::from(width(&s));
                    if ri > 0 && numeric_col[i] && cw < widths[i] {
                        format!("{}{s}", " ".repeat(widths[i] - cw))
                    } else {
                        let mut s = s;
                        while usize::from(width(&s)) < widths[i] {
                            s.push(' ');
                        }
                        s
                    }
                })
                .collect();
            format!(" {} ", cells.join(" │ "))
        })
        .collect()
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

/// Render one collected fence: language label (explicit or
/// auto-guessed from the first line), numbered + highlighted
/// lines with indent guides, a fold note for long fences, and
/// the copy-chip footer. Long fences fold to their first 12
/// lines — the copy chip always carries the complete text.
#[allow(clippy::too_many_arguments)]
fn render_fence(
    rows: &mut Vec<Row>,
    lines: &[String],
    lang: &str,
    explicit: bool,
    pal: &Palette,
    code_bg: Color,
    w: usize,
) {
    if lines.is_empty() {
        return;
    }
    let mut eff_lang = lang.to_string();
    if !explicit && let Some(g) = lines.first().and_then(|l| guess_fence_lang(l)) {
        eff_lang = g.to_string();
    }
    if !eff_lang.is_empty() {
        let label = if explicit {
            format!("▣ {eff_lang}")
        } else {
            format!("▣ {eff_lang} ·auto")
        };
        rows.push(Row {
            spans: vec![(label, Style::default().fg(pal.popup_dim))],
            bg: Some(code_bg),
            ..Default::default()
        });
    }
    const SHOW: usize = 12;
    const FOLD_OVER: usize = 14;
    let total = lines.len();
    let shown = if total > FOLD_OVER { SHOW } else { total };
    let mut in_block = false;
    for (idx, line) in lines.iter().take(shown).enumerate() {
        let hl = highlight_code_line(line, pal, &eff_lang, &mut in_block);
        let hl = indent_guide_spans(&hl, pal);
        for (k, wsp) in hard_wrap_spans(&hl, w.saturating_sub(3))
            .into_iter()
            .enumerate()
        {
            let num = if k == 0 {
                format!("{:>2} ", idx + 1)
            } else {
                "   ".to_string()
            };
            let mut spans = vec![(num, Style::default().fg(pal.popup_dim))];
            spans.extend(wsp);
            rows.push(Row {
                spans,
                bg: Some(code_bg),
                ..Default::default()
            });
        }
    }
    if total > shown {
        rows.push(Row {
            spans: vec![(
                format!("┆ ⋯ {} more lines", total - shown),
                Style::default().fg(pal.popup_dim),
            )],
            bg: Some(code_bg),
            ..Default::default()
        });
    }
    let head = format!("└ {total} lines ");
    let hw = width(&head);
    let mut spans = vec![(head, Style::default().fg(pal.popup_dim))];
    spans.push(("⧉ copy".into(), Style::default().fg(pal.accent)));
    rows.push(Row {
        spans,
        bg: Some(code_bg),
        buttons: vec![(
            hw,
            width("⧉ copy"),
            AgentTarget::CopyFence(lines.join("\n")),
        )],
        ..Default::default()
    });
}

pub(super) fn markdown(
    text: &str,
    w: usize,
    pal: &Palette,
    panel_bg: Color,
    root: &std::path::Path,
    rows: &mut Vec<Row>,
) {
    let base = Style::default().fg(pal.fg);
    let dim = Style::default().fg(pal.popup_dim);
    let code_st = Style::default().fg(pal.match_fg);
    let code_bg = mix(panel_bg, Color::Black, 0.35);
    let mut in_fence = false;
    let mut fence_lang = String::new();
    let mut fence_explicit = false;
    let mut fence_buf: Vec<String> = Vec::new();
    let raw_lines: Vec<&str> = text.lines().collect();
    let mut li = 0usize;
    while li < raw_lines.len() {
        let raw = raw_lines[li];
        li += 1;
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            if in_fence {
                render_fence(
                    rows,
                    &fence_buf,
                    &fence_lang,
                    fence_explicit,
                    pal,
                    code_bg,
                    w,
                );
                fence_buf.clear();
                fence_lang.clear();
                fence_explicit = false;
            } else {
                fence_buf.clear();
                fence_lang = line
                    .trim_start()
                    .trim_start_matches('`')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                fence_explicit = !fence_lang.is_empty();
            }
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            fence_buf.push(line.to_string());
            continue;
        }
        if line.is_empty() {
            rows.push(Row::blank());
            continue;
        }
        if let Some(first) = table_cells(line)
            && !is_table_separator(line)
        {
            let mut block: Vec<Vec<String>> = vec![first];
            while li < raw_lines.len() {
                let next = raw_lines[li].trim_end();
                if is_table_separator(next) {
                    li += 1;
                    continue;
                }
                match table_cells(next) {
                    Some(cells) => {
                        block.push(cells);
                        li += 1;
                    }
                    None => break,
                }
            }
            let aligned = align_table(&block, w);
            let multi = block.len() > 1;
            let zebra_bg = mix(panel_bg, pal.fg, 0.045);
            for (ri, l) in aligned.into_iter().enumerate() {
                let lw = usize::from(width(&l));
                let st = if ri == 0 && multi { bold(base) } else { base };
                let bg = if ri % 2 == 1 { Some(zebra_bg) } else { None };
                rows.push(Row {
                    spans: if ri > 0 {
                        percent_bar_spans(&l, st, pal)
                    } else {
                        vec![(l, st)]
                    },
                    bg,
                    ..Default::default()
                });
                if ri == 0 && multi {
                    rows.push(Row::text(
                        "─".repeat(lw.min(w)),
                        Style::default().fg(pal.border),
                    ));
                }
            }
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
        let heading_level = if trimmed.starts_with('#') {
            trimmed.chars().take_while(|c| *c == '#').count()
        } else {
            0
        };
        let (prefix, body, st, indent) = if heading_level > 0 {
            let hst = match heading_level {
                1 => bold(Style::default().fg(pal.accent)),
                2 => Style::default().fg(pal.accent),
                3 => bold(Style::default().fg(pal.fg)),
                _ => Style::default().fg(pal.fg),
            };
            (
                String::new(),
                trimmed.trim_start_matches('#').trim(),
                hst,
                "",
            )
        } else if let Some(b) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            if let Some(rest) = b.strip_prefix("[ ] ") {
                ("☐ ".to_string(), rest, base, "  ")
            } else if let Some(rest) = b.strip_prefix("[x] ").or_else(|| b.strip_prefix("[X] ")) {
                (
                    "☑ ".to_string(),
                    rest,
                    dim.add_modifier(Modifier::ITALIC),
                    "  ",
                )
            } else {
                ("• ".to_string(), b, base, "  ")
            }
        } else if let Some((num, rest)) = parse_ordered_list(trimmed) {
            let digits = num.trim_end().trim_end_matches('.');
            let p = format!("{:>2}. ", digits);
            let ind = if p.len() >= 5 { "     " } else { "    " };
            (p, rest, base, ind)
        } else if let Some(q) = trimmed
            .strip_prefix("> ")
            .or_else(|| trimmed.strip_prefix('>'))
        {
            (
                "▎ ".to_string(),
                q.trim_start(),
                dim.add_modifier(Modifier::ITALIC),
                "  ",
            )
        } else {
            (String::new(), line, base, "")
        };
        let is_quote = prefix == "▎ ";
        let mut segs = Vec::new();
        if !prefix.is_empty() {
            segs.push((prefix, Style::default().fg(pal.accent)));
        }
        // Section checklist tally: count tasks under this heading
        // until the next heading; the chip renders after the
        // gradient so it keeps its own accent color.
        let chip: Option<String> = if heading_level >= 2 {
            let (mut done, mut open) = (0usize, 0usize);
            for l in raw_lines.iter().skip(li) {
                let t = l.trim_start();
                if t.starts_with('#') {
                    break;
                }
                if t.starts_with("- [ ] ") || t.starts_with("* [ ] ") {
                    open += 1;
                } else if t.starts_with("- [x] ")
                    || t.starts_with("- [X] ")
                    || t.starts_with("* [x] ")
                    || t.starts_with("* [X] ")
                {
                    done += 1;
                }
            }
            (done + open > 0).then(|| format!(" ☑{done}/{}", done + open))
        } else {
            None
        };
        segs.extend(inline_md(body, st, code_st));
        // H1 letters graduate accent -> secondary brand color; H2
        // letters graduate accent -> chrome. Code spans inside a
        // heading ride the same gradient.
        if heading_level == 1 || heading_level == 2 {
            let total: usize = segs.iter().map(|(t, _)| t.chars().count()).sum();
            let mut idx = 0usize;
            let mut grad: Vec<(String, Style)> = Vec::with_capacity(segs.len());
            for (t, _old) in segs.drain(..) {
                let mut run = String::new();
                let mut run_st: Option<Style> = None;
                for ch in t.chars() {
                    let tt = if total > 1 {
                        idx as f32 / (total - 1) as f32
                    } else {
                        0.0
                    };
                    let gst = if heading_level == 1 {
                        bold(Style::default().fg(mix(pal.accent, pal.logo[1], tt)))
                    } else {
                        bold(Style::default().fg(mix(pal.accent, pal.fg, tt * 0.55)))
                    };
                    match run_st {
                        Some(s) if s == gst => run.push(ch),
                        Some(s) => {
                            grad.push((std::mem::take(&mut run), s));
                            run.push(ch);
                            run_st = Some(gst);
                        }
                        None => {
                            run.push(ch);
                            run_st = Some(gst);
                        }
                    }
                    idx += 1;
                }
                if let Some(s) = run_st
                    && !run.is_empty()
                {
                    grad.push((run, s));
                }
            }
            segs = grad;
        }
        if let Some(chip) = chip {
            segs.push((chip, Style::default().fg(pal.accent)));
        }
        let quote_bg = mix(panel_bg, pal.fg, 0.05);
        for l in wrap_styled(&segs, w, indent) {
            let l = swatch_spans(&l);
            let (l, buttons) = linkify_spans(&l, root, pal);
            rows.push(Row {
                spans: l,
                bg: if is_quote { Some(quote_bg) } else { None },
                buttons,
                ..Default::default()
            });
        }
        if heading_level == 1 || heading_level == 2 {
            let (rw, rc) = if heading_level == 1 {
                (w.min(48), pal.border)
            } else {
                (w.min(32), mix(pal.logo[1], panel_bg, 0.45))
            };
            rows.push(Row::text("─".repeat(rw), Style::default().fg(rc)));
        }
    }
    if in_fence {
        render_fence(
            rows,
            &fence_buf,
            &fence_lang,
            fence_explicit,
            pal,
            code_bg,
            w,
        );
    }
}

pub(super) fn tool_icon(kind: &str) -> &'static str {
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

pub(super) fn verb(kind: &str) -> &'static str {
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
