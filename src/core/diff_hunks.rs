//! SCM inline diff, per-hunk staging, and merge-conflict resolution
//! (UE-285 / UE-286).
//!
//! Shared-core, surface-agnostic building blocks for an ultra-modern
//! source-control experience:
//!
//! * [`parse_unified_diff`] turns `git diff` output into structured
//!   [`FileDiff`] / [`Hunk`] values a TUI or desktop surface can render
//!   inline (gutter signs, added/removed counts, previews) without either
//!   surface re-parsing text.
//! * [`hunk_patch`] + [`stage_hunk`] / [`unstage_hunk`] implement
//!   `git add -p`-style per-hunk staging by feeding a single-hunk patch to
//!   `git apply --cached` (and `--reverse` to unstage), so one hunk of a
//!   file can be staged while the rest stays in the working tree.
//! * [`parse_conflicts`] / [`resolve_conflict`] / [`resolve_all`] power a
//!   merge-conflict resolver (ours / theirs / both / diff3 base), and
//!   [`conflicted_files`] lists paths git currently reports as unmerged.
//!
//! Everything here is `std`-only. Git is invoked through
//! [`std::process::Command`] with argument arrays — never through a shell —
//! so paths containing spaces or shell metacharacters are passed verbatim.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

// ---------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------

/// One line inside a [`Hunk`].
///
/// `kind` is the unified-diff marker: `' '` context, `'+'` added,
/// `'-'` removed, `'\\'` for `\ No newline at end of file` annotations.
/// `text` is the line content *without* the marker character.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: char,
    pub text: String,
}

impl DiffLine {
    /// True for an added (`+`) line.
    pub fn is_added(&self) -> bool {
        self.kind == '+'
    }

    /// True for a removed (`-`) line.
    pub fn is_removed(&self) -> bool {
        self.kind == '-'
    }

    /// True for an unchanged context (` `) line.
    pub fn is_context(&self) -> bool {
        self.kind == ' '
    }
}

/// One `@@ -old_start,old_count +new_start,new_count @@` hunk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hunk {
    /// The verbatim `@@ ... @@` header line, including any section heading
    /// git appended after the closing `@@`.
    pub header: String,
    /// 1-based first line of the hunk in the old file (0 for a new file).
    pub old_start: usize,
    /// Number of old-file lines (context + removed) the header declares.
    pub old_count: usize,
    /// 1-based first line of the hunk in the new file (0 for a deletion).
    pub new_start: usize,
    /// Number of new-file lines (context + added) the header declares.
    pub new_count: usize,
    /// Body lines in order, markers split into [`DiffLine::kind`].
    pub lines: Vec<DiffLine>,
}

impl Hunk {
    /// Short human label, e.g. `@@ -10,3 +12,5 @@ (+4 -2)`.
    pub fn label(&self) -> String {
        format!(
            "@@ -{},{} +{},{} @@ (+{} -{})",
            self.old_start,
            self.old_count,
            self.new_start,
            self.new_count,
            self.added(),
            self.removed()
        )
    }

    /// Number of added (`+`) lines actually present in the body.
    pub fn added(&self) -> usize {
        self.lines.iter().filter(|l| l.is_added()).count()
    }

    /// Number of removed (`-`) lines actually present in the body.
    pub fn removed(&self) -> usize {
        self.lines.iter().filter(|l| l.is_removed()).count()
    }

    /// Render at most `max` body lines, markers included, joined by `\n`.
    ///
    /// When the hunk is longer than `max`, a final `… (N more lines)`
    /// line is appended so a surface can show it was truncated. `max == 0`
    /// yields an empty string.
    pub fn preview(&self, max: usize) -> String {
        if max == 0 {
            return String::new();
        }
        let mut out: Vec<String> = self
            .lines
            .iter()
            .take(max)
            .map(|l| format!("{}{}", l.kind, l.text))
            .collect();
        if self.lines.len() > max {
            out.push(format!("… ({} more lines)", self.lines.len() - max));
        }
        out.join("\n")
    }

    /// The section heading git put after the closing `@@`, if any
    /// (usually the enclosing function/class line).
    pub fn section(&self) -> Option<&str> {
        // Header shape: "@@ -a,b +c,d @@ optional section".
        let rest = self.header.strip_prefix("@@")?;
        let close = rest.find("@@")?;
        let section = rest[close + 2..].trim();
        if section.is_empty() {
            None
        } else {
            Some(section)
        }
    }

    /// Old-file lines implied by the body (context + removed).
    fn body_old_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|l| l.is_context() || l.is_removed())
            .count()
    }

    /// New-file lines implied by the body (context + added).
    fn body_new_count(&self) -> usize {
        self.lines
            .iter()
            .filter(|l| l.is_context() || l.is_added())
            .count()
    }
}

/// The diff for a single file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// New-side path (relative to the repository root as git reports it).
    /// For a deleted file this is the path that was deleted.
    pub path: String,
    /// Old-side path when it differs from `path` (rename/copy), or `None`
    /// for a newly added file. For an ordinary modification this is
    /// `Some(path)`-equivalent information kept as `None` only when git
    /// reported `--- /dev/null`; see [`parse_unified_diff`].
    pub old_path: Option<String>,
    /// Hunks in file order. Empty for binary files and pure mode changes.
    pub hunks: Vec<Hunk>,
    /// True when git reported the file as binary.
    pub is_binary: bool,
    /// Verbatim header lines (`diff --git`, `index`, `---`, `+++`,
    /// rename/mode lines, …) exactly as git emitted them, in order.
    /// [`hunk_patch`] replays these so a single-hunk patch stays valid.
    pub file_header: Vec<String>,
}

impl FileDiff {
    /// Total added lines across all hunks.
    pub fn added(&self) -> usize {
        self.hunks.iter().map(Hunk::added).sum()
    }

    /// Total removed lines across all hunks.
    pub fn removed(&self) -> usize {
        self.hunks.iter().map(Hunk::removed).sum()
    }

    /// True when the header says this file is newly added.
    pub fn is_new_file(&self) -> bool {
        self.file_header
            .iter()
            .any(|l| l.starts_with("new file mode") || l == "--- /dev/null")
    }

    /// True when the header says this file is deleted.
    pub fn is_deleted_file(&self) -> bool {
        self.file_header
            .iter()
            .any(|l| l.starts_with("deleted file mode") || l == "+++ /dev/null")
    }

    /// True when git reported a rename (old path differs from new path).
    pub fn is_rename(&self) -> bool {
        match &self.old_path {
            Some(old) => old != &self.path,
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Unified-diff parsing
// ---------------------------------------------------------------------------

/// Split a `diff --git a/<old> b/<new>` line into its two path tokens,
/// honouring git's C-style quoting for paths with special characters.
fn split_git_header_paths(line: &str) -> Vec<String> {
    let rest = line.strip_prefix("diff --git ").unwrap_or(line);
    let mut tokens = Vec::new();
    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == ' ' || c == '\t' {
            chars.next();
            continue;
        }
        if c == '"' {
            // Quoted token: consume until the closing unescaped quote.
            let mut tok = String::new();
            tok.push(chars.next().unwrap()); // opening quote
            while let Some(ch) = chars.next() {
                tok.push(ch);
                if ch == '\\' {
                    if let Some(esc) = chars.next() {
                        tok.push(esc);
                    }
                } else if ch == '"' {
                    break;
                }
            }
            tokens.push(unquote_git_path(&tok));
        } else {
            let mut tok = String::new();
            while let Some(&ch) = chars.peek() {
                if ch == ' ' || ch == '\t' {
                    break;
                }
                tok.push(ch);
                chars.next();
            }
            tokens.push(tok);
        }
    }
    tokens
}

/// Undo git's C-style path quoting (`"a/sp ace\ttab"` → `a/sp ace<TAB>tab`).
/// Unquoted input is returned unchanged. Octal escapes (`\303\251` for
/// UTF-8 bytes) are decoded as bytes and lossily converted back to text.
fn unquote_git_path(raw: &str) -> String {
    let inner = match raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(inner) => inner,
        None => return raw.to_string(),
    };
    let bytes = inner.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let esc = bytes[i + 1];
            match esc {
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                }
                b'"' => {
                    out.push(b'"');
                    i += 2;
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 2;
                }
                b'0'..=b'7' => {
                    // Up to three octal digits.
                    let mut value: u32 = 0;
                    let mut digits = 0;
                    while digits < 3
                        && i + 1 + digits < bytes.len()
                        && (b'0'..=b'7').contains(&bytes[i + 1 + digits])
                    {
                        value = value * 8 + u32::from(bytes[i + 1 + digits] - b'0');
                        digits += 1;
                    }
                    out.push(value as u8);
                    i += 1 + digits;
                }
                other => {
                    out.push(other);
                    i += 2;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Strip a leading `a/` or `b/` diff prefix from a path token.
fn strip_diff_prefix(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("a/") {
        rest
    } else if let Some(rest) = path.strip_prefix("b/") {
        rest
    } else {
        path
    }
}

/// Parse a `--- `/`+++ ` header value into a path, returning `None` for
/// `/dev/null`. A trailing tab + timestamp (non-git unified diffs) is cut.
fn parse_header_path(value: &str) -> Option<String> {
    let value = value.split('\t').next().unwrap_or(value).trim_end();
    let value = unquote_git_path(value.trim());
    if value == "/dev/null" {
        None
    } else {
        Some(strip_diff_prefix(&value).to_string())
    }
}

/// Parse an `@@ -a[,b] +c[,d] @@` header. Counts default to 1 when omitted,
/// per the unified-diff format. Returns `(old_start, old_count, new_start,
/// new_count)`.
fn parse_hunk_header(line: &str) -> Option<(usize, usize, usize, usize)> {
    let rest = line.strip_prefix("@@ ")?;
    let mut parts = rest.split_whitespace();
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    // The closing "@@" must follow (a section heading may trail it).
    if parts.next()? != "@@" {
        return None;
    }
    let parse_range = |range: &str| -> Option<(usize, usize)> {
        match range.split_once(',') {
            Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
            None => Some((range.parse().ok()?, 1)),
        }
    };
    let (old_start, old_count) = parse_range(old)?;
    let (new_start, new_count) = parse_range(new)?;
    Some((old_start, old_count, new_start, new_count))
}

/// True for lines that belong in [`FileDiff::file_header`] when they appear
/// before a file's first hunk.
fn is_file_header_line(line: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "index ",
        "--- ",
        "+++ ",
        "new file mode ",
        "deleted file mode ",
        "old mode ",
        "new mode ",
        "similarity index ",
        "dissimilarity index ",
        "rename from ",
        "rename to ",
        "copy from ",
        "copy to ",
        "Binary files ",
        "GIT binary patch",
    ];
    PREFIXES.iter().any(|p| line.starts_with(p))
}

/// Parse unified-diff text (as produced by `git diff` / `git diff --cached`,
/// possibly covering many files) into structured [`FileDiff`] values.
///
/// Handles, in one pass: multiple files, renames/copies (`rename from/to`),
/// new/deleted files (`/dev/null`), mode-only changes, binary files
/// (`Binary files … differ`, `GIT binary patch`), hunk headers with or
/// without explicit counts and with section headings, and
/// `\ No newline at end of file` annotations. A plain (non-git) unified
/// diff starting at `--- ` is also accepted. Malformed or unrelated lines
/// are skipped rather than failing the whole parse — a surface rendering a
/// diff should degrade, not blank.
///
/// `old_path` semantics: `Some(old)` when git named an old path that is not
/// `/dev/null` (including ordinary modifications, where it equals `path`),
/// `None` for a newly added file.
pub fn parse_unified_diff(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut current: Option<FileDiff> = None;
    let mut hunk: Option<Hunk> = None;
    // Lines still owed by the open hunk, per side. A body line is only
    // consumed while its side still owes lines; this is what stops the
    // `--- `/`+++ ` headers of the *next* file from being eaten as
    // removed/added lines of the previous hunk.
    let mut old_owed: usize = 0;
    let mut new_owed: usize = 0;

    // Closures can't easily borrow all of this mutably, so flushing is a
    // macro-free inline pattern via small helper functions on the values.
    fn flush_hunk(current: &mut Option<FileDiff>, hunk: &mut Option<Hunk>) {
        if let Some(h) = hunk.take() {
            if let Some(fd) = current.as_mut() {
                fd.hunks.push(h);
            }
        }
    }
    fn flush_file(files: &mut Vec<FileDiff>, current: &mut Option<FileDiff>) {
        if let Some(fd) = current.take() {
            files.push(fd);
        }
    }

    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        // Inside an open hunk that still owes lines: consume body lines.
        if hunk.is_some() && (old_owed > 0 || new_owed > 0) {
            let (kind, body) = if line.is_empty() {
                // Some tools emit a bare empty line for empty context.
                (' ', "")
            } else {
                let mut chars = line.chars();
                let first = chars.next().unwrap();
                (first, chars.as_str())
            };
            match kind {
                ' ' if old_owed > 0 && new_owed > 0 => {
                    old_owed -= 1;
                    new_owed -= 1;
                    hunk.as_mut().unwrap().lines.push(DiffLine {
                        kind,
                        text: body.to_string(),
                    });
                    continue;
                }
                '-' if old_owed > 0 => {
                    old_owed -= 1;
                    hunk.as_mut().unwrap().lines.push(DiffLine {
                        kind,
                        text: body.to_string(),
                    });
                    continue;
                }
                '+' if new_owed > 0 => {
                    new_owed -= 1;
                    hunk.as_mut().unwrap().lines.push(DiffLine {
                        kind,
                        text: body.to_string(),
                    });
                    continue;
                }
                '\\' => {
                    // "\ No newline at end of file" — annotates the
                    // previous line, consumes neither side.
                    hunk.as_mut().unwrap().lines.push(DiffLine {
                        kind,
                        text: body.to_string(),
                    });
                    continue;
                }
                _ => {
                    // Not a plausible body line: the hunk was truncated or
                    // malformed. Close it and reprocess this line below.
                    flush_hunk(&mut current, &mut hunk);
                    old_owed = 0;
                    new_owed = 0;
                }
            }
        } else if hunk.is_some() {
            // Hunk body complete; a trailing "\ No newline" line still
            // belongs to it.
            if line.starts_with('\\') {
                let mut chars = line.chars();
                let kind = chars.next().unwrap();
                hunk.as_mut().unwrap().lines.push(DiffLine {
                    kind,
                    text: chars.as_str().to_string(),
                });
                continue;
            }
            flush_hunk(&mut current, &mut hunk);
        }

        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_file(&mut files, &mut current);
            let tokens = split_git_header_paths(line);
            let _ = rest;
            let mut fd = FileDiff {
                file_header: vec![line.to_string()],
                ..FileDiff::default()
            };
            if tokens.len() >= 2 {
                fd.old_path = Some(strip_diff_prefix(&tokens[0]).to_string());
                fd.path = strip_diff_prefix(&tokens[1]).to_string();
            } else if tokens.len() == 1 {
                fd.path = strip_diff_prefix(&tokens[0]).to_string();
            }
            current = Some(fd);
            continue;
        }

        // Plain unified diff without a `diff --git` line.
        if current.is_none() && line.starts_with("--- ") {
            current = Some(FileDiff::default());
        }

        let Some(fd) = current.as_mut() else {
            continue; // preamble / noise before the first file
        };

        if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
            flush_hunk(&mut current, &mut hunk);
            old_owed = old_count;
            new_owed = new_count;
            hunk = Some(Hunk {
                header: line.to_string(),
                old_start,
                old_count,
                new_start,
                new_count,
                lines: Vec::new(),
            });
            continue;
        }

        if is_file_header_line(line) {
            fd.file_header.push(line.to_string());
            if let Some(value) = line.strip_prefix("--- ") {
                fd.old_path = parse_header_path(value);
            } else if let Some(value) = line.strip_prefix("+++ ") {
                if let Some(path) = parse_header_path(value) {
                    fd.path = path;
                }
                // `+++ /dev/null`: keep the path from `diff --git`/`---`.
            } else if let Some(value) = line.strip_prefix("rename from ") {
                fd.old_path = Some(unquote_git_path(value.trim()));
            } else if let Some(value) = line.strip_prefix("rename to ") {
                fd.path = unquote_git_path(value.trim());
            } else if let Some(value) = line.strip_prefix("copy from ") {
                fd.old_path = Some(unquote_git_path(value.trim()));
            } else if let Some(value) = line.strip_prefix("copy to ") {
                fd.path = unquote_git_path(value.trim());
            } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
                fd.is_binary = true;
            }
            continue;
        }
        // Anything else (binary-patch payload, stray text) is ignored; a
        // binary patch's base85 body must never be mistaken for hunks.
    }

    flush_hunk(&mut current, &mut hunk);
    flush_file(&mut files, &mut current);
    files
}

// ---------------------------------------------------------------------------
// Running git
// ---------------------------------------------------------------------------

/// Run `git <args>` in `root`, returning stdout as text. Argument-array
/// invocation only — no shell ever sees these values.
fn run_git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("failed to run git {}: {e}", args.join(" ")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            Err(format!(
                "git {} failed with {}",
                args.join(" "),
                output.status
            ))
        } else {
            Err(format!("git {} failed: {stderr}", args.join(" ")))
        }
    }
}

/// Pipe `patch` to `git apply --cached [--reverse] -` in `root`.
fn apply_cached_patch(root: &Path, patch: &str, reverse: bool) -> Result<(), String> {
    let mut cmd = Command::new("git");
    cmd.arg("apply").arg("--cached");
    if reverse {
        cmd.arg("--reverse");
    }
    cmd.arg("-")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to run git apply --cached: {e}"))?;

    // Write the patch on a side thread so a full stderr pipe can never
    // deadlock against a full stdin pipe; `wait_with_output` drains both
    // output pipes while the writer feeds stdin.
    let mut stdin = child.stdin.take().expect("stdin was piped");
    let patch_owned = patch.to_string();
    let writer = std::thread::spawn(move || {
        // A broken pipe here just means git rejected the patch early; the
        // real diagnosis is on stderr, collected below.
        let _ = stdin.write_all(patch_owned.as_bytes());
        let _ = stdin.flush();
    });

    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting for git apply --cached: {e}"))?;
    let _ = writer.join();

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            Err(format!("git apply --cached failed with {}", output.status))
        } else {
            Err(format!("git apply --cached failed: {stderr}"))
        }
    }
}

// ---------------------------------------------------------------------------
// File diff + hunk staging
// ---------------------------------------------------------------------------

/// Diff one path against the index (`staged == false`, i.e. working-tree
/// changes) or against `HEAD` (`staged == true`, i.e. what is staged).
///
/// Runs `git diff [--cached] -- <path>` in `root` and parses the result.
/// A binary file is returned as a [`FileDiff`] with `is_binary == true`
/// and no hunks. An empty diff (path unchanged, or unknown to git in a way
/// git treats as no-op) is an error, since callers asking for a file diff
/// to render/stage have nothing to act on.
pub fn file_diff(root: &Path, path: &str, staged: bool) -> Result<FileDiff, String> {
    let mut args: Vec<&str> = vec!["diff"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(path);
    let text = run_git(root, &args)?;
    if text.trim().is_empty() {
        return Err(format!(
            "no {} diff for {path}",
            if staged { "staged" } else { "unstaged" }
        ));
    }
    let mut files = parse_unified_diff(&text);
    if files.is_empty() {
        return Err(format!("could not parse diff for {path}"));
    }
    // `git diff -- <path>` yields one file; if a pathspec matched more,
    // prefer the exact path match over blindly taking the first.
    let index = files
        .iter()
        .position(|fd| fd.path == path)
        .unwrap_or(0);
    let mut fd = files.remove(index);
    if fd.path.is_empty() {
        fd.path = path.to_string();
    }
    Ok(fd)
}

/// Build a valid single-hunk patch: the file header verbatim, then exactly
/// one hunk. Suitable for `git apply --cached` (see [`stage_hunk`]).
///
/// Correctness notes:
/// * The hunk header's counts are recomputed from the body lines, so the
///   header always matches the lines actually present even if the source
///   diff was hand-edited or truncated.
/// * `old_start` / `new_start` are kept as git reported them. `git apply`
///   locates the context block itself and tolerates the offset that arises
///   when earlier hunks of the same file were not staged, so no start-line
///   adjustment is needed (or wanted — adjusting would break the context
///   match against the index version of the file).
/// * The patch always ends with a trailing newline, which `git apply`
///   requires to recognise the final line.
/// * If the [`FileDiff`] carries no `---`/`+++` header lines (e.g. it was
///   constructed by hand), they are synthesised from `old_path` / `path`.
pub fn hunk_patch(fd: &FileDiff, hunk_index: usize) -> Result<String, String> {
    if fd.is_binary {
        return Err(format!("{} is binary; hunks cannot be staged", fd.path));
    }
    let hunk = fd.hunks.get(hunk_index).ok_or_else(|| {
        format!(
            "hunk index {hunk_index} out of range for {} ({} hunks)",
            fd.path,
            fd.hunks.len()
        )
    })?;

    let mut patch = String::new();
    let has_old_header = fd.file_header.iter().any(|l| l.starts_with("--- "));
    let has_new_header = fd.file_header.iter().any(|l| l.starts_with("+++ "));
    if fd.file_header.is_empty() {
        patch.push_str(&format!("diff --git a/{0} b/{0}\n", fd.path));
    } else {
        for line in &fd.file_header {
            patch.push_str(line);
            patch.push('\n');
        }
    }
    if !has_old_header {
        match &fd.old_path {
            Some(old) => patch.push_str(&format!("--- a/{old}\n")),
            None => patch.push_str("--- /dev/null\n"),
        }
    }
    if !has_new_header {
        patch.push_str(&format!("+++ b/{}\n", fd.path));
    }

    // Rebuilt header: original starts, body-derived counts, original
    // section heading preserved.
    patch.push_str(&format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start,
        hunk.body_old_count(),
        hunk.new_start,
        hunk.body_new_count()
    ));
    if let Some(section) = hunk.section() {
        patch.push(' ');
        patch.push_str(section);
    }
    patch.push('\n');

    for line in &hunk.lines {
        patch.push(line.kind);
        patch.push_str(&line.text);
        patch.push('\n');
    }
    if !patch.ends_with('\n') {
        patch.push('\n');
    }
    Ok(patch)
}

/// Stage exactly one hunk of `fd` into the index (`git add -p` semantics),
/// leaving the file's other hunks unstaged in the working tree.
///
/// `fd` should come from an unstaged diff ([`file_diff`] with
/// `staged == false`). The single-hunk patch is piped to
/// `git apply --cached -`; context lines let git anchor the hunk in the
/// index version of the file, so no `--unidiff-zero` is needed. On failure
/// git's stderr is returned verbatim in the error.
pub fn stage_hunk(root: &Path, fd: &FileDiff, hunk_index: usize) -> Result<(), String> {
    let patch = hunk_patch(fd, hunk_index)?;
    apply_cached_patch(root, &patch, false)
}

/// Unstage exactly one hunk: the mirror of [`stage_hunk`].
///
/// `fd` should come from a staged diff ([`file_diff`] with
/// `staged == true`); its single-hunk patch is applied to the index in
/// reverse (`git apply --cached --reverse -`), returning that hunk to the
/// working tree while other staged hunks stay staged.
pub fn unstage_hunk(root: &Path, fd: &FileDiff, hunk_index: usize) -> Result<(), String> {
    let patch = hunk_patch(fd, hunk_index)?;
    apply_cached_patch(root, &patch, true)
}

// ---------------------------------------------------------------------------
// Merge conflicts
// ---------------------------------------------------------------------------

/// One merge conflict in a text file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Conflict {
    /// 0-based line index of the `<<<<<<<` marker.
    pub start_line: usize,
    /// Label after `<<<<<<<` (usually `HEAD` or a branch name; may be empty).
    pub ours_label: String,
    /// Label after `>>>>>>>` (usually the incoming branch/commit).
    pub theirs_label: String,
    /// Lines on our side, markers excluded.
    pub ours: Vec<String>,
    /// Common-ancestor lines when the file uses diff3 style
    /// (`|||||||` section); `None` for the default two-way style.
    pub base: Option<Vec<String>>,
    /// Lines on their side, markers excluded.
    pub theirs: Vec<String>,
}

/// How to resolve a conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Keep our side only.
    Ours,
    /// Keep their side only.
    Theirs,
    /// Keep ours followed by theirs (manual cleanup afterwards).
    Both,
    /// Keep the diff3 common-ancestor section. An error in
    /// [`resolve_conflict`] when the conflict has no base section; in
    /// [`resolve_all`] such conflicts resolve to nothing.
    Base,
}

/// Internal conflict with the line ranges resolution needs.
struct ConflictSpan {
    start_line: usize, // <<<<<<<
    end_line: usize,   // >>>>>>>
    ours_label: String,
    theirs_label: String,
    ours: Vec<String>,
    base: Option<Vec<String>>,
    theirs: Vec<String>,
}

/// True when `line` is a conflict marker of the given 7-char kind:
/// exactly the marker, or the marker followed by a space and a label.
/// Eight-or-more repeated characters (a nested/escaped marker in content)
/// deliberately do not count.
fn is_marker(line: &str, marker: &str) -> bool {
    match line.strip_prefix(marker) {
        Some("") => true,
        Some(rest) => rest.starts_with(' ') && !rest.starts_with("  "),
        None => false,
    }
}

/// Label text after a marker, trimmed (empty when absent).
fn marker_label(line: &str, marker: &str) -> String {
    line.strip_prefix(marker)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Scan `lines` for well-formed conflicts. A `<<<<<<<` that never reaches
/// its `=======` / `>>>>>>>` (truncated file, marker quoted in docs) is
/// skipped and scanning resumes after it, so one malformed marker cannot
/// hide later real conflicts.
fn conflict_spans(lines: &[&str]) -> Vec<ConflictSpan> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !is_marker(lines[i], "<<<<<<<") {
            i += 1;
            continue;
        }
        let start = i;
        let ours_label = marker_label(lines[i], "<<<<<<<");
        let mut ours: Vec<String> = Vec::new();
        let mut base: Option<Vec<String>> = None;
        let mut theirs: Vec<String> = Vec::new();
        // Phase: 0 = ours, 1 = base (diff3), 2 = theirs.
        let mut phase = 0u8;
        let mut theirs_label = String::new();
        let mut end: Option<usize> = None;
        let mut j = i + 1;
        while j < lines.len() {
            let line = lines[j];
            if phase == 0 && is_marker(line, "|||||||") {
                base = Some(Vec::new());
                phase = 1;
            } else if phase <= 1 && is_marker(line, "=======") {
                phase = 2;
            } else if phase == 2 && is_marker(line, ">>>>>>>") {
                theirs_label = marker_label(line, ">>>>>>>");
                end = Some(j);
                break;
            } else if is_marker(line, "<<<<<<<") {
                // A fresh start before this conflict closed: this one is
                // malformed; abandon it and let the outer scan retry at
                // the inner marker.
                break;
            } else {
                match phase {
                    0 => ours.push(line.to_string()),
                    1 => base
                        .as_mut()
                        .expect("base section opened before phase 1")
                        .push(line.to_string()),
                    _ => theirs.push(line.to_string()),
                }
            }
            j += 1;
        }
        match end {
            Some(end_line) => {
                spans.push(ConflictSpan {
                    start_line: start,
                    end_line,
                    ours_label,
                    theirs_label,
                    ours,
                    base,
                    theirs,
                });
                i = end_line + 1;
            }
            None => {
                // Malformed/unclosed: step past the start marker only, so
                // an inner well-formed conflict is still found.
                i = start + 1;
            }
        }
    }
    spans
}

/// Find every merge conflict in `text`, in order. Handles the default
/// two-way style and diff3 (`|||||||` base section). Malformed or
/// unclosed marker blocks are ignored safely.
pub fn parse_conflicts(text: &str) -> Vec<Conflict> {
    let lines: Vec<&str> = text.lines().collect();
    conflict_spans(&lines)
        .into_iter()
        .map(|span| Conflict {
            start_line: span.start_line,
            ours_label: span.ours_label,
            theirs_label: span.theirs_label,
            ours: span.ours,
            base: span.base,
            theirs: span.theirs,
        })
        .collect()
}

/// Lines a resolution substitutes for one conflict.
fn resolution_lines(span: &ConflictSpan, res: Resolution) -> Result<Vec<String>, String> {
    match res {
        Resolution::Ours => Ok(span.ours.clone()),
        Resolution::Theirs => Ok(span.theirs.clone()),
        Resolution::Both => {
            let mut both = span.ours.clone();
            both.extend(span.theirs.iter().cloned());
            Ok(both)
        }
        Resolution::Base => span.base.clone().ok_or_else(|| {
            "conflict has no base (diff3) section to resolve to".to_string()
        }),
    }
}

/// Reassemble `lines` honouring the original text's line ending and
/// trailing-newline presence, so resolving a conflict never reformats the
/// rest of the file.
fn reassemble(original: &str, lines: Vec<String>) -> String {
    let newline = if original.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = lines.join(newline);
    if original.ends_with('\n') && !out.is_empty() {
        out.push_str(newline);
    }
    out
}

/// Resolve the `index`-th conflict in `text`, returning the full new text
/// with that conflict block (markers included) replaced by the chosen
/// side(s). Other conflicts are left untouched. Errors when `index` is
/// out of range, or when [`Resolution::Base`] is requested for a conflict
/// without a diff3 base section.
pub fn resolve_conflict(text: &str, index: usize, res: Resolution) -> Result<String, String> {
    let lines: Vec<&str> = text.lines().collect();
    let spans = conflict_spans(&lines);
    let span = spans.get(index).ok_or_else(|| {
        format!(
            "conflict index {index} out of range ({} conflicts)",
            spans.len()
        )
    })?;
    let replacement = resolution_lines(span, res)?;
    let mut out: Vec<String> = lines[..span.start_line]
        .iter()
        .map(|l| l.to_string())
        .collect();
    out.extend(replacement);
    out.extend(lines[span.end_line + 1..].iter().map(|l| l.to_string()));
    Ok(reassemble(text, out))
}

/// Resolve every conflict in `text` the same way, returning the new text.
/// Text without conflicts is returned unchanged. [`Resolution::Base`] on a
/// conflict with no diff3 base section resolves that conflict to nothing
/// (there is no base text to keep); use [`resolve_conflict`] when that
/// case must be an error instead.
pub fn resolve_all(text: &str, res: Resolution) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let spans = conflict_spans(&lines);
    if spans.is_empty() {
        return text.to_string();
    }
    let mut out: Vec<String> = Vec::new();
    let mut cursor = 0;
    for span in &spans {
        out.extend(lines[cursor..span.start_line].iter().map(|l| l.to_string()));
        // Base-without-base-section is the only error case; in bulk mode
        // it contributes no lines (documented above).
        if let Ok(replacement) = resolution_lines(span, res) {
            out.extend(replacement);
        }
        cursor = span.end_line + 1;
    }
    out.extend(lines[cursor..].iter().map(|l| l.to_string()));
    reassemble(text, out)
}

/// Paths git currently reports as unmerged (conflicted) in `root`, via
/// `git diff --name-only --diff-filter=U`. Empty when the tree is clean
/// of conflicts.
pub fn conflicted_files(root: &Path) -> Result<Vec<String>, String> {
    let text = run_git(root, &["diff", "--name-only", "--diff-filter=U"])?;
    Ok(text
        .lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

// ---------------------------------------------------------------------------
// Tests (written, not run here — Michael's cadence: no cargo test until told)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &str = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,4 @@ fn main() {
 context
-old line
+new line
+added line
 tail
@@ -10 +10,2 @@
-old tail
+new tail
+extra
diff --git a/old_name.rs b/new_name.rs
similarity index 90%
rename from old_name.rs
rename to new_name.rs
--- a/old_name.rs
+++ b/new_name.rs
@@ -1 +1 @@
-a
+b
diff --git a/logo.png b/logo.png
index 3333333..4444444 100644
Binary files a/logo.png and b/logo.png differ
diff --git a/created.txt b/created.txt
new file mode 100644
index 0000000..5555555
--- /dev/null
+++ b/created.txt
@@ -0,0 +1,2 @@
+hello
+world
\\ No newline at end of file
";

    #[test]
    fn parses_multiple_files_rename_binary_and_new_file() {
        let files = parse_unified_diff(MULTI);
        assert_eq!(files.len(), 4);

        let main = &files[0];
        assert_eq!(main.path, "src/main.rs");
        assert_eq!(main.old_path.as_deref(), Some("src/main.rs"));
        assert!(!main.is_binary);
        assert_eq!(main.hunks.len(), 2);
        assert_eq!(main.added(), 5);
        assert_eq!(main.removed(), 2);
        assert_eq!(
            main.file_header,
            vec![
                "diff --git a/src/main.rs b/src/main.rs",
                "index 1111111..2222222 100644",
                "--- a/src/main.rs",
                "+++ b/src/main.rs",
            ]
        );

        let first = &main.hunks[0];
        assert_eq!(first.old_start, 1);
        assert_eq!(first.old_count, 3);
        assert_eq!(first.new_start, 1);
        assert_eq!(first.new_count, 4);
        assert_eq!(first.section(), Some("fn main() {"));
        assert_eq!(first.added(), 2);
        assert_eq!(first.removed(), 1);
        assert_eq!(first.label(), "@@ -1,3 +1,4 @@ (+2 -1)");
        assert_eq!(first.preview(2), " context\n-old line\n… (3 more lines)");
        assert_eq!(first.preview(0), "");

        // Omitted count defaults to 1.
        let second = &main.hunks[1];
        assert_eq!(second.old_start, 10);
        assert_eq!(second.old_count, 1);
        assert_eq!(second.new_count, 2);

        let renamed = &files[1];
        assert_eq!(renamed.path, "new_name.rs");
        assert_eq!(renamed.old_path.as_deref(), Some("old_name.rs"));
        assert!(renamed.is_rename());
        assert_eq!(renamed.hunks.len(), 1);

        let binary = &files[2];
        assert_eq!(binary.path, "logo.png");
        assert!(binary.is_binary);
        assert!(binary.hunks.is_empty());

        let created = &files[3];
        assert_eq!(created.path, "created.txt");
        assert_eq!(created.old_path, None);
        assert!(created.is_new_file());
        assert_eq!(created.hunks.len(), 1);
        let last = created.hunks[0].lines.last().unwrap();
        assert_eq!(last.kind, '\\');
        assert_eq!(last.text, " No newline at end of file");
    }

    #[test]
    fn deleted_file_keeps_path_and_marks_deleted() {
        let text = "\
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 5555555..0000000
--- a/gone.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-bye
-now
";
        let files = parse_unified_diff(text);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "gone.txt");
        assert!(files[0].is_deleted_file());
        assert_eq!(files[0].removed(), 2);
    }

    #[test]
    fn hunk_patch_is_exact_single_hunk_with_trailing_newline() {
        let files = parse_unified_diff(MULTI);
        let patch = hunk_patch(&files[0], 1).unwrap();
        let expected = "\
diff --git a/src/main.rs b/src/main.rs
index 1111111..2222222 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -10,1 +10,2 @@
-old tail
+new tail
+extra
";
        assert_eq!(patch, expected);
        assert!(patch.ends_with('\n'));
        // Only the chosen hunk is present.
        assert!(!patch.contains("old line"));
    }

    #[test]
    fn hunk_patch_recomputes_counts_and_keeps_section() {
        // Header counts deliberately wrong; body wins.
        let text = "\
diff --git a/f.rs b/f.rs
--- a/f.rs
+++ b/f.rs
@@ -5,99 +5,99 @@ fn thing() {
 ctx
-a
+b
";
        let files = parse_unified_diff(text);
        // Note: the parser trusts header counts for body consumption, so
        // hand-build the FileDiff the way a truncated source would look.
        let mut fd = files[0].clone();
        fd.hunks[0].lines.truncate(3);
        let patch = hunk_patch(&fd, 0).unwrap();
        assert!(patch.contains("@@ -5,2 +5,2 @@ fn thing() {\n"));
    }

    #[test]
    fn hunk_patch_errors_on_binary_and_bad_index() {
        let files = parse_unified_diff(MULTI);
        assert!(hunk_patch(&files[2], 0).is_err()); // binary
        assert!(hunk_patch(&files[0], 99).is_err()); // out of range
    }

    #[test]
    fn hunk_patch_synthesises_missing_headers() {
        let fd = FileDiff {
            path: "x.rs".to_string(),
            old_path: Some("x.rs".to_string()),
            hunks: vec![Hunk {
                header: "@@ -1,1 +1,1 @@".to_string(),
                old_start: 1,
                old_count: 1,
                new_start: 1,
                new_count: 1,
                lines: vec![
                    DiffLine {
                        kind: '-',
                        text: "a".to_string(),
                    },
                    DiffLine {
                        kind: '+',
                        text: "b".to_string(),
                    },
                ],
            }],
            is_binary: false,
            file_header: Vec::new(),
        };
        let patch = hunk_patch(&fd, 0).unwrap();
        assert_eq!(
            patch,
            "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,1 @@\n-a\n+b\n"
        );
    }

    const CONFLICTED: &str = "\
before
<<<<<<< HEAD
ours one
ours two
=======
theirs one
>>>>>>> feature-branch
middle
<<<<<<< HEAD
ours again
||||||| merged common ancestors
base line
=======
theirs again
>>>>>>> other
after
";

    #[test]
    fn parses_conflicts_including_diff3() {
        let conflicts = parse_conflicts(CONFLICTED);
        assert_eq!(conflicts.len(), 2);

        assert_eq!(conflicts[0].start_line, 1);
        assert_eq!(conflicts[0].ours_label, "HEAD");
        assert_eq!(conflicts[0].theirs_label, "feature-branch");
        assert_eq!(conflicts[0].ours, vec!["ours one", "ours two"]);
        assert_eq!(conflicts[0].base, None);
        assert_eq!(conflicts[0].theirs, vec!["theirs one"]);

        assert_eq!(conflicts[1].start_line, 8);
        assert_eq!(conflicts[1].ours, vec!["ours again"]);
        assert_eq!(
            conflicts[1].base.as_deref(),
            Some(["base line".to_string()].as_slice())
        );
        assert_eq!(conflicts[1].theirs, vec!["theirs again"]);
    }

    #[test]
    fn resolves_each_mode() {
        let ours = resolve_conflict(CONFLICTED, 0, Resolution::Ours).unwrap();
        assert!(ours.starts_with("before\nours one\nours two\nmiddle\n"));
        // Second conflict untouched.
        assert!(ours.contains("<<<<<<< HEAD"));

        let theirs = resolve_conflict(CONFLICTED, 0, Resolution::Theirs).unwrap();
        assert!(theirs.starts_with("before\ntheirs one\nmiddle\n"));

        let both = resolve_conflict(CONFLICTED, 0, Resolution::Both).unwrap();
        assert!(both.starts_with("before\nours one\nours two\ntheirs one\nmiddle\n"));

        let base = resolve_conflict(CONFLICTED, 1, Resolution::Base).unwrap();
        assert!(base.ends_with("middle\nbase line\nafter\n"));

        // Base on a two-way conflict is an error, not a guess.
        assert!(resolve_conflict(CONFLICTED, 0, Resolution::Base).is_err());
        // Out-of-range index is an error.
        assert!(resolve_conflict(CONFLICTED, 7, Resolution::Ours).is_err());
    }

    #[test]
    fn resolve_all_and_trailing_newline_preserved() {
        let resolved = resolve_all(CONFLICTED, Resolution::Theirs);
        assert_eq!(
            resolved,
            "before\ntheirs one\nmiddle\ntheirs again\nafter\n"
        );
        // No conflicts: byte-identical passthrough.
        let clean = "just\ntext\n";
        assert_eq!(resolve_all(clean, Resolution::Ours), clean);
        // No trailing newline stays that way.
        let no_eol = "<<<<<<< HEAD\na\n=======\nb\n>>>>>>> x";
        assert_eq!(resolve_all(no_eol, Resolution::Ours), "a");
    }

    #[test]
    fn malformed_inputs_are_safe() {
        // Unclosed conflict: ignored, no panic.
        assert!(parse_conflicts("<<<<<<< HEAD\nnever closed\n").is_empty());
        // Missing ======= separator.
        assert!(parse_conflicts("<<<<<<< HEAD\na\n>>>>>>> x\n").is_empty());
        // Eight-char markers are content, not conflicts.
        assert!(
            parse_conflicts("<<<<<<<< HEAD\na\n========\nb\n>>>>>>>> x\n").is_empty()
        );
        // A malformed block does not hide a later real conflict.
        let text = "<<<<<<< HEAD\nbroken\n<<<<<<< HEAD\ngood ours\n=======\ngood theirs\n>>>>>>> y\n";
        let conflicts = parse_conflicts(text);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].ours, vec!["good ours"]);

        // Garbage diff text parses to nothing rather than panicking.
        assert!(parse_unified_diff("").is_empty());
        assert!(parse_unified_diff("not a diff\nat all\n").is_empty());
        // Truncated hunk body: lines present are kept.
        let truncated = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,5 +1,5 @@\n only\n";
        let files = parse_unified_diff(truncated);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].hunks[0].lines.len(), 1);
    }

    #[test]
    fn quoted_paths_and_plain_unified_diff() {
        let quoted = "diff --git \"a/sp ace.rs\" \"b/sp ace.rs\"\n--- \"a/sp ace.rs\"\n+++ \"b/sp ace.rs\"\n@@ -1 +1 @@\n-a\n+b\n";
        let files = parse_unified_diff(quoted);
        assert_eq!(files[0].path, "sp ace.rs");

        let plain = "--- a/f.rs\t2026-01-01\n+++ b/f.rs\t2026-01-02\n@@ -1 +1 @@\n-a\n+b\n";
        let files = parse_unified_diff(plain);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "f.rs");
        assert_eq!(files[0].hunks[0].added(), 1);
    }
}
