//! Code intelligence for the editor's context menu: go to definition, find
//! references, inspect a symbol, and the safe mechanical refactors.
//!
//! This is deliberately *not* a language server. It reads the buffer and the
//! project with cheap, well-defined rules so it works for every file type the
//! editor can highlight, with no install step and no background process. Every
//! answer is presented as a set of locations with a confidence, so a rename
//! can refuse when the picture is ambiguous rather than silently corrupting
//! code.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;

/// What kind of thing a word in the buffer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Type,
    Constant,
    Variable,
    Field,
    Macro,
    Unknown,
}

impl SymbolKind {
    pub fn label(self) -> &'static str {
        match self {
            SymbolKind::Function => "function",
            SymbolKind::Type => "type",
            SymbolKind::Constant => "constant",
            SymbolKind::Variable => "variable",
            SymbolKind::Field => "field",
            SymbolKind::Macro => "macro",
            SymbolKind::Unknown => "symbol",
        }
    }
}

/// A place in the project: file, 0-based line, 0-based character column.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub path: PathBuf,
    pub line: usize,
    pub col: usize,
    /// The whole line, trimmed, for display in a picker.
    pub preview: String,
    /// True when this is a declaration rather than a use.
    pub definition: bool,
}

/// The word under the caret plus what it looks like.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// Character column where the word starts on its line.
    pub start: usize,
    /// Character column just past the word.
    pub end: usize,
    pub kind: SymbolKind,
}

impl Word {
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Characters that can appear in an identifier. `.` is handled separately so
/// `self.field` locates `field`, while `a.b()` still works.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte offset of the `char_idx`-th character of `line` (or the line's
/// length when `char_idx` is at/past the end). One forward scan, no
/// per-line `Vec<char>` materialization.
fn byte_of(line: &str, char_idx: usize) -> usize {
    line.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(line.len())
}

/// The word at a character column, with a best-effort kind. Returns `None` on
/// whitespace, punctuation or an empty line.
pub fn word_at(line: &str, col: usize) -> Option<Word> {
    let char_count = line.chars().count();
    if char_count == 0 {
        return None;
    }
    // A caret sitting just after a word (the common case: you typed it and
    // pressed the menu key) belongs to that word.
    let mut i = col.min(char_count - 1);
    let byte_i = byte_of(line, i);
    if !is_word_char(line[byte_i..].chars().next().unwrap()) {
        if i == 0 || !is_word_char(line[..byte_i].chars().next_back().unwrap()) {
            return None;
        }
        i -= 1;
    }
    let byte_i = byte_of(line, i);
    // The word extends over the contiguous word characters around the
    // caret; both walks are bounded by the word's own length.
    let start = i - line[..byte_i]
        .chars()
        .rev()
        .take_while(|c| is_word_char(*c))
        .count();
    let end = i
        + 1
        + line[byte_i..]
            .chars()
            .skip(1)
            .take_while(|c| is_word_char(*c))
            .count();
    // A leading digit run is a number literal, not an identifier.
    if line[byte_of(line, start)..]
        .chars()
        .next()
        .unwrap()
        .is_ascii_digit()
    {
        return None;
    }
    let text = line[byte_of(line, start)..byte_of(line, end)].to_string();
    Some(Word {
        kind: classify(line, start, end),
        text,
        start,
        end,
    })
}

/// Guess a word's kind from how it appears. These are the cheap signals that
/// are right most of the time; anything uncertain stays `Unknown` rather than
/// claiming precision it does not have.
/// The whitespace-delimited token immediately before a word: the keyword
/// that introduces a declaration, when there is one. (Matching whole tokens
/// matters: matching a trimmed prefix against patterns that end in a space
/// can never succeed, which is how declaration kinds were lost before.)
fn prev_token(before: &str) -> &str {
    before.split_whitespace().next_back().unwrap_or("")
}

fn classify(line: &str, start: usize, end: usize) -> SymbolKind {
    let byte_start = byte_of(line, start);
    let byte_end = byte_of(line, end);
    let before = &line[..byte_start];
    let after = &line[byte_end..];
    let word = &line[byte_start..byte_end];
    let after_trim = after.trim_start();
    let first = word.chars().next().unwrap_or(' ');

    if first.is_uppercase()
        && word
            .chars()
            .all(|c| c.is_uppercase() || c.is_numeric() || c == '_')
        && word.chars().any(|c| c.is_ascii_uppercase())
    {
        return SymbolKind::Constant;
    }
    match prev_token(before) {
        "fn" | "def" | "func" | "function" | "sub" => return SymbolKind::Function,
        "struct" | "class" | "enum" | "trait" | "interface" | "type" | "impl" | "record" => {
            return SymbolKind::Type;
        }
        "macro_rules!" | "#define" => return SymbolKind::Macro,
        "const" | "static" => return SymbolKind::Constant,
        "let" | "var" | "mut" => return SymbolKind::Variable,
        _ => {}
    }
    // `name(` or `name (` is a call site; `name:` or `name =` is a binding.
    if after_trim.starts_with('(') {
        return SymbolKind::Function;
    }
    if (after_trim.starts_with(':') && !after_trim.starts_with("::"))
        || after_trim.starts_with(" =")
        || after_trim.starts_with('=')
    {
        return SymbolKind::Field;
    }
    SymbolKind::Unknown
}

/// One identifier occurrence in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub line: usize,
    pub col: usize,
    pub text: String,
    pub kind: SymbolKind,
    /// The declaration line for this occurrence, trimmed.
    pub preview: String,
}

/// Whole-word search over one buffer. Used for definitions and references in
/// the open file (unsaved edits included) without a regex-per-line cost.
pub fn occurrences(text: &str, word: &str) -> Vec<Occurrence> {
    if word.is_empty() {
        return Vec::new();
    }
    let word_chars = word.chars().count();
    let mut out = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        // One pass over the line's char boundaries: a candidate is a byte
        // position where the word matches literally, fenced by non-word
        // characters (or the line edges). A match consumes the word, so
        // candidates never overlap — the same positions the old
        // char-vector scan reported, in the same order.
        let mut preview: Option<String> = None;
        let mut iter = line.char_indices();
        let mut prev: Option<char> = None;
        let mut col = 0usize;
        while let Some((byte, ch)) = iter.next() {
            if line[byte..].starts_with(word) {
                let next = line[byte + word.len()..].chars().next();
                let before_ok = prev.is_none_or(|c| !is_word_char(c));
                let after_ok = next.is_none_or(|c| !is_word_char(c));
                if before_ok && after_ok {
                    let preview = preview
                        .get_or_insert_with(|| line.trim().to_string())
                        .clone();
                    out.push(Occurrence {
                        line: i,
                        col,
                        text: word.to_string(),
                        kind: classify(line, col, col + word_chars),
                        preview,
                    });
                    let mut last = ch;
                    for _ in 1..word_chars {
                        if let Some((_, skipped)) = iter.next() {
                            last = skipped;
                        }
                    }
                    prev = Some(last);
                    col += word_chars;
                    continue;
                }
            }
            prev = Some(ch);
            col += 1;
        }
    }
    out
}

/// Is this occurrence a declaration rather than a use? Kind alone cannot
/// say: a call site and a declaration both classify as `Function` (both are
/// followed by `(`), and an all-caps constant classifies the same at its
/// declaration and at every use. The token before the word and the shape
/// after it carry the distinction.
fn is_declaration(line: &str, occ: &Occurrence) -> bool {
    let before = &line[..byte_of(line, occ.col)];
    let prev = prev_token(before);
    match occ.kind {
        // A function declaration is introduced by a keyword; a bare
        // `name(` is a call.
        SymbolKind::Function => {
            matches!(prev, "fn" | "def" | "func" | "function" | "sub")
        }
        SymbolKind::Type => matches!(
            prev,
            "struct" | "class" | "enum" | "trait" | "interface" | "type" | "impl" | "record"
        ),
        SymbolKind::Constant => {
            if matches!(prev, "const" | "static") {
                return true;
            }
            // An all-caps use (`x = MAX + 1`) is not a declaration; an
            // all-caps binding (`MAX: usize = 4`, `MAX = 4`) is.
            let after = &line[byte_of(line, occ.col + occ.text.chars().count())..];
            let after = after.trim_start();
            after.starts_with(':') || after.starts_with('=')
        }
        // These kinds only arise in declaration position under classify():
        // Variable from let/var/mut, Macro from macro_rules!/#define, and
        // Field from a `name:` / `name =` binding shape.
        SymbolKind::Variable | SymbolKind::Macro | SymbolKind::Field => true,
        SymbolKind::Unknown => false,
    }
}

/// Split one occurrence scan into (declarations, uses) with the
/// declaration predicate applied once per occurrence. `definitions` and
/// `references` are the two halves of this partition, so the three
/// functions can never disagree about a position — and the text is
/// scanned once, not three times.
fn partition(text: &str, word: &str) -> (Vec<Occurrence>, Vec<Occurrence>) {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut defs = Vec::new();
    let mut refs = Vec::new();
    for occ in occurrences(text, word) {
        let line = lines.get(occ.line).copied().unwrap_or("");
        if is_declaration(line, &occ) {
            defs.push(occ);
        } else {
            refs.push(occ);
        }
    }
    (defs, refs)
}

/// Definition candidates: occurrences that are declarations, in the order
/// a person would try them. `word` may be a `Type::member` tail, which is
/// why the field kind is accepted here.
pub fn definitions(text: &str, word: &str) -> Vec<Occurrence> {
    partition(text, word).0
}

/// Every occurrence that is *not* a declaration, i.e. a use.
pub fn references(text: &str, word: &str) -> Vec<Occurrence> {
    partition(text, word).1
}

/// A symbol's health, as shown by **Inspect Symbol**.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub word: Word,
    pub definitions: usize,
    pub references: usize,
    pub lines: Vec<usize>,
    /// Human sentences, already ordered from most to least important.
    pub findings: Vec<String>,
}

pub fn inspect(text: &str, word: &Word) -> Inspection {
    let (defs, refs) = partition(text, &word.text);
    let mut findings = Vec::new();
    let mut lines: Vec<usize> = defs.iter().map(|d| d.line).collect();
    lines.extend(refs.iter().map(|r| r.line));
    lines.sort_unstable();
    lines.dedup();

    if defs.is_empty() {
        findings.push(format!(
            "No declaration found for `{}` in this file; it may come from another module or a dependency.",
            word.text
        ));
    } else if defs.len() > 1 {
        findings.push(format!(
            "`{}` is declared {} times (lines {}). A rename would have to choose one.",
            word.text,
            defs.len(),
            defs.iter()
                .map(|d| (d.line + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    } else {
        findings.push(format!(
            "Declared on line {} as a {}.",
            defs[0].line + 1,
            defs[0].kind.label()
        ));
    }
    findings.push(match refs.len() {
        0 => "Nothing else in this file uses it.".to_string(),
        1 => "Used once elsewhere in this file.".to_string(),
        n => format!("Used {n} times elsewhere in this file."),
    });
    if defs.len() == 1 && refs.is_empty() && defs[0].kind != SymbolKind::Macro {
        findings.push("Unused: consider deleting it or marking it public.".to_string());
    }
    if word.kind == SymbolKind::Unknown {
        findings.push("Its role is unclear from the syntax around it.".to_string());
    }
    Inspection {
        word: word.clone(),
        definitions: defs.len(),
        references: refs.len(),
        lines,
        findings,
    }
}

// ================================================================ refactors

/// A proposed edit. `old` must appear exactly once, or the refactor is
/// refused: a rename that silently changes the wrong thing is worse than no
/// rename at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub path: PathBuf,
    pub old: String,
    pub new: String,
    pub line: usize,
}

/// Why a refactor could not be produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal(pub String);

/// Rename a symbol inside the given buffers.
///
/// `buffers` is what the caller has in memory (path → text); files that are
/// open use their unsaved text, so the rename agrees with what is on screen.
/// Refuses when the new name is not an identifier, already exists in a buffer
/// that defines the old name, or when the token cannot be found exactly.
pub fn rename(
    word: &Word,
    new_name: &str,
    buffers: &[(PathBuf, String)],
) -> Result<Vec<Edit>, Refusal> {
    let new_name = new_name.trim();
    if new_name.is_empty() {
        return Err(Refusal("The new name is empty.".into()));
    }
    if !new_name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        || !new_name.chars().all(is_word_char)
    {
        return Err(Refusal(format!(
            "`{new_name}` is not a valid identifier: use letters, digits and underscores, and do not start with a digit."
        )));
    }
    if is_reserved(new_name) {
        return Err(Refusal(format!("`{new_name}` is a reserved word.")));
    }
    if new_name == word.text {
        return Err(Refusal("The new name is the same as the old one.".into()));
    }

    let mut edits = Vec::new();
    for (path, text) in buffers {
        // A clash is only a problem where the old name is declared, because
        // that is where the new name would become ambiguous.
        let occs = occurrences(text, &word.text);
        if occs.is_empty() {
            continue;
        }
        if occs.iter().any(|o| o.kind != SymbolKind::Unknown)
            && !occurrences(text, new_name).is_empty()
        {
            return Err(Refusal(format!(
                "`{new_name}` already appears in {}; renaming would merge two symbols.",
                path.display()
            )));
        }
        for occ in occs {
            edits.push(Edit {
                path: path.clone(),
                // The token plus its column is enough to rewrite the line; the
                // caller applies it to its own buffer, so offsets never drift.
                old: word.text.clone(),
                new: new_name.to_string(),
                line: occ.line,
            });
        }
    }
    if edits.is_empty() {
        return Err(Refusal(format!(
            "`{}` does not appear in the open buffers.",
            word.text
        )));
    }
    Ok(edits)
}

/// UE-339 (round 40): what the rename prompt should open with.
///
/// `range` is `(line, start_col, end_col)` in 0-based character
/// columns — the span the UI selects/highlights so the user sees
/// exactly what will change; `placeholder` is the prompt's initial
/// value. `source` records whether the server's `prepareRename`
/// answer or the local word produced it, so surfaces can label a
/// server-validated rename differently from a local guess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenamePrefill {
    pub range: (usize, usize, usize),
    pub placeholder: String,
    pub source: RenamePrefillSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenamePrefillSource {
    /// Local word under the caret; not server-validated.
    Local,
    /// Server `prepareRename` range/placeholder.
    Server,
}

/// How a rename should be driven, from server capabilities. Surfaces
/// ask this instead of open-coding the capability checks: with
/// `prepareRename` support the prompt opens locally at once and the
/// server answer refines it asynchronously (never blocking the
/// prompt); without it, a rename-capable server still gets the
/// rename request; with neither, the local mechanical rename runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameCapability {
    PrepareThenPrompt,
    PromptOnly,
    LocalOnly,
}

pub fn rename_capability(supports_prepare_rename: bool, supports_rename: bool) -> RenameCapability {
    match (supports_prepare_rename, supports_rename) {
        (true, _) => RenameCapability::PrepareThenPrompt,
        (false, true) => RenameCapability::PromptOnly,
        (false, false) => RenameCapability::LocalOnly,
    }
}

/// Local prefill for the word at `col` on `line_text` (0-based
/// `line`), or `None` when there is no renameable word there —
/// whitespace/punctuation, a pure number, or a reserved word (the
/// same refusal [`rename`] would produce, surfaced before the prompt
/// opens instead of after the user types a new name).
pub fn rename_prefill(line_text: &str, line: usize, col: usize) -> Option<RenamePrefill> {
    let word = word_at(line_text, col)?;
    if word.text.chars().next().is_some_and(|c| c.is_ascii_digit()) || is_reserved(&word.text) {
        return None;
    }
    Some(RenamePrefill {
        range: (line, word.start, word.end),
        placeholder: word.text,
        source: RenamePrefillSource::Local,
    })
}

/// Merge a server `prepareRename` answer into the local prefill.
/// `server_range` is `((start_line, start_col), (end_line, end_col))`
/// already converted to character columns by the caller (LSP encoding
/// conversion stays in the LSP layer); `server_placeholder` is the
/// server's suggested initial value, if any.
///
/// A sane single-line server range wins over the local word span; a
/// non-empty placeholder wins over the word text. A multi-line,
/// empty, or reversed range is ignored rather than trusted — the
/// prompt must never select a span the rename will not touch. The
/// result is marked [`RenamePrefillSource::Server`] only when the
/// server actually contributed the range or the placeholder.
pub fn merge_server_prefill(
    local: RenamePrefill,
    server_range: Option<((usize, usize), (usize, usize))>,
    server_placeholder: Option<&str>,
) -> RenamePrefill {
    let mut out = local;
    let mut contributed = false;
    if let Some(((start_line, start_col), (end_line, end_col))) = server_range {
        if start_line == end_line && end_col > start_col {
            out.range = (start_line, start_col, end_col);
            contributed = true;
        }
    }
    if let Some(placeholder) = server_placeholder {
        let placeholder = placeholder.trim();
        if !placeholder.is_empty() {
            out.placeholder = placeholder.to_string();
            contributed = true;
        }
    }
    if contributed {
        out.source = RenamePrefillSource::Server;
    }
    out
}

fn is_reserved(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "as",
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "crate",
        "def",
        "default",
        "delete",
        "do",
        "dyn",
        "else",
        "enum",
        "export",
        "extends",
        "extern",
        "false",
        "final",
        "finally",
        "fn",
        "for",
        "from",
        "func",
        "function",
        "go",
        "if",
        "impl",
        "import",
        "in",
        "interface",
        "is",
        "lambda",
        "let",
        "loop",
        "match",
        "mod",
        "move",
        "mut",
        "new",
        "nil",
        "none",
        "null",
        "package",
        "pass",
        "pub",
        "raise",
        "ref",
        "return",
        "self",
        "static",
        "struct",
        "super",
        "switch",
        "this",
        "throw",
        "trait",
        "true",
        "try",
        "type",
        "typeof",
        "union",
        "unsafe",
        "use",
        "var",
        "void",
        "where",
        "while",
        "with",
        "yield",
    ];
    RESERVED.contains(&name.to_ascii_lowercase().as_str())
}

/// Extract the function or block containing a line, so it can be pulled into a
/// new one. Uses indentation and brace balance, which covers Python, Rust, JS
/// and Go closely enough to be useful, and never edits anything by itself.
pub fn enclosing_block(text: &str, line: usize) -> Option<(usize, usize)> {
    let lines: Vec<&str> = text.split('\n').collect();
    if line >= lines.len() {
        return None;
    }
    // Standing on the blank separator under a block means that block: the
    // caret's effective line is the first non-blank line at or above it.
    // (The old indent walk compared every line against the blank line's
    // indent of 0, so it walked to the top of the file.)
    let mut anchor = line;
    while anchor > 0 && lines[anchor].trim().is_empty() {
        anchor -= 1;
    }
    if lines[anchor].trim().is_empty() {
        return None;
    }
    let net: Vec<isize> = lines
        .iter()
        .map(|l| {
            l.chars()
                .map(|c| match c {
                    '{' => 1,
                    '}' => -1,
                    _ => 0,
                })
                .sum()
        })
        .collect();
    let (start, mut end) = brace_block(&net, anchor).or_else(|| indent_block(&lines, anchor))?;
    // Blank lines the caret is standing on, directly under the block, are
    // part of the range the user means.
    if line > end && lines[end + 1..=line].iter().all(|l| l.trim().is_empty()) {
        end = line;
    }
    if start == end {
        None
    } else {
        Some((start, end))
    }
}

/// The innermost brace block touching `anchor`: the block it opens, the
/// block it closes, or the block it sits inside. Brace counting is the
/// module's usual cheap rule — braces inside strings or comments count,
/// which is acceptable for an extraction aid that never edits by itself.
fn brace_block(net: &[isize], anchor: usize) -> Option<(usize, usize)> {
    // The line that closes the block opened at `header`.
    let close_of = |header: usize| -> Option<usize> {
        let mut pending = net[header];
        if pending <= 0 {
            return None;
        }
        for (i, n) in net.iter().enumerate().skip(header + 1) {
            pending += n;
            if pending <= 0 {
                return Some(i);
            }
        }
        None
    };
    if net[anchor] < 0 {
        // The anchor closes a block: match opens against closes upward.
        let mut pending = 1isize;
        for j in (0..anchor).rev() {
            if net[j] < 0 {
                pending += -net[j];
            } else if net[j] > 0 {
                pending -= net[j];
                if pending == 0 {
                    return Some((j, anchor));
                }
            }
        }
        return None;
    }
    if net[anchor] > 0 {
        // The anchor opens a block.
        return close_of(anchor).map(|close| (anchor, close));
    }
    // A plain body line: the header is the first unmatched opener above.
    let mut pending = 0isize;
    for j in (0..anchor).rev() {
        if net[j] < 0 {
            pending += -net[j];
        } else if net[j] > 0 {
            if pending == 0 {
                return close_of(j).map(|close| (j, close));
            }
            pending -= net[j];
        }
    }
    None
}

/// Indentation-based fallback for brace-free languages (Python): the
/// header is the nearest less-indented line above the anchor, and the
/// block runs until indentation returns to the header's level.
fn indent_block(lines: &[&str], anchor: usize) -> Option<(usize, usize)> {
    let indent_of = |l: &str| l.chars().take_while(|c| *c == ' ' || *c == '\t').count();
    let target = indent_of(lines[anchor]);
    let mut header = anchor;
    if target == 0 {
        // The anchor itself must head an indented run to be a block.
        let has_body = lines[anchor + 1..]
            .iter()
            .find(|l| !l.trim().is_empty())
            .is_some_and(|l| indent_of(l) > 0);
        if !has_body {
            return None;
        }
    } else {
        loop {
            if header == 0 {
                return None;
            }
            header -= 1;
            if lines[header].trim().is_empty() {
                continue;
            }
            if indent_of(lines[header]) < target {
                break;
            }
        }
    }
    let header_indent = indent_of(lines[header]);
    let mut end = anchor;
    for (i, l) in lines.iter().enumerate().skip(anchor + 1) {
        if l.trim().is_empty() {
            continue;
        }
        if indent_of(l) <= header_indent {
            break;
        }
        end = i;
    }
    if end == header {
        None
    } else {
        Some((header, end))
    }
}

/// Sort the selected lines (or the whole buffer when nothing is selected).
pub fn sort_lines(text: &str, from: usize, to: usize) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let to = to.min(lines.len().saturating_sub(1));
    if from >= to {
        return text.to_string();
    }
    let slice = &mut lines[from..=to];
    slice.sort_by_key(|l| l.trim_start().to_ascii_lowercase());
    lines.join("\n")
}

/// Remove duplicate lines, keeping the first. Only exact duplicates that are
/// not blank collide, so intentional spacing survives.
pub fn dedupe_lines(text: &str, from: usize, to: usize) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let to = to.min(lines.len().saturating_sub(1));
    if from >= to {
        return text.to_string();
    }
    let mut seen = BTreeSet::new();
    let mut keep = Vec::with_capacity(to - from + 1);
    for l in &lines[from..=to] {
        // Keys borrow the line text; only the set nodes allocate.
        let key = l.trim_end();
        if key.trim().is_empty() || seen.insert(key) {
            keep.push(*l);
        }
    }
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    out.extend_from_slice(&lines[..from]);
    out.extend(keep);
    out.extend_from_slice(&lines[(to + 1).min(lines.len())..]);
    out.join("\n")
}

/// Collect the words defined in a file, for the outline/symbol list.
pub fn outline(text: &str) -> Vec<Occurrence> {
    let mut out: Vec<Occurrence> = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        let trimmed = line.trim_start();
        let Some(kind) = header_kind(trimmed) else {
            continue;
        };
        let offset = line.chars().count() - trimmed.chars().count();
        // The declared name is the first identifier after the keyword.
        let rest = trimmed.split_once(' ').map(|(_, r)| r).unwrap_or("");
        let name: String = rest
            .trim_start_matches(['&', '*', '!'])
            .chars()
            .take_while(|c| is_word_char(*c))
            .collect();
        if name.is_empty() {
            continue;
        }
        out.push(Occurrence {
            line: i,
            col: offset + trimmed.chars().count() - rest.chars().count() + rest.chars().count()
                - rest.trim_start().chars().count()
                + (rest.trim_start().chars().count()
                    - rest
                        .trim_start()
                        .trim_start_matches(['&', '*'])
                        .chars()
                        .count()),
            text: name,
            kind,
            preview: trimmed.to_string(),
        });
    }
    out
}

fn header_kind(trimmed: &str) -> Option<SymbolKind> {
    for (prefix, kind) in [
        ("pub fn ", SymbolKind::Function),
        ("fn ", SymbolKind::Function),
        ("pub async fn ", SymbolKind::Function),
        ("async fn ", SymbolKind::Function),
        ("def ", SymbolKind::Function),
        ("async def ", SymbolKind::Function),
        ("func ", SymbolKind::Function),
        ("function ", SymbolKind::Function),
        ("pub struct ", SymbolKind::Type),
        ("struct ", SymbolKind::Type),
        ("pub enum ", SymbolKind::Type),
        ("enum ", SymbolKind::Type),
        ("class ", SymbolKind::Type),
        ("pub trait ", SymbolKind::Type),
        ("trait ", SymbolKind::Type),
        ("interface ", SymbolKind::Type),
        ("type ", SymbolKind::Type),
        ("pub const ", SymbolKind::Constant),
        ("const ", SymbolKind::Constant),
        ("pub static ", SymbolKind::Constant),
        ("static ", SymbolKind::Constant),
        ("macro_rules! ", SymbolKind::Macro),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix)
            && rest.chars().next().is_some_and(is_word_char)
        {
            return Some(kind);
        }
    }
    None
}

// ================================================================ project-wide

/// Search the project for a whole word, reusing the editor's own search so
/// results, filters and limits behave identically to Find in Files.
pub fn project_references(
    root: &Path,
    word: &str,
    overrides: &[(PathBuf, String)],
    limit: usize,
) -> Result<Vec<Location>, String> {
    let query = crate::search::Query {
        text: word.to_string(),
        whole_word: true,
        case_sensitive: true,
        regex: false,
    };
    let filter = crate::search::FilterSet::default();
    let overrides: std::collections::HashMap<PathBuf, String> = overrides.iter().cloned().collect();
    let results = crate::search::search(root, &query, &filter, &overrides)
        .map_err(|e| format!("Search failed: {e}"))?;
    let mut out = Vec::new();
    for file in results.files {
        let text = overrides
            .get(&file.path)
            .cloned()
            .or_else(|| std::fs::read_to_string(&file.path).ok());
        for hit in file.matches {
            let source = text.as_deref().unwrap_or("");
            out.push(Location {
                path: file.path.clone(),
                line: hit.line,
                col: hit.start,
                preview: hit.text.clone(),
                definition: source
                    .split('\n')
                    .nth(hit.line)
                    .map(|l| {
                        matches!(
                            classify(l, hit.start, hit.end.max(hit.start)),
                            SymbolKind::Function
                                | SymbolKind::Type
                                | SymbolKind::Constant
                                | SymbolKind::Variable
                                | SymbolKind::Macro
                        )
                    })
                    .unwrap_or(false),
            });
            if out.len() >= limit {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

thread_local! {
    /// Compiled word matchers, keyed by the word. Compiling a regex costs
    /// far more than the scans it serves, and callers ask for the same
    /// words repeatedly (every caret move in a rename preview).
    static WORD_REGEX_CACHE: std::cell::RefCell<std::collections::HashMap<String, Option<Regex>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// A compiled word-boundary matcher, for callers that want to preview a rename
/// count without building edits.
pub fn word_regex(word: &str) -> Option<Regex> {
    WORD_REGEX_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(compiled) = cache.get(word) {
            return compiled.clone();
        }
        let compiled = Regex::new(&format!(r"\b{}\b", regex::escape(word))).ok();
        // Bounded: a rename preview touches a handful of words; if a
        // caller ever churns through more, it just recompiles.
        if cache.len() < 128 {
            cache.insert(word.to_string(), compiled.clone());
        }
        compiled
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"struct Point {
    x: i32,
}

fn magnitude(p: Point) -> i32 {
    let total = p.x * p.x;
    total
}

fn main() {
    let origin = Point { x: 0 };
    let _ = magnitude(origin);
}
"#;

    #[test]
    fn finds_the_word_under_and_just_after_the_caret() {
        let line = "    let total = p.x * p.x;";
        let w = word_at(line, 9).unwrap();
        assert_eq!(w.text, "total");
        // Caret immediately after the word still selects it.
        assert_eq!(word_at(line, 13).unwrap().text, "total");
        // `.` splits, so the field is found on its own. (`x` is at column
        // 18: `total` spans 8..13, `=` is 14, `p` is 16, `.` is 17.)
        assert_eq!(word_at(line, 18).unwrap().text, "x");
        // Column 15 is the space after `=`; neither neighbour is a word
        // character, so nothing is selected. (Column 8 is the `t` of
        // `total` itself.)
        assert!(word_at(line, 15).is_none(), "whitespace is not a word");
        assert!(word_at("    1234", 5).is_none(), "numbers are not symbols");
        assert!(word_at("", 0).is_none());
    }

    #[test]
    fn classifies_declarations_and_uses() {
        let w = word_at("fn magnitude(p: Point) -> i32 {", 4).unwrap();
        assert_eq!(
            (w.text.as_str(), w.kind),
            ("magnitude", SymbolKind::Function)
        );
        assert_eq!(word_at("struct Point {", 8).unwrap().kind, SymbolKind::Type);
        let mut w = word_at("    let _ = magnitude(origin);", 20).unwrap();
        assert_eq!(w.kind, SymbolKind::Function);
        w.kind = SymbolKind::Function;
        assert_eq!(
            word_at("const MAX: usize = 4;", 7).unwrap().kind,
            SymbolKind::Constant
        );
    }

    #[test]
    fn definitions_are_declarations_and_references_are_uses() {
        let defs = definitions(SRC, "magnitude");
        assert_eq!(defs.len(), 1, "{defs:?}");
        assert_eq!(defs[0].line, 4);
        let refs = references(SRC, "magnitude");
        assert_eq!(refs.len(), 1, "{refs:?}");
        // The call `let _ = magnitude(origin);` is SRC line 11 (line 12 is
        // the closing brace of `main`).
        assert_eq!(refs[0].line, 11);

        // A type used in a signature is a use, the struct is the definition.
        let defs = definitions(SRC, "Point");
        assert_eq!(defs.len(), 1, "{defs:?}");
        assert_eq!(defs[0].line, 0);
    }

    #[test]
    fn inspection_explains_an_unused_symbol() {
        let text = "fn helper() {}\nfn main() {}\n";
        let w = word_at("fn helper() {}", 4).unwrap();
        let report = inspect(text, &w);
        assert_eq!(report.definitions, 1);
        assert_eq!(report.references, 0);
        assert!(
            report.findings.iter().any(|f| f.contains("Unused")),
            "{:?}",
            report.findings
        );
    }

    #[test]
    fn duplicate_declarations_are_reported_not_guessed() {
        let text = "fn dup() {}\nfn dup() {}\nfn main() { dup(); }\n";
        let w = word_at("fn dup() {}", 4).unwrap();
        let report = inspect(text, &w);
        assert_eq!(report.definitions, 2);
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.contains("declared 2 times")),
            "{:?}",
            report.findings
        );
    }

    #[test]
    fn rename_prefill_local_and_server_merge() {
        let line = "    let total = magnitude(origin);";
        let col = line.find("magnitude").unwrap() + 2;
        let local = rename_prefill(line, 9, col).expect("word prefill");
        assert_eq!(local.placeholder, "magnitude");
        assert_eq!(local.range, (9, col - 2, col - 2 + "magnitude".len()));
        assert_eq!(local.source, RenamePrefillSource::Local);
        // No word / reserved word / number: no prompt prefill.
        assert!(rename_prefill(line, 9, 0).is_none());
        assert!(rename_prefill("fn main() {}", 0, 0).is_none());
        assert!(rename_prefill("let x = 42;", 0, 9).is_none());

        // Server range + placeholder win and mark the source.
        let merged = merge_server_prefill(
            local.clone(),
            Some(((9, 16), (9, 25))),
            Some("magnitude_v2"),
        );
        assert_eq!(merged.range, (9, 16, 25));
        assert_eq!(merged.placeholder, "magnitude_v2");
        assert_eq!(merged.source, RenamePrefillSource::Server);
        // Insane server answers are ignored, local prefill stands.
        let merged = merge_server_prefill(local.clone(), Some(((9, 25), (10, 3))), Some("  "));
        assert_eq!(merged, local);
        let merged = merge_server_prefill(local.clone(), Some(((9, 25), (9, 25))), None);
        assert_eq!(merged, local);

        assert_eq!(
            rename_capability(true, true),
            RenameCapability::PrepareThenPrompt
        );
        assert_eq!(rename_capability(false, true), RenameCapability::PromptOnly);
        assert_eq!(rename_capability(false, false), RenameCapability::LocalOnly);
    }

    #[test]
    fn rename_refuses_bad_and_clashing_names() {
        let path = PathBuf::from("a.rs");
        let buf = vec![(path.clone(), SRC.to_string())];
        let w = word_at("fn magnitude(p: Point) -> i32 {", 4).unwrap();

        assert!(rename(&w, "", &buf).is_err());
        assert!(rename(&w, "2bad", &buf).is_err());
        assert!(rename(&w, "has space", &buf).is_err());
        assert!(rename(&w, "fn", &buf).is_err());
        assert!(rename(&w, "magnitude", &buf).is_err());
        // `Point` is already there, so this would merge two symbols.
        assert!(rename(&w, "Point", &buf).is_err());

        let edits = rename(&w, "length", &buf).unwrap();
        assert_eq!(edits.len(), 2, "one declaration, one call");
        assert!(edits.iter().all(|e| e.new == "length"));
        assert_eq!(edits[0].line, 4);
        // The call site is SRC line 11, as in the references test above.
        assert_eq!(edits[1].line, 11);
    }

    #[test]
    fn rename_does_not_touch_substrings() {
        let text = "fn cat() {}\nfn category() {}\nfn main() { cat(); }\n";
        let buf = vec![(PathBuf::from("a.rs"), text.to_string())];
        let w = word_at("fn cat() {}", 4).unwrap();
        let edits = rename(&w, "feline", &buf).unwrap();
        assert_eq!(edits.len(), 2, "`category` must be left alone");
    }

    #[test]
    fn enclosing_block_covers_the_whole_function() {
        let (start, end) = enclosing_block(SRC, 8).unwrap();
        assert_eq!(start, 4);
        assert_eq!(end, 8);
        // A one-line file has no block to extract.
        assert!(enclosing_block("fn a() {}", 0).is_none());
    }

    #[test]
    fn sort_and_dedupe_only_touch_the_given_lines() {
        let text = "b\na\nc\n";
        assert_eq!(sort_lines(text, 0, 2), "a\nb\nc\n");
        // The trailing empty element after the final newline is preserved.
        assert_eq!(dedupe_lines("x\nx\n\ny\nx\n", 0, 2), "x\n\ny\nx\n");
        assert_eq!(dedupe_lines("a\nb\n", 0, 0), "a\nb\n");
        assert_eq!(sort_lines("only\n", 0, 0), "only\n");
    }

    #[test]
    fn outline_lists_declarations_with_their_lines() {
        let found = outline(SRC);
        let names: Vec<(&str, usize)> = found.iter().map(|o| (o.text.as_str(), o.line)).collect();
        assert_eq!(
            names,
            // `fn main() {` is SRC line 9 (line 10 is its first body line).
            vec![("Point", 0), ("magnitude", 4), ("main", 9)],
            "{found:?}"
        );
        assert_eq!(found[0].kind, SymbolKind::Type);
        assert_eq!(found[1].kind, SymbolKind::Function);
    }
}
