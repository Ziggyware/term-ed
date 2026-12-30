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

/// LaTeX-style icon names understood by the chat renderer, mapped
/// to their Unicode glyphs. `$\rightarrow$` (or bare `\rightarrow`)
/// renders as →. Unknown names stay literal, so currency ($5),
/// paths, and escape sequences are never mangled.
fn icon_glyph(name: &str) -> Option<&'static str> {
    Some(match name {
        // Arrows
        "leftarrow" => "←",
        "rightarrow" => "→",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "leftrightarrow" => "↔",
        "Leftarrow" => "⇐",
        "Rightarrow" => "⇒",
        "Uparrow" => "⇑",
        "Downarrow" => "⇓",
        "Leftrightarrow" => "⇔",
        "longleftarrow" => "⟵",
        "longrightarrow" => "⟶",
        "Longleftarrow" => "⟸",
        "Longrightarrow" => "⟹",
        "mapsto" => "↦",
        "Mapsto" => "⟼",
        "hookleftarrow" => "↩",
        "hookrightarrow" => "↪",
        "twoheadleftarrow" => "↢",
        "twoheadrightarrow" => "↠",
        "leftarrowtail" => "↢",
        "rightarrowtail" => "↣",
        "nearrow" => "↗",
        "nwarrow" => "↖",
        "searrow" => "↘",
        "swarrow" => "↙",
        "curvearrowleft" => "↶",
        "curvearrowright" => "↷",
        "updownarrow" => "↕",
        "Updownarrow" => "⇕",
        "leadsto" => "⇝",
        "rightsquigarrow" => "⇝",
        // Operators and relations
        "pm" => "±",
        "mp" => "∓",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "ast" => "∗",
        "star" => "★",
        "bigstar" => "★",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "odot" => "⊙",
        "dagger" => "†",
        "ddagger" => "‡",
        "leq" => "≤",
        "geq" => "≥",
        "neq" => "≠",
        "equiv" => "≡",
        "approx" => "≈",
        "sim" => "∼",
        "simeq" => "≃",
        "propto" => "∝",
        "in" => "∈",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "empty" => "∅",
        "emptyset" => "∅",
        "exists" => "∃",
        "nexists" => "∄",
        "forall" => "∀",
        "neg" => "¬",
        "land" => "∧",
        "lor" => "∨",
        "cap" => "∩",
        "cup" => "∪",
        "therefore" => "∴",
        "because" => "∵",
        // Big operators and misc math
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "oint" => "∮",
        "sqrt" => "√",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "aleph" => "ℵ",
        "hbar" => "ℏ",
        "ell" => "ℓ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "prime" => "′",
        "Prime" => "″",
        "angle" => "∠",
        "triangle" => "△",
        // Greek letters
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Shapes and UI icons
        "heart" => "♥",
        "diamond" => "◆",
        "lozenge" => "◊",
        "square" => "■",
        "blacksquare" => "■",
        "whitecircle" => "○",
        "blackcircle" => "●",
        "circle" => "●",
        "checkmark" => "✓",
        "tick" => "✓",
        "cross" => "✗",
        "ballotbox" => "☐",
        "ballotcheck" => "☑",
        "gear" => "⚙",
        "scissors" => "✂",
        "pencil" => "✎",
        "warning" => "⚠",
        "info" => "ℹ",
        "section" => "§",
        "paragraph" => "¶",
        "degree" => "°",
        "permille" => "‰",
        "copyright" => "©",
        "registered" => "®",
        "trademark" => "™",
        _ => return None,
    })
}

/// Scan an icon escape at `chars[start]`: either the documented
/// `$\name$` form or a bare `\name`. Returns the glyph and the
/// number of chars consumed. Unknown names yield None so the
/// text stays literal.
fn icon_at(chars: &[char], start: usize) -> Option<(&'static str, usize)> {
    let mut i = start;
    let wrapped = chars.get(i) == Some(&'$');
    if wrapped {
        i += 1;
    }
    if chars.get(i) != Some(&'\\') {
        return None;
    }
    i += 1;
    let name_start = i;
    while chars.get(i).is_some_and(|c| c.is_ascii_alphabetic()) {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name: String = chars[name_start..i].iter().collect();
    let glyph = icon_glyph(&name)?;
    if wrapped {
        if chars.get(i) != Some(&'$') {
            return None;
        }
        i += 1;
    }
    Some((glyph, i - start))
}

/// Expand icon escapes in plain (non-markdown) chat text: user
/// messages, thoughts, notices, and plan items.
fn expand_icons_str(text: &str) -> String {
    if !text.contains('$') && !text.contains('\\') {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        if (chars[i] == '$' || chars[i] == '\\')
            && let Some((glyph, len)) = icon_at(&chars, i)
        {
            out.push_str(glyph);
            i += len;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Lightweight syntax highlighting for fenced code in chat:
/// comments, strings, numbers, keywords, and types get palette
/// colors. Block-comment state carries across fence lines.
fn highlight_code_line(
    line: &str,
    pal: &Palette,
    lang: &str,
    in_block_comment: &mut bool,
) -> Vec<(String, Style)> {
    fn push_span(spans: &mut Vec<(String, Style)>, text: String, style: Style) {
        if !text.is_empty() {
            spans.push((text, style));
        }
    }
    const KEYWORDS: [&str; 42] = [
        "fn", "let", "mut", "pub", "struct", "enum", "trait", "impl", "for", "in", "if",
        "else", "match", "return", "loop", "while", "break", "continue", "const", "static",
        "use", "mod", "crate", "async", "await", "move", "ref", "type", "where", "as", "true",
        "false", "class", "def", "import", "from", "function", "var", "func", "package", "go",
        "echo",
    ];
    let base = Style::default().fg(pal.fg);
    let kw_st = Style::default().fg(pal.accent);
    let ty_st = Style::default().fg(pal.logo[0]);
    let str_st = Style::default().fg(pal.success);
    let num_st = Style::default().fg(pal.warning);
    let com_st = Style::default()
        .fg(pal.popup_dim)
        .add_modifier(Modifier::ITALIC);
    let hash_comment = ["python", "bash", "sh", "shell", "ruby", "perl", "yaml", "toml", "make"]
        .iter()
        .any(|l| lang.contains(l));
    let chars: Vec<char> = line.chars().collect();
    let mut spans: Vec<(String, Style)> = Vec::new();
    let mut i = 0usize;
    // Consume a block comment starting at i (chars[i..i+2] == "/*" or
    // already inside one); updates the carried state.
    let take_block = |chars: &[char], i: &mut usize, spans: &mut Vec<(String, Style)>| {
        let start = *i;
        while *i < chars.len() {
            if chars[*i] == '*' && chars.get(*i + 1) == Some(&'/') {
                *i += 2;
                push_span(spans, chars[start..*i].iter().collect(), com_st);
                return false;
            }
            *i += 1;
        }
        push_span(spans, chars[start..*i].iter().collect(), com_st);
        true
    };
    if *in_block_comment {
        *in_block_comment = take_block(&chars, &mut i, &mut spans);
    }
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            push_span(&mut spans, chars[i..].iter().collect(), com_st);
            break;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            *in_block_comment = take_block(&chars, &mut i, &mut spans);
            continue;
        }
        if c == '#' && hash_comment {
            push_span(&mut spans, chars[i..].iter().collect(), com_st);
            break;
        }
        if c == '"' || c == '\'' || c == '`' {
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i = (i + 2).min(chars.len());
                } else if chars[i] == c {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            push_span(&mut spans, chars[start..i].iter().collect(), str_st);
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_')
            {
                i += 1;
            }
            push_span(&mut spans, chars[start..i].iter().collect(), num_st);
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let st = if KEYWORDS.contains(&word.as_str()) {
                kw_st
            } else if word.chars().next().is_some_and(|f| f.is_ascii_uppercase()) {
                ty_st
            } else {
                base
            };
            push_span(&mut spans, word, st);
            continue;
        }
        push_span(&mut spans, c.to_string(), base);
        i += 1;
    }
    spans
}

/// Guess a fence language from its first line when the model left
/// the fence unlabeled, so highlighting and the ▣ label still work.
fn guess_fence_lang(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if let Some(shebang) = t.strip_prefix("#!") {
        return Some(
            if shebang.contains("python") {
                "python"
            } else if shebang.contains("node") {
                "javascript"
            } else {
                "bash"
            },
        );
    }
    if t.starts_with('{') || t.starts_with('[') {
        return Some("json");
    }
    if t.starts_with("<?xml") {
        return Some("xml");
    }
    if t.starts_with("<?php") {
        return Some("php");
    }
    if t.starts_with("fn ") || t.starts_with("pub fn") || t.starts_with("impl ") {
        return Some("rust");
    }
    if t.starts_with("def ") || t.starts_with("import ") || t.starts_with("from ") {
        return Some("python");
    }
    if t.starts_with("package ") || t.starts_with("func ") {
        return Some("go");
    }
    if t.starts_with("function ") || t.starts_with("const ") || t.starts_with("let ") {
        return Some("javascript");
    }
    None
}

/// Locate a clickable file reference in display text: first a
/// `path:line` token whose file exists, else a bare path token
/// (contains `/` or a short extension) that exists under `root`
/// (or absolutely). Returns (byte range, absolute path, line).
fn file_ref_span(
    text: &str,
    root: &std::path::Path,
) -> Option<(usize, usize, std::path::PathBuf, Option<u32>)> {
    let chars: Vec<char> = text.chars().collect();
    let mut byte_of: Vec<usize> = Vec::with_capacity(chars.len() + 1);
    let mut b = 0usize;
    for c in &chars {
        byte_of.push(b);
        b += c.len_utf8();
    }
    byte_of.push(b);
    let resolve = |token: &str| -> Option<std::path::PathBuf> {
        let cand = if std::path::Path::new(token).is_absolute() {
            std::path::PathBuf::from(token)
        } else {
            root.join(token)
        };
        cand.is_file().then_some(cand)
    };
    // Pass 1: path:line.
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == ':' && i > 0 {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                let mut s = i;
                while s > 0
                    && (chars[s - 1].is_ascii_alphanumeric()
                        || matches!(chars[s - 1], '_' | '.' | '/' | '\\' | '-'))
                {
                    s -= 1;
                }
                let token: String = chars[s..i].iter().collect();
                if token.contains('.') {
                    let digits: String = chars[i + 1..j].iter().collect();
                    if let Ok(line) = digits.parse::<u32>()
                        && let Some(p) = resolve(&token)
                    {
                        return Some((byte_of[s], byte_of[j], p, Some(line)));
                    }
                }
            }
        }
        i += 1;
    }
    // Pass 2: bare existing path.
    let is_trim = |c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | ':'
        )
    };
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        let raw: String = chars[start..i].iter().collect();
        let token = raw.trim_matches(is_trim);
        if token.is_empty() || token.contains("://") {
            continue;
        }
        let has_sep = token.contains('/');
        let has_ext = token.rsplit('.').next().is_some_and(|e| {
            !e.is_empty()
                && e.len() <= 5
                && e.bytes().all(|x| x.is_ascii_alphanumeric())
                && token.contains('.')
        });
        if !has_sep && !has_ext {
            continue;
        }
        if let Some(p) = resolve(token) {
            let lo = byte_of[start] + raw.find(token).unwrap_or(0);
            return Some((lo, lo + token.len(), p, None));
        }
    }
    None
}

/// Declaration name introduced by a diff line (`fn foo`, `class Bar`),
/// for semantic edit summaries. None for non-declarations.
fn decl_name(line: &str) -> Option<String> {
    let mut words = line.trim_start().split_whitespace();
    let mut w = words.next()?;
    loop {
        match w {
            "pub" | "pub(crate)" | "async" | "static" | "final" | "abstract" | "export"
            | "default" | "override" | "virtual" => {
                w = words.next()?;
            }
            _ => break,
        }
    }
    if !matches!(
        w,
        "fn" | "struct"
            | "enum"
            | "trait"
            | "impl"
            | "class"
            | "def"
            | "function"
            | "interface"
            | "type"
            | "func"
    ) {
        return None;
    }
    let name = words.next()?;
    let ident: String = name
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() {
        None
    } else {
        Some(ident)
    }
}

/// (position, length) of entry `i` within its consecutive-Thought run.
fn thought_span(entries: &[Entry], i: usize) -> (usize, usize) {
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
fn agent_repeat_pos(entries: &[Entry], i: usize) -> usize {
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
fn turn_sparkline(entries: &[Entry]) -> Option<String> {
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
fn inline_md(line: &str, base: Style, code: Style) -> Vec<(String, Style)> {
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
                        out.push((
                            std::mem::take(&mut cur),
                            style(in_code, in_bold, in_italic),
                        ));
                    }
                    let link_st =
                        style(false, in_bold, in_italic).add_modifier(Modifier::UNDERLINED);
                    out.push((expand_icons_str(&label), link_st));
                    idx = k + 1;
                    linked = true;
                }
            }
            if !linked {
                cur.push(c);
            }
        } else if (c == '$' || c == '\\') && !in_code {
            // Icon: `$
ame$` or bare `
ame` (see icon_glyph).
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
fn table_cells(line: &str) -> Option<Vec<String>> {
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
fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|')
        && t.ends_with('|')
        && t.len() > 2
        && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Justify table columns: pad every cell to its column width and
/// join with ` │ `, shrinking the widest columns until each row
/// fits `w` cells.
fn align_table(rows: &[Vec<String>], w: usize) -> Vec<String> {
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
                        b.is_ascii_digit()
                            || matches!(b, b'.' | b',' | b'%' | b'-' | b'+' | b'$')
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

fn markdown(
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
    let mut fence_no = 0usize;
    let mut fence_lang = String::new();
    let mut fence_explicit = false;
    let mut fence_labeled = false;
    let mut fence_buf: Vec<String> = Vec::new();
    let mut in_block_comment = false;
    let raw_lines: Vec<&str> = text.lines().collect();
    let mut li = 0usize;
    while li < raw_lines.len() {
        let raw = raw_lines[li];
        li += 1;
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            if in_fence {
                // Closing fence: stamped footer with a copy chip
                // that grabs the whole block in one click.
                if !fence_buf.is_empty() {
                    let head = format!("└ {} lines ", fence_buf.len());
                    let hw = width(&head);
                    let mut spans = vec![(head, Style::default().fg(pal.popup_dim))];
                    spans.push(("⧉ copy".into(), Style::default().fg(pal.accent)));
                    rows.push(Row {
                        spans,
                        bg: Some(code_bg),
                        buttons: vec![(
                            hw,
                            width("⧉ copy"),
                            AgentTarget::CopyFence(fence_buf.join("\n")),
                        )],
                        ..Default::default()
                    });
                }
                fence_buf.clear();
                fence_lang.clear();
                fence_explicit = false;
                fence_labeled = false;
                in_block_comment = false;
            } else {
                fence_no = 0;
                fence_lang = line
                    .trim_start()
                    .trim_start_matches('`')
                    .trim()
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                fence_explicit = !fence_lang.is_empty();
                fence_labeled = false;
            }
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            if !fence_labeled {
                if !fence_explicit
                    && let Some(g) = guess_fence_lang(line)
                {
                    fence_lang = g.to_string();
                }
                if !fence_lang.is_empty() {
                    let label = if fence_explicit {
                        format!("▣ {fence_lang}")
                    } else {
                        format!("▣ {fence_lang} ·auto")
                    };
                    rows.push(Row {
                        spans: vec![(label, Style::default().fg(pal.popup_dim))],
                        bg: Some(code_bg),
                        ..Default::default()
                    });
                }
                fence_labeled = true;
            }
            fence_no += 1;
            fence_buf.push(line.to_string());
            let hl = highlight_code_line(line, pal, &fence_lang, &mut in_block_comment);
            let wrapped = hard_wrap_spans(&hl, w.saturating_sub(3));
            for (k, wsp) in wrapped.into_iter().enumerate() {
                let num = if k == 0 {
                    format!("{fence_no:>2} ")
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
                    spans: vec![(l, st)],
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
        } else if let Some(b) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            if let Some(rest) = b.strip_prefix("[ ] ") {
                ("☐ ".to_string(), rest, base, "  ")
            } else if let Some(rest) = b
                .strip_prefix("[x] ")
                .or_else(|| b.strip_prefix("[X] "))
            {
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
        } else if let Some(q) = trimmed.strip_prefix("> ").or_else(|| trimmed.strip_prefix('>')) {
            ("▎ ".to_string(), q.trim_start(), dim.add_modifier(Modifier::ITALIC), "  ")
        } else {
            (String::new(), line, base, "")
        };
        let is_quote = prefix == "▎ ";
        let mut segs = Vec::new();
        if !prefix.is_empty() {
            segs.push((prefix, Style::default().fg(pal.accent)));
        }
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

/// Hard-wrap styled spans to `max_w` display columns, splitting
/// at arbitrary character boundaries (code and diff lines never
/// word-wrap). Always returns at least one (possibly empty) line.
fn hard_wrap_spans(spans: &[(String, Style)], max_w: usize) -> Vec<Vec<(String, Style)>> {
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
fn color_tokens(text: &str) -> Vec<(usize, usize, u8, u8, u8)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let boundary = i == 0
            || (bytes[i - 1] as char).is_whitespace()
            || matches!(bytes[i - 1], b'(' | b'[' | b':' | b',' | b';');
        if bytes[i] == b'#' && boundary {
            let hex = |k: usize| -> bool {
                k < bytes.len() && (bytes[k] as char).is_ascii_hexdigit()
            };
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
fn swatch_spans(spans: &[(String, Style)]) -> Vec<(String, Style)> {
    let joined: String = spans.iter().map(|(t, _)| t.as_str()).collect();
    let toks = color_tokens(&joined);
    if toks.is_empty() {
        return spans.to_vec();
    }
    let mut cur: Vec<(String, Style)> = spans.to_vec();
    for &(lo, hi, r, g, b) in toks.iter().rev() {
        let lum = (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0;
        let fg = if lum > 0.62 { Color::Black } else { Color::White };
        let st = Style::default()
            .fg(fg)
            .bg(Color::Rgb { r, g, b })
            .add_modifier(Modifier::BOLD);
        cur = restyle_range(&cur, lo, hi, st);
    }
    cur
}

/// Underline the first existing file reference in a row's spans
/// and attach its click target. Returns the (possibly re-styled)
/// spans plus button rects in display columns from the row start.
fn linkify_spans(
    spans: &[(String, Style)],
    root: &std::path::Path,
    pal: &Palette,
) -> (Vec<(String, Style)>, Vec<(u16, u16, AgentTarget)>) {
    let joined: String = spans.iter().map(|(t, _)| t.as_str()).collect();
    match file_ref_span(&joined, root) {
        Some((lo, hi, path, line)) => {
            let st = Style::default()
                .fg(pal.accent)
                .add_modifier(Modifier::UNDERLINED);
            let out = restyle_range(spans, lo, hi, st);
            let x = width(&joined[..lo]);
            let wdt = width(&joined[lo..hi]);
            (out, vec![(x, wdt, AgentTarget::OpenFile(path, line))])
        }
        None => (spans.to_vec(), Vec::new()),
    }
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
fn marked_spans(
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
fn diff_lines(
    old: Option<&str>,
    new: &str,
    limit: usize,
) -> (Vec<(char, String, Vec<(usize, usize)>)>, usize) {
    let old = old.unwrap_or("");
    let d = similar::TextDiff::configure()
        .timeout(Duration::from_millis(20))
        .diff_lines(old, new);
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let clean = |s: &str| s.trim_end_matches(['\n', '\r']);
    let mut out: Vec<(char, String, Vec<(usize, usize)>)> = Vec::with_capacity(limit.min(16));
    let mut total = 0usize;
    for op in d.ops() {
        match *op {
            similar::DiffOp::Equal { .. } => {}
            similar::DiffOp::Insert {
                new_index,
                new_len,
            } => {
                for k in 0..new_len {
                    total += 1;
                    if out.len() < limit {
                        out.push((
                            '+',
                            clean(new_lines[new_index + k]).to_string(),
                            Vec::new(),
                        ));
                    }
                }
            }
            similar::DiffOp::Delete {
                old_index,
                old_len,
            } => {
                for k in 0..old_len {
                    total += 1;
                    if out.len() < limit {
                        out.push((
                            '-',
                            clean(old_lines[old_index + k]).to_string(),
                            Vec::new(),
                        ));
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
                            out.push((
                                '-',
                                clean(old_lines[old_index + k]).to_string(),
                                m,
                            ));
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
                            out.push((
                                '+',
                                clean(new_lines[new_index + k]).to_string(),
                                m,
                            ));
                        }
                    }
                }
            }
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

/// Chat visualization totals over the transcript: user turns,
/// tool cards by outcome, distinct files touched, and the
/// added/removed line counts across every diff.
#[derive(Default)]
struct TurnTotals {
    turns: usize,
    tools: usize,
    done: usize,
    failed: usize,
    running: usize,
    files: usize,
    added: usize,
    removed: usize,
}

fn turn_totals(entries: &[Entry]) -> TurnTotals {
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

/// Footer line under the transcript. While working it extends
/// the live status line with elapsed seconds, the running tool
/// count and plan progress; when idle it folds the usage/cost
/// readout together with the session totals.
fn tx_status_line(app: &App, w: usize, working: bool) -> Option<Row> {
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
fn tx_session_row(app: &App, w: usize, pal: &Palette) -> Option<Row> {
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
                        spans.push((
                            "✉ ".into(),
                            bold(Style::default().fg(pal.accent)),
                        ));
                        slip_open = false;
                    } else if is_first {
                        spans.push((
                            format!("{turn_no:02} "),
                            Style::default().fg(pal.popup_dim),
                        ));
                        spans.push((
                            "› ".into(),
                            bold(Style::default().fg(pal.accent)),
                        ));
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
                rows.push(Row::text(
                    format!("↻ repeated reply ×{repeat_pos}"),
                    dim,
                ));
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
                title_spans.push((
                    format!("∥{lane} "),
                    Style::default().fg(pal.accent),
                ));
            }
            title_spans.push((title, Style::default().fg(pal.fg)));
            title_spans.push((format!(" · {status_word}"), status_st));
            if delegate {
                title_spans.push((" ∥".into(), Style::default().fg(pal.popup_dim)));
            }
            if let Some(len) = batch_tag {
                title_spans.push((
                    format!(" ⧉{len}"),
                    Style::default().fg(pal.popup_dim),
                ));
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
                        let body =
                            marked_spans(text, marks, Style::default().fg(fgc), pal, *sign);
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
                // Runs of identical lines (progress spinners,
                // repeated warnings) collapse to one ×n line.
                let mut collapsed: Vec<(String, usize)> = Vec::new();
                for l in &all {
                    match collapsed.last_mut() {
                        Some((prev, n)) if prev.as_str() == *l => *n += 1,
                        _ => collapsed.push(((*l).to_string(), 1)),
                    }
                }
                for (l, n) in collapsed.iter().take(4) {
                    let st = if l.to_ascii_lowercase().contains("error") {
                        Style::default().fg(pal.error)
                    } else {
                        line_st
                    };
                    let body = if *n > 1 {
                        format!("  │ {l} ×{n}")
                    } else {
                        format!("  │ {l}")
                    };
                    let sp = swatch_spans(&[(ellipsize(&body, w), st)]);
                    let (sp, buttons) = linkify_spans(&sp, &app.explorer.root, pal);
                    rows.push(Row {
                        spans: sp,
                        buttons,
                        ..Default::default()
                    });
                }
                if collapsed.len() > 4 {
                    rows.push(Row::text(
                        format!("  │ … {} more lines", collapsed.len() - 4),
                        dim,
                    ));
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
                for (k, l) in wrap_text(&expanded, w.saturating_sub(2)).into_iter().enumerate() {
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
            for (k, l) in wrap_text(&body, w.saturating_sub(2)).into_iter().enumerate() {
                let line = if k == 0 {
                    format!("{glyph}{l}")
                } else {
                    format!("  {l}")
                };
                rows.push(Row {
                    spans: vec![(line, st)],
                    bg,
                    ..Default::default()
                });
            }
        }
    }
    rows
}


/// AV-81: is this tool card a delegated sub-agent at work?
/// 1-based ordinal of entry `i` among user turns (stable: user
/// entries are append-only, so a turn's number never changes).
fn user_turn_ordinal(entries: &[Entry], i: usize) -> usize {
    entries[..=i]
        .iter()
        .filter(|e| matches!(e, Entry::User(_)))
        .count()
}

/// Position of entry `i` within its run of identical consecutive
/// notices (1 = first). Repeated system notices stack quietly
/// instead of flooding the transcript.
fn notice_run(entries: &[Entry], i: usize) -> usize {
    let (text, error) = match &entries[i] {
        Entry::Notice { text, error } => (text, *error),
        _ => return 1,
    };
    let mut run = 1usize;
    let mut j = i;
    while j > 0 {
        j -= 1;
        match &entries[j] {
            Entry::Notice { text: t2, error: e2 } if t2 == text && *e2 == error => {
                run += 1;
            }
            _ => break,
        }
    }
    run
}

/// 1-based lane number of the delegate card at `i` among all
/// delegate cards up to and including it (append-only, hence
/// stable for a card's whole life).
fn delegate_lane(entries: &[Entry], i: usize) -> usize {
    entries[..=i]
        .iter()
        .filter(|e| matches!(e, Entry::Tool(c) if is_delegate_card(c)))
        .count()
}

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
        return rows;
    }

    if !presentation_shown
        && let Some(strip) = tx_session_row(app, w, pal)
    {
        rows.push(strip);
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
        if let Some(row) = tx_status_line(app, w, true) {
            rows.push(row);
        }
    } else if let Some(row) = tx_status_line(app, w, false) {
        rows.push(row);
    }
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
    fn turn_totals_count_turns_tools_files_and_lines() {
        let entries = vec![
            Entry::User("hi".into()),
            Entry::Tool(ToolCard {
                id: "1".into(),
                title: "Edit".into(),
                kind: "edit".into(),
                status: ToolStatus::Done,
                locations: vec![],
                diffs: vec![crate::agent::DiffView {
                    path: std::path::PathBuf::from("src/a.rs"),
                    old: Some("one\ntwo".into()),
                    new: "one\ntwo\nthree".into(),
                }],
                text: None,
            }),
            Entry::Tool(ToolCard {
                id: "2".into(),
                title: "Run".into(),
                kind: "execute".into(),
                status: ToolStatus::Failed,
                locations: vec![],
                diffs: vec![],
                text: Some("boom".into()),
            }),
            Entry::Tool(ToolCard {
                id: "3".into(),
                title: "Search".into(),
                kind: "search".into(),
                status: ToolStatus::Running,
                locations: vec![],
                diffs: vec![],
                text: None,
            }),
            Entry::User("again".into()),
        ];
        let t = turn_totals(&entries);
        assert_eq!(t.turns, 2);
        assert_eq!(t.tools, 3);
        assert_eq!(t.running, 1);
        assert_eq!(t.done, 1);
        assert_eq!(t.failed, 1);
        assert_eq!(t.files, 1);
        assert_eq!(t.added, 3);
        assert_eq!(t.removed, 2);
    }

    #[test]
    fn inline_md_renders_links_as_underlined_labels() {
        let spans = inline_md(
            "see [the docs](https://example.invalid/x) now",
            Style::default(),
            Style::default(),
        );
        assert!(
            spans
                .iter()
                .any(|(s, st)| s == "the docs" && st.add_modifier == Modifier::UNDERLINED),
            "{spans:?}"
        );
        assert!(
            spans.iter().all(|(s, _)| !s.contains("example.invalid")),
            "{spans:?}"
        );
        // Broken link syntax stays literal.
        let spans = inline_md("a [bracket] here", Style::default(), Style::default());
        assert!(spans.iter().any(|(s, _)| s.contains("[bracket]")));
    }

    #[test]
    fn align_table_pads_columns_and_shrinks_to_fit() {
        let rows = vec![
            vec!["name".to_string(), "value".to_string()],
            vec!["a-very-long-name".to_string(), "1".to_string()],
        ];
        let wide = align_table(&rows, 60);
        assert_eq!(wide.len(), 2);
        assert!(wide[0].starts_with(" name"), "{:?}", wide[0]);
        assert!(wide[0].contains('│'), "{:?}", wide[0]);
        assert!(wide[1].starts_with(" a-very-long-name │ 1"), "{:?}", wide[1]);
        assert_eq!(
            UnicodeWidthStr::width(wide[0].as_str()),
            UnicodeWidthStr::width(wide[1].as_str()),
            "padded rows share one width"
        );
        let narrow = align_table(&rows, 14);
        for l in &narrow {
            assert!(UnicodeWidthStr::width(l.as_str()) <= 14, "{l:?}");
        }
    }

    #[test]
    fn table_cells_parses_rows_and_separators() {
        assert_eq!(
            table_cells("| a | b |").unwrap(),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(table_cells("no pipes here").is_none());
        assert!(is_table_separator("|---|---|"));
        assert!(!is_table_separator("| a | b |"));
    }
    #[test]
    fn ordinals_and_notice_runs_are_stable() {
        let entries = vec![
            Entry::User("a".into()),
            Entry::Notice { text: "x".into(), error: false },
            Entry::Notice { text: "x".into(), error: false },
            Entry::Notice { text: "x".into(), error: false },
            Entry::Notice { text: "y".into(), error: true },
            Entry::User("b".into()),
        ];
        assert_eq!(user_turn_ordinal(&entries, 0), 1);
        assert_eq!(user_turn_ordinal(&entries, 4), 1);
        assert_eq!(user_turn_ordinal(&entries, 5), 2);
        assert_eq!(notice_run(&entries, 1), 1);
        assert_eq!(notice_run(&entries, 2), 2);
        assert_eq!(notice_run(&entries, 3), 3);
        assert_eq!(notice_run(&entries, 4), 1);
        assert_eq!(notice_run(&entries, 0), 1);
    }

    #[test]
    fn delegate_lane_counts_only_delegate_cards() {
        let card = |id: &str, title: &str| {
            Entry::Tool(ToolCard {
                id: id.into(),
                title: title.into(),
                kind: "execute".into(),
                status: ToolStatus::Running,
                locations: vec![],
                diffs: vec![],
                text: None,
            })
        };
        let entries = vec![
            card("1", "delegate_task"),
            card("2", "Run tests"),
            card("3", "Delegate a review"),
        ];
        assert_eq!(delegate_lane(&entries, 0), 1);
        assert_eq!(delegate_lane(&entries, 2), 2);
    }
    #[test]
    fn inline_md_renders_icon_syntax() {
        let base = Style::default();
        // Documented wrapped form: $\rightarrow$ -> arrow glyph.
        let spans = inline_md("go $\\rightarrow$ now", base, Style::default());
        assert!(spans.iter().any(|(s, _)| s == "→"), "{spans:?}");
        assert!(
            spans.iter().all(|(s, _)| !s.contains("rightarrow")),
            "{spans:?}"
        );
        // Bare form renders too.
        let spans = inline_md("up \\uparrow!", base, Style::default());
        assert!(spans.iter().any(|(s, _)| s == "↑"), "{spans:?}");
        // Icons keep the surrounding text style (bold carries over).
        let spans = inline_md("**$\\star$**", base, Style::default());
        assert!(
            spans
                .iter()
                .any(|(s, st)| s == "★" && st.add_modifier == Modifier::BOLD),
            "{spans:?}"
        );
        // Currency and unknown names stay literal.
        let joined: String = inline_md(
            "costs $5 and $\\foobar$ here",
            base,
            Style::default(),
        )
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
        assert!(joined.contains("$5"), "{joined}");
        assert!(joined.contains("\\foobar"), "{joined}");
        // Inside code spans, icons stay literal text.
        let code = Style::default().fg(Color::Cyan);
        let spans = inline_md("`$\\rightarrow$`", base, code);
        assert!(
            spans
                .iter()
                .any(|(s, st)| s == "$\\rightarrow$" && *st == code),
            "{spans:?}"
        );
        // Unclosed wrapped form: the $ stays literal and the bare
        // \name still renders (bare form is supported syntax).
        let joined: String = inline_md("a $\\rightarrow b", base, Style::default())
            .iter()
            .map(|(s, _)| s.as_str())
            .collect();
        assert!(joined.starts_with("a $"), "{joined}");
        assert!(joined.contains('→'), "{joined}");
    }

    #[test]
    fn expand_icons_str_handles_plain_chat_text() {
        assert_eq!(expand_icons_str("a $\\geq$ b \\star"), "a ≥ b ★");
        assert_eq!(expand_icons_str("C:\\users\\test"), "C:\\users\\test");
        assert_eq!(expand_icons_str("no icons here"), "no icons here");
        assert_eq!(expand_icons_str("$\\alpha$"), "α");
    }
    #[test]
    fn highlight_code_line_colors_keywords_strings_comments() {
        let pal = crate::theme::load("vs").expect("builtin theme").palette;
        let mut bc = false;
        let kw = highlight_code_line("fn main() {}", &pal, "rust", &mut bc);
        assert!(kw.iter().any(|(t, s)| t == "fn" && s.fg == Some(pal.accent)));
        let st = highlight_code_line("let x = \"hi\";", &pal, "rust", &mut bc);
        assert!(st.iter().any(|(t, s)| t == "\"hi\"" && s.fg == Some(pal.success)));
        let cm = highlight_code_line("// note", &pal, "rust", &mut bc);
        assert!(cm.iter().all(|(_, s)| s.fg == Some(pal.popup_dim)));
        // Block-comment state carries across fence lines.
        let mut bc2 = false;
        let _ = highlight_code_line("/* open", &pal, "rust", &mut bc2);
        assert!(bc2);
        let rest = highlight_code_line("still */ code", &pal, "rust", &mut bc2);
        assert!(!bc2);
        assert!(rest[0].0.contains("still"));
    }

    #[test]
    fn guess_fence_lang_from_first_line() {
        assert_eq!(guess_fence_lang("#!/usr/bin/env python3"), Some("python"));
        assert_eq!(guess_fence_lang("{\"a\": 1}"), Some("json"));
        assert_eq!(guess_fence_lang("def f():"), Some("python"));
        assert_eq!(guess_fence_lang("pub fn main() {}"), Some("rust"));
        assert_eq!(guess_fence_lang("just some prose"), None);
    }

    #[test]
    fn file_ref_span_finds_path_line_and_bare_paths() {
        let root =
            std::env::temp_dir().join(format!("termed_linktest_{}", std::process::id()));
        let dir = root.join("src");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.rs"), "fn main() {}").unwrap();
        let (lo, hi, p, line) = file_ref_span("see src/x.rs:42 ok", &root).expect("path:line");
        assert_eq!(&"see src/x.rs:42 ok"[lo..hi], "src/x.rs:42");
        assert_eq!(line, Some(42));
        assert!(p.ends_with("x.rs"));
        let (lo2, hi2, _, line2) =
            file_ref_span("open src/x.rs please", &root).expect("bare path");
        assert_eq!(&"open src/x.rs please"[lo2..hi2], "src/x.rs");
        assert_eq!(line2, None);
        assert!(file_ref_span("no file here", &root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn color_tokens_parse_hex_tokens() {
        assert_eq!(color_tokens("fill #ff8000 now"), vec![(5, 12, 255, 128, 0)]);
        assert_eq!(color_tokens("#f80"), vec![(0, 4, 255, 136, 0)]);
        assert!(color_tokens("issue#42 open").is_empty());
        assert!(color_tokens("#1234567").is_empty());
    }

    #[test]
    fn swatch_spans_paint_hex_tokens() {
        let spans = vec![("paint #00ff00 lad".to_string(), Style::default())];
        let out = swatch_spans(&spans);
        assert!(out
            .iter()
            .any(|(t, s)| t == "#00ff00" && s.bg == Some(Color::Rgb { r: 0, g: 255, b: 0 })));
    }

    #[test]
    fn decl_name_extracts_declarations() {
        assert_eq!(decl_name("fn render_it() {").as_deref(), Some("render_it"));
        assert_eq!(decl_name("pub struct Row {").as_deref(), Some("Row"));
        assert_eq!(decl_name("    def handler(self):").as_deref(), Some("handler"));
        assert_eq!(decl_name("let x = 1;"), None);
        assert_eq!(decl_name("// fn fake()"), None);
    }

    #[test]
    fn thought_span_and_repeat_positions() {
        let es = vec![
            Entry::User("u".to_string()),
            Entry::Thought("a".to_string()),
            Entry::Thought("b".to_string()),
            Entry::Thought("c".to_string()),
            Entry::Agent("same".to_string()),
            Entry::Agent("same".to_string()),
            Entry::Agent("diff".to_string()),
        ];
        assert_eq!(thought_span(&es, 1), (1, 3));
        assert_eq!(thought_span(&es, 2), (2, 3));
        assert_eq!(thought_span(&es, 3), (3, 3));
        assert_eq!(agent_repeat_pos(&es, 4), 1);
        assert_eq!(agent_repeat_pos(&es, 5), 2);
        assert_eq!(agent_repeat_pos(&es, 6), 1);
    }

    #[test]
    fn turn_sparkline_needs_four_turns() {
        let few = vec![
            Entry::User("a".to_string()),
            Entry::User("bb".to_string()),
            Entry::User("ccc".to_string()),
        ];
        assert!(turn_sparkline(&few).is_none());
        let many: Vec<Entry> = (1..=6).map(|n| Entry::User("x".repeat(n * 10))).collect();
        let spark = turn_sparkline(&many).expect("sparkline");
        assert_eq!(spark.chars().count(), 6);
    }

    #[test]
    fn diff_lines_marks_changed_words() {
        let (lines, total) =
            diff_lines(Some("fn old_name() {}\nkeep\n"), "fn new_name() {}\nkeep\n", 12);
        assert_eq!(total, 2);
        assert_eq!(lines.len(), 2);
        let (s0, t0, m0) = &lines[0];
        assert_eq!(*s0, '-');
        assert!(!m0.is_empty());
        let marked: String = m0.iter().map(|&(lo, hi)| &t0[lo..hi]).collect();
        assert!(marked.contains("old_name"), "marked: {marked}");
        let (s1, t1, m1) = &lines[1];
        assert_eq!(*s1, '+');
        assert!(!m1.is_empty());
        let marked1: String = m1.iter().map(|&(lo, hi)| &t1[lo..hi]).collect();
        assert!(marked1.contains("new_name"), "marked: {marked1}");
    }

    #[test]
    fn hard_wrap_spans_splits_styled_text() {
        let spans = vec![
            ("hello".to_string(), Style::default()),
            (" world".to_string(), Style::default().fg(Color::Red)),
        ];
        let wrapped = hard_wrap_spans(&spans, 5);
        let joined: Vec<String> = wrapped
            .iter()
            .map(|l| l.iter().map(|(t, _)| t.as_str()).collect())
            .collect();
        assert_eq!(
            joined,
            vec![
                "hello".to_string(),
                " worl".to_string(),
                "d".to_string()
            ]
        );
        assert_eq!(hard_wrap_spans(&[], 5).len(), 1);
    }

    #[test]
    fn linkify_spans_underlines_file_refs() {
        let pal = crate::theme::load("vs").expect("builtin theme").palette;
        let root = std::env::temp_dir().join(format!("termed_linktest2_{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/y.rs"), "").unwrap();
        let spans = vec![("see src/y.rs:9 ok".to_string(), Style::default())];
        let (out, buttons) = linkify_spans(&spans, &root, &pal);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].0, 4);
        assert!(out
            .iter()
            .any(|(t, s)| t == "src/y.rs:9" && s.add_modifier.contains(Modifier::UNDERLINED)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn align_table_right_aligns_numeric_columns() {
        let rows = vec![
            vec!["name".to_string(), "count".to_string()],
            vec!["a".to_string(), "7".to_string()],
            vec!["bb".to_string(), "123".to_string()],
        ];
        let out = align_table(&rows, 40);
        assert!(out[1].contains("│     7"), "{out:?}");
        assert!(out[2].trim_end().ends_with("123"), "{out:?}");
        assert!(out[0].contains("count"), "{out:?}");
    }

    #[test]
    fn markdown_fence_highlights_guesses_and_copies() {
        let pal = crate::theme::load("vs").expect("builtin theme").palette;
        let root = std::env::temp_dir();
        let mut rows = Vec::new();
        markdown(
            "```\nfn main() {}\n```",
            40,
            &pal,
            Color::Black,
            &root,
            &mut rows,
        );
        let texts: Vec<String> = rows
            .iter()
            .map(|r| r.spans.iter().map(|(t, _)| t.as_str()).collect())
            .collect();
        assert!(texts.iter().any(|t| t.contains("▣ rust ·auto")), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("└ 1 lines")), "{texts:?}");
        assert!(rows.iter().any(|r| r.buttons.iter().any(|(_, _, t)| matches!(
            t,
            AgentTarget::CopyFence(c) if c.as_str() == "fn main() {}"
        ))));
        assert!(rows
            .iter()
            .any(|r| r.spans.iter().any(|(t, s)| t == "fn" && s.fg == Some(pal.accent))));
    }

    #[test]
    fn markdown_h1_uses_gradient_letters() {
        let pal = crate::theme::load("vs").expect("builtin theme").palette;
        let mut rows = Vec::new();
        markdown("# Title", 40, &pal, Color::Black, &std::env::temp_dir(), &mut rows);
        let title_row = rows
            .iter()
            .find(|r| r.spans.iter().any(|(t, _)| t.contains('T')))
            .expect("heading row");
        let fgs: Vec<_> = title_row.spans.iter().filter_map(|(_, s)| s.fg).collect();
        assert!(fgs.len() >= 2, "{fgs:?}");
        assert_ne!(fgs[0], *fgs.last().unwrap(), "gradient should vary: {fgs:?}");
    }

}
