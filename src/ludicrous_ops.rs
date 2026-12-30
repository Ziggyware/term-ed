//! Ludicrous ops (packet D): test synthesizer, dependency surgeon,
//! performance prophet, natural-language debugger, meeting-to-code.
//!
//! Standalone, `std` only, no network. Every public function returns
//! `(title, hint)` rows for a list UI and is bounded in files scanned,
//! bytes read, and rows returned. The only writes anywhere are under
//! `<root>/.termed/ludicrous/` (generated tests / meeting plan); source
//! files are never modified, and suggested probes / bisect steps are
//! preview text only.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------- bounds

const MAX_FILES: usize = 400;
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_DEPTH: usize = 7;
const MAX_ROWS: usize = 160;
const MAX_FUNCTIONS: usize = 64;
const MAX_DEPS: usize = 240;
const MAX_FINDINGS: usize = 240;
const MAX_ITEMS_PER_KIND: usize = 50;

type Rows = Vec<(String, String)>;

fn row(rows: &mut Rows, title: impl Into<String>, hint: impl Into<String>) {
    if rows.len() < MAX_ROWS {
        rows.push((
            trunc(&one_line(&title.into()), 180),
            trunc(&one_line(&hint.into()), 320),
        ));
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn trunc(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn ludicrous_dir(root: &Path) -> Option<PathBuf> {
    let dir = root.join(".termed").join("ludicrous");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Write `name` (a bare file name, never a path) under `.termed/ludicrous/`.
fn write_ludicrous(root: &Path, name: &str, content: &str) -> Option<PathBuf> {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }
    let path = ludicrous_dir(root)?.join(name);
    fs::write(&path, content).ok()?;
    Some(path)
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_source_ext(ext: &str) -> bool {
    matches!(
        ext,
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "go"
            | "java"
            | "cs"
            | "cpp"
            | "cc"
            | "c"
            | "h"
            | "hpp"
    )
}

/// Bounded recursive walk: skips VCS/build/vendor dirs, caps depth/files/size.
fn walk_sources(root: &Path, filter: Option<&str>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if out.len() >= MAX_FILES || depth > MAX_DEPTH {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if out.len() >= MAX_FILES {
                break;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if path.is_dir() {
                if !matches!(
                    name.as_str(),
                    ".git"
                        | "target"
                        | "node_modules"
                        | ".termed"
                        | "dist"
                        | "build"
                        | ".venv"
                        | "__pycache__"
                        | ".next"
                ) && !name.starts_with('.')
                {
                    stack.push((path, depth + 1));
                }
            } else if is_source_ext(&ext_of(&path)) {
                if let Some(f) = filter {
                    if !f.is_empty() && !path.display().to_string().contains(f) {
                        continue;
                    }
                }
                if fs::metadata(&path)
                    .map(|m| m.len() <= MAX_FILE_BYTES)
                    .unwrap_or(false)
                {
                    out.push(path);
                }
            }
        }
    }
    out.sort();
    out
}

fn read_bounded(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES * 4 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn strip_line_comment<'a>(line: &'a str, ext: &str) -> &'a str {
    let marker = if ext == "py" { "#" } else { "//" };
    match line.find(marker) {
        // Keep URLs / format strings roughly intact: only strip when the
        // marker is not preceded by ':' (http://) — good enough heuristically.
        Some(i) if i == 0 || !line[..i].ends_with(':') => &line[..i],
        _ => line,
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn sanitize_ident(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty()
        || out
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
    {
        out.insert(0, '_');
    }
    out
}

/// Split on `sep` at nesting depth 0 across `()[]{}<>` and quotes.
fn split_top_level(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let (mut depth, mut angle, mut in_str, mut esc) = (0i32, 0i32, false, false);
    let mut cur = String::new();
    for c in s.chars() {
        if in_str {
            cur.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                cur.push(c);
            }
            '(' | '[' | '{' => {
                depth += 1;
                cur.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            '<' => {
                angle += 1;
                cur.push(c);
            }
            '>' => {
                if angle > 0 {
                    angle -= 1;
                }
                cur.push(c);
            }
            c if c == sep && depth == 0 && angle == 0 => {
                parts.push(cur.trim().to_string());
                cur = String::new();
            }
            c => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur.trim().to_string());
    }
    parts
}

/// Given byte index of an opening delimiter, return (inner, index past close).
fn balanced(text: &str, open_idx: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let open = *bytes.get(open_idx)? as char;
    let close = match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '<' => '>',
        _ => return None,
    };
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (i, c) in text[open_idx..].char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            c if c == open => depth += 1,
            c if c == close => {
                depth -= 1;
                if depth == 0 {
                    let end = open_idx + i;
                    return Some((
                        text[open_idx + open.len_utf8()..end].to_string(),
                        end + c.len_utf8(),
                    ));
                }
            }
            _ => {}
        }
        if i > 64 * 1024 {
            return None;
        }
    }
    None
}

fn line_of(text: &str, byte_idx: usize) -> usize {
    text[..byte_idx.min(text.len())].matches('\n').count() + 1
}

fn ident_at(text: &str, start: usize) -> Option<(String, usize)> {
    let mut end = start;
    for (i, c) in text[start..].char_indices() {
        if c.is_ascii_alphanumeric() || c == '_' {
            end = start + i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == start {
        None
    } else {
        Some((text[start..end].to_string(), end))
    }
}

fn skip_ws(text: &str, mut i: usize) -> usize {
    while i < text.len() && text.as_bytes()[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

// ================================================================ 12. tests

#[derive(Debug, Clone, PartialEq)]
struct FnSig {
    name: String,
    params: Vec<(String, String)>, // (name, type)
    ret: String,
    line: usize,
    lang: &'static str,
    body_ops: usize, // operators/branches in body ≈ mutant sites
    existing_asserts: usize,
}

fn parse_params_rust(inner: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in split_top_level(inner, ',') {
        let p = part.trim();
        if p.is_empty() || p == "self" || p == "&self" || p == "&mut self" || p.starts_with("self:")
        {
            continue;
        }
        if let Some((name, ty)) = p.split_once(':') {
            let name = name
                .trim()
                .trim_start_matches("mut ")
                .trim_start_matches('&')
                .trim();
            // Pattern params like `(a, b): (i32, i32)` get a synthetic name.
            let name = if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.is_empty()
            {
                name.to_string()
            } else {
                format!("arg{}", out.len())
            };
            out.push((name, ty.trim().to_string()));
        } else {
            out.push((format!("arg{}", out.len()), p.to_string()));
        }
    }
    out
}

fn count_body_stats(text: &str, after_sig: usize) -> (usize, usize) {
    let rest = &text[after_sig.min(text.len())..];
    let Some(brace) = rest.find('{') else {
        return (0, 0);
    };
    if rest[..brace].contains(';') {
        return (0, 0); // declaration only
    }
    let Some((body, _)) = balanced(rest, brace) else {
        return (0, 0);
    };
    let ops = [
        "+", "-", "*", "/", "%", "==", "!=", "<=", ">=", "&&", "||", " if ", " match ", "?",
    ]
    .iter()
    .map(|op| body.matches(op).count())
    .sum();
    let asserts = body.matches("assert").count();
    (ops, asserts)
}

fn parse_rust_functions(text: &str) -> Vec<FnSig> {
    let mut out = Vec::new();
    let mut search = 0usize;
    while out.len() < MAX_FUNCTIONS {
        let Some(rel_i) = text[search..].find("fn ") else {
            break;
        };
        let at = search + rel_i;
        search = at + 3;
        // Must be a keyword boundary, not e.g. `myfn `.
        if at > 0 {
            let prev = text.as_bytes()[at - 1] as char;
            if prev.is_ascii_alphanumeric() || prev == '_' {
                continue;
            }
        }
        let name_start = skip_ws(text, at + 3);
        let Some((name, after_name)) = ident_at(text, name_start) else {
            continue;
        };
        if name.starts_with("test_") {
            continue;
        }
        // Skip #[test] fns: attribute in the preceding ~120 bytes.
        let pre = &text[at.saturating_sub(160)..at];
        let pre = pre.rsplit(['}', ';']).next().unwrap_or(pre);
        if pre.contains("#[test]") || pre.contains("#[tokio::test") {
            continue;
        }
        let mut i = skip_ws(text, after_name);
        if i < text.len() && text.as_bytes()[i] == b'<' {
            match balanced(text, i) {
                Some((_, end)) => i = skip_ws(text, end),
                None => continue,
            }
        }
        if i >= text.len() || text.as_bytes()[i] != b'(' {
            continue;
        }
        let Some((params_inner, after_params)) = balanced(text, i) else {
            continue;
        };
        let tail = &text[after_params..(after_params + 300).min(text.len())];
        let ret = if let Some(stripped) = tail.trim_start().strip_prefix("->") {
            let end = stripped.find(['{', ';']).unwrap_or(stripped.len());
            let r = stripped[..end].trim();
            // Drop a trailing `where ...` clause.
            r.split(" where ").next().unwrap_or(r).trim().to_string()
        } else {
            "()".to_string()
        };
        let (body_ops, existing_asserts) = count_body_stats(text, after_params);
        out.push(FnSig {
            name,
            params: parse_params_rust(&params_inner),
            ret,
            line: line_of(text, at),
            lang: "rust",
            body_ops,
            existing_asserts,
        });
    }
    out
}

fn parse_typed_params(inner: &str, lang: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in split_top_level(inner, ',') {
        let p = part.trim().trim_start_matches("...").trim();
        if p.is_empty() || p == "self" || p == "cls" {
            continue;
        }
        // Python: name: type = default | name = default. TS: name?: type = default.
        let (lhs, ty) = match p.split_once(':') {
            Some((n, t)) => {
                let t = t.split('=').next().unwrap_or(t).trim().to_string();
                (n.trim().trim_end_matches('?').to_string(), t)
            }
            None => {
                let n = p.split('=').next().unwrap_or(p).trim().to_string();
                (
                    n,
                    if lang == "python" {
                        "Any".into()
                    } else {
                        "unknown".into()
                    },
                )
            }
        };
        let name = if lhs
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            && !lhs.is_empty()
        {
            lhs.trim_start_matches('*').to_string()
        } else {
            format!("arg{}", out.len())
        };
        out.push((name, ty));
    }
    out
}

fn parse_ts_functions(text: &str) -> Vec<FnSig> {
    let mut out: Vec<FnSig> = Vec::new();
    // `function name(params): ret` (also async/export prefixed).
    let mut search = 0usize;
    while out.len() < MAX_FUNCTIONS {
        let Some(rel_i) = text[search..].find("function ") else {
            break;
        };
        let at = search + rel_i;
        search = at + 9;
        let name_start = skip_ws(text, at + 9);
        let Some((name, after_name)) = ident_at(text, name_start) else {
            continue;
        };
        let mut i = skip_ws(text, after_name);
        if i < text.len() && text.as_bytes()[i] == b'<' {
            match balanced(text, i) {
                Some((_, end)) => i = skip_ws(text, end),
                None => continue,
            }
        }
        if i >= text.len() || text.as_bytes()[i] != b'(' {
            continue;
        }
        let Some((inner, after)) = balanced(text, i) else {
            continue;
        };
        let tail = text[after..(after + 200).min(text.len())].trim_start();
        let ret = tail
            .strip_prefix(':')
            .map(|r| {
                r[..r.find(['{', ';', '=']).unwrap_or(r.len())]
                    .trim()
                    .to_string()
            })
            .unwrap_or_else(|| "unknown".into());
        let (body_ops, existing_asserts) = count_body_stats(text, after);
        out.push(FnSig {
            name,
            params: parse_typed_params(&inner, "ts"),
            ret,
            line: line_of(text, at),
            lang: "ts",
            body_ops,
            existing_asserts,
        });
    }
    // Arrow: `const name = (params): ret =>` / `const name = async (params) =>`.
    for (lineno, line) in text.lines().enumerate() {
        if out.len() >= MAX_FUNCTIONS {
            break;
        }
        let t = line.trim();
        let Some(rest) = ["const ", "let ", "var ", "export const ", "export let "]
            .iter()
            .find_map(|p| t.strip_prefix(p))
        else {
            continue;
        };
        let Some((name, after_name)) = ident_at(rest, 0) else {
            continue;
        };
        let Some(eq) = rest[after_name..].find('=') else {
            continue;
        };
        let rhs = rest[after_name + eq + 1..]
            .trim_start()
            .trim_start_matches("async ")
            .trim_start();
        if !rhs.starts_with('(') {
            continue;
        }
        let Some((inner, after)) = balanced(rhs, 0) else {
            continue;
        };
        let tail = rhs[after..].trim_start();
        if !tail.starts_with("=>") && !tail.starts_with(':') {
            continue;
        }
        let ret = tail
            .strip_prefix(':')
            .map(|r| r[..r.find("=>").unwrap_or(r.len())].trim().to_string())
            .unwrap_or_else(|| "unknown".into());
        if out.iter().any(|f| f.name == name && f.line == lineno + 1) {
            continue;
        }
        out.push(FnSig {
            name,
            params: parse_typed_params(&inner, "ts"),
            ret,
            line: lineno + 1,
            lang: "ts",
            body_ops: line.matches(['+', '-', '*', '/']).count(),
            existing_asserts: 0,
        });
    }
    out.sort_by_key(|f| f.line);
    out
}

fn parse_python_functions(text: &str) -> Vec<FnSig> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    while i < lines.len() && out.len() < MAX_FUNCTIONS {
        let t = lines[i].trim_start();
        let rest = t
            .strip_prefix("async def ")
            .or_else(|| t.strip_prefix("def "));
        let Some(rest) = rest else {
            i += 1;
            continue;
        };
        let Some((name, after_name)) = ident_at(rest, 0) else {
            i += 1;
            continue;
        };
        if name.starts_with("test_") {
            i += 1;
            continue;
        }
        // Join up to 6 lines until parens balance.
        let mut joined = rest[after_name..].to_string();
        let mut j = i;
        while !joined.contains(')') && j + 1 < lines.len() && j < i + 6 {
            j += 1;
            joined.push(' ');
            joined.push_str(lines[j].trim());
        }
        let joined = joined.trim_start();
        if !joined.starts_with('(') {
            i += 1;
            continue;
        }
        let Some((inner, after)) = balanced(joined, 0) else {
            i += 1;
            continue;
        };
        let tail = joined[after..].trim();
        let ret = tail
            .strip_prefix("->")
            .map(|r| r.trim_end_matches(':').trim().to_string())
            .unwrap_or_else(|| "Any".into());
        out.push(FnSig {
            name,
            params: parse_typed_params(&inner, "python"),
            ret,
            line: i + 1,
            lang: "python",
            body_ops: 0,
            existing_asserts: 0,
        });
        i = j + 1;
    }
    out
}

fn detect_lang(path: Option<&Path>, text: &str) -> &'static str {
    match path.map(ext_of).as_deref() {
        Some("rs") => return "rust",
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => return "ts",
        Some("py") => return "python",
        _ => {}
    }
    let rust = text.matches("fn ").count() + text.matches("let mut").count();
    let py = text.matches("\ndef ").count() + usize::from(text.starts_with("def "));
    let ts = text.matches("function ").count() + text.matches("=>").count();
    if py >= rust && py >= ts && py > 0 {
        "python"
    } else if ts > rust {
        "ts"
    } else {
        "rust"
    }
}

fn parse_functions(text: &str, lang: &str) -> Vec<FnSig> {
    match lang {
        "ts" => parse_ts_functions(text),
        "python" => parse_python_functions(text),
        _ => parse_rust_functions(text),
    }
}

/// Edge / boundary values for a parameter type, as display literals.
fn edge_values(ty: &str) -> Vec<String> {
    let t = ty.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    if has(&["bool"]) {
        vec!["true".into(), "false".into()]
    } else if has(&["option", "optional", "maybe"]) {
        vec!["None".into(), "Some(<edge>)".into()]
    } else if has(&["result"]) {
        vec!["Ok(<edge>)".into(), "Err(<edge>)".into()]
    } else if has(&["hashmap", "btreemap", "dict", "map<", "record<"]) {
        vec!["{}".into(), "{one entry}".into(), "{duplicate keys}".into()]
    } else if has(&["vec", "array", "slice", "list", "[]", "set<", "hashset"]) {
        vec![
            "[]".into(),
            "[one]".into(),
            "[many, with duplicates]".into(),
            "[already sorted] / [reverse sorted]".into(),
        ]
    } else if has(&["string", "str", "char", "text"]) {
        vec![
            "\"\"".into(),
            "\"a\"".into(),
            "\"  whitespace\\n\\t\"".into(),
            "\"héllo 🦀 unicode\"".into(),
            "\"x\" * 10_000 (long)".into(),
        ]
    } else if has(&["path", "pathbuf"]) {
        vec![
            "\"\"".into(),
            "\".\"".into(),
            "\"missing/../escape\"".into(),
            "\"a/b/c.txt\"".into(),
        ]
    } else if has(&["f32", "f64", "float", "double"]) {
        vec![
            "0.0".into(),
            "-0.0".into(),
            "f64::NAN".into(),
            "f64::INFINITY".into(),
            "1e-300 (subnormal-ish)".into(),
        ]
    } else if has(&["u8", "u16", "u32", "u64", "u128", "usize", "uint"]) {
        vec!["0".into(), "1".into(), "MAX".into(), "MAX - 1".into()]
    } else if has(&[
        "i8", "i16", "i32", "i64", "i128", "isize", "int", "number", "long",
    ]) {
        vec![
            "0".into(),
            "1".into(),
            "-1".into(),
            "MAX".into(),
            "MIN".into(),
        ]
    } else if has(&["date", "time", "duration"]) {
        vec![
            "epoch/zero".into(),
            "far future".into(),
            "invalid/negative".into(),
        ]
    } else {
        vec![
            "default/empty".into(),
            "typical value".into(),
            "extreme value".into(),
        ]
    }
}

/// Heuristic mutation score: how much of the estimated mutant space the
/// generated assertion set plausibly kills. Not a real mutation run.
fn mutation_score(sig: &FnSig, generated_tests: usize, assertion_sites: usize) -> u32 {
    let distinct_types: BTreeSet<&str> = sig.params.iter().map(|(_, t)| t.as_str()).collect();
    let edge_breadth: usize = sig.params.iter().map(|(_, t)| edge_values(t).len()).sum();
    let mut score = 20u32;
    score += (generated_tests as u32 * 8).min(32);
    score += (assertion_sites as u32 * 4).min(24);
    score += (distinct_types.len() as u32 * 4).min(12);
    score += (edge_breadth as u32).min(12);
    if sig.params.is_empty() {
        score = score.min(45); // nothing to vary: mutants hide easily
    }
    if sig.body_ops > 40 {
        score = score.saturating_sub(10); // large body, same tests cover less
    }
    score.min(95)
}

fn render_generated_tests(sigs: &[FnSig], source_label: &str) -> String {
    let mut s = String::new();
    s.push_str("// Generated by term-ed ludicrous test_synthesizer — skeletons, not source.\n");
    s.push_str(&format!("// Source: {source_label}\n"));
    s.push_str("// Fill each TODO oracle with the real expected value, then move the\n");
    s.push_str("// tests next to the code under test. Calls are commented so this file\n");
    s.push_str("// stays syntactically valid standalone (`rustc --test`).\n\n");
    for sig in sigs {
        let base = sanitize_ident(&sig.name);
        let params_disp = sig
            .params
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        s.push_str(&format!(
            "// {}:{} {}({}) -> {}  [{}]\n",
            source_label, sig.line, sig.name, params_disp, sig.ret, sig.lang
        ));
        // 1) edge cases: one case row per edge index, cycling per-param values.
        let edges: Vec<Vec<String>> = sig.params.iter().map(|(_, t)| edge_values(t)).collect();
        let case_count = edges.iter().map(|e| e.len()).max().unwrap_or(1).clamp(1, 6);
        s.push_str("#[test]\n");
        s.push_str(&format!("fn {base}_edge_cases() {{\n"));
        if sig.params.is_empty() {
            s.push_str(&format!("    // let got = {}();\n", sig.name));
            s.push_str("    // TODO oracle: assert_eq!(got, <expected>);\n");
        } else {
            for case in 0..case_count {
                let args: Vec<String> = edges.iter().map(|e| e[case % e.len()].clone()).collect();
                s.push_str(&format!(
                    "    // case {case}: let got = {}({}); assert_eq!(got, <expected>); // TODO oracle\n",
                    sig.name,
                    args.join(", ")
                ));
            }
        }
        s.push_str(&format!(
            "    assert!({case_count} > 0, \"edge table for {} is non-empty\");\n}}\n\n",
            sig.name
        ));
        // 2) determinism / property skeleton.
        s.push_str("#[test]\n");
        s.push_str(&format!("fn {base}_property_deterministic() {{\n"));
        s.push_str("    // Property: same input twice => same output (drop if intentionally\n");
        s.push_str("    // stateful/random; then assert the invariant that does hold, e.g.\n");
        match sig.ret.to_lowercase().as_str() {
            r if r.contains("option") => {
                s.push_str("    //   result.is_none() || <predicate on Some value>.\n")
            }
            r if r.contains("result") => s.push_str(
                "    //   Ok values satisfy <postcondition>; Err is the documented kind.\n",
            ),
            r if r.contains("vec") || r.contains("list") || r.contains("array") => {
                s.push_str("    //   output length / sortedness / no-duplicates invariant.\n")
            }
            r if r.contains("bool") => s.push_str(
                "    //   complement input flips or preserves the result as documented.\n",
            ),
            _ => s.push_str("    //   output stays in the documented range / round-trips.\n"),
        }
        s.push_str(&format!(
            "    // let a = {}(<typical>); let b = {}(<typical>); assert_eq!(a, b);\n",
            sig.name, sig.name
        ));
        s.push_str(
            "    assert!(true, \"TODO: replace with the property assertion above\");\n}\n\n",
        );
        // 3) deterministic fuzz-ish no-panic skeleton (seeded LCG, no deps).
        s.push_str("#[test]\n");
        s.push_str(&format!("fn {base}_fuzz_no_panic() {{\n"));
        s.push_str("    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;\n");
        s.push_str("    for _ in 0..256 {\n");
        s.push_str("        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);\n");
        s.push_str("        let _bits = seed >> 33;\n");
        s.push_str(&format!(
            "        // TODO: derive {} args from _bits (mod ranges / byte slices) and call it;\n",
            sig.name
        ));
        s.push_str(
            "        // the assertion is: returns (Ok/Err/None all fine), never panics/hangs.\n",
        );
        s.push_str("    }\n}\n\n");
    }
    s
}

/// 12 · Parse signatures from the active file (Rust/TS/Python), generate
/// property/fuzz/edge skeletons under `.termed/ludicrous/generated_tests.rs`,
/// and score them with a mutation-kill heuristic.
pub fn test_synthesizer(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let (text, label, lang) = match active {
        Some((path, text)) if !text.trim().is_empty() => (
            text.to_string(),
            rel(root, path),
            detect_lang(Some(path), text),
        ),
        _ if input.contains("fn ") || input.contains("def ") || input.contains("function ") => (
            input.to_string(),
            "<input>".to_string(),
            detect_lang(None, input),
        ),
        _ => {
            row(
                &mut rows,
                "12 · Test synthesizer — no active file",
                "open a Rust/TS/Python file (or paste signatures as input) and re-run",
            );
            return rows;
        }
    };
    let sigs = parse_functions(&text, lang);
    if sigs.is_empty() {
        row(
            &mut rows,
            format!("12 · Test synthesizer — no functions found in {label}"),
            format!("parsed as {lang}; looked for fn/function/def signatures (test fns skipped)"),
        );
        return rows;
    }
    let content = render_generated_tests(&sigs, &label);
    let written = write_ludicrous(root, "generated_tests.rs", &content);
    let tests_per_fn = 3usize; // edge + property + fuzz
    let total_tests = sigs.len() * tests_per_fn;
    row(
        &mut rows,
        format!(
            "12 · Test synthesizer — {} function(s), {} tests ({})",
            sigs.len(),
            total_tests,
            lang
        ),
        match &written {
            Some(p) => format!(
                "skeletons written to {} (not into the source tree); fill TODO oracles",
                rel(root, p)
            ),
            None => "could not write .termed/ludicrous/generated_tests.rs".to_string(),
        },
    );
    for sig in &sigs {
        let assertion_sites = tests_per_fn * 2 + sig.existing_asserts;
        let score = mutation_score(sig, tests_per_fn, assertion_sites);
        let params_disp = sig
            .params
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        let edge_hint = sig
            .params
            .iter()
            .map(|(n, t)| format!("{n}∈{{{}}}", edge_values(t).join(", ")))
            .collect::<Vec<_>>()
            .join("; ");
        row(
            &mut rows,
            format!(
                "{}({}) -> {} — {} tests · line {}",
                sig.name, params_disp, sig.ret, tests_per_fn, sig.line
            ),
            format!(
                "mutation score {score}/100 (~{} mutant sites in body, {} assertion sites incl. {} existing); edges: {}",
                sig.body_ops,
                assertion_sites,
                sig.existing_asserts,
                if edge_hint.is_empty() {
                    "no params — vary state/fixtures instead".to_string()
                } else {
                    edge_hint
                }
            ),
        );
    }
    row(
        &mut rows,
        "Mutation check is a heuristic, not a run",
        "score = test count + assertion sites + type/edge breadth vs body operator count; run cargo-mutants / Stryker / mutmut for real kills",
    );
    rows
}

// ============================================================ 13. dependencies

#[derive(Debug, Clone, PartialEq)]
struct Dep {
    name: String,
    constraint: String,
    ecosystem: &'static str, // cargo | npm | pip
    kind: String,            // normal | dev | build | peer | optional
    flags: Vec<String>,
    score: u32,
}

fn quoted_value(s: &str) -> Option<String> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn parse_cargo_toml(text: &str) -> Vec<Dep> {
    let mut out = Vec::new();
    let mut kind: Option<String> = None;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    while i < lines.len() && out.len() < MAX_DEPS {
        let line = lines[i].trim();
        i += 1;
        if line.starts_with('[') {
            let header = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_lowercase();
            kind = if header == "dependencies"
                || header.ends_with(".dependencies")
                    && !header.contains("dev")
                    && !header.contains("build")
            {
                Some("normal".into())
            } else if header.contains("dev-dependencies") {
                Some("dev".into())
            } else if header.contains("build-dependencies") {
                Some("build".into())
            } else {
                None
            };
            continue;
        }
        let Some(k) = &kind else { continue };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((raw_name, raw_value)) = line.split_once('=') else {
            continue;
        };
        let name = raw_name.trim().trim_matches('"').trim().to_string();
        if name.is_empty() || name.contains(' ') {
            continue;
        }
        // Join a multi-line inline table.
        let mut value = raw_value.trim().to_string();
        while value.starts_with('{') && !value.contains('}') && i < lines.len() {
            value.push(' ');
            value.push_str(lines[i].trim());
            i += 1;
        }
        let (constraint, mut flags) = if value.starts_with('"') {
            (quoted_value(&value).unwrap_or_default(), Vec::new())
        } else if value.starts_with('{') {
            let mut f = Vec::new();
            if value.contains("git") {
                f.push("git dependency (unpinned to a registry release)".into());
            }
            if value.contains("path") {
                f.push("path dependency".into());
            }
            if value.contains("workspace") && value.contains("true") {
                f.push("workspace-inherited version".into());
            }
            let version = value
                .split("version")
                .nth(1)
                .and_then(|rest| rest.split_once('=').map(|(_, v)| v))
                .and_then(quoted_value)
                .unwrap_or_else(|| {
                    if f.is_empty() {
                        value.clone()
                    } else {
                        "(no version)".into()
                    }
                });
            (version, f)
        } else {
            (value.clone(), Vec::new())
        };
        if constraint.is_empty() {
            flags.push("empty constraint".into());
        }
        out.push(Dep {
            name,
            constraint,
            ecosystem: "cargo",
            kind: k.clone(),
            flags,
            score: 0,
        });
    }
    out
}

/// Scan `"key": "value"` string pairs inside a JSON object body.
fn scan_quoted_pairs(inner: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0usize;
    let read_string = |chars: &[char], mut i: usize| -> Option<(String, usize)> {
        if chars.get(i) != Some(&'"') {
            return None;
        }
        i += 1;
        let mut s = String::new();
        while i < chars.len() {
            match chars[i] {
                '\\' if i + 1 < chars.len() => {
                    s.push(chars[i + 1]);
                    i += 2;
                }
                '"' => return Some((s, i + 1)),
                c => {
                    s.push(c);
                    i += 1;
                }
            }
        }
        None
    };
    while i < chars.len() && out.len() < MAX_DEPS {
        if chars[i] == '"' {
            if let Some((key, after_key)) = read_string(&chars, i) {
                let mut j = after_key;
                while j < chars.len() && (chars[j].is_whitespace() || chars[j] == ':') {
                    j += 1;
                }
                if let Some((value, after_value)) = read_string(&chars, j) {
                    out.push((key, value));
                    i = after_value;
                    continue;
                }
                i = after_key;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn parse_package_json(text: &str) -> Vec<Dep> {
    let mut out = Vec::new();
    for (section, kind) in [
        ("dependencies", "normal"),
        ("devDependencies", "dev"),
        ("peerDependencies", "peer"),
        ("optionalDependencies", "optional"),
    ] {
        let needle = format!("\"{section}\"");
        // For plain "dependencies", avoid matching inside devDependencies etc:
        // require the char before the quote to not be a letter.
        let mut search = 0usize;
        let found = loop {
            let Some(rel_i) = text[search..].find(&needle) else {
                break None;
            };
            let at = search + rel_i;
            let prev_ok = at == 0 || !(text.as_bytes()[at - 1] as char).is_ascii_alphanumeric();
            if prev_ok {
                break Some(at);
            }
            search = at + needle.len();
        };
        let Some(at) = found else { continue };
        let Some(brace_rel) = text[at..].find('{') else {
            continue;
        };
        let Some((inner, _)) = balanced(text, at + brace_rel) else {
            continue;
        };
        for (name, constraint) in scan_quoted_pairs(&inner) {
            if out.len() >= MAX_DEPS {
                break;
            }
            out.push(Dep {
                name,
                constraint,
                ecosystem: "npm",
                kind: kind.into(),
                flags: Vec::new(),
                score: 0,
            });
        }
    }
    out
}

fn parse_requirements(text: &str) -> Vec<Dep> {
    let mut out = Vec::new();
    for raw in text.lines() {
        if out.len() >= MAX_DEPS {
            break;
        }
        let line = raw.split(" #").next().unwrap_or(raw).trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('-') {
            continue;
        }
        let name_end = line
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '[' | ']'))
            })
            .unwrap_or(line.len());
        if name_end == 0 {
            continue;
        }
        let name = line[..name_end].split('[').next().unwrap_or("").to_string();
        let constraint = line[name_end..].trim().trim_start_matches('[').to_string();
        let constraint = match constraint.find(']') {
            Some(close) if line[..name_end].contains('[') => {
                constraint[close + 1..].trim().to_string()
            }
            _ => constraint,
        };
        out.push(Dep {
            name,
            constraint: if constraint.is_empty() {
                "(unpinned)".into()
            } else {
                constraint
            },
            ecosystem: "pip",
            kind: "normal".into(),
            flags: Vec::new(),
            score: 0,
        });
    }
    out
}

fn first_major(constraint: &str) -> Option<u64> {
    let mut num = String::new();
    for c in constraint.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else if !num.is_empty() {
            break;
        }
    }
    num.parse().ok()
}

fn flag_dep(dep: &mut Dep, duplicated: &BTreeSet<String>) {
    let c_owned = dep.constraint.trim().to_string();
    let c = c_owned.as_str();
    let cl = c.to_lowercase();
    let add = |flag: &str, pts: u32, dep: &mut Dep| {
        if !dep.flags.iter().any(|f| f == flag) {
            dep.flags.push(flag.to_string());
        }
        dep.score += pts;
    };
    if c == "*"
        || cl == "latest"
        || c.contains('x') && first_major(c).is_none()
        || c == "(unpinned)"
    {
        add(
            "wildcard/unpinned — any future major can land silently",
            40,
            dep,
        );
    }
    if (c.starts_with(">=") || c.starts_with('>')) && !c.contains('<') {
        add("open-ended lower bound only (>= with no ceiling)", 30, dep);
    }
    if cl.contains("git+") || cl.starts_with("git") || cl.contains("://") {
        add(
            "URL/git source — no registry versioning or audit trail",
            25,
            dep,
        );
    }
    if c.starts_with('=') && !c.starts_with("==")
        || c.starts_with("==")
        || c.starts_with('~') && dep.ecosystem == "cargo"
    {
        add("exact/tilde pin — patch fixes need a manual bump", 10, dep);
    }
    match first_major(c) {
        Some(0) => add(
            "pre-1.0 (0.x) — minor bumps may break API; review changelogs",
            20,
            dep,
        ),
        Some(m) if m >= 1 && dep.ecosystem == "cargo" && c.starts_with('=') => {}
        _ => {}
    }
    if ["alpha", "beta", "rc", "pre", "dev"]
        .iter()
        .any(|p| cl.contains(p))
        && first_major(c).is_some()
    {
        add("prerelease constraint", 15, dep);
    }
    let norm = dep.name.to_lowercase().replace('_', "-");
    if duplicated.contains(&norm) {
        add(
            "same name in multiple ecosystems/sections — duplicated ecosystem risk",
            20,
            dep,
        );
    }
    if dep.kind == "dev" {
        dep.score = dep.score.saturating_sub(5);
    }
    // A clean caret/compatible constraint still gets a small base score so
    // ordering among healthy deps is stable (older majors first).
    if dep.score == 0 {
        dep.score = match first_major(c) {
            Some(0) => 20,
            Some(1) => 6,
            Some(_) => 3,
            None => 8,
        };
    }
}

fn lockfile_stats(root: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    let cargo_lock = root.join("Cargo.lock");
    if let Some(text) = read_bounded(&cargo_lock) {
        let pkgs = text.matches("[[package]]").count();
        let bytes = fs::metadata(&cargo_lock).map(|m| m.len()).unwrap_or(0);
        notes.push(format!(
            "Cargo.lock: {pkgs} locked packages, {} KiB — transitive bloat {}",
            bytes / 1024,
            if pkgs > 300 {
                "HIGH (>300)"
            } else if pkgs > 120 {
                "moderate"
            } else {
                "lean"
            }
        ));
    }
    let pkg_lock = root.join("package-lock.json");
    if let Some(text) = read_bounded(&pkg_lock) {
        let pkgs = text.matches("\"node_modules/").count();
        let bytes = fs::metadata(&pkg_lock).map(|m| m.len()).unwrap_or(0);
        notes.push(format!(
            "package-lock.json: ~{pkgs} installed packages, {} KiB — transitive bloat {}",
            bytes / 1024,
            if pkgs > 800 {
                "HIGH (>800)"
            } else if pkgs > 250 {
                "moderate"
            } else {
                "lean"
            }
        ));
    }
    for name in [
        "yarn.lock",
        "pnpm-lock.yaml",
        "Pipfile.lock",
        "poetry.lock",
        "uv.lock",
    ] {
        let p = root.join(name);
        if let Ok(m) = fs::metadata(&p) {
            notes.push(format!("{name}: {} KiB present", m.len() / 1024));
        }
    }
    notes
}

/// 13 · Parse Cargo.toml / package.json / requirements.txt, flag risky
/// constraints, estimate lockfile bloat, propose an upgrade order.
/// No network: registry freshness is explicitly *not* checked.
pub fn dependency_surgeon(
    root: &Path,
    _input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut deps: Vec<Dep> = Vec::new();
    let mut manifests = Vec::new();
    if let Some(text) = read_bounded(&root.join("Cargo.toml")) {
        manifests.push("Cargo.toml");
        deps.extend(parse_cargo_toml(&text));
    }
    if let Some(text) = read_bounded(&root.join("package.json")) {
        manifests.push("package.json");
        deps.extend(parse_package_json(&text));
    }
    for req in ["requirements.txt", "requirements-dev.txt"] {
        if let Some(text) = read_bounded(&root.join(req)) {
            manifests.push(req);
            deps.extend(parse_requirements(&text));
        }
    }
    if deps.is_empty() {
        row(
            &mut rows,
            "13 · Dependency surgeon — no manifests with dependencies",
            "looked for Cargo.toml, package.json, requirements.txt at the workspace root",
        );
        row(
            &mut rows,
            "Registry check not done (no network)",
            "freshness/CVE status needs crates.io / npm / PyPI — run cargo outdated, npm outdated, or pip list --outdated",
        );
        return rows;
    }
    // Duplicated names across ecosystems or repeated within one.
    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for d in &deps {
        seen.entry(d.name.to_lowercase().replace('_', "-"))
            .or_default()
            .insert(format!("{}:{}", d.ecosystem, d.kind));
    }
    let duplicated: BTreeSet<String> = seen
        .iter()
        .filter(|(_, places)| places.len() > 1)
        .map(|(name, _)| name.clone())
        .collect();
    for dep in &mut deps {
        flag_dep(dep, &duplicated);
    }
    deps.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    let ecosystems: BTreeSet<&str> = deps.iter().map(|d| d.ecosystem).collect();
    let flagged = deps.iter().filter(|d| !d.flags.is_empty()).count();
    row(
        &mut rows,
        format!(
            "13 · Dependency surgeon — {} deps ({}) from {}",
            deps.len(),
            ecosystems.iter().copied().collect::<Vec<_>>().join("+"),
            manifests.join(", ")
        ),
        format!(
            "{flagged} flagged; ranked by constraint risk. Registry check not done (no network) — versions judged on constraint shape only"
        ),
    );
    for note in lockfile_stats(root) {
        row(&mut rows, "Lockfile bloat", note);
    }
    if ecosystems.len() > 1 {
        row(
            &mut rows,
            format!("{} ecosystems in one workspace", ecosystems.len()),
            "each ecosystem is its own audit/update cadence; duplicated names are flagged per-dep below",
        );
    }
    let order: Vec<String> = deps.iter().take(6).map(|d| d.name.clone()).collect();
    row(
        &mut rows,
        "Proposed upgrade order (riskiest constraints first)",
        format!(
            "{} → then the rest in row order; one ecosystem at a time, tests green between steps",
            order.join(" → ")
        ),
    );
    for (i, dep) in deps.iter().enumerate() {
        let action = if dep
            .flags
            .iter()
            .any(|f| f.contains("wildcard") || f.contains("open-ended"))
        {
            "pin a compatible range first, then upgrade deliberately"
        } else if dep.flags.iter().any(|f| f.contains("pre-1.0")) {
            "read changelog for breaking minors before bumping"
        } else if dep.flags.iter().any(|f| f.contains("exact")) {
            "relax to a compatible range so patches flow"
        } else if dep.flags.is_empty() {
            "healthy constraint; bump when registry check says a newer major exists"
        } else {
            "review flagged risk, then bump"
        };
        row(
            &mut rows,
            format!(
                "#{} {} {} ({}, {})",
                i + 1,
                dep.name,
                dep.constraint,
                dep.ecosystem,
                dep.kind
            ),
            format!(
                "risk {}/100{}; next: {action}",
                dep.score,
                if dep.flags.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", dep.flags.join("; "))
                }
            ),
        );
    }
    rows
}

// ============================================================ 14. performance

#[derive(Debug, Clone, PartialEq)]
struct Finding {
    category: &'static str,
    severity: u32, // 1..=10
    file: String,
    line: usize,
    snippet: String,
}

fn perf_fix(category: &str) -> (&'static str, &'static str) {
    // (gain class, concrete fix)
    match category {
        "alloc-in-loop" => (
            "allocations ∝ iterations → ~constant; often 2–10× in hot loops",
            "hoist the allocation out of the loop and clear/reuse it (String::clear, Vec::clear, write! into a reused buffer)",
        ),
        "clone-in-loop" => (
            "copies ∝ iterations; large when the cloned value is big",
            "borrow instead of cloning, or clone once before the loop; use Rc/Arc only if ownership truly must be shared",
        ),
        "nested-loop" => (
            "O(n²) → O(n) or O(n log n); biggest wins as n grows",
            "build a HashMap/HashSet index before the outer loop, or sort + two-pointer merge",
        ),
        "linear-scan-in-loop" => (
            "O(n²) hidden inside a helper call",
            "precompute a HashSet/HashMap for membership/lookup, or binary_search a sorted slice",
        ),
        "sort-in-loop" => (
            "O(n² log n) → O(n log n)",
            "sort once outside the loop; if inserting incrementally, use a binary heap / BTreeMap",
        ),
        "regex-in-loop" => (
            "compilation dwarfs matching cost",
            "compile the Regex once (LazyLock/static) and reuse it",
        ),
        "lock-in-loop" => (
            "contention + syscall-ish overhead per iteration",
            "hold the lock across the loop if safe, or batch the work under one acquisition",
        ),
        "sync-io-in-render" => (
            "frame budget: one blocking read can cost whole frames (16ms+)",
            "move IO off the render path: load once, cache, or fetch on a worker and poll a channel",
        ),
        "sync-io-in-loop" => (
            "syscalls ∝ iterations",
            "batch the IO (one read/write, buffered writer) or hoist it out of the loop",
        ),
        "unbounded-collect" => (
            "memory ∝ input size; OOM risk on hostile/large input",
            "stream instead of collecting, or add .take(limit) / pagination / chunking",
        ),
        _ => (
            "varies",
            "profile first, then apply the standard fix for this pattern",
        ),
    }
}

struct LoopCtx {
    entry_depth: i32,
    indent: usize,
    expires: Option<usize>,
}

fn is_loop_header(code: &str, ext: &str) -> bool {
    let t = code.trim_start();
    if ext == "py" {
        return (t.starts_with("for ") || t.starts_with("while ")) && t.ends_with(':');
    }
    t.starts_with("for ")
        || t.starts_with("for(")
        || t.starts_with("while ")
        || t.starts_with("while(")
        || t.starts_with("loop {")
        || t.contains(".for_each(")
        || t.contains(" for ")
        || t.contains("{for ")
        || t.contains("; for ")
        || t.contains(" while ")
        || t.contains("for (")
        || t.contains("while (")
}

fn scan_text_perf(file: &str, text: &str, ext: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut depth: i32 = 0;
    let mut loops: Vec<LoopCtx> = Vec::new();
    let mut current_fn = String::new();
    let lines: Vec<&str> = text.lines().collect();
    for (idx, raw) in lines.iter().enumerate() {
        if findings.len() >= MAX_FINDINGS {
            break;
        }
        let lineno = idx + 1;
        let code = strip_line_comment(raw, ext);
        let t = code.trim();
        if t.is_empty() {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        // Track enclosing function for render-context detection.
        for kw in ["fn ", "function ", "def "] {
            if let Some(pos) = t.find(kw) {
                if let Some((name, _)) = ident_at(t, pos + kw.len()) {
                    current_fn = name.to_lowercase();
                }
            }
        }
        // Expire loop contexts we have left.
        loops.retain(|ctx| {
            if let Some(exp) = ctx.expires {
                if lineno > exp {
                    return false;
                }
            }
            if ext == "py" {
                indent > ctx.indent || (is_loop_header(code, ext) && indent > ctx.indent)
            } else {
                ctx.entry_depth <= depth
            }
        });
        let loop_header = is_loop_header(code, ext);
        let in_loop = !loops.is_empty() || (loop_header && code.contains('{'));
        let nested = loop_header && !loops.is_empty();
        let render_ctx = ["render", "draw", "paint", "frame", "ui_", "_ui", "present"]
            .iter()
            .any(|n| current_fn.contains(n));
        let push = |category: &'static str, severity: u32, findings: &mut Vec<Finding>| {
            findings.push(Finding {
                category,
                severity,
                file: file.to_string(),
                line: lineno,
                snippet: trunc(t, 110),
            });
        };
        if nested {
            push("nested-loop", 9, &mut findings);
        }
        if in_loop {
            if code.contains(".clone()") || code.contains(".to_owned()") {
                push("clone-in-loop", 7, &mut findings);
            }
            let alloc_tokens = [
                "Vec::new()",
                "String::new()",
                "format!(",
                "vec![",
                "Box::new(",
                ".to_string()",
                "HashMap::new()",
                "HashSet::new()",
                "new Array",
                "Array.from(",
            ];
            if alloc_tokens.iter().any(|tok| code.contains(tok)) {
                push("alloc-in-loop", 7, &mut findings);
            }
            if [".contains(", ".position(", ".iter().any(", ".iter().find("]
                .iter()
                .any(|tok| code.contains(tok))
                && !loop_header
            {
                push("linear-scan-in-loop", 8, &mut findings);
            }
            if code.contains(".sort") || code.contains("sorted(") {
                push("sort-in-loop", 8, &mut findings);
            }
            if code.contains("Regex::new")
                || code.contains("new RegExp")
                || code.contains("re.compile")
            {
                push("regex-in-loop", 8, &mut findings);
            }
            if code.contains(".lock()")
                || code.contains(".read().unwrap")
                || code.contains(".write().unwrap")
            {
                push("lock-in-loop", 6, &mut findings);
            }
        }
        let sync_io = [
            "fs::read",
            "fs::write",
            "File::open",
            "File::create",
            "read_to_string",
            "read_dir",
            "thread::sleep",
            "TcpStream::connect",
            "readFileSync",
            "writeFileSync",
            "open(",
        ]
        .iter()
        .any(|tok| code.contains(tok))
            && !(ext == "py" && code.contains("open(") && !render_ctx && !in_loop);
        if sync_io && render_ctx {
            push("sync-io-in-render", 10, &mut findings);
        } else if sync_io && in_loop {
            push("sync-io-in-loop", 8, &mut findings);
        }
        if code.contains(".collect()") || code.contains(".collect::<") {
            let window: String = lines[idx.saturating_sub(3)..=idx].join(" ");
            let bounded = window.contains(".take(")
                || window.contains("limit")
                || window.contains(".chunks(");
            if !bounded {
                let sev = if window.contains("read_dir") || window.contains(".lines()") || in_loop {
                    7
                } else {
                    5
                };
                push("unbounded-collect", sev, &mut findings);
            }
        }
        // Push this loop for following lines.
        if loop_header {
            let opens = code.matches('{').count() as i32;
            loops.push(LoopCtx {
                entry_depth: depth + opens.max(0),
                indent,
                expires: if opens == 0 && ext != "py" {
                    Some(lineno + 1)
                } else {
                    None
                },
            });
        }
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        if depth < 0 {
            depth = 0;
        }
    }
    findings
}

/// 14 · Scan the workspace (optional `input` = file-path filter) for hot-path
/// anti-patterns, ranked by severity × frequency.
pub fn performance_prophet(
    root: &Path,
    input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let filter = if input.trim().is_empty() {
        None
    } else {
        Some(input.trim())
    };
    let files = walk_sources(root, filter);
    if files.is_empty() {
        row(
            &mut rows,
            "14 · Performance prophet — no source files matched",
            match filter {
                Some(f) => format!(
                    "filter '{f}' matched nothing under the workspace (bounded walk, build/vendor dirs skipped)"
                ),
                None => "no .rs/.ts/.js/.py/... files found under the workspace".to_string(),
            },
        );
        return rows;
    }
    let mut all: Vec<Finding> = Vec::new();
    let mut total_lines = 0usize;
    for path in &files {
        if all.len() >= MAX_FINDINGS {
            break;
        }
        let Some(text) = read_bounded(path) else {
            continue;
        };
        total_lines += text.lines().count();
        all.extend(scan_text_perf(&rel(root, path), &text, &ext_of(path)));
    }
    if all.is_empty() {
        row(
            &mut rows,
            format!(
                "14 · Performance prophet — clean sweep ({} files, {} lines)",
                files.len(),
                total_lines
            ),
            "no alloc/clone-in-loop, nested loops, sync-IO-in-render, or unbounded collect found; profile before optimizing further",
        );
        return rows;
    }
    let mut freq: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut by_cat: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &all {
        *freq
            .entry((f.category.to_string(), f.file.clone()))
            .or_default() += 1;
        *by_cat.entry(f.category).or_default() += 1;
    }
    let rank = |f: &Finding| -> u32 {
        f.severity * 10
            + (freq
                .get(&(f.category.to_string(), f.file.clone()))
                .copied()
                .unwrap_or(1)
                .min(10) as u32)
    };
    all.sort_by(|a, b| {
        rank(b)
            .cmp(&rank(a))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    let summary = by_cat
        .iter()
        .map(|(c, n)| format!("{c}×{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    row(
        &mut rows,
        format!(
            "14 · Performance prophet — {} finding(s) in {} files / {} lines",
            all.len(),
            files.len(),
            total_lines
        ),
        format!(
            "ranked severity × frequency: {summary}. Heuristic scan — confirm hotness with a profiler before rewriting"
        ),
    );
    for f in all.iter().take(60) {
        let (gain, fix) = perf_fix(f.category);
        row(
            &mut rows,
            format!(
                "{}:{} — {} (severity {}/10)",
                f.file, f.line, f.category, f.severity
            ),
            format!("`{}` · gain: {gain} · fix: {fix}", f.snippet),
        );
    }
    if all.len() > 60 {
        row(
            &mut rows,
            format!("…and {} more findings", all.len() - 60),
            "pass a file-path filter as input to narrow the scan",
        );
    }
    rows
}

// ============================================================ 15. NL debugger

struct HypTemplate {
    keywords: &'static [&'static str],
    title: &'static str,
    search_terms: &'static [&'static str],
    test: &'static str,
}

const HYPOTHESES: &[HypTemplate] = &[
    HypTemplate {
        keywords: &[
            "crash",
            "panic",
            "abort",
            "segfault",
            "unwrap",
            "exception",
            "stack overflow",
        ],
        title: "Unhandled failure path panics/aborts instead of recovering",
        search_terms: &["unwrap(", "expect(", "panic!", "unreachable!", "todo!"],
        test: "reproduce with the failing input; check the panic location/backtrace against these sites",
    },
    HypTemplate {
        keywords: &[
            "slow",
            "hang",
            "freeze",
            "frozen",
            "timeout",
            "stuck",
            "unresponsive",
            "lag",
        ],
        title: "Blocking work or an unbounded loop stalls the main path",
        search_terms: &[
            "sleep",
            "loop {",
            "while true",
            ".lock()",
            "recv()",
            "join()",
        ],
        test: "sample CPU/stack while hung; add timing probes around the suspect call",
    },
    HypTemplate {
        keywords: &["leak", "memory", "oom", "grows", "growth", "ram"],
        title: "Unbounded growth: cache/collection/queue never evicts or drains",
        search_terms: &["push(", "insert(", "collect()", "cache", "Vec::new"],
        test: "watch RSS over repeated operations; check whether the collection size returns to baseline",
    },
    HypTemplate {
        keywords: &[
            "blank",
            "invisible",
            "not showing",
            "doesn't render",
            "not render",
            "white screen",
            "black screen",
            "flicker",
            "garbled",
            "overlaps",
        ],
        title: "Render path draws with wrong theme/geometry or never redraws",
        search_terms: &["render", "draw", "theme", "color", "redraw", "invalidate"],
        test: "force a redraw/resize; inspect the style/geometry values actually used for the blank region",
    },
    HypTemplate {
        keywords: &[
            "wrong",
            "incorrect",
            "off by",
            "stale",
            "outdated",
            "not updating",
            "doesn't update",
        ],
        title: "Stale state: a cache/copy is read instead of the source of truth",
        search_terms: &["cache", "clone()", "snapshot", "refresh", "invalidate"],
        test: "change the source value and trace which copy the output reads; check invalidation points",
    },
    HypTemplate {
        keywords: &[
            "save",
            "load",
            "file",
            "disk",
            "persist",
            "lost",
            "disappeared",
            "corrupt",
        ],
        title: "Persistence path writes/reads a different location or partial data",
        search_terms: &["write", "read_to_string", "File::create", "rename", "flush"],
        test: "check the resolved path and file contents after the operation; look for write-without-flush/rename",
    },
    HypTemplate {
        keywords: &[
            "network",
            "connection",
            "connect",
            "request fails",
            "offline",
            "dns",
            "tls",
            "certificate",
        ],
        title: "Network call fails/times out and the error is swallowed or misreported",
        search_terms: &["connect", "timeout", "retry", "status", "map_err"],
        test: "log the raw error/status at the call site; retry the same request outside the app",
    },
    HypTemplate {
        keywords: &[
            "login",
            "auth",
            "token",
            "session",
            "permission",
            "unauthorized",
            "403",
            "401",
        ],
        title: "Credential/session state is expired, scoped wrong, or never refreshed",
        search_terms: &["token", "session", "auth", "expiry", "refresh"],
        test: "check token expiry/scope at failure time; force a fresh login and compare",
    },
    HypTemplate {
        keywords: &[
            "intermittent",
            "sometimes",
            "flaky",
            "random",
            "race",
            "occasionally",
        ],
        title: "Race/ordering: outcome depends on timing or iteration order",
        search_terms: &["spawn", "thread", "channel", "HashMap", "async", "lock()"],
        test: "run the repro in a loop (50×); add ordering probes — a race changes signature under logging",
    },
    HypTemplate {
        keywords: &["deadlock", "locks up", "both waiting"],
        title: "Lock ordering deadlock between two acquisition sites",
        search_terms: &["lock()", "Mutex", "RwLock", "guard"],
        test: "capture thread stacks while deadlocked; compare acquisition order at both sites",
    },
    HypTemplate {
        keywords: &[
            "encoding",
            "mojibake",
            "unicode",
            "utf",
            "characters broken",
            "emoji",
        ],
        title: "Encoding boundary mangles text (bytes vs chars, lossy conversion)",
        search_terms: &["from_utf8", "lossy", "as_bytes", "chars()", "encode"],
        test: "round-trip a known unicode string through the path and diff bytes at each hop",
    },
    HypTemplate {
        keywords: &[
            "scroll", "keyboard", "input", "typing", "cursor", "click", "focus",
        ],
        title: "Input routing/focus state sends events to the wrong handler",
        search_terms: &["focus", "key", "event", "scroll", "cursor"],
        test: "log received events + focused element; check whether the handler is registered/enabled",
    },
    HypTemplate {
        keywords: &["build", "compile", "linker", "won't build", "type error"],
        title: "Build breakage from a recent signature/dependency change",
        search_terms: &["TODO", "FIXME"],
        test: "build from clean; the first error is usually the real one — bisect recent commits",
    },
];

const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "when",
    "with",
    "this",
    "that",
    "then",
    "than",
    "from",
    "into",
    "after",
    "before",
    "while",
    "does",
    "doesnt",
    "isnt",
    "wont",
    "cant",
    "every",
    "always",
    "never",
    "just",
    "very",
    "really",
    "screen",
    "shows",
    "showing",
    "happens",
    "happening",
    "thing",
];

/// Distinctive terms from a symptom: quoted strings, identifiers, long words.
fn symptom_terms(symptom: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let push = |t: String, terms: &mut Vec<String>| {
        let t = t.trim().to_string();
        if t.len() >= 3 && !terms.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
            terms.push(t);
        }
    };
    // Quoted strings are likely exact error text.
    let mut rest = symptom;
    while let Some(start) = rest.find(['"', '\'', '`']) {
        let quote = rest[start..].chars().next().unwrap();
        let after = &rest[start + quote.len_utf8()..];
        match after.find(quote) {
            Some(end) => {
                push(after[..end].to_string(), &mut terms);
                rest = &after[end + quote.len_utf8()..];
            }
            None => break,
        }
    }
    for word in symptom.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':')) {
        let w = word.trim_matches(':');
        if w.is_empty() {
            continue;
        }
        let is_ident = w.contains('_')
            || w.contains("::")
            || (w.chars().any(|c| c.is_ascii_uppercase())
                && w.chars().any(|c| c.is_ascii_lowercase())
                && w.len() >= 4)
            || w.chars().all(|c| c.is_ascii_digit()) && w.len() >= 3;
        if is_ident {
            push(w.to_string(), &mut terms);
        } else if w.len() >= 5 && !STOPWORDS.contains(&w.to_lowercase().as_str()) {
            push(w.to_lowercase(), &mut terms);
        }
        if terms.len() >= 24 {
            break;
        }
    }
    terms
}

#[derive(Default)]
struct SearchHits {
    per_file: BTreeMap<String, (usize, Vec<String>)>, // file -> (hits, sample evidence)
    per_term: BTreeMap<String, usize>,
}

fn search_workspace(root: &Path, terms: &[String]) -> SearchHits {
    let mut hits = SearchHits::default();
    if terms.is_empty() {
        return hits;
    }
    let lowered: Vec<(String, String)> = terms
        .iter()
        .map(|t| (t.clone(), t.to_lowercase()))
        .collect();
    for path in walk_sources(root, None) {
        let Some(text) = read_bounded(&path) else {
            continue;
        };
        let file = rel(root, &path);
        for (lineno, line) in text.lines().enumerate() {
            let ll = line.to_lowercase();
            for (term, lt) in &lowered {
                if ll.contains(lt.as_str()) {
                    *hits.per_term.entry(term.clone()).or_default() += 1;
                    let entry = hits.per_file.entry(file.clone()).or_default();
                    entry.0 += 1;
                    if entry.1.len() < 3 {
                        entry.1.push(format!(
                            "{}:{} `{}`",
                            file,
                            lineno + 1,
                            trunc(line.trim(), 90)
                        ));
                    }
                }
            }
        }
    }
    hits
}

fn git_recent(root: &Path, suspect_files: &[String]) -> Vec<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(root)
        .args(["log", "--oneline", "-n", "15"]);
    if !suspect_files.is_empty() {
        cmd.arg("--");
        for f in suspect_files.iter().take(5) {
            cmd.arg(f);
        }
    }
    match cmd.output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn probe_line(file: &str, line: usize, symptom: &str) -> String {
    let tag = format!(
        "[probe] {}:{} {}",
        file,
        line,
        trunc(&one_line(symptom), 60)
    );
    if file.ends_with(".py") {
        format!("print({tag:?}, flush=True)  # TODO probe: add state vars")
    } else if file.ends_with(".ts")
        || file.ends_with(".js")
        || file.ends_with(".tsx")
        || file.ends_with(".jsx")
    {
        format!("console.log({tag:?});  // TODO probe: add state vars")
    } else {
        format!("eprintln!({tag:?});  // TODO probe: add state vars with {{:?}}")
    }
}

/// 15 · Symptom → ranked hypotheses with code-search evidence, a git bisect
/// plan over recent commits touching suspect files, and probe lines to add
/// (preview only — nothing is edited).
pub fn natural_language_debugger(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let symptom = if !input.trim().is_empty() {
        input.trim().to_string()
    } else if let Some((_, text)) = active {
        // Fallback: first non-empty lines of the active buffer as the symptom.
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        String::new()
    };
    if symptom.trim().is_empty() {
        row(
            &mut rows,
            "15 · NL debugger — describe the symptom",
            "input = what happens vs what you expected (exact error text helps); or open a file with the error",
        );
        return rows;
    }
    let symptom_l = symptom.to_lowercase();
    let terms = symptom_terms(&symptom);
    // Search for symptom terms plus the matched templates' code terms.
    let matched: Vec<&HypTemplate> = HYPOTHESES
        .iter()
        .filter(|h| h.keywords.iter().any(|k| symptom_l.contains(k)))
        .collect();
    let mut search_terms = terms.clone();
    for h in &matched {
        for t in h.search_terms {
            if !search_terms.iter().any(|x| x == t) {
                search_terms.push(t.to_string());
            }
        }
    }
    let hits = search_workspace(root, &search_terms);
    let mut suspects: Vec<(String, usize, Vec<String>)> = hits
        .per_file
        .iter()
        .map(|(f, (n, ev))| (f.clone(), *n, ev.clone()))
        .collect();
    suspects.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    row(
        &mut rows,
        format!("15 · NL debugger — {}", trunc(&one_line(&symptom), 110)),
        format!(
            "terms searched: {}; {} file(s) with hits. Hypotheses ranked by keyword match + code evidence",
            if terms.is_empty() {
                "(none distinctive)".into()
            } else {
                terms.join(", ")
            },
            suspects.len()
        ),
    );

    // Ranked hypotheses.
    let mut ranked: Vec<(u32, String, String)> = Vec::new();
    for h in &matched {
        let kw_hits = h
            .keywords
            .iter()
            .filter(|k| symptom_l.contains(**k))
            .count() as u32;
        let evidence: usize = h
            .search_terms
            .iter()
            .map(|t| hits.per_term.get(*t).copied().unwrap_or(0))
            .sum();
        let score = 50 + kw_hits * 10 + (evidence.min(30) as u32);
        let ev_text = if evidence > 0 {
            format!("{evidence} code hit(s) for {}", h.search_terms.join("/"))
        } else {
            format!("no code hits for {} — weaker", h.search_terms.join("/"))
        };
        ranked.push((
            score,
            h.title.to_string(),
            format!("evidence: {ev_text} · confirm/falsify: {}", h.test),
        ));
    }
    if ranked.is_empty() {
        for (title, test) in [
            (
                "Recent-change regression (no keyword signature matched)",
                "bisect recent commits (plan below); check what changed in suspect files",
            ),
            (
                "Input/state-dependent path not exercised by the happy path",
                "minimize the failing input; compare against a working input byte by byte",
            ),
            (
                "Environment/config difference (paths, env vars, versions)",
                "dump effective config at startup and diff against a working setup",
            ),
            (
                "Error is swallowed somewhere and surfaces as wrong behavior",
                "search for ignored Results/empty catches on the path and log them",
            ),
        ] {
            ranked.push((40, title.to_string(), format!("confirm/falsify: {test}")));
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    for (i, (score, title, hint)) in ranked.iter().enumerate() {
        row(
            &mut rows,
            format!("H{} · {} (score {})", i + 1, title, score),
            hint.clone(),
        );
    }

    // Suspect files with evidence.
    for (file, n, evidence) in suspects.iter().take(5) {
        row(
            &mut rows,
            format!("Suspect: {file} ({n} hits)"),
            evidence.join(" · "),
        );
    }

    // Bisect plan from git history.
    let suspect_names: Vec<String> = suspects.iter().take(5).map(|(f, _, _)| f.clone()).collect();
    let commits = git_recent(root, &suspect_names);
    if commits.is_empty() {
        row(
            &mut rows,
            "Bisect plan — no git history available",
            "not a git repo (or no commits touching suspects); initialize/track history to enable bisect",
        );
    } else {
        let test_cmd = if root.join("Cargo.toml").exists() {
            "cargo test"
        } else if root.join("package.json").exists() {
            "npm test"
        } else if root.join("requirements.txt").exists() || root.join("pyproject.toml").exists() {
            "pytest"
        } else {
            "<your repro command>"
        };
        let oldest = commits
            .last()
            .and_then(|c| c.split_whitespace().next())
            .unwrap_or("HEAD~10");
        row(
            &mut rows,
            format!(
                "Bisect plan — {} recent commit(s){}",
                commits.len(),
                if suspect_names.is_empty() {
                    ""
                } else {
                    " touching suspects"
                }
            ),
            format!(
                "preview only: git bisect start; git bisect bad HEAD; git bisect good {oldest}; then run `{test_cmd}` (or your repro) and mark good/bad each step; git bisect reset when done"
            ),
        );
        for c in commits.iter().take(8) {
            row(
                &mut rows,
                format!("  commit {c}"),
                "candidate regression point — check its diff against the symptom first",
            );
        }
    }

    // Probe insertion suggestions (preview only).
    let probe_targets: Vec<(String, usize)> = if !suspects.is_empty() {
        suspects
            .iter()
            .take(3)
            .map(|(f, _, ev)| {
                let line = ev
                    .first()
                    .and_then(|e| e.split(':').nth(1))
                    .and_then(|n| n.split_whitespace().next())
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1);
                (f.clone(), line)
            })
            .collect()
    } else if let Some((path, _)) = active {
        vec![(rel(root, path), 1)]
    } else {
        Vec::new()
    };
    for (file, line) in probe_targets {
        row(
            &mut rows,
            format!("Probe (preview only) — insert near {file}:{line}"),
            probe_line(&file, line, &symptom),
        );
    }
    rows
}

// ============================================================ 18. meeting→code

#[derive(Debug, Clone, PartialEq)]
struct MeetingItem {
    kind: &'static str, // decision | action | criterion | question
    owner: String,
    text: String,
    line: usize,
}

fn split_statements(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in line.chars() {
        cur.push(c);
        if matches!(c, '.' | '?' | '!' | ';') {
            let s = cur.trim().to_string();
            if s.len() > 2 {
                out.push(s);
            }
            cur = String::new();
        }
    }
    let s = cur.trim().to_string();
    if s.len() > 2 {
        out.push(s);
    }
    out
}

/// "Alice: …" / "Alice Smith: …" speaker prefix, excluding known labels.
fn speaker_of(line: &str) -> Option<(String, String)> {
    let (prefix, rest) = line.split_once(':')?;
    let p = prefix.trim();
    let labels = [
        "todo",
        "action",
        "decision",
        "decided",
        "note",
        "owner",
        "question",
        "criteria",
        "acceptance",
    ];
    if p.is_empty()
        || p.split_whitespace().count() > 3
        || !p
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == ' ' || c == '-')
        || labels.contains(&p.to_lowercase().as_str())
    {
        return None;
    }
    Some((p.to_string(), rest.trim().to_string()))
}

fn extract_owner(text: &str, speaker: &str) -> String {
    let lower = text.to_lowercase();
    // @name
    if let Some(at) = text.find('@') {
        if let Some((name, _)) = ident_at(text, at + 1) {
            return name;
        }
    }
    for marker in ["assigned to ", "owner: ", "owner is ", "assignee: "] {
        if let Some(pos) = lower.find(marker) {
            let rest = text[pos + marker.len()..].trim_start();
            if let Some((name, _)) = ident_at(rest, 0) {
                return name;
            }
        }
    }
    // "Alice will …" / "Alice to …" at statement start.
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() >= 3 {
        let first = words[0].trim_matches(|c: char| !c.is_ascii_alphabetic());
        if first
            .chars()
            .next()
            .map(|c| c.is_ascii_uppercase())
            .unwrap_or(false)
            && matches!(
                words[1].to_lowercase().as_str(),
                "will" | "to" | "should" | "owns"
            )
            && !matches!(
                first.to_lowercase().as_str(),
                "we" | "the" | "this" | "it" | "decision" | "i"
            )
        {
            return first.to_string();
        }
    }
    if lower.contains("i will") || lower.contains("i'll") || lower.contains("i can take") {
        return if speaker.is_empty() {
            "me".into()
        } else {
            speaker.to_string()
        };
    }
    if !speaker.is_empty() && (lower.contains("todo") || lower.contains("action")) {
        return speaker.to_string();
    }
    String::new()
}

fn extract_meeting(text: &str) -> Vec<MeetingItem> {
    let mut items: Vec<MeetingItem> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let push = |kind: &'static str,
                owner: String,
                stmt: &str,
                line: usize,
                items: &mut Vec<MeetingItem>,
                seen: &mut BTreeSet<String>,
                counts: &mut BTreeMap<&str, usize>| {
        let clean = trunc(&one_line(stmt), 240);
        let key = format!("{kind}:{}", clean.to_lowercase());
        if clean.len() < 4 || !seen.insert(key) {
            return;
        }
        let n = counts.entry(kind).or_default();
        if *n >= MAX_ITEMS_PER_KIND {
            return;
        }
        *n += 1;
        items.push(MeetingItem {
            kind,
            owner,
            text: clean,
            line,
        });
    };
    for (idx, raw_line) in text.lines().enumerate() {
        let lineno = idx + 1;
        let line = raw_line
            .trim()
            .trim_start_matches(['-', '*', '•', ' '])
            .trim();
        if line.is_empty() {
            continue;
        }
        let (speaker, body) = match speaker_of(line) {
            Some((s, rest)) => (s, rest),
            None => (String::new(), line.to_string()),
        };
        for stmt in split_statements(&body) {
            let l = stmt.to_lowercase();
            let is_question = stmt.trim_end().ends_with('?')
                || [
                    "open question",
                    "tbd",
                    "unclear",
                    "unknown whether",
                    "need to decide",
                    "decide whether",
                    "question:",
                ]
                .iter()
                .any(|p| l.contains(p));
            let is_decision = [
                "decided",
                "decision:",
                "agreed",
                "we will go with",
                "go with ",
                "chosen",
                "approved",
                "resolved",
                "settled on",
                "final call",
                "consensus",
            ]
            .iter()
            .any(|p| l.contains(p));
            let owner = extract_owner(&stmt, &speaker);
            let is_action = [
                "todo",
                "action item",
                "action:",
                "assigned to",
                "follow up",
                "follow-up",
                "we need to",
                "i will",
                "i'll",
                "task:",
            ]
            .iter()
            .any(|p| l.contains(p))
                || (!owner.is_empty()
                    && (l.contains(" will ") || l.contains(" to ") || l.contains('@')));
            let is_criterion = [
                "acceptance",
                "done when",
                "must ",
                "should ",
                "shall ",
                "criteria",
                "given ",
                "requirement",
            ]
            .iter()
            .any(|p| l.contains(p));
            if is_decision {
                push(
                    "decision",
                    owner.clone(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
            if is_action && !is_decision {
                push(
                    "action",
                    owner.clone(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
            if is_criterion && !is_decision && !is_question {
                push(
                    "criterion",
                    String::new(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
            if is_question {
                push(
                    "question",
                    String::new(),
                    &stmt,
                    lineno,
                    &mut items,
                    &mut seen,
                    &mut counts,
                );
            }
        }
    }
    items
}

fn meeting_markdown(items: &[MeetingItem]) -> String {
    let mut s =
        String::from("# Meeting → code\n\nGenerated by term-ed ludicrous meeting_to_code.\n");
    for (kind, heading) in [
        ("decision", "Decisions"),
        ("action", "Action items"),
        ("criterion", "Acceptance criteria"),
        ("question", "Open questions"),
    ] {
        s.push_str(&format!("\n## {heading}\n\n"));
        let group: Vec<&MeetingItem> = items.iter().filter(|i| i.kind == kind).collect();
        if group.is_empty() {
            s.push_str("- (none extracted)\n");
        }
        for item in group {
            let owner = if item.owner.is_empty() {
                String::new()
            } else {
                format!(" (@{})", item.owner)
            };
            if kind == "action" {
                s.push_str(&format!(
                    "- [ ] {}{} _(line {})_\n",
                    item.text, owner, item.line
                ));
            } else {
                s.push_str(&format!(
                    "- {}{} _(line {})_\n",
                    item.text, owner, item.line
                ));
            }
        }
    }
    s
}

fn meeting_json(items: &[MeetingItem]) -> String {
    let mut s = String::from("{\n");
    for (idx, kind) in ["decision", "action", "criterion", "question"]
        .iter()
        .enumerate()
    {
        let plural = match *kind {
            "criterion" => "criteria".to_string(),
            other => format!("{other}s"),
        };
        s.push_str(&format!("  \"{plural}\": ["));
        let group: Vec<&MeetingItem> = items.iter().filter(|i| &i.kind == kind).collect();
        for (i, item) in group.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "\n    {{\"text\": \"{}\", \"owner\": \"{}\", \"line\": {}}}",
                json_escape(&item.text),
                json_escape(&item.owner),
                item.line
            ));
        }
        if !group.is_empty() {
            s.push_str("\n  ");
        }
        s.push(']');
        if idx < 3 {
            s.push(',');
        }
        s.push('\n');
    }
    s.push_str("}\n");
    s
}

/// 18 · Transcript (input, or the active file) → decisions, action items
/// with owners, acceptance criteria, open questions. Writes tasks markdown
/// + plan JSON under `.termed/ludicrous/`.
pub fn meeting_to_code(
    root: &Path,
    input: &str,
    active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let text = if !input.trim().is_empty() {
        input.to_string()
    } else if let Some((_, t)) = active {
        t.to_string()
    } else {
        String::new()
    };
    if text.trim().is_empty() {
        row(
            &mut rows,
            "18 · Meeting → code — no transcript",
            "pass the transcript as input or open it as the active file",
        );
        return rows;
    }
    let items = extract_meeting(&text);
    let count = |kind: &str| items.iter().filter(|i| i.kind == kind).count();
    let md_path = write_ludicrous(root, "meeting_tasks.md", &meeting_markdown(&items));
    let json_path = write_ludicrous(root, "meeting_plan.json", &meeting_json(&items));
    row(
        &mut rows,
        format!(
            "18 · Meeting → code — {} decision(s), {} action(s), {} criteria, {} question(s)",
            count("decision"),
            count("action"),
            count("criterion"),
            count("question")
        ),
        format!(
            "written: {} · {}",
            md_path
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(md write failed)".into()),
            json_path
                .as_ref()
                .map(|p| rel(root, p))
                .unwrap_or_else(|| "(json write failed)".into())
        ),
    );
    if items.is_empty() {
        row(
            &mut rows,
            "Nothing extracted",
            "looked for decided/agreed, TODO/will/assigned-to with owners, must/should/done-when, and ?/TBD open questions",
        );
        return rows;
    }
    for (kind, label) in [
        ("decision", "Decision"),
        ("action", "Action"),
        ("criterion", "Criterion"),
        ("question", "Question"),
    ] {
        for item in items.iter().filter(|i| i.kind == kind) {
            row(
                &mut rows,
                format!("{label}: {}", item.text),
                format!(
                    "line {}{}",
                    item.line,
                    if item.owner.is_empty() {
                        if kind == "action" {
                            " · owner: UNASSIGNED — assign before planning".to_string()
                        } else {
                            String::new()
                        }
                    } else {
                        format!(" · owner: {}", item.owner)
                    }
                ),
            );
        }
    }
    rows
}

// ==================================================================== tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "termed-ludicrous-ops-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    // ---- 12 test synthesizer ----

    #[test]
    fn parses_rust_signatures_and_skips_tests() {
        let src = "pub fn add(a: i32, b: i32) -> i32 { a + b }\n\
                   async fn fetch(url: &str, retries: u32) -> Result<String, Error> { todo!() }\n\
                   #[test]\nfn test_add() {}\n\
                   fn plain() {}\n";
        let sigs = parse_rust_functions(src);
        let names: Vec<&str> = sigs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["add", "fetch", "plain"]);
        assert_eq!(sigs[0].params.len(), 2);
        assert_eq!(sigs[0].ret, "i32");
        assert!(sigs[1].ret.starts_with("Result<"));
        assert_eq!(sigs[2].ret, "()");
    }

    #[test]
    fn parses_ts_and_python_signatures() {
        let ts = "export function greet(name: string, loud?: boolean): string { return name; }\n\
                  const double = (n: number): number => n * 2;\n";
        let sigs = parse_ts_functions(ts);
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].params[0], ("name".into(), "string".into()));
        assert_eq!(sigs[1].name, "double");

        let py = "def area(w: float, h: float = 1.0) -> float:\n    return w * h\n\n\
                  async def load(path):\n    pass\n";
        let sigs = parse_python_functions(py);
        assert_eq!(sigs.len(), 2);
        assert_eq!(sigs[0].ret, "float");
        assert_eq!(sigs[1].params[0].0, "path");
    }

    #[test]
    fn edge_values_are_type_aware() {
        assert!(edge_values("u32").contains(&"0".to_string()));
        assert!(!edge_values("u32").iter().any(|v| v == "-1"));
        assert!(edge_values("i64").iter().any(|v| v == "-1"));
        assert!(edge_values("bool").contains(&"false".to_string()));
        assert!(edge_values("&str").iter().any(|v| v.contains("unicode")));
        assert!(edge_values("Vec<i32>").iter().any(|v| v == "[]"));
        assert!(edge_values("Option<String>").iter().any(|v| v == "None"));
    }

    #[test]
    fn synthesizer_writes_only_under_ludicrous() {
        let root = temp_root("synth");
        let src_path = root.join("lib.rs");
        let src = "pub fn clamp(x: i32, lo: i32, hi: i32) -> i32 { x.max(lo).min(hi) }\n";
        fs::write(&src_path, src).unwrap();
        let rows = test_synthesizer(&root, "", Some((&src_path, src)));
        assert!(
            rows.iter()
                .any(|(t, _)| t.contains("clamp") && t.contains("3 tests")),
            "{rows:?}"
        );
        let generated = root.join(".termed/ludicrous/generated_tests.rs");
        let content = fs::read_to_string(&generated).unwrap();
        assert!(content.contains("clamp_edge_cases"));
        assert!(content.contains("clamp_fuzz_no_panic"));
        assert_eq!(
            fs::read_to_string(&src_path).unwrap(),
            src,
            "source untouched"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn synthesizer_without_active_file_explains() {
        let root = temp_root("synth-none");
        let rows = test_synthesizer(&root, "", None);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].0.contains("no active file"));
        let _ = fs::remove_dir_all(&root);
    }

    // ---- 13 dependency surgeon ----

    #[test]
    fn parses_cargo_package_and_requirements() {
        let cargo = "[package]\nname = \"x\"\n\n[dependencies]\nserde = \"1.0\"\n\
                     wild = \"*\"\nold = { version = \"0.2\", features = [\"a\"] }\n\
                     local = { path = \"../local\" }\n\n[dev-dependencies]\ncriterion = \"0.5\"\n";
        let deps = parse_cargo_toml(cargo);
        assert_eq!(deps.len(), 5);
        assert_eq!(deps[0].constraint, "1.0");
        assert_eq!(deps[2].constraint, "0.2");
        assert!(deps[3].flags.iter().any(|f| f.contains("path")));
        assert_eq!(deps[4].kind, "dev");

        let pkg = r#"{"dependencies":{"react":"^18.2.0","left-pad":"latest"},
                      "devDependencies":{"vitest":"^1.0.0"}}"#;
        let deps = parse_package_json(pkg);
        assert_eq!(deps.len(), 3, "{deps:?}");
        assert!(deps.iter().any(|d| d.name == "vitest" && d.kind == "dev"));

        let req = "# comment\nrequests>=2.0\nflask==3.0.0\nnumpy\n-r other.txt\n";
        let deps = parse_requirements(req);
        assert_eq!(deps.len(), 3);
        assert_eq!(deps[2].constraint, "(unpinned)");
    }

    #[test]
    fn flags_rank_wildcards_and_open_ended_highest() {
        let root = temp_root("deps");
        fs::write(
            root.join("Cargo.toml"),
            "[dependencies]\ngood = \"1.4\"\nwild = \"*\"\npre = \"0.3\"\n",
        )
        .unwrap();
        fs::write(root.join("requirements.txt"), "requests>=2.0\n").unwrap();
        fs::write(
            root.join("Cargo.lock"),
            "[[package]]\nname=\"a\"\n[[package]]\nname=\"b\"\n",
        )
        .unwrap();
        let rows = dependency_surgeon(&root, "", None);
        assert!(rows[0].1.contains("Registry check not done"), "{rows:?}");
        assert!(rows.iter().any(|(_, h)| h.contains("Cargo.lock: 2 locked")));
        let first_dep = rows.iter().find(|(t, _)| t.starts_with("#1")).unwrap();
        assert!(
            first_dep.0.contains("wild"),
            "wildcard ranked first: {first_dep:?}"
        );
        assert!(
            rows.iter()
                .any(|(t, h)| t.contains("requests") && h.contains("open-ended"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    // ---- 14 performance prophet ----

    #[test]
    fn scanner_finds_loop_antipatterns() {
        let src = "fn f(items: Vec<String>, needles: Vec<String>) {\n\
                   \x20   for item in &items {\n\
                   \x20       let copy = item.clone();\n\
                   \x20       let s = format!(\"{copy}\");\n\
                   \x20       for n in &needles {\n\
                   \x20           println!(\"{n}\");\n\
                   \x20       }\n\
                   \x20       if needles.contains(item) {}\n\
                   \x20   }\n\
                   }\n";
        let findings = scan_text_perf("a.rs", src, "rs");
        let cats: Vec<&str> = findings.iter().map(|f| f.category).collect();
        assert!(cats.contains(&"clone-in-loop"), "{cats:?}");
        assert!(cats.contains(&"alloc-in-loop"), "{cats:?}");
        assert!(cats.contains(&"nested-loop"), "{cats:?}");
        assert!(cats.contains(&"linear-scan-in-loop"), "{cats:?}");
        // Line numbers are real.
        let clone = findings
            .iter()
            .find(|f| f.category == "clone-in-loop")
            .unwrap();
        assert_eq!(clone.line, 3);
    }

    #[test]
    fn scanner_flags_sync_io_in_render_and_unbounded_collect() {
        let src = "fn render_frame(&self) {\n\
                   \x20   let data = std::fs::read_to_string(\"x.txt\").unwrap();\n\
                   \x20   let all: Vec<_> = data.lines().collect();\n\
                   }\n\
                   fn bounded(it: impl Iterator<Item = i32>) -> Vec<i32> {\n\
                   \x20   it.take(10).collect()\n\
                   }\n";
        let findings = scan_text_perf("ui.rs", src, "rs");
        let cats: Vec<&str> = findings.iter().map(|f| f.category).collect();
        assert!(cats.contains(&"sync-io-in-render"), "{cats:?}");
        assert_eq!(
            cats.iter().filter(|c| **c == "unbounded-collect").count(),
            1,
            "{cats:?}"
        );
    }

    #[test]
    fn prophet_respects_file_filter() {
        let root = temp_root("perf");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/hot.rs"),
            "fn f(v: Vec<String>) { for x in &v { let _ = x.clone(); } }\n",
        )
        .unwrap();
        fs::write(root.join("src/cold.rs"), "fn g() {}\n").unwrap();
        let rows = performance_prophet(&root, "cold.rs", None);
        assert!(rows[0].0.contains("clean sweep"), "{rows:?}");
        let rows = performance_prophet(&root, "", None);
        assert!(
            rows.iter()
                .any(|(t, _)| t.contains("clone-in-loop") && t.contains("hot.rs")),
            "{rows:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // ---- 15 NL debugger ----

    #[test]
    fn symptom_terms_extract_quoted_and_idents() {
        let terms = symptom_terms(
            "app crashes with \"index out of bounds\" in render_frame when scrolling",
        );
        assert!(
            terms.iter().any(|t| t == "index out of bounds"),
            "{terms:?}"
        );
        assert!(terms.iter().any(|t| t == "render_frame"), "{terms:?}");
    }

    #[test]
    fn debugger_ranks_hypotheses_with_evidence_and_probes() {
        let root = temp_root("debug");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/ui.rs"),
            "fn render_frame() { let x = value.unwrap(); draw(x); }\n",
        )
        .unwrap();
        let rows = natural_language_debugger(
            &root,
            "the app crashes and panics when I open the editor",
            None,
        );
        assert!(rows.iter().any(|(t, _)| t.starts_with("H1")), "{rows:?}");
        assert!(
            rows.iter().any(|(t, _)| t.contains("Suspect: src/ui.rs")),
            "{rows:?}"
        );
        assert!(
            rows.iter()
                .any(|(t, h)| t.contains("Probe (preview only)") && h.contains("eprintln!")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|(t, _)| t.contains("Bisect plan")),
            "{rows:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debugger_without_symptom_asks() {
        let root = temp_root("debug-none");
        let rows = natural_language_debugger(&root, "", None);
        assert_eq!(rows.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    // ---- 18 meeting to code ----

    #[test]
    fn extracts_decisions_actions_criteria_questions() {
        let transcript = "Alice: We decided to go with Postgres for storage.\n\
                          Bob: I will write the migration by Friday.\n\
                          TODO: @carol update the docs.\n\
                          The API must return 404 for missing records.\n\
                          It should respond within 200ms.\n\
                          What about offline sync?\n\
                          Open question: TBD on pricing.\n";
        let items = extract_meeting(transcript);
        let by_kind = |k: &str| items.iter().filter(|i| i.kind == k).collect::<Vec<_>>();
        assert_eq!(by_kind("decision").len(), 1, "{items:?}");
        let actions = by_kind("action");
        assert!(actions.iter().any(|a| a.owner == "Bob"), "{actions:?}");
        assert!(actions.iter().any(|a| a.owner == "carol"), "{actions:?}");
        assert!(by_kind("criterion").len() >= 2, "{items:?}");
        assert_eq!(by_kind("question").len(), 2, "{items:?}");
    }

    #[test]
    fn meeting_writes_md_and_json_under_ludicrous() {
        let root = temp_root("meeting");
        let rows = meeting_to_code(
            &root,
            "We agreed to ship Friday. Dana will cut the release. It must pass CI.",
            None,
        );
        assert!(rows[0].0.contains("1 decision"), "{rows:?}");
        let md = fs::read_to_string(root.join(".termed/ludicrous/meeting_tasks.md")).unwrap();
        assert!(md.contains("- [ ]") && md.contains("Dana"), "{md}");
        let json = fs::read_to_string(root.join(".termed/ludicrous/meeting_plan.json")).unwrap();
        assert!(
            json.contains("\"decisions\"") && json.contains("\"owner\": \"Dana\""),
            "{json}"
        );
        // Nothing written outside .termed/ludicrous.
        assert!(!root.join("meeting_tasks.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn meeting_falls_back_to_active_file() {
        let root = temp_root("meeting-active");
        let path = root.join("notes.txt");
        let rows = meeting_to_code(
            &root,
            "",
            Some((&path, "Decision: use SQLite. Must work offline.")),
        );
        assert!(rows[0].0.contains("1 decision"), "{rows:?}");
        let _ = fs::remove_dir_all(&root);
    }
}
