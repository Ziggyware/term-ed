use super::*;

/// Hard-wrap styled spans to `max_w` display columns, splitting
/// at arbitrary character boundaries (code and diff lines never
/// word-wrap). Always returns at least one (possibly empty) line.
pub(super) fn hard_wrap_spans(spans: &[(String, Style)], max_w: usize) -> Vec<Vec<(String, Style)>> {
    let max_w = max_w.max(1);
    let mut lines: Vec<Vec<(String, Style)>> = vec![Vec::new()];
    let mut used = 0usize;
    for (tok, st) in spans {
        let mut cur = String::new();
        for c in tok.chars() {
            let c = if c == '\t' { ' ' } else { c };
            if c.is_control() {
                continue;
            }
            let cw = c.width().unwrap_or(0);
            if used + cw > max_w && used > 0 {
                if !cur.is_empty() {
                    lines
                        .last_mut()
                        .unwrap()
                        .push((std::mem::take(&mut cur), *st));
                }
                lines.push(Vec::new());
                used = 0;
            }
            cur.push(c);
            used += cw;
        }
        if !cur.is_empty() {
            lines.last_mut().unwrap().push((cur, *st));
        }
    }
    lines
}

/// Re-style the byte range [lo, hi) of the spans' joined text,
/// splitting spans at the range boundaries. lo/hi must sit on
/// char boundaries.
fn restyle_range(
    spans: &[(String, Style)],
    lo: usize,
    hi: usize,
    style: Style,
) -> Vec<(String, Style)> {
    let mut out: Vec<(String, Style)> = Vec::with_capacity(spans.len() + 2);
    let mut pos = 0usize;
    for (tok, st) in spans {
        let end = pos + tok.len();
        let seg_lo = pos.max(lo);
        let seg_hi = end.min(hi);
        if seg_lo < seg_hi {
            if pos < seg_lo {
                out.push((tok[..seg_lo - pos].to_string(), *st));
            }
            out.push((tok[seg_lo - pos..seg_hi - pos].to_string(), style));
            if seg_hi < end {
                out.push((tok[seg_hi - pos..].to_string(), *st));
            }
        } else if !tok.is_empty() {
            out.push((tok.clone(), *st));
        }
        pos = end;
    }
    out
}

/// Found `#rrggbb` / `#rgb` tokens: (byte lo, byte hi, r, g, b).
/// `#` must begin a token, so refs like `issue#42` are ignored.
pub(super) fn color_tokens(text: &str) -> Vec<(usize, usize, u8, u8, u8)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let boundary = i == 0
            || (bytes[i - 1] as char).is_whitespace()
            || matches!(bytes[i - 1], b'(' | b'[' | b':' | b',' | b';');
        if bytes[i] == b'#' && boundary {
            let hex =
                |k: usize| -> bool { k < bytes.len() && (bytes[k] as char).is_ascii_hexdigit() };
            let parse = |s: &str| u8::from_str_radix(s, 16).unwrap_or(0);
            if (1..=6).all(|k| hex(i + k)) && !hex(i + 7) {
                let h = &text[i + 1..i + 7];
                out.push((i, i + 7, parse(&h[0..2]), parse(&h[2..4]), parse(&h[4..6])));
                i += 7;
                continue;
            }
            if (1..=3).all(|k| hex(i + k)) && !hex(i + 4) {
                let h = &text[i + 1..i + 4];
                let (r, g, b) = (parse(&h[0..1]), parse(&h[1..2]), parse(&h[2..3]));
                out.push((i, i + 4, r * 16 + r, g * 16 + g, b * 16 + b));
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Paint `#rrggbb` tokens as color swatches: the hex text itself
/// on a block of its own color, with contrasting foreground.
pub(super) fn swatch_spans(spans: &[(String, Style)]) -> Vec<(String, Style)> {
    let joined: String = spans.iter().map(|(t, _)| t.as_str()).collect();
    let toks = color_tokens(&joined);
    if toks.is_empty() {
        return spans.to_vec();
    }
    let mut cur: Vec<(String, Style)> = spans.to_vec();
    for &(lo, hi, r, g, b) in toks.iter().rev() {
        let lum = (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0;
        let fg = if lum > 0.62 {
            Color::Black
        } else {
            Color::White
        };
        let st = Style::default()
            .fg(fg)
            .bg(Color::Rgb(r, g, b))
            .add_modifier(Modifier::BOLD);
        cur = restyle_range(&cur, lo, hi, st);
    }
    cur
}

/// Color for a file reference by extension (`.rs` amber, `.md`
/// sky, ...), so links read by kind at a glance. Falls back to
/// the accent.
pub(super) fn ext_color(path: &std::path::Path, pal: &Palette) -> Color {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "rs" => Color::Rgb(230, 126, 34),
        "py" => Color::Rgb(255, 209, 102),
        "js" | "ts" | "tsx" | "jsx" | "mjs" | "cjs" => Color::Rgb(240, 220, 90),
        "md" | "markdown" | "txt" => Color::Rgb(120, 200, 255),
        "json" | "toml" | "yaml" | "yml" | "lock" => Color::Rgb(165, 220, 165),
        "html" | "htm" | "css" | "scss" => Color::Rgb(255, 140, 160),
        "go" => Color::Rgb(90, 210, 210),
        "sh" | "bash" | "zsh" => Color::Rgb(180, 230, 150),
        _ => pal.accent,
    }
}

/// Locate an absolute URL (`scheme://...`) in display text.
/// Returns (byte range, url). Trailing sentence punctuation is
/// trimmed from the match.
pub(super) fn url_span(text: &str) -> Option<(usize, usize, String)> {
    let bytes = text.as_bytes();
    let sep = text.find("://")?;
    let after = sep + 3;
    if after >= bytes.len() {
        return None;
    }
    // Scheme start: walk back over non-space, non-delimiter bytes.
    let mut s = sep;
    while s > 0 {
        let c = bytes[s - 1] as char;
        if c.is_whitespace() || matches!(c, '(' | '[' | '<' | '"' | '\'' | '`') {
            break;
        }
        s -= 1;
    }
    if s == sep || !text[s..sep].bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let mut e = after;
    while e < bytes.len() {
        let c = bytes[e] as char;
        if c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`') {
            break;
        }
        e += 1;
    }
    while e > after
        && matches!(
            bytes[e - 1] as char,
            '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']'
        )
    {
        e -= 1;
    }
    (e > after).then(|| (s, e, text[s..e].to_string()))
}

/// Display host for a URL: scheme, path, port, and leading `www.`
/// stripped. None for relative links, anchors, and mailto.
pub(super) fn url_host(url: &str) -> Option<String> {
    let off = url.find("://")? + 3;
    let rest = &url[off..];
    let host = rest.split('/').next()?;
    let host = host.split(':').next()?;
    let host = host.strip_suffix('.').unwrap_or(host);
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then(|| host.to_string())
}

/// Trailing mini bar for the first `N%` value in a table row
/// (█ filled / ░ empty, 8 cells), green at ≥50%, amber below.
pub(super) fn percent_bar_spans(row: &str, base: Style, pal: &Palette) -> Vec<(String, Style)> {
    let bytes = row.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i > 0 {
            let mut s = i;
            while s > 0 && (bytes[s - 1].is_ascii_digit() || bytes[s - 1] == b'.') {
                s -= 1;
            }
            if s < i
                && let Ok(v) = row[s..i].parse::<f64>()
                && v <= 100.0
            {
                let filled = ((v / 100.0 * 8.0).round() as usize).min(8);
                let bar = format!(" {}{}", "█".repeat(filled), "░".repeat(8 - filled));
                let st = Style::default().fg(if v >= 50.0 { pal.success } else { pal.warning });
                return vec![(row.to_string(), base), (bar, st)];
            }
        }
        i += 1;
    }
    vec![(row.to_string(), base)]
}

/// Overlay dim indent guides (┆ every 2 columns) on a code line's
/// leading whitespace, preserving total width (tabs count 2).
pub(super) fn indent_guide_spans(spans: &[(String, Style)], pal: &Palette) -> Vec<(String, Style)> {
    let guide = Style::default().fg(pal.popup_dim);
    let mut out: Vec<(String, Style)> = Vec::new();
    let mut depth = 0usize;
    let mut leading = true;
    'outer: for (tok, st) in spans {
        if !leading {
            out.push((tok.clone(), *st));
            continue;
        }
        let mut run = String::new();
        let mut run_guide = false;
        for (bi, c) in tok.char_indices() {
            match c {
                ' ' | '\t' => {
                    let reps = if c == '\t' { 2 } else { 1 };
                    for _ in 0..reps {
                        let g = depth.is_multiple_of(2);
                        if g != run_guide && !run.is_empty() {
                            out.push((
                                std::mem::take(&mut run),
                                if run_guide { guide } else { *st },
                            ));
                        }
                        run_guide = g;
                        run.push(if g { '┆' } else { ' ' });
                        depth += 1;
                    }
                }
                _ => {
                    if !run.is_empty() {
                        out.push((
                            std::mem::take(&mut run),
                            if run_guide { guide } else { *st },
                        ));
                    }
                    out.push((tok[bi..].to_string(), *st));
                    leading = false;
                    continue 'outer;
                }
            }
        }
        if !run.is_empty() {
            out.push((run, if run_guide { guide } else { *st }));
        }
    }
    out
}

/// Underline the first existing file reference in a row's spans
/// and attach its click target. Returns the (possibly re-styled)
/// spans plus button rects in display columns from the row start.
pub(super) fn linkify_spans(
    spans: &[(String, Style)],
    root: &std::path::Path,
    pal: &Palette,
) -> (SpanList, ButtonList) {
    let joined: String = spans.iter().map(|(t, _)| t.as_str()).collect();
    if let Some((lo, hi, path, line)) = file_ref_span(&joined, root) {
        let st = Style::default()
            .fg(ext_color(&path, pal))
            .add_modifier(Modifier::UNDERLINED);
        let out = restyle_range(spans, lo, hi, st);
        let x = width(&joined[..lo]);
        let wdt = width(&joined[lo..hi]);
        return (out, vec![(x, wdt, AgentTarget::OpenFile(path, line))]);
    }
    // No file reference: an absolute URL becomes click-to-copy.
    if let Some((lo, hi, url)) = url_span(&joined) {
        let st = Style::default()
            .fg(pal.accent)
            .add_modifier(Modifier::UNDERLINED);
        let out = restyle_range(spans, lo, hi, st);
        let x = width(&joined[..lo]);
        let wdt = width(&joined[lo..hi]);
        return (out, vec![(x, wdt, AgentTarget::CopyText(url))]);
    }
    (spans.to_vec(), Vec::new())
}

/// Byte ranges of the words that changed between a replaced
/// old/new line pair: inserted words (in `line`) when `inserted`,
/// else the deleted words (in `line`).
fn word_marks(line: &str, other: &str, inserted: bool) -> Vec<(usize, usize)> {
    let d = if inserted {
        similar::TextDiff::from_words(other, line)
    } else {
        similar::TextDiff::from_words(line, other)
    };
    let mut ranges = Vec::new();
    let mut pos = 0usize;
    for change in d.iter_all_changes() {
        let v = change.value();
        let hit = if inserted {
            change.tag() == similar::ChangeTag::Insert
        } else {
            change.tag() == similar::ChangeTag::Delete
        };
        if hit && !v.trim().is_empty() {
            ranges.push((pos, pos + v.len()));
        }
        match change.tag() {
            similar::ChangeTag::Equal => pos += v.len(),
            similar::ChangeTag::Insert if inserted => pos += v.len(),
            similar::ChangeTag::Delete if !inserted => pos += v.len(),
            _ => {}
        }
    }
    ranges
}

/// Split a diff line into base/changed-word spans (changed words
/// bold and pulled toward the sign color).
pub(super) fn marked_spans(
    text: &str,
    marks: &[(usize, usize)],
    base: Style,
    pal: &Palette,
    sign: char,
) -> Vec<(String, Style)> {
    if marks.is_empty() {
        return vec![(text.to_string(), base)];
    }
    let hot = bold(Style::default().fg(mix(
        pal.fg,
        if sign == '-' {
            pal.diff_deleted
        } else {
            pal.diff_added
        },
        0.6,
    )));
    let mut out = Vec::new();
    let mut pos = 0usize;
    for &(lo, hi) in marks {
        if lo > pos && lo <= text.len() {
            out.push((text[pos..lo].to_string(), base));
        }
        if hi <= text.len() && lo < hi {
            out.push((text[lo..hi].to_string(), hot));
        }
        pos = pos.max(hi.min(text.len()));
    }
    if pos < text.len() {
        out.push((text[pos..].to_string(), base));
    }
    out
}

/// Changed lines of a diff snippet with word-level marks: returns
/// up to `limit` changed lines and the total changed count. Each
/// line carries byte ranges of its changed words (empty outside
/// replaced-line pairs). Paired -/+ lines sit adjacent.
pub(super) fn diff_lines(old: Option<&str>, new: &str, limit: usize) -> (Vec<DiffLine>, usize) {
    let old = old.unwrap_or("");
    let d = similar::TextDiff::configure()
        .timeout(Duration::from_millis(20))
        .diff_lines(old, new);
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    fn clean(s: &str) -> &str {
        s.trim_end_matches(['\n', '\r'])
    }
    let mut out: Vec<DiffLine> = Vec::with_capacity(limit.min(16));
    let mut total = 0usize;
    for op in d.ops() {
        match *op {
            similar::DiffOp::Equal { .. } => {}
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for k in 0..new_len {
                    total += 1;
                    if out.len() < limit {
                        out.push(('+', clean(new_lines[new_index + k]).to_string(), Vec::new()));
                    }
                }
            }
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for k in 0..old_len {
                    total += 1;
                    if out.len() < limit {
                        out.push(('-', clean(old_lines[old_index + k]).to_string(), Vec::new()));
                    }
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let paired = old_len.min(new_len);
                for k in 0..old_len.max(new_len) {
                    if k < old_len {
                        total += 1;
                        if out.len() < limit {
                            let m = if k < paired {
                                word_marks(
                                    clean(old_lines[old_index + k]),
                                    clean(new_lines[new_index + k]),
                                    false,
                                )
                            } else {
                                Vec::new()
                            };
                            out.push(('-', clean(old_lines[old_index + k]).to_string(), m));
                        }
                    }
                    if k < new_len {
                        total += 1;
                        if out.len() < limit {
                            let m = if k < paired {
                                word_marks(
                                    clean(new_lines[new_index + k]),
                                    clean(old_lines[old_index + k]),
                                    true,
                                )
                            } else {
                                Vec::new()
                            };
                            out.push(('+', clean(new_lines[new_index + k]).to_string(), m));
                        }
                    }
                }
            }
        }
    }
    (out, total)
}
