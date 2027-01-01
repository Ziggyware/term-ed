//! Ludicrous ops (packet D): test synthesizer, dependency surgeon,
//! performance prophet, natural-language debugger, meeting-to-code.
//!
//! Standalone, `std` only, no network. Every public function returns
//! `(title, hint)` rows for a list UI and is bounded in files scanned,
//! bytes read, and rows returned. The only writes anywhere are under
//! `<root>/.termed/ludicrous/` (generated tests / meeting plan); source
//! files are never modified, and suggested probes / bisect steps are
//! preview text only.
#![allow(unused_imports)]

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
                if let Some(f) = filter
                    && !f.is_empty()
                    && !path.display().to_string().contains(f)
                {
                    continue;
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

mod test_synthesizer;
mod dependency_surgeon;
mod performance_prophet;
mod nl_debugger;
mod meeting_to_code;

pub use test_synthesizer::*;
pub use dependency_surgeon::*;
pub use performance_prophet::*;
pub use nl_debugger::*;
pub use meeting_to_code::*;
use test_synthesizer::{FnSig, parse_params_rust, count_body_stats, parse_rust_functions, parse_typed_params, parse_ts_functions, parse_python_functions, detect_lang, parse_functions, edge_values, mutation_score, render_generated_tests};
use dependency_surgeon::{Dep, quoted_value, parse_cargo_toml, scan_quoted_pairs, parse_package_json, parse_requirements, first_major, flag_dep, lockfile_stats};
use performance_prophet::{Finding, perf_fix, LoopCtx, is_loop_header, scan_text_perf};
use nl_debugger::{HypTemplate, HYPOTHESES, STOPWORDS, symptom_terms, SearchHits, search_workspace, git_recent, probe_line};
use meeting_to_code::{MeetingItem, split_statements, speaker_of, extract_owner, extract_meeting, meeting_markdown, meeting_json};

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(test)]
static COUNTER: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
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
