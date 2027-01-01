use super::*;

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub(super) fn spinner() -> &'static str {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    SPINNER[(ms / 90) as usize % SPINNER.len()]
}

/// Seconds since the Unix epoch: the animation clock for AV-81 faces
/// (same source the spinner uses, so stage and spinner agree).
pub(super) fn tick_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// One rendered row of the transcript.
#[derive(Default, Clone)]
pub(super) struct Row {
    pub(super) spans: Vec<(String, Style)>,
    pub(super) bg: Option<Color>,
    pub(super) target: Option<AgentTarget>,
    /// Extra click targets inside the row: (x offset, width, target).
    pub(super) buttons: Vec<(u16, u16, AgentTarget)>,
}

pub(super) type SpanList = Vec<(String, Style)>;
pub(super) type ButtonList = Vec<(u16, u16, AgentTarget)>;
pub(super) type DiffLine = (char, String, Vec<(usize, usize)>);

impl Row {
    pub(super) fn text(s: impl Into<String>, st: Style) -> Self {
        Row {
            spans: vec![(s.into(), st)],
            ..Default::default()
        }
    }
    pub(super) fn blank() -> Self {
        Row::default()
    }
}

/// The display columns `[lo, hi)` of a row inside the selection, in display
/// column units.
pub(super) fn selection_cols(sel: AgentSelection, abs_row: usize, tw: u16) -> Option<(u16, u16)> {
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
pub(super) fn selection_text(rows: &[Row], sel: AgentSelection, tw: usize) -> String {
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
pub(super) fn wrap_styled(segs: &[(String, Style)], w: usize, indent: &str) -> Vec<Vec<(String, Style)>> {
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
pub(super) fn chunk(s: &str, w: usize) -> Vec<String> {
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
