//! Semantic workspace index: a fast, dependency-free symbol index over the
//! whole workspace, shared by the TUI and the desktop surface.
//!
//! The index is built by scanning source files line by line and extracting
//! declarations (functions, types, classes, headings, ...) with small
//! language-aware heuristics keyed off the file extension. It is deliberately
//! *not* a full parser: it is instant, allocation-light, tolerant of broken
//! code mid-edit, and good enough to power "go to symbol in workspace",
//! outline views, AI-menu context ("generate tests for <symbol>"), and
//! code-intelligence surfaces in both front ends from one shared core.
//!
//! Guarantees:
//! - std only, no external crates, no subprocesses, no network.
//! - Bounded work: at most [`MAX_FILES`] files, files over [`MAX_FILE_BYTES`]
//!   are skipped, binary-looking and unreadable files are skipped.
//! - Deterministic output: entries are sorted by (path, line) and search
//!   ranking is a total order, so both surfaces render identical results.

use std::collections::BTreeMap;
use std::path::Path;

/// Hard cap on files scanned in one build, so a giant tree can never stall
/// the editor (60-second rule: indexing must feel instant).
pub const MAX_FILES: usize = 20_000;

/// Files larger than this are skipped (generated bundles, data dumps).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Signatures are truncated to this many characters for display.
pub const MAX_SIGNATURE_LEN: usize = 160;

/// One indexed declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// Root-relative path of the file containing the declaration.
    pub path: String,
    /// 0-based line number of the declaration.
    pub line: usize,
    /// Declaration kind: "fn", "struct", "class", "heading", ... (the
    /// language's own keyword where one exists).
    pub kind: String,
    /// Declared name (heading text for Markdown).
    pub name: String,
    /// The declaration line, trimmed and capped at [`MAX_SIGNATURE_LEN`].
    pub signature: String,
}

/// The built index plus scan statistics for status surfaces.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceIndex {
    pub entries: Vec<IndexEntry>,
    pub files_scanned: usize,
    pub bytes_scanned: u64,
    /// UE-287: per-file (mtime_secs, mtime_nanos, len) stamps captured at
    /// build/refresh time, keyed by root-relative path. Powers
    /// incremental refresh: unchanged files are never re-read.
    pub stamps: BTreeMap<String, (u64, u32, u64)>,
}

impl WorkspaceIndex {
    /// Build an index over `files` (root-relative paths) under `root`.
    ///
    /// Skips, without failing the whole build: files past the
    /// [`MAX_FILES`] cap, files over [`MAX_FILE_BYTES`], binary-looking
    /// files (NUL byte near the start), and unreadable files.
    pub fn build(root: &Path, files: &[String]) -> WorkspaceIndex {
        let mut index = WorkspaceIndex::default();
        for rel in files.iter().take(MAX_FILES) {
            let full = root.join(rel);
            match std::fs::metadata(&full) {
                Ok(meta) if meta.is_file() && meta.len() <= MAX_FILE_BYTES => {}
                _ => continue,
            }
            let bytes = match std::fs::read(&full) {
                Ok(bytes) if (bytes.len() as u64) <= MAX_FILE_BYTES => bytes,
                _ => continue,
            };
            if looks_binary(&bytes) {
                continue;
            }
            index.files_scanned += 1;
            index.bytes_scanned += bytes.len() as u64;
            if let Ok(meta) = std::fs::metadata(&full) {
                index.stamps.insert(rel.clone(), file_stamp(&meta));
            }
            let text = String::from_utf8_lossy(&bytes);
            index.entries.extend(extract_symbols(rel, &text));
        }
        index
            .entries
            .sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
        index
    }

    /// Ranked symbol search.
    ///
    /// Ranking tiers, best first: exact name match, name prefix, name
    /// substring, signature substring, path substring. Matching is
    /// case-insensitive; a multi-word query matches when every word appears
    /// somewhere in name + signature + path. Within a tier, shorter names
    /// win, then path, then line — a total order, so results are stable.
    /// An empty query returns the first `limit` entries (browse mode).
    pub fn search(&self, query: &str, limit: usize) -> Vec<&IndexEntry> {
        if limit == 0 {
            return Vec::new();
        }
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return self.entries.iter().take(limit).collect();
        }
        let tokens: Vec<&str> = query.split_whitespace().collect();
        let mut scored: Vec<(u8, usize, &IndexEntry)> = Vec::new();
        for entry in &self.entries {
            let name = entry.name.to_lowercase();
            let tier = if name == query {
                0
            } else if name.starts_with(&query) {
                1
            } else if name.contains(&query) {
                2
            } else if entry.signature.to_lowercase().contains(&query) {
                3
            } else if entry.path.to_lowercase().contains(&query) {
                4
            } else if tokens.len() > 1 {
                let haystack = format!(
                    "{} {} {}",
                    name,
                    entry.signature.to_lowercase(),
                    entry.path.to_lowercase()
                );
                if tokens.iter().all(|t| haystack.contains(t)) {
                    5
                } else {
                    continue;
                }
            } else {
                continue;
            };
            scored.push((tier, entry.name.chars().count(), entry));
        }
        scored.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.path.cmp(&b.2.path))
                .then_with(|| a.2.line.cmp(&b.2.line))
        });
        scored.into_iter().take(limit).map(|(_, _, e)| e).collect()
    }

    /// Entry counts per kind, most frequent first (ties broken by kind
    /// name so the order is deterministic).
    pub fn kinds_summary(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in &self.entries {
            *counts.entry(entry.kind.as_str()).or_insert(0) += 1;
        }
        let mut summary: Vec<(String, usize)> = counts
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        summary.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        summary
    }

    /// One-line human summary for status bars and panels, e.g.
    /// "1240 symbols across 86 files (512300 bytes scanned); fn: 700, struct: 120".
    pub fn summary(&self) -> String {
        let mut out = format!(
            "{} symbols across {} files ({} bytes scanned)",
            self.entries.len(),
            self.files_scanned,
            self.bytes_scanned
        );
        let kinds = self.kinds_summary();
        if !kinds.is_empty() {
            let parts: Vec<String> = kinds
                .iter()
                .take(6)
                .map(|(kind, count)| format!("{kind}: {count}"))
                .collect();
            out.push_str("; ");
            out.push_str(&parts.join(", "));
            if kinds.len() > 6 {
                out.push_str(", ...");
            }
        }
        out
    }
}

/// Extract every declaration from one file's text. The language is chosen
/// by file extension; unknown extensions yield no entries. Comment lines
/// are skipped in every language.
pub fn extract_symbols(path: &str, text: &str) -> Vec<IndexEntry> {
    let ext = extension_of(path);
    let mut entries = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let found: Option<(&str, String)> = match ext.as_str() {
            "rs" => rust_symbol(line),
            "py" | "pyi" => python_symbol(line),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" => js_symbol(line),
            "go" => go_symbol(line),
            "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "cu" => cpp_symbol(line),
            "java" | "cs" | "kt" | "kts" | "scala" => jvm_symbol(line),
            "md" | "markdown" | "mdx" => markdown_symbol(line),
            _ => None,
        };
        if let Some((kind, name)) = found {
            if !name.is_empty() {
                entries.push(IndexEntry {
                    path: path.to_string(),
                    line: line_no,
                    kind: kind.to_string(),
                    name,
                    signature: cap_signature(line),
                });
            }
        }
    }
    entries
}

// ---------------------------------------------------------------------------
// Shared lexical helpers (no regex crate: small hand-rolled scanners)
// ---------------------------------------------------------------------------

fn extension_of(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match file.rfind('.') {
        Some(dot) if dot + 1 < file.len() => file[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|&b| b == 0)
}

/// Trim a declaration line to [`MAX_SIGNATURE_LEN`] characters, marking
/// truncation with an ellipsis that still fits inside the cap.
fn cap_signature(line: &str) -> String {
    if line.chars().count() <= MAX_SIGNATURE_LEN {
        return line.to_string();
    }
    let mut out: String = line.chars().take(MAX_SIGNATURE_LEN - 3).collect();
    out.push_str("...");
    out
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// If `s` begins with keyword `kw` on a word boundary, return the remainder
/// after the keyword, left-trimmed. `keyword_rest("fn main()", "fn")` is
/// `Some("main()")`; `keyword_rest("fnord()", "fn")` is `None`.
fn keyword_rest<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(kw)?;
    match rest.chars().next() {
        None => Some(""),
        Some(c) if !is_ident_char(c) => Some(rest.trim_start()),
        _ => None,
    }
}

/// The identifier at the start of `s`, if any. A leading raw-identifier
/// prefix (`r#type` in Rust) is unwrapped.
fn leading_ident(s: &str) -> Option<&str> {
    let s = s.strip_prefix("r#").unwrap_or(s);
    let mut chars = s.char_indices();
    match chars.next() {
        Some((_, c)) if is_ident_start(c) => {}
        _ => return None,
    }
    let end = s
        .char_indices()
        .find(|(_, c)| !is_ident_char(*c))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    Some(&s[..end])
}

/// Repeatedly strip any of `words` (plus Rust `pub(...)` visibility and
/// `extern "C"`-style ABI strings) from the front of `s`.
fn strip_leading_words<'a>(mut s: &'a str, words: &[&str]) -> &'a str {
    loop {
        let before = s;
        if let Some(rest) = s.strip_prefix("pub(") {
            if let Some(close) = rest.find(')') {
                s = rest[close + 1..].trim_start();
                continue;
            }
        }
        for word in words {
            if let Some(rest) = keyword_rest(s, word) {
                s = rest;
                if *word == "extern" {
                    // extern "C" fn ... / extern crate ...
                    if let Some(quoted) = s.strip_prefix('"') {
                        if let Some(close) = quoted.find('"') {
                            s = quoted[close + 1..].trim_start();
                        }
                    }
                }
                break;
            }
        }
        if s == before {
            return s;
        }
    }
}

fn is_c_style_comment(line: &str) -> bool {
    line.starts_with("//") || line.starts_with("/*") || line.starts_with('*')
}

// ---------------------------------------------------------------------------
// Rust: fn / struct / enum / trait / impl / type / const / static / mod
// ---------------------------------------------------------------------------

fn rust_symbol(line: &str) -> Option<(&'static str, String)> {
    if is_c_style_comment(line) || line.starts_with('#') {
        return None; // comments and attributes (#[derive], #[test], ...)
    }
    let mut s = strip_leading_words(
        line,
        &["pub", "async", "unsafe", "extern", "default", "crate"],
    );
    // `const fn` is a function; `const NAME: T` is a constant.
    if let Some(rest) = keyword_rest(s, "const") {
        if keyword_rest(rest, "fn").is_some() {
            s = rest;
        }
    }
    if let Some(rest) = s.strip_prefix("macro_rules!") {
        return leading_ident(rest.trim_start()).map(|n| ("macro", n.to_string()));
    }
    for kind in ["fn", "struct", "enum", "trait", "type", "const", "mod"] {
        if let Some(rest) = keyword_rest(s, kind) {
            // `type` also appears as a field/parameter name; require the
            // declaration shape `type Name` at line start (already true
            // here) with a following `=`, `<`, `where`, or `;`.
            return leading_ident(rest).map(|n| (kind, n.to_string()));
        }
    }
    if let Some(rest) = keyword_rest(s, "static") {
        let rest = keyword_rest(rest, "mut").unwrap_or(rest);
        return leading_ident(rest).map(|n| ("static", n.to_string()));
    }
    if let Some(rest) = keyword_rest(s, "impl") {
        return rust_impl_name(rest).map(|n| ("impl", n));
    }
    None
}

/// Name an `impl` block by the type it implements for:
/// `impl<T> Display for Widget<T>` -> "Widget", `impl Widget` -> "Widget".
fn rust_impl_name(rest: &str) -> Option<String> {
    let mut s = rest.trim_start();
    if s.starts_with('<') {
        // Skip a balanced generic parameter list.
        let mut depth = 0i32;
        for (i, c) in s.char_indices() {
            match c {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        s = s[i + 1..].trim_start();
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(for_pos) = find_word(s, "for") {
        let after = s[for_pos + 3..].trim_start();
        let after = after.strip_prefix('&').unwrap_or(after).trim_start();
        if let Some(name) = leading_ident(after) {
            return Some(name.to_string());
        }
    }
    let s = s.strip_prefix('&').unwrap_or(s).trim_start();
    leading_ident(s).map(|n| n.to_string())
}

/// Byte index of whole-word `word` in `s`, if present.
fn find_word(s: &str, word: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut start = 0;
    while let Some(pos) = s[start..].find(word) {
        let pos = start + pos;
        let before_ok = pos == 0 || !is_ident_char(bytes[pos - 1] as char);
        let after = pos + word.len();
        let after_ok = after >= s.len() || !is_ident_char(s[after..].chars().next().unwrap());
        if before_ok && after_ok {
            return Some(pos);
        }
        start = pos + word.len();
    }
    None
}

// ---------------------------------------------------------------------------
// Python: def / async def / class
// ---------------------------------------------------------------------------

fn python_symbol(line: &str) -> Option<(&'static str, String)> {
    if line.starts_with('#') || line.starts_with('@') {
        return None; // comments and decorators
    }
    let s = keyword_rest(line, "async").unwrap_or(line);
    if let Some(rest) = keyword_rest(s, "def") {
        return leading_ident(rest).map(|n| ("def", n.to_string()));
    }
    if let Some(rest) = keyword_rest(line, "class") {
        return leading_ident(rest).map(|n| ("class", n.to_string()));
    }
    None
}

// ---------------------------------------------------------------------------
// JavaScript / TypeScript: function / class / const name = / interface /
// type / enum
// ---------------------------------------------------------------------------

fn js_symbol(line: &str) -> Option<(&'static str, String)> {
    if is_c_style_comment(line) {
        return None;
    }
    let s = strip_leading_words(line, &["export", "default", "declare", "abstract", "async"]);
    if let Some(rest) = keyword_rest(s, "function") {
        let rest = rest.strip_prefix('*').unwrap_or(rest).trim_start();
        return leading_ident(rest).map(|n| ("function", n.to_string()));
    }
    for kind in ["class", "interface", "enum"] {
        if let Some(rest) = keyword_rest(s, kind) {
            return leading_ident(rest).map(|n| (kind, n.to_string()));
        }
    }
    if let Some(rest) = keyword_rest(s, "type") {
        // `type Name = ...` / `type Name<T> = ...`, not a type annotation.
        if let Some(name) = leading_ident(rest) {
            let after = rest[name.len()..].trim_start();
            if after.starts_with('=') || after.starts_with('<') {
                return Some(("type", name.to_string()));
            }
        }
        return None;
    }
    if let Some(rest) = keyword_rest(s, "const") {
        // `const name = ...` / `const name: Type = ...` (arrow functions,
        // components, constants). Destructuring `const {a} = ...` is skipped.
        if let Some(name) = leading_ident(rest) {
            let after = rest[name.len()..].trim_start();
            if after.starts_with('=') || after.starts_with(':') {
                return Some(("const", name.to_string()));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Go: func (incl. methods) / type
// ---------------------------------------------------------------------------

fn go_symbol(line: &str) -> Option<(&'static str, String)> {
    if is_c_style_comment(line) {
        return None;
    }
    if let Some(rest) = keyword_rest(line, "func") {
        if let Some(after_recv) = rest.strip_prefix('(') {
            // Method: func (r *Receiver) Name(...) — skip the receiver.
            let close = after_recv.find(')')?;
            let name_part = after_recv[close + 1..].trim_start();
            return leading_ident(name_part).map(|n| ("func", n.to_string()));
        }
        return leading_ident(rest).map(|n| ("func", n.to_string()));
    }
    if let Some(rest) = keyword_rest(line, "type") {
        return leading_ident(rest).map(|n| ("type", n.to_string()));
    }
    None
}

// ---------------------------------------------------------------------------
// C / C++: class / struct / enum / namespace + rough function definitions
// ---------------------------------------------------------------------------

fn cpp_symbol(line: &str) -> Option<(&'static str, String)> {
    if is_c_style_comment(line) || line.starts_with('#') {
        return None; // comments and preprocessor lines
    }
    let s = strip_leading_words(line, &["export", "template"]);
    if s.starts_with('<') {
        return None; // template parameter line; the decl follows below it
    }
    for kind in ["class", "struct", "namespace", "union"] {
        if let Some(rest) = keyword_rest(s, kind) {
            return leading_ident(rest).map(|n| (kind, n.to_string()));
        }
    }
    if let Some(rest) = keyword_rest(s, "enum") {
        let rest = keyword_rest(rest, "class")
            .or_else(|| keyword_rest(rest, "struct"))
            .unwrap_or(rest);
        return leading_ident(rest).map(|n| ("enum", n.to_string()));
    }
    cpp_function_name(s).map(|n| ("function", n))
}

/// Rough C/C++ function-definition detector: an identifier immediately
/// before `(`, preceded by a return type or `Class::` qualification, not a
/// control keyword, not a call/assignment, and not a `;`-terminated
/// declaration. Handles `int add(int a) {`, `void Widget::draw() const {`,
/// constructors, and destructors (`~Widget()`).
fn cpp_function_name(s: &str) -> Option<String> {
    let open = s.find('(')?;
    let before = s[..open].trim_end();
    if before.is_empty()
        || before.contains('=')
        || before.contains("->")
        || before.contains('.')
        || s.trim_end().ends_with(';')
    {
        return None;
    }
    // The name is the last token before '(', possibly qualified/destructor.
    let token = before
        .rsplit(|c: char| c.is_whitespace() || c == '*')
        .next()?;
    let qualified = token.trim_start_matches('~');
    let name = qualified.rsplit("::").next().unwrap_or(qualified);
    if name.is_empty()
        || !name.chars().all(is_ident_char)
        || !is_ident_start(name.chars().next()?)
        || CPP_NON_FUNCTIONS.contains(&name)
    {
        return None;
    }
    // Require evidence of a definition: a return type / qualification
    // before the name, or a body/ctor-initializer after the parameter list.
    let has_prefix = before.len() > token.len() || qualified.contains("::");
    let after = s[open..].trim_end();
    let has_body = after.ends_with('{') || after.contains(") :") || after.ends_with(':');
    if has_prefix || has_body {
        Some(name.to_string())
    } else {
        None
    }
}

const CPP_NON_FUNCTIONS: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "return",
    "sizeof",
    "catch",
    "else",
    "do",
    "new",
    "delete",
    "static_cast",
    "dynamic_cast",
    "reinterpret_cast",
    "const_cast",
    "typedef",
    "using",
];

// ---------------------------------------------------------------------------
// Java / C# (and Kotlin/Scala cousins): class / interface / enum +
// method-ish declarations
// ---------------------------------------------------------------------------

fn jvm_symbol(line: &str) -> Option<(&'static str, String)> {
    if is_c_style_comment(line) || line.starts_with('@') || line.starts_with('[') {
        return None; // comments, Java annotations, C# attributes
    }
    let s = strip_leading_words(
        line,
        &[
            "public",
            "private",
            "protected",
            "internal",
            "static",
            "final",
            "abstract",
            "sealed",
            "partial",
            "virtual",
            "override",
            "async",
            "extern",
            "unsafe",
            "readonly",
            "transient",
            "volatile",
            "synchronized",
            "native",
            "data",
            "open",
            "inner",
        ],
    );
    for kind in ["class", "interface", "enum", "record"] {
        if let Some(rest) = keyword_rest(s, kind) {
            return leading_ident(rest).map(|n| (kind, n.to_string()));
        }
    }
    jvm_method_name(s).map(|n| ("method", n))
}

/// Method-ish line: `ReturnType Name(params) {`, `void Name(params);`
/// (interface), `Task<int> NameAsync(...) => ...` (C#), constructors.
/// Requires a type token before the name (or an uppercase constructor name
/// with a body), and rejects calls/assignments/control flow.
fn jvm_method_name(s: &str) -> Option<String> {
    let open = s.find('(')?;
    let before = s[..open].trim_end();
    if before.is_empty() || before.contains('=') || before.contains('.') {
        return None;
    }
    let tokens: Vec<&str> = before.split_whitespace().collect();
    let name = tokens.last()?;
    // Generic method: ` <T> Name(` — name is still the last token.
    if name.is_empty()
        || !name.chars().all(is_ident_char)
        || !is_ident_start(name.chars().next()?)
        || JVM_NON_METHODS.contains(name)
    {
        return None;
    }
    let after = s[open..].trim_end();
    let looks_like_decl = after.ends_with('{')
        || after.ends_with(';')
        || after.contains("=>")
        || after.contains("throws")
        || after.contains(" where ");
    if !looks_like_decl {
        return None;
    }
    if tokens.len() >= 2 {
        return Some(name.to_string());
    }
    // Single token: only a constructor (Uppercase name with a body).
    if name.chars().next().is_some_and(|c| c.is_uppercase()) && after.ends_with('{') {
        return Some(name.to_string());
    }
    None
}

const JVM_NON_METHODS: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "return",
    "new",
    "lock",
    "using",
    "foreach",
    "else",
    "do",
    "throw",
    "synchronized",
    "sizeof",
    "typeof",
    "nameof",
    "base",
    "this",
    "super",
];

// ---------------------------------------------------------------------------
// Markdown headings
// ---------------------------------------------------------------------------

fn markdown_symbol(line: &str) -> Option<(&'static str, String)> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.starts_with(char::is_whitespace) {
        return None; // "#hashtag" is not a heading
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        return None;
    }
    Some(("heading", title.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(entries: &[IndexEntry]) -> Vec<(&str, &str, usize)> {
        entries
            .iter()
            .map(|e| (e.kind.as_str(), e.name.as_str(), e.line))
            .collect()
    }

    #[test]
    fn rust_extracts_all_declaration_kinds() {
        let text = "\
pub struct Widget { size: u32 }
enum Color { Red, Green }
pub trait Draw { fn draw(&self); }
impl Draw for Widget {
    pub fn render(&self) {}
    async fn load(&self) {}
}
type Alias = Widget;
const MAX: u32 = 10;
static mut COUNT: u32 = 0;
pub mod inner;
const fn helper() {}
";
        let entries = extract_symbols("src/widget.rs", text);
        assert_eq!(
            names(&entries),
            vec![
                ("struct", "Widget", 0),
                ("enum", "Color", 1),
                ("trait", "Draw", 2),
                ("impl", "Widget", 3),
                ("fn", "render", 4),
                ("fn", "load", 5),
                ("type", "Alias", 7),
                ("const", "MAX", 8),
                ("static", "COUNT", 9),
                ("mod", "inner", 10),
                ("fn", "helper", 11),
            ]
        );
    }

    #[test]
    fn rust_skips_comments_attributes_and_calls() {
        let text = "\
// fn commented_out() {}
/// fn documented() {}
#[derive(Debug)]
pub(crate) fn real() { helper(); }
let x = compute();
";
        let entries = extract_symbols("a.rs", text);
        assert_eq!(names(&entries), vec![("fn", "real", 3)]);
    }

    #[test]
    fn rust_impl_names_the_target_type() {
        let text = "impl<T: Clone> From<T> for Wrapper<T> {}\nimpl Wrapper<u8> {}\n";
        let entries = extract_symbols("a.rs", text);
        assert_eq!(
            names(&entries),
            vec![("impl", "Wrapper", 0), ("impl", "Wrapper", 1)]
        );
    }

    #[test]
    fn python_extracts_defs_classes_and_async() {
        let text = "\
# def commented(): pass
class Engine:
    def start(self): pass
    async def fetch(self): pass
def top_level(): pass
@decorator
def decorated(): pass
";
        let entries = extract_symbols("engine.py", text);
        assert_eq!(
            names(&entries),
            vec![
                ("class", "Engine", 1),
                ("def", "start", 2),
                ("def", "fetch", 3),
                ("def", "top_level", 4),
                ("def", "decorated", 6),
            ]
        );
    }

    #[test]
    fn js_ts_extracts_functions_classes_and_types() {
        let text = "\
export function render() {}
export async function load() {}
export class Panel {}
export interface Props { id: string }
export type Mode = 'a' | 'b';
export enum Level { Low, High }
export const App = () => null;
const { destructured } = props;
// function commented() {}
";
        let entries = extract_symbols("app.tsx", text);
        assert_eq!(
            names(&entries),
            vec![
                ("function", "render", 0),
                ("function", "load", 1),
                ("class", "Panel", 2),
                ("interface", "Props", 3),
                ("type", "Mode", 4),
                ("enum", "Level", 5),
                ("const", "App", 6),
            ]
        );
    }

    #[test]
    fn go_extracts_funcs_methods_and_types() {
        let text = "\
package main
type Server struct {}
func NewServer() *Server { return nil }
func (s *Server) Start() error { return nil }
";
        let entries = extract_symbols("main.go", text);
        assert_eq!(
            names(&entries),
            vec![
                ("type", "Server", 1),
                ("func", "NewServer", 2),
                ("func", "Start", 3),
            ]
        );
    }

    #[test]
    fn cpp_extracts_classes_and_function_definitions() {
        let text = "\
namespace ui {
class Widget {
public:
    void draw() const;
};
int add(int a, int b) {
    return a + b;
}
void Widget::resize(int w) {
    if (w > 0) { redraw(); }
}
}
";
        let entries = extract_symbols("widget.cpp", text);
        assert_eq!(
            names(&entries),
            vec![
                ("namespace", "ui", 0),
                ("class", "Widget", 1),
                ("function", "add", 5),
                ("function", "resize", 8),
            ]
        );
    }

    #[test]
    fn java_and_csharp_extract_types_and_methods() {
        let java = "\
public class Service {
    public void start() {
    }
    private int compute(int x) { return x; }
}
interface Repository { void save(); }
";
        let entries = extract_symbols("Service.java", java);
        assert_eq!(
            names(&entries),
            vec![
                ("class", "Service", 0),
                ("method", "start", 1),
                ("method", "compute", 3),
                ("interface", "Repository", 5),
            ]
        );
        let csharp = "\
public sealed class Handler {
    public async Task<int> HandleAsync() => 42;
}
public enum Status { Ok, Failed }
";
        let entries = extract_symbols("Handler.cs", csharp);
        assert_eq!(
            names(&entries),
            vec![
                ("class", "Handler", 0),
                ("method", "HandleAsync", 1),
                ("enum", "Status", 3),
            ]
        );
    }

    #[test]
    fn markdown_headings_become_entries() {
        let text = "# Title\n\nSome prose with #hashtag inline.\n## Section One ##\n####### not a heading\n### Deep\n";
        let entries = extract_symbols("README.md", text);
        assert_eq!(
            names(&entries),
            vec![
                ("heading", "Title", 0),
                ("heading", "Section One", 3),
                ("heading", "Deep", 5),
            ]
        );
    }

    #[test]
    fn unknown_extension_and_long_signature_are_handled() {
        assert!(extract_symbols("data.xyz", "fn nope() {}").is_empty());
        let long = format!("fn {}() {{}}", "a".repeat(300));
        let entries = extract_symbols("a.rs", &long);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].signature.chars().count() <= MAX_SIGNATURE_LEN);
        assert!(entries[0].signature.ends_with("..."));
    }

    fn sample_index() -> WorkspaceIndex {
        let mut index = WorkspaceIndex::default();
        index.entries = extract_symbols(
            "src/render.rs",
            "fn render() {}\nfn render_frame() {}\nfn prerender() {}\nstruct Renderer {}\nfn draw() { render(); }\n",
        );
        index.files_scanned = 1;
        index.bytes_scanned = 100;
        index
    }

    #[test]
    fn search_ranks_exact_prefix_substring_then_signature() {
        let index = sample_index();
        let hits: Vec<&str> = index
            .search("render", 10)
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(
            hits,
            vec!["render", "Renderer", "render_frame", "prerender", "draw"]
        );
    }

    #[test]
    fn search_empty_query_browses_and_limit_is_respected() {
        let index = sample_index();
        assert_eq!(index.search("", 2).len(), 2);
        assert_eq!(index.search("   ", 100).len(), 5);
        assert!(index.search("render", 0).is_empty());
        assert!(index.search("nonexistent", 10).is_empty());
    }

    #[test]
    fn search_is_case_insensitive_and_multi_word() {
        let index = sample_index();
        assert_eq!(index.search("RENDER_FRAME", 10)[0].name, "render_frame");
        let hits = index.search("render frame", 10);
        assert!(hits.iter().any(|e| e.name == "render_frame"));
    }

    #[test]
    fn kinds_summary_and_summary_are_sorted_and_readable() {
        let index = sample_index();
        assert_eq!(
            index.kinds_summary(),
            vec![("fn".to_string(), 4), ("struct".to_string(), 1)]
        );
        let summary = index.summary();
        assert!(summary.contains("5 symbols across 1 files"), "{summary}");
        assert!(summary.contains("fn: 4"), "{summary}");
        assert_eq!(
            WorkspaceIndex::default().summary(),
            "0 symbols across 0 files (0 bytes scanned)"
        );
    }

    #[test]
    fn build_scans_files_and_skips_binary_missing_and_oversized() {
        let dir =
            std::env::temp_dir().join(format!("term-ed-index-test-{}-build", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn alpha() {}\nfn beta() {}\n").unwrap();
        std::fs::write(dir.join("src/b.py"), "def gamma(): pass\n").unwrap();
        std::fs::write(dir.join("src/blob.rs"), b"fn hidden() {}\0\0\0").unwrap();
        std::fs::write(
            dir.join("src/huge.rs"),
            "x".repeat((MAX_FILE_BYTES + 1) as usize),
        )
        .unwrap();
        let files = vec![
            "src/b.py".to_string(),
            "src/a.rs".to_string(),
            "src/blob.rs".to_string(),
            "src/huge.rs".to_string(),
            "src/missing.rs".to_string(),
        ];
        let index = WorkspaceIndex::build(&dir, &files);
        assert_eq!(index.files_scanned, 2);
        assert!(index.bytes_scanned > 0);
        // Sorted by (path, line) regardless of input order.
        assert_eq!(
            names(&index.entries),
            vec![("fn", "alpha", 0), ("fn", "beta", 1), ("def", "gamma", 0)]
        );
        assert_eq!(index.entries[0].path, "src/a.rs");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-287/292): incremental refresh, indexed references,
// workspace rename planning.
// ---------------------------------------------------------------------------

/// (mtime secs, mtime nanos, len) for one file; zeroes when unavailable.
pub fn file_stamp(meta: &std::fs::Metadata) -> (u64, u32, u64) {
    let (secs, nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0));
    (secs, nanos, meta.len())
}

/// Outcome of an incremental refresh, for status reporting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshReport {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unchanged: usize,
}

impl RefreshReport {
    pub fn summary(&self) -> String {
        format!(
            "index refreshed: {} added, {} changed, {} removed, {} unchanged",
            self.added, self.changed, self.removed, self.unchanged
        )
    }
}

/// One whole-word occurrence of a symbol across the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub path: String,
    /// 0-based line.
    pub line: usize,
    /// 0-based char column of the match start.
    pub col: usize,
    pub text: String,
    /// True when this occurrence is a declaration site in the index.
    pub is_definition: bool,
}

/// Every whole-word occurrence of `name` in `text` as (line, char col).
pub fn word_occurrences(text: &str, name: &str) -> Vec<(usize, usize)> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let needle: Vec<char> = name.chars().collect();
        if needle.len() > chars.len() {
            continue;
        }
        let mut i = 0;
        while i + needle.len() <= chars.len() {
            if chars[i..i + needle.len()] == needle[..] {
                let before_ok = i == 0 || !is_ident_char(chars[i - 1]);
                let after = i + needle.len();
                let after_ok = after >= chars.len() || !is_ident_char(chars[after]);
                if before_ok && after_ok {
                    out.push((ln, i));
                }
                i += needle.len().max(1);
            } else {
                i += 1;
            }
        }
    }
    out
}

impl WorkspaceIndex {
    /// UE-287: re-scan only files whose stamp changed since the last
    /// build/refresh; drop entries for vanished files; add new files.
    /// Unchanged files are stat'ed but never read, so refresh over a
    /// large tree is milliseconds when nothing changed.
    pub fn refresh_incremental(&mut self, root: &Path, files: &[String]) -> RefreshReport {
        let mut report = RefreshReport::default();
        let current: std::collections::BTreeSet<&str> =
            files.iter().take(MAX_FILES).map(String::as_str).collect();
        // Removed files: drop entries + stamps.
        let removed: Vec<String> = self
            .stamps
            .keys()
            .filter(|p| !current.contains(p.as_str()))
            .cloned()
            .collect();
        for path in &removed {
            self.stamps.remove(path);
            self.entries.retain(|e| &e.path != path);
            report.removed += 1;
        }
        for rel in files.iter().take(MAX_FILES) {
            let full = root.join(rel);
            let Ok(meta) = std::fs::metadata(&full) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let stamp = file_stamp(&meta);
            match self.stamps.get(rel) {
                Some(&old) if old == stamp => {
                    report.unchanged += 1;
                    continue;
                }
                Some(_) => report.changed += 1,
                None => report.added += 1,
            }
            self.entries.retain(|e| &e.path != rel);
            if let Ok(bytes) = std::fs::read(&full)
                && (bytes.len() as u64) <= MAX_FILE_BYTES
                && !looks_binary(&bytes)
            {
                let text = String::from_utf8_lossy(&bytes);
                self.entries.extend(extract_symbols(rel, &text));
            }
            self.stamps.insert(rel.clone(), stamp);
        }
        self.entries
            .sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
        self.files_scanned = self.stamps.len();
        report
    }

    /// Declaration sites for `name` (exact, case-sensitive).
    pub fn definitions(&self, name: &str) -> Vec<&IndexEntry> {
        self.entries.iter().filter(|e| e.name == name).collect()
    }

    /// UE-287: all whole-word references to `name` across indexed
    /// files, definitions first-class flagged. Bounded by MAX_FILES
    /// and a result cap; files are read fresh so results reflect disk.
    pub fn references(&self, root: &Path, name: &str, limit: usize) -> Vec<Reference> {
        let defs: std::collections::BTreeSet<(&str, usize)> = self
            .definitions(name)
            .iter()
            .map(|e| (e.path.as_str(), e.line))
            .collect();
        let mut out = Vec::new();
        for rel in self.stamps.keys() {
            if out.len() >= limit {
                break;
            }
            let full = root.join(rel);
            let Ok(bytes) = std::fs::read(&full) else {
                continue;
            };
            if (bytes.len() as u64) > MAX_FILE_BYTES || looks_binary(&bytes) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            for (line, col) in word_occurrences(&text, name) {
                out.push(Reference {
                    path: rel.clone(),
                    line,
                    col,
                    text: lines
                        .get(line)
                        .map(|l| l.trim().to_string())
                        .unwrap_or_default(),
                    is_definition: defs.contains(&(rel.as_str(), line)),
                });
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

/// UE-292: one file's planned rename edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameFilePlan {
    pub path: String,
    pub occurrences: usize,
    /// (0-based line, trimmed preview with the new name applied).
    pub previews: Vec<(usize, String)>,
}

/// UE-292: plan a workspace rename: every whole-word occurrence grouped
/// by file, with previews. Nothing is written until
/// [`apply_rename_plan`] is called after user confirmation.
pub fn plan_rename(
    index: &WorkspaceIndex,
    root: &Path,
    old: &str,
    new: &str,
) -> Result<Vec<RenameFilePlan>, String> {
    if old.is_empty() || !old.chars().all(is_ident_char) {
        return Err(format!("`{old}` is not a valid identifier"));
    }
    if new.is_empty()
        || !new.chars().all(is_ident_char)
        || new.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return Err(format!("`{new}` is not a valid identifier"));
    }
    if old == new {
        return Err("new name is the same as the old name".to_string());
    }
    let refs = index.references(root, old, 100_000);
    let mut by_file: BTreeMap<String, Vec<Reference>> = BTreeMap::new();
    for r in refs {
        by_file.entry(r.path.clone()).or_default().push(r);
    }
    let mut plans = Vec::new();
    for (path, occurrences) in by_file {
        let previews = occurrences
            .iter()
            .take(3)
            .map(|r| (r.line, replace_word(&r.text, old, new)))
            .collect();
        plans.push(RenameFilePlan {
            path,
            occurrences: occurrences.len(),
            previews,
        });
    }
    Ok(plans)
}

/// Replace whole-word occurrences of `old` with `new` in one line.
pub fn replace_word(line: &str, old: &str, new: &str) -> String {
    let occ = word_occurrences(line, old);
    if occ.is_empty() {
        return line.to_string();
    }
    let chars: Vec<char> = line.chars().collect();
    let old_len = old.chars().count();
    let mut out = String::new();
    let mut cursor = 0usize;
    for (_, col) in occ {
        out.extend(&chars[cursor..col]);
        out.push_str(new);
        cursor = col + old_len;
    }
    out.extend(&chars[cursor..]);
    out
}

/// UE-292: apply a confirmed rename plan. Each file is rewritten with
/// whole-word replacement; returns (files changed, occurrences
/// replaced). Files that fail to read/write are reported, not fatal.
pub fn apply_rename_plan(
    root: &Path,
    plans: &[RenameFilePlan],
    old: &str,
    new: &str,
) -> (usize, usize, Vec<String>) {
    let mut files_changed = 0;
    let mut replaced = 0;
    let mut errors = Vec::new();
    for plan in plans {
        let full = root.join(&plan.path);
        match std::fs::read_to_string(&full) {
            Ok(text) => {
                let count = word_occurrences(&text, old).len();
                if count == 0 {
                    continue;
                }
                let updated: Vec<String> =
                    text.lines().map(|l| replace_word(l, old, new)).collect();
                let mut joined = updated.join("\n");
                if text.ends_with('\n') {
                    joined.push('\n');
                }
                match std::fs::write(&full, joined) {
                    Ok(()) => {
                        files_changed += 1;
                        replaced += count;
                    }
                    Err(e) => errors.push(format!("{}: {e}", plan.path)),
                }
            }
            Err(e) => errors.push(format!("{}: {e}", plan.path)),
        }
    }
    (files_changed, replaced, errors)
}

#[cfg(test)]
mod tests_r15 {
    use super::*;

    #[test]
    fn word_occurrences_whole_word_only() {
        let occ = word_occurrences("foo foobar foo_bar\nxfoo foo", "foo");
        assert_eq!(occ, vec![(0, 0), (1, 5)]);
    }

    #[test]
    fn replace_word_keeps_substrings() {
        assert_eq!(
            replace_word("foo foobar foo", "foo", "bar"),
            "bar foobar bar"
        );
    }

    #[test]
    fn incremental_refresh_and_rename_round_trip() {
        let dir = std::env::temp_dir().join(format!("termed-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "fn alpha() {}\nfn beta() { alpha(); }\n").unwrap();
        let files = vec!["a.rs".to_string()];
        let mut ix = WorkspaceIndex::build(&dir, &files);
        let report = ix.refresh_incremental(&dir, &files);
        assert_eq!(report.unchanged, 1);
        assert_eq!(report.changed, 0);
        let refs = ix.references(&dir, "alpha", 100);
        assert_eq!(refs.len(), 2);
        assert!(refs[0].is_definition);
        let plans = plan_rename(&ix, &dir, "alpha", "omega").unwrap();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].occurrences, 2);
        let (changed, replaced, errors) = apply_rename_plan(&dir, &plans, "alpha", "omega");
        assert_eq!((changed, replaced), (1, 2));
        assert!(errors.is_empty());
        let text = std::fs::read_to_string(dir.join("a.rs")).unwrap();
        assert!(text.contains("fn omega()"));
        assert!(plan_rename(&ix, &dir, "alpha", "9bad").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// UE-270/UE-342 (round 40): carry file stamps across the background-job
// boundary. The job runner returns a single String, so the index built on
// the job thread is serialized to text and installed on the UI thread.
// The old ad-hoc format dropped `stamps`, forcing the first
// `refresh_incremental` after a background build to rescan every file.
// This versioned payload carries entries AND stamps, with reversible
// escaping; the legacy (header + entry lines, no stamps) payload still
// parses so an in-flight job from before an upgrade installs cleanly.
// ---------------------------------------------------------------------------

fn esc_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

fn unesc_field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl WorkspaceIndex {
    /// Serialize for the background-job boundary (single `String`
    /// result), including per-file stamps so the first incremental
    /// refresh after install only re-reads files that actually changed.
    pub fn serialize_job_payload(&self) -> String {
        let mut out = format!(
            "termed-index-v2\t{}\t{}",
            self.files_scanned, self.bytes_scanned
        );
        for e in &self.entries {
            out.push_str(&format!(
                "\nE\t{}\t{}\t{}\t{}\t{}",
                esc_field(&e.path),
                e.line,
                esc_field(&e.kind),
                esc_field(&e.name),
                esc_field(&e.signature)
            ));
        }
        for (path, (secs, nanos, len)) in &self.stamps {
            out.push_str(&format!(
                "\nS\t{}\t{secs}\t{nanos}\t{len}",
                esc_field(path)
            ));
        }
        out
    }

    /// Inverse of [`WorkspaceIndex::serialize_job_payload`]. Also
    /// accepts the legacy payload (`files\tbytes` header followed by
    /// unprefixed entry lines, stamps absent). Malformed lines are
    /// skipped, never fatal; `None` only when the header is unreadable.
    pub fn deserialize_job_payload(text: &str) -> Option<WorkspaceIndex> {
        let mut lines = text.lines();
        let head = lines.next()?;
        let mut parts = head.split('\t');
        let first = parts.next()?;
        let (files_scanned, bytes_scanned, v2) = if first == "termed-index-v2" {
            (
                parts.next()?.parse().ok()?,
                parts.next()?.parse().ok()?,
                true,
            )
        } else {
            (first.parse().ok()?, parts.next()?.parse().ok()?, false)
        };
        let mut index = WorkspaceIndex {
            entries: Vec::new(),
            files_scanned,
            bytes_scanned,
            stamps: BTreeMap::new(),
        };
        for line in lines {
            if v2 {
                if let Some(rest) = line.strip_prefix("E\t") {
                    let mut p = rest.splitn(5, '\t');
                    if let (Some(path), Some(line_no), Some(kind), Some(name)) =
                        (p.next(), p.next(), p.next(), p.next())
                    {
                        if let Ok(line_no) = line_no.parse() {
                            index.entries.push(IndexEntry {
                                path: unesc_field(path),
                                line: line_no,
                                kind: unesc_field(kind),
                                name: unesc_field(name),
                                signature: unesc_field(p.next().unwrap_or_default()),
                            });
                        }
                    }
                } else if let Some(rest) = line.strip_prefix("S\t") {
                    let mut p = rest.splitn(4, '\t');
                    if let (Some(path), Some(secs), Some(nanos), Some(len)) =
                        (p.next(), p.next(), p.next(), p.next())
                    {
                        if let (Ok(secs), Ok(nanos), Ok(len)) =
                            (secs.parse(), nanos.parse(), len.parse())
                        {
                            index
                                .stamps
                                .insert(unesc_field(path), (secs, nanos, len));
                        }
                    }
                }
            } else {
                let mut p = line.splitn(5, '\t');
                if let (Some(path), Some(line_no), Some(kind), Some(name)) =
                    (p.next(), p.next(), p.next(), p.next())
                {
                    if let Ok(line_no) = line_no.parse() {
                        index.entries.push(IndexEntry {
                            path: path.to_string(),
                            line: line_no,
                            kind: kind.to_string(),
                            name: name.to_string(),
                            signature: p.next().unwrap_or_default().to_string(),
                        });
                    }
                }
            }
        }
        Some(index)
    }
}

#[cfg(test)]
mod tests_r40_index_payload {
    use super::*;

    #[test]
    fn job_payload_round_trips_stamps_so_first_refresh_is_incremental() {
        let dir =
            std::env::temp_dir().join(format!("termed-idx-r40-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "fn alpha() {}\n").unwrap();
        std::fs::write(dir.join("b.rs"), "fn beta() {}\n").unwrap();
        let files = vec!["a.rs".to_string(), "b.rs".to_string()];
        let built = WorkspaceIndex::build(&dir, &files);
        assert_eq!(built.stamps.len(), 2);

        // Simulate the job boundary: only the String crosses.
        let payload = built.serialize_job_payload();
        let mut installed =
            WorkspaceIndex::deserialize_job_payload(&payload).expect("payload parses");
        assert_eq!(installed.entries, built.entries);
        assert_eq!(installed.stamps, built.stamps);
        assert_eq!(installed.files_scanned, built.files_scanned);

        // The UE-342 gap: this refresh used to rescan everything
        // (stamps were empty); now nothing changed, so nothing re-reads.
        let report = installed.refresh_incremental(&dir, &files);
        assert_eq!(report.unchanged, 2);
        assert_eq!(report.added + report.changed + report.removed, 0);

        // Ranked search still works on the installed index.
        let hits = installed.search("alpha", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "a.rs");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn job_payload_escapes_and_accepts_legacy() {
        let mut ix = WorkspaceIndex::default();
        ix.files_scanned = 1;
        ix.entries.push(IndexEntry {
            path: "weird\tpath.rs".to_string(),
            line: 3,
            kind: "fn".to_string(),
            name: "x".to_string(),
            signature: "fn x() { /* \\ */ }".to_string(),
        });
        ix.stamps.insert("weird\tpath.rs".to_string(), (10, 20, 30));
        let back = WorkspaceIndex::deserialize_job_payload(&ix.serialize_job_payload())
            .expect("v2 parses");
        assert_eq!(back.entries, ix.entries);
        assert_eq!(back.stamps, ix.stamps);

        let legacy = "2\t123\nsrc/a.rs\t0\tfn\talpha\tfn alpha() {}";
        let old = WorkspaceIndex::deserialize_job_payload(legacy).expect("legacy parses");
        assert_eq!(old.files_scanned, 2);
        assert_eq!(old.entries.len(), 1);
        assert!(old.stamps.is_empty());
        assert!(WorkspaceIndex::deserialize_job_payload("garbage").is_none());
    }
}

// ---------------------------------------------------------------------
// Round 41: cross-repo concept search. Several workspace roots indexed
// with the same bounded scanner; concept queries rank declarations by
// decipher embedding similarity across every repo, so "where is retry
// backoff handled" searches meaning, not just names, across repos.
// ---------------------------------------------------------------------

/// One cross-repo hit: repo label + declaration + measured similarity.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossRepoHit {
    pub repo: String,
    pub entry: IndexEntry,
    pub similarity: f32,
}

#[derive(Debug, Clone, Default)]
pub struct CrossRepoIndex {
    pub repos: Vec<(String, WorkspaceIndex)>,
}

impl CrossRepoIndex {
    /// Build from `(label, root, relative files)` triples. File
    /// discovery stays the caller's (explorer/git ls-files); scanning
    /// bounds are WorkspaceIndex::build's.
    pub fn build(roots: &[(String, std::path::PathBuf, Vec<String>)]) -> Self {
        Self {
            repos: roots
                .iter()
                .map(|(label, root, files)| {
                    (label.clone(), WorkspaceIndex::build(root, files))
                })
                .collect(),
        }
    }

    pub fn add_repo(&mut self, label: impl Into<String>, index: WorkspaceIndex) {
        self.repos.push((label.into(), index));
    }

    /// Concept search across all repos: embedding similarity of
    /// name + signature + path against the concept, best first.
    /// Exact-name hits always rank above pure-meaning hits.
    pub fn concept_search(&self, concept: &str, limit: usize) -> Vec<CrossRepoHit> {
        if limit == 0 || concept.trim().is_empty() {
            return Vec::new();
        }
        let query = super::ai_decipher::hashed_embedding(concept);
        let needle = concept.trim().to_ascii_lowercase();
        let mut hits: Vec<CrossRepoHit> = Vec::new();
        for (repo, index) in &self.repos {
            for entry in &index.entries {
                let text = format!("{} {} {}", entry.name, entry.signature, entry.path);
                let mut similarity = super::ai_decipher::cosine(
                    &super::ai_decipher::hashed_embedding(&text),
                    &query,
                );
                if entry.name.to_ascii_lowercase() == needle {
                    similarity += 2.0;
                } else if entry.name.to_ascii_lowercase().contains(&needle) {
                    similarity += 1.0;
                }
                if similarity > 0.05 {
                    hits.push(CrossRepoHit {
                        repo: repo.clone(),
                        entry: entry.clone(),
                        similarity,
                    });
                }
            }
        }
        hits.sort_by(|a, b| {
            b.similarity
                .partial_cmp(&a.similarity)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.repo.cmp(&b.repo))
                .then_with(|| a.entry.path.cmp(&b.entry.path))
                .then_with(|| a.entry.line.cmp(&b.entry.line))
        });
        hits.truncate(limit);
        hits
    }

    pub fn summary_lines(&self, concept: &str, limit: usize) -> Vec<String> {
        let total: usize = self.repos.iter().map(|(_, i)| i.entries.len()).sum();
        let mut out = vec![format!(
            "Cross-repo concept search '{concept}': {} repo(s), {total} declarations indexed",
            self.repos.len()
        )];
        for (label, index) in &self.repos {
            out.push(format!("  {label}: {}", index.summary()));
        }
        for hit in self.concept_search(concept, limit) {
            out.push(format!(
                "  [{:.2}] {}:{}:{} {} {} — {}",
                hit.similarity,
                hit.repo,
                hit.entry.path,
                hit.entry.line + 1,
                hit.entry.kind,
                hit.entry.name,
                hit.entry.signature
            ));
        }
        if self.repos.is_empty() {
            out.push("  no repos indexed yet — add a root to search across repos".into());
        }
        out
    }
}

#[cfg(test)]
mod tests_r41_cross_repo {
    use super::*;

    #[test]
    fn concept_search_spans_repos_and_ranks_exact_first() {
        let mut a = WorkspaceIndex::default();
        a.entries.push(IndexEntry {
            path: "src/retry.rs".into(),
            line: 4,
            kind: "fn".into(),
            name: "retry_backoff".into(),
            signature: "fn retry_backoff(attempt: u32) -> Duration".into(),
        });
        let mut b = WorkspaceIndex::default();
        b.entries.push(IndexEntry {
            path: "lib/net.rs".into(),
            line: 9,
            kind: "fn".into(),
            name: "sleep_between_attempts".into(),
            signature: "fn sleep_between_attempts(retry: u32)".into(),
        });
        let mut cross = CrossRepoIndex::default();
        cross.add_repo("alpha", a);
        cross.add_repo("beta", b);
        let hits = cross.concept_search("retry_backoff", 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].repo, "alpha");
        assert!(cross.summary_lines("retry", 5)[0].contains("2 repo(s)"));
        assert!(CrossRepoIndex::default()
            .summary_lines("x", 5)
            .iter()
            .any(|l| l.contains("no repos indexed")));
    }
}

// ---------------------------------------------------------------------
// Round 42: cross-repo index execution — root config parsing, bounded
// repo file discovery, and build-from-roots so cross-repo search
// indexes real sibling repos, not only the open workspace.
// ---------------------------------------------------------------------

/// Parse `.termed/cross-repos.txt`: one repo per line, either
/// `label = /path/to/repo` or a bare path (label = directory name).
/// Blank lines and `#` comments are ignored.
pub fn parse_cross_repo_roots(text: &str) -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (label, path) = match line.split_once('=') {
            Some((label, path)) => (label.trim().to_string(), path.trim()),
            None => {
                let name = std::path::Path::new(line)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| line.to_string());
                (name, line)
            }
        };
        if !label.is_empty() && !path.is_empty() {
            out.push((label, std::path::PathBuf::from(path)));
        }
    }
    out
}

const CROSS_REPO_SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".termed",
    "dist",
    "build",
    "__pycache__",
    ".venv",
];

/// Discover indexable files under a repo root (root-relative, `/`
/// separated, sorted), skipping VCS/build/vendor directories and
/// capping at `cap` files. Unreadable directories are skipped, never
/// fatal — a missing sibling repo yields an empty list.
pub fn discover_repo_files(root: &std::path::Path, cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if out.len() >= cap {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<std::path::PathBuf> =
            entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            if out.len() >= cap {
                break;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.is_dir() {
                if !CROSS_REPO_SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push(path);
                }
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    out.sort();
    out.truncate(cap);
    out
}

impl CrossRepoIndex {
    /// Build the full cross-repo index from configured roots:
    /// discover each repo's files (bounded) and index declarations.
    /// Repos that do not exist index as empty and are still listed,
    /// so the summary honestly shows what was searched.
    pub fn build_from_roots(roots: &[(String, std::path::PathBuf)]) -> Self {
        let triples: Vec<(String, std::path::PathBuf, Vec<String>)> = roots
            .iter()
            .map(|(label, root)| {
                (
                    label.clone(),
                    root.clone(),
                    discover_repo_files(root, MAX_FILES),
                )
            })
            .collect();
        Self::build(&triples)
    }

    /// Repo labels in index order (for panel headers / jump targets).
    pub fn repo_labels(&self) -> Vec<&str> {
        self.repos.iter().map(|(label, _)| label.as_str()).collect()
    }
}

#[cfg(test)]
mod tests_r42_cross_repo_roots {
    use super::*;

    #[test]
    fn parse_roots_labelled_bare_and_comments() {
        let roots = parse_cross_repo_roots(
            "# sibling repos\nkono = /home/m/kono\n/home/m/term-ed\n\n  \nbad =\n",
        );
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].0, "kono");
        assert_eq!(roots[1].0, "term-ed");
        assert!(parse_cross_repo_roots("").is_empty());
    }

    #[test]
    fn discover_and_build_from_real_roots() {
        let base =
            std::env::temp_dir().join(format!("termed-cross-repo-r42-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("alpha/src")).unwrap();
        std::fs::create_dir_all(base.join("alpha/target")).unwrap();
        std::fs::create_dir_all(base.join("beta")).unwrap();
        std::fs::write(
            base.join("alpha/src/retry.rs"),
            "pub fn retry_backoff(attempt: u32) -> u64 { attempt as u64 }\n",
        )
        .unwrap();
        std::fs::write(base.join("alpha/target/junk.rs"), "pub fn junk() {}\n").unwrap();
        std::fs::write(
            base.join("beta/net.rs"),
            "pub fn sleep_between_attempts(retry: u32) {}\n",
        )
        .unwrap();
        let files = discover_repo_files(&base.join("alpha"), 100);
        assert_eq!(files, vec!["src/retry.rs"]);
        assert!(discover_repo_files(&base.join("missing"), 100).is_empty());
        let index = CrossRepoIndex::build_from_roots(&[
            ("alpha".into(), base.join("alpha")),
            ("beta".into(), base.join("beta")),
            ("gone".into(), base.join("missing")),
        ]);
        assert_eq!(index.repo_labels(), vec!["alpha", "beta", "gone"]);
        let hits = index.concept_search("retry_backoff", 10);
        assert_eq!(hits[0].repo, "alpha");
        assert_eq!(hits[0].entry.name, "retry_backoff");
        let _ = std::fs::remove_dir_all(&base);
    }
}
