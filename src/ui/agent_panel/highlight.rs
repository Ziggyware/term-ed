use super::*;

/// Lightweight syntax highlighting for fenced code in chat:
/// comments, strings, numbers, keywords, and types get palette
/// colors. Block-comment state carries across fence lines.
pub(super) fn highlight_code_line(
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
        "fn", "let", "mut", "pub", "struct", "enum", "trait", "impl", "for", "in", "if", "else",
        "match", "return", "loop", "while", "break", "continue", "const", "static", "use", "mod",
        "crate", "async", "await", "move", "ref", "type", "where", "as", "true", "false", "class",
        "def", "import", "from", "function", "var", "func", "package", "go", "echo",
    ];
    let base = Style::default().fg(pal.fg);
    let kw_st = Style::default().fg(pal.accent);
    let ty_st = Style::default().fg(pal.logo[0]);
    let str_st = Style::default().fg(pal.success);
    let num_st = Style::default().fg(pal.warning);
    let com_st = Style::default()
        .fg(pal.popup_dim)
        .add_modifier(Modifier::ITALIC);
    let hash_comment = [
        "python", "bash", "sh", "shell", "ruby", "perl", "yaml", "toml", "make",
    ]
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
pub(super) fn guess_fence_lang(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if let Some(shebang) = t.strip_prefix("#!") {
        return Some(if shebang.contains("python") {
            "python"
        } else if shebang.contains("node") {
            "javascript"
        } else {
            "bash"
        });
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
pub(super) fn file_ref_span(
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
pub(super) fn decl_name(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    let mut w = words.next()?;
    while matches!(
        w,
        "pub"
            | "pub(crate)"
            | "async"
            | "static"
            | "final"
            | "abstract"
            | "export"
            | "default"
            | "override"
            | "virtual"
    ) {
        w = words.next()?;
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
    if ident.is_empty() { None } else { Some(ident) }
}
