//! Tasks system (UE-289): VS Code-compatible `tasks.json` support from one
//! shared core, so the TUI and the desktop surface list, run, and report
//! problems for the exact same tasks.
//!
//! What lives here:
//! - [`parse_tasks`] — `tasks.json` in JSONC form (`//` and `/* */`
//!   comments and trailing commas are tolerated), accepting either the
//!   canonical `{"tasks": [...]}` object or a bare array.
//! - [`discover`] — find task files under a workspace root
//!   (`.termed/tasks.json` first, then `.vscode/tasks.json`).
//! - [`shell_line`] — render a task as one POSIX shell line the surfaces'
//!   existing terminal/task runner can execute, with correct quoting,
//!   `cwd`, environment, and `${workspaceFolder}` substitution.
//! - [`match_problems`] — problem matchers (`$rustc`, `$tsc`, `$gcc`,
//!   `$python`, plus a generic `file:line:col: severity: message`
//!   fallback) that turn captured task output into navigable problems.
//! - [`builtin_tasks`] — zero-config tasks detected from the workspace
//!   itself (Cargo, npm/pnpm/yarn/bun scripts, Make targets, pytest).
//! - [`resolve_order`] — `dependsOn` topological ordering with cycle
//!   detection, so composite tasks run their prerequisites first.
//! - [`WatchSpec`] / [`FileWatcher`] — watch mode (UE-340): a task may
//!   declare `watch` globs in tasks.json (or take builtin defaults per
//!   toolchain); the watcher is a poll-based mtime/size snapshot diff
//!   with debounce, so surfaces re-run the task when sources change.
//!   `isBackground` tasks are flagged on [`Task::is_background`].
//! - [`TaskOutputChannel`] — a bounded ring buffer of one task's output
//!   lines (streaming-chunk aware) whose problems are parsed on demand
//!   through the same matchers, for background/watch output panes.
//!
//! This module never spawns processes; it describes argv/shell lines and
//! parses output, leaving execution and permission prompts to the surfaces.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// One runnable task, normalized from `tasks.json` or builtin detection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Task {
    /// Display name (`label` in tasks.json). Unique within a file by
    /// convention; `dependsOn` refers to tasks by this name.
    pub label: String,
    /// Program to run (or, when `args` is empty and this contains
    /// whitespace, a shell fragment — see [`shell_line`]).
    pub command: String,
    /// Arguments, already split. Each is shell-quoted by [`shell_line`].
    pub args: Vec<String>,
    /// Working directory (`options.cwd`), if the task overrides it.
    pub cwd: Option<String>,
    /// Task group: `"build"`, `"test"`, or `""` for ungrouped. Accepts
    /// both the string form and `{ "kind": "build", "isDefault": true }`.
    pub group: String,
    /// Human-readable detail line (`detail` in tasks.json), may be empty.
    pub detail: String,
    /// Environment variables (`options.env`), in file order. Names that
    /// are not valid shell identifiers are skipped by [`shell_line`].
    pub env: Vec<(String, String)>,
    /// Problem matcher name, e.g. `"$rustc"`; empty means generic.
    pub problem_matcher: String,
    /// Labels of tasks that must run before this one (`dependsOn`).
    pub depends_on: Vec<String>,
    /// `isBackground` in tasks.json: a long-running task (dev server,
    /// compiler in watch mode) the surface keeps running and reports
    /// output from instead of waiting for it to exit.
    pub is_background: bool,
    /// Watch spec from the tasks.json `watch` field, when declared.
    /// `None` means "not declared" — surfaces can still watch the task
    /// via [`Task::effective_watch`], which falls back to builtin
    /// defaults for the task's toolchain. Builtin tasks always carry
    /// `Some` defaults.
    pub watch: Option<WatchSpec>,
}

impl Task {
    /// A minimal task with no args/cwd/env; fill the rest as needed.
    pub fn new(label: impl Into<String>, command: impl Into<String>) -> Self {
        Task {
            label: label.into(),
            command: command.into(),
            ..Task::default()
        }
    }

    /// One-line display: `label — detail` when a detail exists.
    pub fn display(&self) -> String {
        if self.detail.is_empty() {
            self.label.clone()
        } else {
            format!("{} — {}", self.label, self.detail)
        }
    }

    /// True when the task explicitly declares watch globs.
    pub fn is_watchable(&self) -> bool {
        self.watch
            .as_ref()
            .is_some_and(|spec| !spec.globs.is_empty())
    }

    /// The watch spec to actually use: the declared one when it has
    /// globs, otherwise builtin defaults for the task's command /
    /// problem matcher (keeping a declared debounce when present).
    /// Always returns a spec with non-empty globs, so any task can be
    /// put in watch mode.
    pub fn effective_watch(&self) -> WatchSpec {
        match &self.watch {
            Some(spec) if !spec.globs.is_empty() => spec.clone(),
            Some(spec) => WatchSpec {
                globs: builtin_watch_spec(&self.command, &self.problem_matcher).globs,
                debounce_ms: spec.debounce_ms,
            },
            None => builtin_watch_spec(&self.command, &self.problem_matcher),
        }
    }
}

/// Default debounce for watch re-runs, in milliseconds.
pub const DEFAULT_WATCH_DEBOUNCE_MS: u64 = 300;
/// Upper bound accepted for a declared debounce (one minute).
pub const MAX_WATCH_DEBOUNCE_MS: u64 = 60_000;

/// What to watch for a task in watch mode: path globs relative to the
/// workspace root plus the debounce applied between re-runs.
///
/// Parsed from the tasks.json `watch` field, which accepts:
/// - `true` — builtin defaults for the task's toolchain;
/// - `false` / absent — not declared (`Task::watch == None`);
/// - `"src/**/*.rs"` or `["src/**/*.rs", "Cargo.toml"]` — globs with
///   the default debounce;
/// - `{"globs": [...], "debounceMs": 500}` — explicit form (aliases:
///   `files`/`include`/`patterns`/`glob`/`paths` for the list,
///   `debounce_ms`/`debounce`/`delayMs` for the number,
///   `{"enabled": false}` to opt out). An object with no globs takes
///   the builtin glob defaults and keeps its debounce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSpec {
    /// Globs relative to the workspace root, e.g. `"src/**/*.rs"`.
    /// See [`glob_match`] for the supported syntax.
    pub globs: Vec<String>,
    /// Minimum milliseconds between watch-triggered re-runs; changes
    /// inside the window coalesce into one trailing re-run.
    pub debounce_ms: u64,
}

impl Default for WatchSpec {
    fn default() -> Self {
        WatchSpec {
            globs: Vec::new(),
            debounce_ms: DEFAULT_WATCH_DEBOUNCE_MS,
        }
    }
}

impl WatchSpec {
    /// A spec from globs (trimmed, empties dropped, duplicates removed,
    /// order preserved) with the default debounce.
    pub fn new(globs: Vec<String>) -> Self {
        let mut cleaned: Vec<String> = Vec::new();
        for glob in globs {
            let glob = glob.trim().to_string();
            if !glob.is_empty() && !cleaned.contains(&glob) {
                cleaned.push(glob);
            }
        }
        WatchSpec {
            globs: cleaned,
            debounce_ms: DEFAULT_WATCH_DEBOUNCE_MS,
        }
    }

    /// Builder: set the debounce, clamped to
    /// `0..=MAX_WATCH_DEBOUNCE_MS`.
    pub fn with_debounce_ms(mut self, debounce_ms: u64) -> Self {
        self.debounce_ms = debounce_ms.min(MAX_WATCH_DEBOUNCE_MS);
        self
    }

    /// True when `rel_path` (relative to the workspace root) matches
    /// any of this spec's globs.
    pub fn matches_path(&self, rel_path: &Path) -> bool {
        let rel = rel_path.to_string_lossy().replace('\\', "/");
        self.globs.iter().any(|glob| glob_match(glob, &rel))
    }
}

/// Builtin watch defaults for a toolchain, chosen by command first and
/// problem matcher second: cargo/rustc watches `**/*.rs` + `Cargo.toml`,
/// node-family and `$tsc` watch TS/JS/CSS/HTML sources + `package.json`,
/// make/gcc watch C/C++ sources + `Makefile`, python/pytest watch
/// `**/*.py`, go and dotnet and java/maven/gradle likewise, and
/// anything else watches `**/*` (the watcher's excluded directories
/// keep that sane).
pub fn builtin_watch_spec(command: &str, problem_matcher: &str) -> WatchSpec {
    let first_token = command.split_whitespace().next().unwrap_or("");
    let cmd = first_token
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let matcher = problem_matcher
        .trim()
        .trim_start_matches('$')
        .to_ascii_lowercase();
    let globs: &[&str] = match (cmd.as_str(), matcher.as_str()) {
        ("cargo" | "rustc", _) | (_, "rustc" | "cargo") => &["**/*.rs", "Cargo.toml"],
        ("npm" | "yarn" | "pnpm" | "bun" | "node" | "deno", _) | (_, "tsc") => &[
            "**/*.ts",
            "**/*.tsx",
            "**/*.js",
            "**/*.jsx",
            "**/*.mjs",
            "**/*.cjs",
            "**/*.css",
            "**/*.html",
            "package.json",
        ],
        ("make" | "gmake" | "gcc" | "g++" | "clang" | "clang++" | "cc", _)
        | (_, "gcc" | "g++" | "clang" | "clang++") => &[
            "**/*.c", "**/*.h", "**/*.cpp", "**/*.cc", "**/*.cxx", "**/*.hpp", "Makefile",
        ],
        ("python" | "python3" | "pytest", _) | (_, "python") => &["**/*.py", "pyproject.toml"],
        ("go", _) => &["**/*.go", "go.mod"],
        ("dotnet", _) => &["**/*.cs", "**/*.csproj", "**/*.sln"],
        ("java" | "mvn" | "gradle" | "gradlew", _) => &["**/*.java", "pom.xml", "build.gradle"],
        _ => &["**/*"],
    };
    WatchSpec::new(globs.iter().map(|g| g.to_string()).collect())
}

/// Parse the tasks.json `watch` value (see [`WatchSpec`] for the
/// accepted forms). `command`/`problem_matcher` supply builtin
/// defaults for `true` and for objects without globs.
fn parse_watch_spec(
    value: Option<&serde_json::Value>,
    command: &str,
    problem_matcher: &str,
) -> Option<WatchSpec> {
    match value {
        None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => None,
        Some(serde_json::Value::Bool(true)) => Some(builtin_watch_spec(command, problem_matcher)),
        Some(serde_json::Value::String(_)) | Some(serde_json::Value::Array(_)) => {
            let spec = WatchSpec::new(string_list(value));
            if spec.globs.is_empty() {
                None
            } else {
                Some(spec)
            }
        }
        Some(serde_json::Value::Object(obj)) => {
            if obj.get("enabled").and_then(|v| v.as_bool()) == Some(false) {
                return None;
            }
            let globs = ["globs", "files", "include", "patterns", "glob", "paths"]
                .iter()
                .find_map(|key| obj.get(*key))
                .map(|v| string_list(Some(v)))
                .unwrap_or_default();
            let debounce_ms = ["debounceMs", "debounce_ms", "debounce", "delayMs"]
                .iter()
                .find_map(|key| obj.get(*key))
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_f64().map(|f| f.round().max(0.0) as u64))
                });
            let spec = if globs.is_empty() {
                builtin_watch_spec(command, problem_matcher)
            } else {
                WatchSpec::new(globs)
            };
            Some(match debounce_ms {
                Some(ms) => spec.with_debounce_ms(ms),
                None => spec,
            })
        }
        Some(_) => None,
    }
}

/// Match a workspace-relative `path` against one watch `pattern`.
///
/// Supported syntax (paths use `/` separators; `\` is normalized):
/// - `*` — any run of characters within one path segment;
/// - `?` — one character within a segment;
/// - `**` as a whole segment — zero or more whole segments, so
///   `src/**/*.rs` also matches `src/main.rs`;
/// - `{rs,toml}` — alternation, expanded before matching;
/// - a pattern with no `/` (e.g. `*.rs`, `Cargo.toml`, `Makefile`)
///   matches the file name at any depth, gitignore-style;
/// - a trailing `/` means everything under that directory (`src/`).
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let mut pattern = pattern.trim().replace('\\', "/");
    if let Some(stripped) = pattern.strip_prefix("./") {
        pattern = stripped.to_string();
    }
    if pattern.ends_with('/') {
        pattern.push_str("**");
    }
    let path = path.replace('\\', "/");
    let path = path
        .strip_prefix("./")
        .unwrap_or(&path)
        .trim_start_matches('/');
    if pattern.is_empty() || path.is_empty() {
        return false;
    }
    expand_braces(&pattern)
        .iter()
        .any(|expanded| glob_match_expanded(expanded, path))
}

fn glob_match_expanded(pattern: &str, path: &str) -> bool {
    let pat_segments: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path_segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if pat_segments.is_empty() || path_segments.is_empty() {
        return false;
    }
    if pat_segments.len() == 1 {
        // No slash: match the file name at any depth.
        let name = path_segments[path_segments.len() - 1];
        return pat_segments[0] == "**" || segment_match(pat_segments[0], name);
    }
    match_segments(&pat_segments, &path_segments)
}

fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        if pattern.len() == 1 {
            return true;
        }
        // `**` consumes zero or more whole segments.
        return (0..=path.len()).any(|skip| match_segments(&pattern[1..], &path[skip..]));
    }
    if path.is_empty() {
        return false;
    }
    segment_match(pattern[0], path[0]) && match_segments(&pattern[1..], &path[1..])
}

/// Wildcard match within one path segment: `*` any run, `?` one char.
fn segment_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    // dp[i][j]: pat[..i] matches text[..j].
    let mut dp = vec![vec![false; text.len() + 1]; pat.len() + 1];
    dp[0][0] = true;
    for i in 1..=pat.len() {
        if pat[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    for i in 1..=pat.len() {
        for j in 1..=text.len() {
            dp[i][j] = match pat[i - 1] {
                '*' => dp[i - 1][j] || dp[i][j - 1],
                '?' => dp[i - 1][j - 1],
                c => c == text[j - 1] && dp[i - 1][j - 1],
            };
        }
    }
    dp[pat.len()][text.len()]
}

/// Expand `{a,b}` alternations (nesting allowed), capped at 64
/// expansions so a pathological pattern cannot blow up matching.
fn expand_braces(pattern: &str) -> Vec<String> {
    let mut out = vec![pattern.to_string()];
    loop {
        let mut next: Vec<String> = Vec::new();
        let mut expanded_any = false;
        for pat in out {
            match expand_first_brace(&pat) {
                Some(expansions) => {
                    expanded_any = true;
                    next.extend(expansions);
                }
                None => next.push(pat),
            }
        }
        out = next;
        if !expanded_any || out.len() >= 64 {
            break;
        }
    }
    out.truncate(64);
    out
}

fn expand_first_brace(pattern: &str) -> Option<Vec<String>> {
    let open = pattern.find('{')?;
    let mut depth = 0usize;
    let mut close = None;
    for (idx, ch) in pattern[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let inside = &pattern[open + 1..close];
    // Split on top-level commas only.
    let mut parts: Vec<&str> = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in inside.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&inside[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&inside[start..]);
    if parts.len() < 2 {
        return None;
    }
    Some(
        parts
            .iter()
            .map(|part| format!("{}{}{}", &pattern[..open], part, &pattern[close + 1..]))
            .collect(),
    )
}

/// One problem extracted from task output by a problem matcher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Problem {
    /// File path as printed by the tool (may be relative or empty for
    /// location-less diagnostics).
    pub path: String,
    /// 1-based line, or 0 when unknown.
    pub line: usize,
    /// 1-based column, or 0 when unknown.
    pub column: usize,
    /// `"error"`, `"warning"`, `"info"`, or `"note"` (lowercase).
    pub severity: String,
    /// Diagnostic message text.
    pub message: String,
}

impl Problem {
    /// `path:line:col: severity: message`, omitting unknown parts.
    pub fn label(&self) -> String {
        let mut out = String::new();
        if !self.path.is_empty() {
            out.push_str(&self.path);
            if self.line > 0 {
                out.push_str(&format!(":{}", self.line));
                if self.column > 0 {
                    out.push_str(&format!(":{}", self.column));
                }
            }
            out.push_str(": ");
        }
        if !self.severity.is_empty() {
            out.push_str(&self.severity);
            out.push_str(": ");
        }
        out.push_str(&self.message);
        out
    }

    /// True for errors (the problems that should fail a task run).
    pub fn is_error(&self) -> bool {
        self.severity == "error"
    }
}

// ---------------------------------------------------------------------------
// tasks.json parsing (JSONC)
// ---------------------------------------------------------------------------

/// Strip `//` line comments and `/* */` block comments that appear
/// outside string literals, preserving newlines (so error line numbers
/// from the JSON parser still match the original file) and leaving
/// string contents — including `//` inside URLs — untouched.
fn strip_jsonc_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            // Copy the whole UTF-8 sequence verbatim; only `"` and `\`
            // are significant and both are ASCII, so byte copying is safe
            // as long as we never split a multi-byte sequence. We copy
            // byte-by-byte into a Vec-backed String via push of chars
            // decoded from the original str instead.
            let ch_len = utf8_len(b);
            out.push_str(&text[i..i + ch_len]);
            if b == b'\\' && i + ch_len < bytes.len() {
                let esc_len = utf8_len(bytes[i + ch_len]);
                out.push_str(&text[i + ch_len..i + ch_len + esc_len]);
                i += ch_len + esc_len;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += ch_len;
            continue;
        }
        match b {
            b'"' => {
                in_string = true;
                out.push('"');
                i += 1;
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                // Line comment: blank it out, keep the newline.
                while i < bytes.len() && bytes[i] != b'\n' {
                    out.push(' ');
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                out.push_str("  ");
                i += 2;
                while i < bytes.len()
                    && !(bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/')
                {
                    out.push(if bytes[i] == b'\n' { '\n' } else { ' ' });
                    i += 1;
                }
                if i < bytes.len() {
                    out.push_str("  ");
                    i += 2;
                }
            }
            _ => {
                let ch_len = utf8_len(b);
                out.push_str(&text[i..i + ch_len]);
                i += ch_len;
            }
        }
    }
    out
}

/// Length of the UTF-8 sequence starting with lead byte `b`
/// (1 for ASCII and for stray continuation bytes).
fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else if b >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

/// Remove trailing commas (`,` immediately before `}` or `]`, ignoring
/// whitespace) outside string literals — JSONC allows them, serde_json
/// does not.
fn strip_trailing_commas(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            let ch_len = utf8_len(b);
            out.push_str(&text[i..i + ch_len]);
            if b == b'\\' && i + ch_len < bytes.len() {
                let esc_len = utf8_len(bytes[i + ch_len]);
                out.push_str(&text[i + ch_len..i + ch_len + esc_len]);
                i += ch_len + esc_len;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += ch_len;
            continue;
        }
        match b {
            b'"' => {
                in_string = true;
                out.push('"');
                i += 1;
            }
            b',' => {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'}' || bytes[j] == b']') {
                    out.push(' ');
                } else {
                    out.push(',');
                }
                i += 1;
            }
            _ => {
                let ch_len = utf8_len(b);
                out.push_str(&text[i..i + ch_len]);
                i += ch_len;
            }
        }
    }
    out
}

fn as_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn string_list(v: Option<&serde_json::Value>) -> Vec<String> {
    match v {
        Some(serde_json::Value::Array(items)) => items.iter().filter_map(as_string).collect(),
        Some(other) => as_string(other).into_iter().collect(),
        None => Vec::new(),
    }
}

/// Parse one task object. Returns `None` for entries with neither a
/// command nor a recognizable `type`/`script` pair (e.g. pure
/// `dependsOn` composites still parse — they get an empty command and
/// exist so [`resolve_order`] can walk through them).
fn parse_one_task(v: &serde_json::Value, index: usize) -> Option<Task> {
    let obj = v.as_object()?;
    let get = |k: &str| obj.get(k);

    let mut command = get("command").and_then(as_string).unwrap_or_default();
    let mut args = string_list(get("args"));

    // VS Code's typed tasks: { "type": "npm", "script": "build" } and
    // friends carry no explicit command.
    if command.is_empty() {
        let ty = get("type").and_then(as_string).unwrap_or_default();
        let script = get("script").and_then(as_string);
        match (ty.as_str(), script) {
            ("npm" | "yarn" | "pnpm" | "bun", Some(script)) => {
                command = ty;
                if args.is_empty() {
                    args = vec!["run".to_string(), script];
                }
            }
            ("gulp" | "grunt" | "jake", Some(script)) => {
                command = ty;
                if args.is_empty() {
                    args = vec![script];
                }
            }
            _ => {}
        }
    }

    let depends_on: Vec<String> = match get("dependsOn") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Object(o) => o.get("label").and_then(as_string),
                _ => None,
            })
            .collect(),
        Some(other) => as_string(other).into_iter().collect(),
        None => Vec::new(),
    };

    if command.is_empty() && depends_on.is_empty() {
        return None;
    }

    let label = get("label")
        .and_then(as_string)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if command.is_empty() {
                format!("task {}", index + 1)
            } else if args.is_empty() {
                command.clone()
            } else {
                format!("{} {}", command, args.join(" "))
            }
        });

    let group = match get("group") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Object(o)) => o.get("kind").and_then(as_string).unwrap_or_default(),
        _ => String::new(),
    };

    let options = get("options").and_then(|o| o.as_object());
    let cwd = options
        .and_then(|o| o.get("cwd"))
        .and_then(as_string)
        .or_else(|| get("cwd").and_then(as_string))
        .filter(|s| !s.is_empty());
    let env_obj = options
        .and_then(|o| o.get("env"))
        .or_else(|| get("env"))
        .and_then(|e| e.as_object());
    let env: Vec<(String, String)> = env_obj
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| as_string(v).map(|v| (k.clone(), v)))
                .collect()
        })
        .unwrap_or_default();

    let problem_matcher = match get("problemMatcher") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(items)) => items
            .first()
            .map(|first| match first {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Object(o) => o
                    .get("base")
                    .and_then(as_string)
                    .or_else(|| o.get("owner").and_then(as_string))
                    .unwrap_or_default(),
                _ => String::new(),
            })
            .unwrap_or_default(),
        Some(serde_json::Value::Object(o)) => o
            .get("base")
            .and_then(as_string)
            .or_else(|| o.get("owner").and_then(as_string))
            .unwrap_or_default(),
        _ => String::new(),
    };

    let watch = parse_watch_spec(
        get("watch").or_else(|| options.and_then(|o| o.get("watch"))),
        &command,
        &problem_matcher,
    );
    let is_background = get("isBackground")
        .and_then(|v| v.as_bool())
        .or_else(|| get("background").and_then(|v| v.as_bool()))
        .unwrap_or(false);

    Some(Task {
        label,
        command,
        args,
        cwd,
        group,
        detail: get("detail").and_then(as_string).unwrap_or_default(),
        env,
        problem_matcher,
        depends_on,
        is_background,
        watch,
    })
}

/// Parse `tasks.json` text (JSONC: comments and trailing commas allowed).
///
/// Accepts the canonical `{"version": "2.0.0", "tasks": [...]}` object or
/// a bare array of task objects. Entries with no command and no
/// `dependsOn` are skipped; a file with no `tasks` array is an error.
pub fn parse_tasks(text: &str) -> Result<Vec<Task>, String> {
    let cleaned = strip_trailing_commas(&strip_jsonc_comments(text));
    let value: serde_json::Value =
        serde_json::from_str(&cleaned).map_err(|e| format!("tasks.json: {e}"))?;
    let items = match &value {
        serde_json::Value::Array(items) => items.clone(),
        serde_json::Value::Object(obj) => match obj.get("tasks") {
            Some(serde_json::Value::Array(items)) => items.clone(),
            Some(_) => return Err("tasks.json: \"tasks\" is not an array".to_string()),
            None => return Err("tasks.json: no \"tasks\" array".to_string()),
        },
        _ => return Err("tasks.json: expected an object or array".to_string()),
    };
    Ok(items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| parse_one_task(item, i))
        .collect())
}

/// Discover task files under `root`: `.termed/tasks.json` first (the
/// native location wins the listing order), then `.vscode/tasks.json`.
/// Files that are missing, unreadable, or unparseable are skipped — a
/// broken tasks.json must not take the whole task list down with it.
pub fn discover(root: &Path) -> Vec<(PathBuf, Vec<Task>)> {
    let mut out = Vec::new();
    for rel in [".termed/tasks.json", ".vscode/tasks.json"] {
        let path = root.join(rel);
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(tasks) = parse_tasks(&text) {
                out.push((path, tasks));
            }
        }
    }
    out
}

/// All tasks from every discovered file, flattened in discovery order.
pub fn discover_all(root: &Path) -> Vec<Task> {
    discover(root)
        .into_iter()
        .flat_map(|(_, tasks)| tasks)
        .collect()
}

// ---------------------------------------------------------------------------
// Shell rendering
// ---------------------------------------------------------------------------

/// True when `name` is a valid POSIX shell variable name
/// (`[A-Za-z_][A-Za-z0-9_]*`).
fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// POSIX single-quote escaping: tokens made only of shell-safe
/// characters pass through bare; everything else is single-quoted with
/// embedded quotes escaped as `'\''`. Empty tokens become `''`.
pub fn shell_quote(token: &str) -> String {
    let safe = !token.is_empty()
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if safe {
        return token.to_string();
    }
    format!("'{}'", token.replace('\'', "'\\''"))
}

/// Substitute the variables this core knows about. `${workspaceFolder}`
/// (and the legacy `${workspaceRoot}`) become `root`; every other
/// `${...}` variable (e.g. `${file}`, `${lineNumber}`) is left as-is
/// for the surface, which knows the active editor, to expand.
fn substitute(text: &str, root: &Path) -> String {
    let root_str = root.to_string_lossy();
    text.replace("${workspaceFolder}", &root_str)
        .replace("${workspaceRoot}", &root_str)
}

/// Render `task` as a single POSIX shell line:
///
/// ```text
/// cd '<cwd>' && VAR='value' command 'arg one' arg2
/// ```
///
/// - `cwd` (after substitution) becomes a `cd ... &&` prefix when set.
/// - Environment entries with valid names become `VAR='value'` prefixes;
///   invalid names are skipped rather than emitted into the shell.
/// - Command and args are single-quote escaped via [`shell_quote`].
///   Exception: when `args` is empty and `command` contains whitespace,
///   the command is treated as a shell fragment and emitted verbatim —
///   that is how VS Code `type: "shell"` tasks such as
///   `"command": "cargo build --release"` are meant to run. Tasks that
///   need literal quoting should pass `args`.
/// - `${workspaceFolder}` is substituted with `root` everywhere
///   (command, args, cwd, env values); other `${...}` variables are
///   left untouched for the surface to expand.
pub fn shell_line(task: &Task, root: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();

    if let Some(cwd) = &task.cwd {
        let cwd = substitute(cwd, root);
        if !cwd.trim().is_empty() {
            parts.push(format!("cd {} &&", shell_quote(&cwd)));
        }
    }

    let mut line = String::new();
    for (name, value) in &task.env {
        if valid_env_name(name) {
            line.push_str(&format!(
                "{}={} ",
                name,
                shell_quote(&substitute(value, root))
            ));
        }
    }

    let command = substitute(&task.command, root);
    if task.args.is_empty() && command.chars().any(char::is_whitespace) {
        line.push_str(&command);
    } else {
        line.push_str(&shell_quote(&command));
        for arg in &task.args {
            line.push(' ');
            line.push_str(&shell_quote(&substitute(arg, root)));
        }
    }
    parts.push(line);
    parts.join(" ")
}

/// Tasks in dependency order for running `label`: every `dependsOn`
/// prerequisite (transitively, depth-first, each once) followed by the
/// task itself. Composite tasks with an empty command are included so
/// the caller can skip executing them while still running their deps.
///
/// Errors name the missing label or the dependency cycle.
pub fn resolve_order(tasks: &[Task], label: &str) -> Result<Vec<Task>, String> {
    let by_label: HashMap<&str, &Task> = tasks.iter().map(|t| (t.label.as_str(), t)).collect();
    let mut out: Vec<Task> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    let mut stack: Vec<String> = Vec::new();

    fn visit(
        label: &str,
        by_label: &HashMap<&str, &Task>,
        out: &mut Vec<Task>,
        done: &mut Vec<String>,
        stack: &mut Vec<String>,
    ) -> Result<(), String> {
        if done.iter().any(|d| d == label) {
            return Ok(());
        }
        if stack.iter().any(|s| s == label) {
            let mut cycle = stack.clone();
            cycle.push(label.to_string());
            return Err(format!("task dependency cycle: {}", cycle.join(" -> ")));
        }
        let task = by_label
            .get(label)
            .ok_or_else(|| format!("unknown task: {label}"))?;
        stack.push(label.to_string());
        for dep in &task.depends_on {
            visit(dep, by_label, out, done, stack)?;
        }
        stack.pop();
        done.push(label.to_string());
        out.push((*task).clone());
        Ok(())
    }

    visit(label, &by_label, &mut out, &mut done, &mut stack)?;
    Ok(out)
}

/// Tasks belonging to `group` (`"build"`, `"test"`, ...), in order.
pub fn tasks_in_group<'a>(tasks: &'a [Task], group: &str) -> Vec<&'a Task> {
    tasks.iter().filter(|t| t.group == group).collect()
}

// ---------------------------------------------------------------------------
// Problem matchers
// ---------------------------------------------------------------------------

fn dedupe(problems: Vec<Problem>) -> Vec<Problem> {
    let mut out: Vec<Problem> = Vec::new();
    for p in problems {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Parse a `path:line[:col]:` prefix. Returns
/// `(path, line, column, rest)` where `rest` is what follows the final
/// colon, trimmed. Paths may themselves contain colons (Windows drive
/// letters, `C:\src\main.c:10:5:`) — the numeric fields anchor the parse.
fn parse_location_prefix(line: &str) -> Option<(String, usize, usize, &str)> {
    let bytes = line.as_bytes();
    // Find `:digits:` (line) optionally followed by `digits:` (column).
    // Scan from the left but require the path part to be non-empty and
    // free of spaces at the boundary we accept last: try every colon,
    // keep the first that yields a full match with a plausible path.
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' {
            let (path, rest) = line.split_at(i);
            let rest = &rest[1..];
            if let Some((line_no, after)) = take_number(rest) {
                if let Some(after_colon) = after.strip_prefix(':') {
                    // path:line: rest  (column unknown) — but only when
                    // what follows is not another number+colon, which
                    // the branch below handles first.
                    if let Some((col, after_col)) = take_number(after_colon) {
                        if let Some(msg) = after_col.strip_prefix(':') {
                            if plausible_path(path) {
                                return Some((path.trim().to_string(), line_no, col, msg.trim()));
                            }
                        }
                    }
                    if plausible_path(path) {
                        return Some((path.trim().to_string(), line_no, 0, after_colon.trim()));
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn take_number(s: &str) -> Option<(usize, &str)> {
    let digits: usize = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    s[..digits].parse::<usize>().ok().map(|n| (n, &s[digits..]))
}

/// A path printed by a compiler: non-empty, no leading whitespace inside,
/// and not a bare severity/keyword. Spaces are allowed (paths with
/// spaces exist) but a path containing `" : "` style fragments is not.
fn plausible_path(path: &str) -> bool {
    let p = path.trim();
    !p.is_empty()
        && !p.contains("://")
        && !matches!(
            p.to_ascii_lowercase().as_str(),
            "error" | "warning" | "note" | "info" | "fatal error"
        )
}

/// Split a leading severity word off `rest`: `error: msg`,
/// `warning: msg`, `fatal error: msg`, `info: msg`, `note: msg`
/// (case-insensitive). Returns `(severity, message)`.
fn split_severity(rest: &str) -> Option<(String, String)> {
    let lower = rest.to_ascii_lowercase();
    for sev in ["fatal error", "error", "warning", "info", "note"] {
        if let Some(after) = lower.strip_prefix(sev) {
            if let Some(msg) = after.strip_prefix(':') {
                let normalized = if sev == "fatal error" { "error" } else { sev };
                // Message from the original (case-preserved) text.
                let msg_start = rest.len() - msg.len();
                return Some((normalized.to_string(), rest[msg_start..].trim().to_string()));
            }
        }
    }
    None
}

/// Generic matcher: `path:line:col: severity: message` and
/// `path:line: severity: message` lines anywhere in the output.
fn match_generic(output: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        if let Some((path, line_no, col, rest)) = parse_location_prefix(line) {
            if let Some((severity, message)) = split_severity(rest) {
                out.push(Problem {
                    path,
                    line: line_no,
                    column: col,
                    severity,
                    message,
                });
            }
        }
    }
    out
}

/// `$gcc` / clang: same shape as generic, but `note:` lines (which gcc
/// emits as secondary context for an error already reported) are dropped
/// so the problem list is not flooded with duplicates of one diagnostic.
fn match_gcc(output: &str) -> Vec<Problem> {
    match_generic(output)
        .into_iter()
        .filter(|p| p.severity != "note")
        .collect()
}

/// `$tsc`: `src/app.ts(12,5): error TS2304: Cannot find name 'x'.`
/// Also accepts the `path:line:col - error TS....` pretty variant's
/// first line shape via the generic fallback for unmatched lines.
fn match_tsc(output: &str) -> Vec<Problem> {
    let mut out = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        let parsed = (|| {
            let open = line.rfind('(')?;
            let close = line[open..].find(')')? + open;
            let path = line[..open].trim().to_string();
            if path.is_empty() || path.contains(' ') && !path.contains('/') && !path.contains('\\')
            {
                // A parenthesized fragment in prose, not a location.
                if !path.contains('.') {
                    return None;
                }
            }
            let inside = &line[open + 1..close];
            let (line_s, col_s) = inside.split_once(',')?;
            let line_no: usize = line_s.trim().parse().ok()?;
            let col: usize = col_s.trim().parse().ok()?;
            let rest = line[close + 1..].trim().strip_prefix(':')?.trim();
            let (severity, message) = split_severity(rest)?;
            Some(Problem {
                path,
                line: line_no,
                column: col,
                severity,
                message,
            })
        })();
        if let Some(p) = parsed {
            out.push(p);
        }
    }
    out
}

/// `$rustc` / cargo: diagnostics look like
///
/// ```text
/// error[E0308]: mismatched types
///   --> src/main.rs:10:5
/// warning: unused variable: `x`
///   --> src/lib.rs:3:9
/// ```
///
/// The location is on a following `-->` line, so this matcher pairs a
/// severity header with the next location line. Cargo's summary lines
/// (`error: could not compile ...`, `aborting due to ...`) are skipped;
/// a header with no location still becomes a location-less problem so
/// nothing is silently lost.
fn match_rustc(output: &str) -> Vec<Problem> {
    let lines: Vec<&str> = output.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        let header = parse_rustc_header(line);
        if let Some((severity, message)) = header {
            if message.contains("could not compile")
                || message.starts_with("aborting due to")
                || message.starts_with("build failed")
            {
                i += 1;
                continue;
            }
            // Look ahead a few lines for the `-->` location.
            let mut location: Option<(String, usize, usize)> = None;
            for ahead in lines.iter().skip(i + 1).take(6) {
                let ahead = ahead.trim();
                if let Some(loc) = ahead.strip_prefix("-->") {
                    location = parse_arrow_location(loc.trim());
                    break;
                }
                if parse_rustc_header(ahead).is_some() {
                    break;
                }
            }
            let (path, line_no, col) = location.unwrap_or_default();
            out.push(Problem {
                path,
                line: line_no,
                column: col,
                severity,
                message,
            });
        }
        i += 1;
    }
    out
}

/// `error[E0308]: msg`, `error: msg`, `warning: msg` at line start
/// (rustc headers are never indented; indented `= note:` lines and
/// source snippets must not match).
fn parse_rustc_header(line: &str) -> Option<(String, String)> {
    for sev in ["error", "warning"] {
        if let Some(rest) = line.strip_prefix(sev) {
            // Optional [E0308] code.
            let rest = if let Some(bracket) = rest.strip_prefix('[') {
                let close = bracket.find(']')?;
                &bracket[close + 1..]
            } else {
                rest
            };
            if let Some(msg) = rest.strip_prefix(':') {
                let msg = msg.trim();
                if !msg.is_empty() {
                    return Some((sev.to_string(), msg.to_string()));
                }
            }
        }
    }
    None
}

/// `src/main.rs:10:5` from a rustc `-->` line.
fn parse_arrow_location(loc: &str) -> Option<(String, usize, usize)> {
    // Anchor on the last two `:number` fields so paths with colons work.
    let (head, col_s) = loc.rsplit_once(':')?;
    let col: usize = col_s.trim().parse().ok()?;
    let (path, line_s) = head.rsplit_once(':')?;
    let line_no: usize = line_s.trim().parse().ok()?;
    Some((path.trim().to_string(), line_no, col))
}

/// `$python`: tracebacks
///
/// ```text
/// Traceback (most recent call last):
///   File "app.py", line 42, in main
///     run()
///   File "app.py", line 10, in run
///     raise ValueError("boom")
/// ValueError: boom
/// ```
///
/// One problem is produced per traceback, located at the innermost
/// (last) frame, with the exception line as the message. A lone frame
/// with no exception line still yields a problem. `path:line: Warning:`
/// style lines are picked up by the generic pass as warnings.
fn match_python(output: &str) -> Vec<Problem> {
    #[derive(Clone)]
    struct Frame {
        path: String,
        line: usize,
    }
    fn parse_frame(line: &str) -> Option<Frame> {
        let rest = line.trim().strip_prefix("File \"")?;
        let (path, rest) = rest.split_once('"')?;
        let rest = rest.trim().strip_prefix(',')?.trim();
        let rest = rest.strip_prefix("line ")?;
        let (line_no, _) = take_number(rest)?;
        Some(Frame {
            path: path.to_string(),
            line: line_no,
        })
    }
    fn is_exception_line(line: &str) -> bool {
        let line = line.trim();
        if line.is_empty() || line.starts_with(|c: char| c.is_whitespace()) {
            return false;
        }
        let head = line.split(':').next().unwrap_or("");
        let head = head.trim();
        // Exception class names: dotted identifiers ending in
        // Error/Exception/Warning, plus the well-known bare ones.
        let bare = head.rsplit('.').next().unwrap_or(head);
        (bare.ends_with("Error")
            || bare.ends_with("Exception")
            || bare.ends_with("Warning")
            || matches!(
                bare,
                "KeyboardInterrupt"
                    | "SystemExit"
                    | "StopIteration"
                    | "StopAsyncIteration"
                    | "GeneratorExit"
                    | "AssertionError"
            ))
            && head
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
            && head.chars().next().is_some_and(|c| c.is_ascii_uppercase())
    }

    let mut out = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let flush = |frames: &mut Vec<Frame>, message: Option<String>, out: &mut Vec<Problem>| {
        if let Some(frame) = frames.last() {
            out.push(Problem {
                path: frame.path.clone(),
                line: frame.line,
                column: 0,
                severity: "error".to_string(),
                message: message.unwrap_or_else(|| "Traceback".to_string()),
            });
        }
        frames.clear();
    };

    for raw in output.lines() {
        if let Some(frame) = parse_frame(raw) {
            frames.push(frame);
            continue;
        }
        if !frames.is_empty() && is_exception_line(raw) {
            flush(&mut frames, Some(raw.trim().to_string()), &mut out);
        }
    }
    flush(&mut frames, None, &mut out);

    // Warnings printed as `path:line: UserWarning: msg` etc.
    for p in match_generic(output) {
        out.push(p);
    }
    out
}

/// Run a problem matcher over captured task output.
///
/// Recognized names (with or without the `$`): `rustc`/`cargo`, `tsc`,
/// `gcc`/`g++`/`clang`, `python`. Empty and unknown matcher names fall
/// back to the generic `path:line:col: severity: message` matcher, so
/// output from an unconfigured tool still yields navigable problems.
/// Results are de-duplicated, first occurrence wins.
pub fn match_problems(matcher: &str, output: &str) -> Vec<Problem> {
    let name = matcher.trim().trim_start_matches('$').to_ascii_lowercase();
    let problems = match name.as_str() {
        "rustc" | "cargo" => match_rustc(output),
        "tsc" => match_tsc(output),
        "gcc" | "g++" | "clang" | "clang++" => match_gcc(output),
        "python" => match_python(output),
        _ => match_generic(output),
    };
    dedupe(problems)
}

// ---------------------------------------------------------------------------
// Builtin task detection
// ---------------------------------------------------------------------------

fn builtin(
    label: &str,
    command: &str,
    args: &[&str],
    group: &str,
    detail: &str,
    matcher: &str,
) -> Task {
    Task {
        label: label.to_string(),
        command: command.to_string(),
        args: args.iter().map(|s| s.to_string()).collect(),
        group: group.to_string(),
        detail: detail.to_string(),
        problem_matcher: matcher.to_string(),
        watch: Some(builtin_watch_spec(command, matcher)),
        ..Task::default()
    }
}

/// Zero-config tasks detected from what actually exists under `root`:
///
/// - `Cargo.toml` → `cargo build` / `cargo test` /
///   `cargo clippy --all-targets` (matcher `$rustc`).
/// - `package.json` → one task per `scripts` entry (capped at 24),
///   using pnpm/yarn/bun when their lockfile is present, else npm.
///   `test` runs as `<pm> test`, everything else `<pm> run <script>`.
/// - `Makefile`/`makefile`/`GNUmakefile` → one task per real target
///   parsed from the file (capped at 24), or a bare `make` when no
///   targets parse.
/// - `pyproject.toml`, `pytest.ini`, or `conftest.py` →
///   `python3 -m pytest -q` (matcher `$python`).
///
/// Detection is filesystem-real: nothing is offered for tools whose
/// marker files are absent, and script/target names come from the
/// files themselves.
pub fn builtin_tasks(root: &Path) -> Vec<Task> {
    let mut out = Vec::new();

    if root.join("Cargo.toml").is_file() {
        out.push(builtin(
            "cargo build",
            "cargo",
            &["build"],
            "build",
            "Build the Cargo workspace",
            "$rustc",
        ));
        out.push(builtin(
            "cargo test",
            "cargo",
            &["test"],
            "test",
            "Run the Cargo test suite",
            "$rustc",
        ));
        out.push(builtin(
            "cargo clippy",
            "cargo",
            &["clippy", "--all-targets"],
            "build",
            "Lint with Clippy (all targets)",
            "$rustc",
        ));
    }

    let package_json = root.join("package.json");
    if package_json.is_file() {
        let pm = if root.join("pnpm-lock.yaml").is_file() {
            "pnpm"
        } else if root.join("yarn.lock").is_file() {
            "yarn"
        } else if root.join("bun.lockb").is_file() || root.join("bun.lock").is_file() {
            "bun"
        } else {
            "npm"
        };
        if let Ok(text) = std::fs::read_to_string(&package_json) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(scripts) = value.get("scripts").and_then(|s| s.as_object()) {
                    let mut names: Vec<&String> = scripts.keys().collect();
                    names.sort();
                    // build/test first, then the rest alphabetically.
                    names.sort_by_key(|n| match n.as_str() {
                        "build" => 0,
                        "test" => 1,
                        _ => 2,
                    });
                    for name in names.into_iter().take(24) {
                        let script_cmd = scripts
                            .get(name)
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let group = match name.as_str() {
                            "build" => "build",
                            "test" => "test",
                            _ => "",
                        };
                        let matcher = if script_cmd.contains("tsc") {
                            "$tsc"
                        } else {
                            ""
                        };
                        let args: Vec<&str> = if name == "test" {
                            vec!["test"]
                        } else {
                            vec!["run", name.as_str()]
                        };
                        out.push(builtin(
                            &format!("{pm}: {name}"),
                            pm,
                            &args,
                            group,
                            script_cmd,
                            matcher,
                        ));
                    }
                }
            }
        }
    }

    let makefile = ["Makefile", "makefile", "GNUmakefile"]
        .iter()
        .map(|name| root.join(name))
        .find(|p| p.is_file());
    if let Some(makefile) = makefile {
        let targets = std::fs::read_to_string(&makefile)
            .map(|text| make_targets(&text))
            .unwrap_or_default();
        if targets.is_empty() {
            out.push(builtin(
                "make",
                "make",
                &[],
                "build",
                "Run the default Make target",
                "$gcc",
            ));
        } else {
            for target in targets.into_iter().take(24) {
                let group = match target.as_str() {
                    "test" | "check" => "test",
                    "all" | "build" => "build",
                    _ => "",
                };
                out.push(builtin(
                    &format!("make: {target}"),
                    "make",
                    &[target.as_str()],
                    group,
                    "",
                    "$gcc",
                ));
            }
        }
    }

    if root.join("pyproject.toml").is_file()
        || root.join("pytest.ini").is_file()
        || root.join("conftest.py").is_file()
    {
        out.push(builtin(
            "pytest",
            "python3",
            &["-m", "pytest", "-q"],
            "test",
            "Run the pytest suite",
            "$python",
        ));
    }

    out
}

/// Real target names from a Makefile: `name:` / `name: deps` at column
/// zero, excluding variable assignments (`:=`, `=`), pattern rules
/// (`%`), special targets (`.PHONY` etc.), and recipe lines. Multiple
/// targets on one line (`build test:`) each count. Order preserved,
/// duplicates removed.
fn make_targets(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with('\t') || line.starts_with(' ') || line.starts_with('#') {
            continue;
        }
        let Some((head, _rest)) = line.split_once(':') else {
            continue;
        };
        // `VAR := value` and `VAR ::= value` are assignments, not targets.
        if head.contains('=') || line[head.len()..].starts_with(":=") {
            continue;
        }
        for name in head.split_whitespace() {
            if name.starts_with('.')
                || name.contains('%')
                || name.contains('$')
                || name.contains('/')
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
            {
                continue;
            }
            if !out.iter().any(|t| t == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Watch mode: poll-based file watcher (UE-340)
// ---------------------------------------------------------------------------

/// Pure debounce decision: may a watch re-run fire at `now_ms` given
/// the previous fire time and the debounce window? No previous fire
/// always fires (leading edge); a zero debounce always fires; a clock
/// reading before the last fire (skew) does not.
pub fn should_fire(last_fire_ms: Option<u64>, now_ms: u64, debounce_ms: u64) -> bool {
    if debounce_ms == 0 {
        return true;
    }
    match last_fire_ms {
        None => true,
        Some(last) => now_ms >= last && now_ms - last >= debounce_ms,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Directory names never descended into while scanning, unless a glob
/// explicitly names the directory as a segment (e.g. `target/**`).
const WATCH_EXCLUDED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "target",
    "node_modules",
    "__pycache__",
    ".venv",
];

/// Poll-based file watcher for watch-mode tasks: no OS notification
/// backend, just a snapshot of `(mtime, size)` for every file under
/// `root` matching the globs, diffed on each [`FileWatcher::poll`].
///
/// The surface calls `poll` on its own tick (e.g. every 250–500 ms);
/// a non-empty return means "re-run the task now". Debounce is
/// leading+trailing: the first change fires immediately, changes
/// inside the debounce window coalesce and are returned by the first
/// poll after the window expires. Created, modified, and deleted
/// files all count. Symlinked directories are not followed, scanning
/// is depth-capped, and [`WATCH_EXCLUDED_DIRS`] are skipped unless a
/// glob names them.
#[derive(Debug, Clone)]
pub struct FileWatcher {
    root: PathBuf,
    globs: Vec<String>,
    debounce_ms: u64,
    snapshot: HashMap<PathBuf, (SystemTime, u64)>,
    pending: Vec<PathBuf>,
    last_fire_ms: Option<u64>,
}

impl FileWatcher {
    /// Watch `globs` under `root` with the default debounce. The
    /// initial snapshot is taken now, so the first poll is empty
    /// unless something already changed. Empty `globs` watches
    /// nothing.
    pub fn new(root: impl Into<PathBuf>, globs: Vec<String>) -> Self {
        let mut watcher = FileWatcher {
            root: root.into(),
            globs,
            debounce_ms: DEFAULT_WATCH_DEBOUNCE_MS,
            snapshot: HashMap::new(),
            pending: Vec::new(),
            last_fire_ms: None,
        };
        watcher.snapshot = watcher.scan();
        watcher
    }

    /// Watch from a [`WatchSpec`] (globs and debounce).
    pub fn from_spec(root: impl Into<PathBuf>, spec: &WatchSpec) -> Self {
        let mut watcher = FileWatcher::new(root, spec.globs.clone());
        watcher.debounce_ms = spec.debounce_ms.min(MAX_WATCH_DEBOUNCE_MS);
        watcher
    }

    /// Watch a task using its [`Task::effective_watch`] spec, so
    /// tasks without a declared `watch` field still get builtin
    /// defaults.
    pub fn for_task(root: impl Into<PathBuf>, task: &Task) -> Self {
        FileWatcher::from_spec(root, &task.effective_watch())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn globs(&self) -> &[String] {
        &self.globs
    }

    pub fn debounce_ms(&self) -> u64 {
        self.debounce_ms
    }

    pub fn set_debounce_ms(&mut self, debounce_ms: u64) {
        self.debounce_ms = debounce_ms.min(MAX_WATCH_DEBOUNCE_MS);
    }

    /// Number of files currently in the snapshot.
    pub fn watched_count(&self) -> usize {
        self.snapshot.len()
    }

    /// Changes detected but held back by the debounce window.
    pub fn pending(&self) -> &[PathBuf] {
        &self.pending
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// When the last batch was returned, in the same millisecond
    /// clock [`FileWatcher::poll_at`] takes.
    pub fn last_fire_ms(&self) -> Option<u64> {
        self.last_fire_ms
    }

    /// Diff the tree against the snapshot using the wall clock.
    /// Returns the changed paths (sorted) when a re-run should fire,
    /// or an empty vec when nothing changed or the debounce window
    /// is still holding changes back (see [`FileWatcher::pending`]).
    pub fn poll(&mut self) -> Vec<PathBuf> {
        self.poll_at(now_ms())
    }

    /// [`FileWatcher::poll`] with an explicit millisecond clock, for
    /// surfaces with their own tick time and for deterministic tests.
    pub fn poll_at(&mut self, now_ms: u64) -> Vec<PathBuf> {
        let current = self.scan();
        let mut changed: Vec<PathBuf> = Vec::new();
        for (path, stamp) in &current {
            if self.snapshot.get(path) != Some(stamp) {
                changed.push(path.clone());
            }
        }
        for path in self.snapshot.keys() {
            if !current.contains_key(path) {
                changed.push(path.clone());
            }
        }
        self.snapshot = current;
        if !changed.is_empty() {
            self.pending.extend(changed);
            self.pending.sort();
            self.pending.dedup();
        }
        if self.pending.is_empty() {
            return Vec::new();
        }
        if should_fire(self.last_fire_ms, now_ms, self.debounce_ms) {
            self.last_fire_ms = Some(now_ms);
            std::mem::take(&mut self.pending)
        } else {
            Vec::new()
        }
    }

    /// Re-snapshot without firing and forget pending changes and the
    /// debounce clock (e.g. after the surface re-runs the task for
    /// another reason).
    pub fn reset(&mut self) {
        self.snapshot = self.scan();
        self.pending.clear();
        self.last_fire_ms = None;
    }

    fn scan(&self) -> HashMap<PathBuf, (SystemTime, u64)> {
        let mut out: HashMap<PathBuf, (SystemTime, u64)> = HashMap::new();
        if self.globs.is_empty() {
            return out;
        }
        // Iterative walk; symlinked dirs are not followed (DirEntry
        // file_type does not traverse links), depth is capped.
        let mut stack: Vec<(PathBuf, usize)> = vec![(self.root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                if file_type.is_dir() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if depth < 32 && !self.is_excluded_dir(&name) {
                        stack.push((path, depth + 1));
                    }
                } else if self.matches(&path) {
                    if let Ok(metadata) = entry.metadata() {
                        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
                        out.insert(path, (modified, metadata.len()));
                    }
                }
            }
        }
        out
    }

    fn is_excluded_dir(&self, name: &str) -> bool {
        WATCH_EXCLUDED_DIRS.contains(&name)
            && !self
                .globs
                .iter()
                .any(|glob| glob.split('/').any(|segment| segment == name))
    }

    fn matches(&self, path: &Path) -> bool {
        let rel = path.strip_prefix(&self.root).unwrap_or(path);
        let rel = rel.to_string_lossy().replace('\\', "/");
        self.globs.iter().any(|glob| glob_match(glob, &rel))
    }
}

// ---------------------------------------------------------------------------
// Task output channel: bounded ring buffer + problems (UE-340)
// ---------------------------------------------------------------------------

/// Default ring-buffer capacity (lines) for a [`TaskOutputChannel`].
pub const DEFAULT_TASK_OUTPUT_CAPACITY: usize = 2000;

/// Lifecycle of the task feeding an output channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TaskRunState {
    #[default]
    Idle,
    Running,
    /// Exited with code 0.
    Succeeded,
    /// Exited with a non-zero code.
    Failed,
}

/// One task's output pane state: a bounded ring buffer of output
/// lines plus run state, with problems parsed on demand through the
/// task's problem matcher ([`match_problems`]).
///
/// Feed it either complete lines ([`TaskOutputChannel::push_line`])
/// or raw streaming chunks ([`TaskOutputChannel::push`], which
/// buffers a trailing partial line until its newline arrives — the
/// partial is still shown by [`TaskOutputChannel::lines`] so prompts
/// without newlines are visible). When the buffer is full the oldest
/// lines are dropped and counted in
/// [`TaskOutputChannel::dropped_lines`]. Problems are re-parsed from
/// the buffered text on each call, so multi-line diagnostics (rustc
/// header + `-->` location, python tracebacks) pair correctly.
#[derive(Debug, Clone)]
pub struct TaskOutputChannel {
    name: String,
    problem_matcher: String,
    capacity: usize,
    lines: VecDeque<String>,
    partial: String,
    total_lines: u64,
    dropped_lines: u64,
    state: TaskRunState,
    exit_code: Option<i32>,
}

impl TaskOutputChannel {
    /// A channel named `name` (usually the task label) parsing
    /// problems with `problem_matcher` (e.g. `"$rustc"`, `""` for
    /// generic), at the default capacity.
    pub fn new(name: impl Into<String>, problem_matcher: impl Into<String>) -> Self {
        TaskOutputChannel::with_capacity(name, problem_matcher, DEFAULT_TASK_OUTPUT_CAPACITY)
    }

    /// A channel with an explicit line capacity (clamped to at
    /// least 1).
    pub fn with_capacity(
        name: impl Into<String>,
        problem_matcher: impl Into<String>,
        capacity: usize,
    ) -> Self {
        TaskOutputChannel {
            name: name.into(),
            problem_matcher: problem_matcher.into(),
            capacity: capacity.max(1),
            lines: VecDeque::new(),
            partial: String::new(),
            total_lines: 0,
            dropped_lines: 0,
            state: TaskRunState::Idle,
            exit_code: None,
        }
    }

    /// A channel for `task`: its label and problem matcher.
    pub fn for_task(task: &Task) -> Self {
        TaskOutputChannel::new(task.label.clone(), task.problem_matcher.clone())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn problem_matcher(&self) -> &str {
        &self.problem_matcher
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn state(&self) -> TaskRunState {
        self.state
    }

    pub fn is_running(&self) -> bool {
        self.state == TaskRunState::Running
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// Mark a run as started. Output is kept (call
    /// [`TaskOutputChannel::clear`] first for a fresh pane, as watch
    /// re-runs usually do).
    pub fn mark_started(&mut self) {
        self.state = TaskRunState::Running;
        self.exit_code = None;
    }

    /// Mark the run finished: flushes any partial line, records the
    /// exit code, and sets the state (`Some(0)` succeeded,
    /// `Some(non-zero)` failed, `None` — killed/unknown — back to
    /// idle).
    pub fn mark_finished(&mut self, exit_code: Option<i32>) {
        self.flush_partial();
        self.exit_code = exit_code;
        self.state = match exit_code {
            Some(0) => TaskRunState::Succeeded,
            Some(_) => TaskRunState::Failed,
            None => TaskRunState::Idle,
        };
    }

    /// Append one complete line (a trailing `\n`/`\r\n` is stripped;
    /// a buffered partial line is prepended).
    pub fn push_line(&mut self, line: impl AsRef<str>) {
        let line = line.as_ref();
        let line = line.strip_suffix('\n').unwrap_or(line);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut full = std::mem::take(&mut self.partial);
        full.push_str(line);
        self.store_line(full);
    }

    /// Append a raw output chunk: complete lines are stored, a
    /// trailing partial line is buffered until more output (or
    /// [`TaskOutputChannel::flush_partial`]) completes it.
    pub fn push(&mut self, chunk: &str) {
        for piece in chunk.split_inclusive('\n') {
            if let Some(complete) = piece.strip_suffix('\n') {
                let complete = complete.strip_suffix('\r').unwrap_or(complete);
                let mut full = std::mem::take(&mut self.partial);
                full.push_str(complete);
                self.store_line(full);
            } else {
                self.partial.push_str(piece);
            }
        }
    }

    /// Store any buffered partial line as a complete line.
    pub fn flush_partial(&mut self) {
        if !self.partial.is_empty() {
            let line = std::mem::take(&mut self.partial);
            self.store_line(line);
        }
    }

    fn store_line(&mut self, line: String) {
        self.total_lines += 1;
        if self.lines.len() >= self.capacity {
            self.lines.pop_front();
            self.dropped_lines += 1;
        }
        self.lines.push_back(line);
    }

    /// Buffered lines, oldest first, including a trailing partial
    /// line when one is buffered.
    pub fn lines(&self) -> Vec<&str> {
        self.lines
            .iter()
            .map(|line| line.as_str())
            .chain((!self.partial.is_empty()).then_some(self.partial.as_str()))
            .collect()
    }

    pub fn line_count(&self) -> usize {
        self.lines.len() + usize::from(!self.partial.is_empty())
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.partial.is_empty()
    }

    /// All buffered output as one string, newline-terminated when
    /// non-empty.
    pub fn text(&self) -> String {
        let lines = self.lines();
        if lines.is_empty() {
            String::new()
        } else {
            let mut out = lines.join("\n");
            out.push('\n');
            out
        }
    }

    /// Problems parsed from the buffered output via the channel's
    /// matcher (see [`match_problems`]).
    pub fn problems(&self) -> Vec<Problem> {
        match_problems(&self.problem_matcher, &self.text())
    }

    pub fn error_count(&self) -> usize {
        self.problems().iter().filter(|p| p.is_error()).count()
    }

    pub fn warning_count(&self) -> usize {
        self.problems()
            .iter()
            .filter(|p| p.severity == "warning")
            .count()
    }

    /// Lines ever stored, including ones since dropped.
    pub fn total_lines(&self) -> u64 {
        self.total_lines
    }

    /// Lines evicted from the ring buffer because it was full.
    pub fn dropped_lines(&self) -> u64 {
        self.dropped_lines
    }

    /// Drop all buffered output and counters. Run state and exit
    /// code are kept.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.partial.clear();
        self.total_lines = 0;
        self.dropped_lines = 0;
    }

    /// UE-340 (round 40): paint-ready panel model for this channel —
    /// see [`TaskPanelModel`]. `scroll_top` is the first buffered line
    /// to show; pass `usize::MAX` (or use
    /// [`TaskOutputChannel::panel_model_tail`]) to follow the tail,
    /// which is what a watch/background pane does until the user
    /// scrolls away.
    pub fn panel_model(&self, scroll_top: usize, max_rows: usize) -> TaskPanelModel {
        let problems = self.problems();
        let error_count = problems.iter().filter(|p| p.is_error()).count();
        let warning_count = problems.iter().filter(|p| p.severity == "warning").count();
        let lines = self.lines();
        let total = lines.len();
        let max_rows = max_rows.max(1);
        let first = if scroll_top >= total {
            total.saturating_sub(max_rows)
        } else {
            scroll_top.min(total.saturating_sub(1).max(0))
        };
        let mut rows: Vec<TaskPanelRow> = Vec::new();
        if self.dropped_lines > 0 && first == 0 {
            rows.push(TaskPanelRow {
                kind: TaskPanelRowKind::Notice,
                text: format!(
                    "… {} earlier line(s) dropped (ring buffer {})",
                    self.dropped_lines, self.capacity
                ),
                line_index: None,
            });
        }
        if total == 0 {
            rows.push(TaskPanelRow {
                kind: TaskPanelRowKind::Notice,
                text: match self.state {
                    TaskRunState::Running => "Running… no output yet".to_string(),
                    TaskRunState::Idle => "No output yet — run the task".to_string(),
                    TaskRunState::Succeeded => "Finished with no output".to_string(),
                    TaskRunState::Failed => "Failed with no output".to_string(),
                },
                line_index: None,
            });
        }
        for (offset, line) in lines[first..].iter().take(max_rows).enumerate() {
            rows.push(TaskPanelRow {
                kind: TaskPanelRowKind::Output,
                text: (*line).to_string(),
                line_index: Some(first + offset),
            });
        }
        TaskPanelModel {
            title: self.name.clone(),
            status_line: self.panel_status_line(error_count, warning_count),
            state: self.state,
            exit_code: self.exit_code,
            rows,
            first_line: first,
            total_lines: total,
            dropped_lines: self.dropped_lines,
            at_bottom: first + max_rows >= total,
            problems,
            error_count,
            warning_count,
        }
    }

    /// Tail-following panel model: the last `max_rows` lines.
    pub fn panel_model_tail(&self, max_rows: usize) -> TaskPanelModel {
        self.panel_model(usize::MAX, max_rows)
    }

    fn panel_status_line(&self, errors: usize, warnings: usize) -> String {
        let state = match (self.state, self.exit_code) {
            (TaskRunState::Idle, _) => "idle".to_string(),
            (TaskRunState::Running, _) => "running…".to_string(),
            (TaskRunState::Succeeded, _) => "succeeded (exit 0)".to_string(),
            (TaskRunState::Failed, Some(code)) => format!("failed (exit {code})"),
            (TaskRunState::Failed, None) => "failed".to_string(),
        };
        let mut out = format!("{} — {state}", self.name);
        if errors > 0 || warnings > 0 {
            out.push_str(&format!(" · {errors} error(s), {warnings} warning(s)"));
        }
        out
    }
}

/// UE-340 (round 40): everything a surface needs to paint one task's
/// output panel without reaching into the channel: title/status for
/// the header, a window of rows for the body, scroll bookkeeping, and
/// the parsed problems for a problems strip / click-to-jump. Rows are
/// plain text plus a kind; surfaces own colors and hit-testing, and
/// map a clicked problem back through `problems[i].path/line/column`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPanelModel {
    pub title: String,
    /// `name — running… · 2 error(s), 1 warning(s)` header text.
    pub status_line: String,
    pub state: TaskRunState,
    pub exit_code: Option<i32>,
    pub rows: Vec<TaskPanelRow>,
    /// Buffered-line index of the first output row shown.
    pub first_line: usize,
    /// Buffered lines available (partial trailing line included).
    pub total_lines: usize,
    pub dropped_lines: u64,
    /// True when the window reaches the newest line (tail-follow).
    pub at_bottom: bool,
    pub problems: Vec<Problem>,
    pub error_count: usize,
    pub warning_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskPanelRowKind {
    Output,
    /// Dropped-lines / empty-state notice, painted dimmed.
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPanelRow {
    pub kind: TaskPanelRowKind,
    pub text: String,
    /// Index into the channel's buffered lines; `None` for notices.
    pub line_index: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_root(tag: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "termed-tasks-test-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_jsonc_tasks_object() {
        let text = r#"{
            // leading comment with a "quote" and https://example.com
            "version": "2.0.0",
            "tasks": [
                {
                    "label": "build it",
                    "type": "shell",
                    "command": "cargo",
                    "args": ["build", "--release",],
                    "group": { "kind": "build", "isDefault": true },
                    "detail": "Release build",
                    "options": {
                        "cwd": "${workspaceFolder}/crates/app",
                        "env": { "RUSTFLAGS": "-C opt-level=3", "URL": "https://x.dev//a" }
                    },
                    "problemMatcher": ["$rustc", "$gcc"],
                    "dependsOn": "prep",
                },
                /* block comment */
                { "label": "prep", "command": "echo", "args": ["hi there"] },
                { "label": "all", "dependsOn": ["prep", "build it"] },
                { "type": "npm", "script": "dev" },
                { "label": "empty husk" }
            ]
        }"#;
        let tasks = parse_tasks(text).unwrap();
        assert_eq!(tasks.len(), 4, "husk without command/deps is skipped");
        let build = &tasks[0];
        assert_eq!(build.label, "build it");
        assert_eq!(build.command, "cargo");
        assert_eq!(build.args, vec!["build", "--release"]);
        assert_eq!(build.group, "build");
        assert_eq!(build.detail, "Release build");
        assert_eq!(build.cwd.as_deref(), Some("${workspaceFolder}/crates/app"));
        assert!(
            build
                .env
                .contains(&("URL".to_string(), "https://x.dev//a".to_string()))
        );
        assert_eq!(build.problem_matcher, "$rustc");
        assert_eq!(build.depends_on, vec!["prep"]);
        assert_eq!(tasks[2].command, "");
        assert_eq!(tasks[2].depends_on, vec!["prep", "build it"]);
        assert_eq!(tasks[3].command, "npm");
        assert_eq!(tasks[3].args, vec!["run", "dev"]);
    }

    #[test]
    fn parses_bare_array_and_group_string() {
        let tasks = parse_tasks(
            r#"[{"label":"t","command":"make","group":"test","problemMatcher":"$gcc"}]"#,
        )
        .unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].group, "test");
        assert_eq!(tasks[0].problem_matcher, "$gcc");
        assert!(parse_tasks("{}").is_err());
        assert!(parse_tasks("not json").is_err());
    }

    #[test]
    fn discover_prefers_termed_then_vscode() {
        let root = temp_root("discover");
        std::fs::create_dir_all(root.join(".vscode")).unwrap();
        std::fs::write(
            root.join(".vscode/tasks.json"),
            r#"{"tasks":[{"label":"vs","command":"echo"}]}"#,
        )
        .unwrap();
        let found = discover(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1[0].label, "vs");

        std::fs::create_dir_all(root.join(".termed")).unwrap();
        std::fs::write(
            root.join(".termed/tasks.json"),
            r#"{"tasks":[{"label":"native","command":"echo"}]}"#,
        )
        .unwrap();
        let found = discover(&root);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1[0].label, "native");
        assert_eq!(discover_all(&root).len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shell_line_quotes_and_substitutes() {
        let root = Path::new("/home/dev/my proj");
        let task = Task {
            label: "x".into(),
            command: "cargo".into(),
            args: vec![
                "build".into(),
                "--config".into(),
                "a b'c".into(),
                "${workspaceFolder}/out".into(),
                "${file}".into(),
                "".into(),
            ],
            cwd: Some("${workspaceFolder}/sub dir".into()),
            env: vec![
                ("GOOD_NAME".into(), "v v".into()),
                ("9BAD".into(), "nope".into()),
                ("ALSO-BAD".into(), "nope".into()),
            ],
            ..Task::default()
        };
        let line = shell_line(&task, root);
        assert_eq!(
            line,
            "cd '/home/dev/my proj/sub dir' && GOOD_NAME='v v' cargo build \
             --config 'a b'\\''c' '/home/dev/my proj/out' '${file}' ''"
        );
        assert!(!line.contains("9BAD"));
        assert!(!line.contains("ALSO-BAD"));
    }

    #[test]
    fn shell_line_fragment_command_and_plain() {
        let root = Path::new("/ws");
        let fragment = Task::new("f", "cargo build --release && ./run.sh");
        assert_eq!(
            shell_line(&fragment, root),
            "cargo build --release && ./run.sh"
        );
        let plain = Task {
            args: vec!["-la".into()],
            ..Task::new("p", "ls")
        };
        assert_eq!(shell_line(&plain, root), "ls -la");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a/b-c_d.txt"), "a/b-c_d.txt");
    }

    #[test]
    fn resolve_order_walks_deps_and_detects_cycles() {
        let mk = |label: &str, deps: &[&str]| Task {
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
            ..Task::new(label, "echo")
        };
        let tasks = vec![
            mk("all", &["build", "lint"]),
            mk("build", &["prep"]),
            mk("lint", &["prep"]),
            mk("prep", &[]),
        ];
        let order: Vec<String> = resolve_order(&tasks, "all")
            .unwrap()
            .into_iter()
            .map(|t| t.label)
            .collect();
        assert_eq!(order, vec!["prep", "build", "lint", "all"]);

        let cyclic = vec![mk("a", &["b"]), mk("b", &["a"])];
        assert!(resolve_order(&cyclic, "a").unwrap_err().contains("cycle"));
        assert!(
            resolve_order(&tasks, "nope")
                .unwrap_err()
                .contains("unknown")
        );
    }

    #[test]
    fn rustc_matcher_pairs_headers_with_locations() {
        let output = "\
   Compiling app v0.1.0
error[E0308]: mismatched types
  --> src/main.rs:10:5
   |
10 |     let x: u32 = \"hi\";
   |                  ^^^^ expected u32
warning: unused variable: `y`
  --> src/lib.rs:3:9
error: could not compile `app` (bin \"app\") due to 1 previous error
";
        let problems = match_problems("$rustc", output);
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0].path, "src/main.rs");
        assert_eq!((problems[0].line, problems[0].column), (10, 5));
        assert_eq!(problems[0].severity, "error");
        assert_eq!(problems[0].message, "mismatched types");
        assert_eq!(problems[1].severity, "warning");
        assert_eq!(
            problems[1].label(),
            "src/lib.rs:3:9: warning: unused variable: `y`"
        );
    }

    #[test]
    fn tsc_matcher() {
        let output = "src/app.ts(12,5): error TS2304: Cannot find name 'foo'.\n\
                      src/util.ts(3,1): warning TS6133: 'x' is declared but never read.\n\
                      Found 2 errors.\n";
        let problems = match_problems("$tsc", output);
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0].path, "src/app.ts");
        assert_eq!((problems[0].line, problems[0].column), (12, 5));
        assert!(problems[0].message.contains("TS2304"));
        assert_eq!(problems[1].severity, "warning");
    }

    #[test]
    fn gcc_and_generic_matchers() {
        let output = "src/main.c:10:5: error: 'x' undeclared\n\
                      src/main.c:10:5: note: each undeclared identifier is reported once\n\
                      src/main.c:12: warning: implicit declaration\n\
                      /usr/include/stdio.h:1:1: fatal error: missing.h: No such file\n";
        let gcc = match_problems("$gcc", output);
        assert_eq!(gcc.len(), 3, "note dropped for gcc: {gcc:?}");
        assert_eq!(gcc[1].column, 0);
        assert_eq!(gcc[2].severity, "error");

        // Unknown matcher falls back to generic (note kept).
        let generic = match_problems("$madeUpMatcher", output);
        assert_eq!(generic.len(), 4);
        assert_eq!(match_problems("", output).len(), 4);
    }

    #[test]
    fn python_matcher_traceback() {
        let output = "\
Traceback (most recent call last):
  File \"app.py\", line 42, in main
    run()
  File \"app.py\", line 10, in run
    raise ValueError(\"boom\")
ValueError: boom
";
        let problems = match_problems("$python", output);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].path, "app.py");
        assert_eq!(problems[0].line, 10, "innermost frame wins");
        assert_eq!(problems[0].message, "ValueError: boom");
        assert!(problems[0].is_error());
    }

    #[test]
    fn builtin_detection_cargo_npm_make_pytest() {
        let root = temp_root("builtins");
        assert!(builtin_tasks(&root).is_empty());

        std::fs::write(root.join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        std::fs::write(
            root.join("package.json"),
            r#"{"scripts":{"dev":"vite","build":"tsc -b && vite build","test":"vitest run"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("Makefile"),
            "CC := gcc\n.PHONY: all test\nall: build\nbuild:\n\t$(CC) main.c\ntest: build\n\t./a.out\n%.o: %.c\n",
        )
        .unwrap();
        std::fs::write(root.join("pyproject.toml"), "[project]\nname='x'\n").unwrap();

        let tasks = builtin_tasks(&root);
        let labels: Vec<&str> = tasks.iter().map(|t| t.label.as_str()).collect();
        assert!(labels.contains(&"cargo build"), "{labels:?}");
        assert!(labels.contains(&"cargo test"));
        assert!(labels.contains(&"cargo clippy"));
        assert!(labels.contains(&"npm: build"));
        assert!(labels.contains(&"npm: test"));
        assert!(labels.contains(&"npm: dev"));
        assert!(labels.contains(&"make: all"));
        assert!(labels.contains(&"make: build"));
        assert!(labels.contains(&"make: test"));
        assert!(labels.contains(&"pytest"));

        let npm_build = tasks.iter().find(|t| t.label == "npm: build").unwrap();
        assert_eq!(npm_build.args, vec!["run", "build"]);
        assert_eq!(npm_build.group, "build");
        assert_eq!(npm_build.problem_matcher, "$tsc");
        let npm_test = tasks.iter().find(|t| t.label == "npm: test").unwrap();
        assert_eq!(npm_test.args, vec!["test"]);
        let cargo_test = tasks.iter().find(|t| t.label == "cargo test").unwrap();
        assert_eq!(cargo_test.problem_matcher, "$rustc");
        assert_eq!(tasks_in_group(&tasks, "test").len(), 4);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn builtin_package_manager_from_lockfile() {
        let root = temp_root("pm");
        std::fs::write(root.join("package.json"), r#"{"scripts":{"build":"x"}}"#).unwrap();
        std::fs::write(root.join("pnpm-lock.yaml"), "lockfileVersion: 9\n").unwrap();
        let tasks = builtin_tasks(&root);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].command, "pnpm");
        assert_eq!(tasks[0].label, "pnpm: build");
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn parses_watch_forms_and_background() {
        let text = r#"{"tasks":[
            {"label":"plain","command":"echo"},
            {"label":"auto","command":"cargo","args":["build"],"watch":true},
            {"label":"list","command":"make","watch":["src/**/*.c","Makefile"]},
            {"label":"one","command":"python3","watch":"**/*.py"},
            {"label":"obj","command":"npm","args":["run","dev"],"isBackground":true,
             "watch":{"globs":["src/**/*.{ts,tsx}"],"debounceMs":750}},
            {"label":"obj-defaults","command":"cargo","watch":{"debounce_ms":100}},
            {"label":"off","command":"cargo","watch":false},
            {"label":"opted-out","command":"cargo","watch":{"enabled":false}},
            {"label":"empty","command":"cargo","watch":[]}
        ]}"#;
        let tasks = parse_tasks(text).unwrap();
        let by_label = |label: &str| tasks.iter().find(|t| t.label == label).unwrap();

        assert_eq!(by_label("plain").watch, None);
        assert!(!by_label("plain").is_background);
        assert!(!by_label("plain").is_watchable());
        // Undeclared tasks still get builtin defaults on demand.
        assert_eq!(by_label("plain").effective_watch().globs, vec!["**/*"]);

        let auto = by_label("auto").watch.as_ref().unwrap();
        assert_eq!(auto.globs, vec!["**/*.rs", "Cargo.toml"]);
        assert_eq!(auto.debounce_ms, DEFAULT_WATCH_DEBOUNCE_MS);
        assert!(by_label("auto").is_watchable());

        assert_eq!(
            by_label("list").watch.as_ref().unwrap().globs,
            vec!["src/**/*.c", "Makefile"]
        );
        assert_eq!(
            by_label("one").watch.as_ref().unwrap().globs,
            vec!["**/*.py"]
        );

        let obj = by_label("obj");
        assert!(obj.is_background);
        let obj_watch = obj.watch.as_ref().unwrap();
        assert_eq!(obj_watch.globs, vec!["src/**/*.{ts,tsx}"]);
        assert_eq!(obj_watch.debounce_ms, 750);

        let obj_defaults = by_label("obj-defaults").watch.as_ref().unwrap();
        assert_eq!(obj_defaults.globs, vec!["**/*.rs", "Cargo.toml"]);
        assert_eq!(obj_defaults.debounce_ms, 100);

        assert_eq!(by_label("off").watch, None);
        assert_eq!(by_label("opted-out").watch, None);
        assert_eq!(by_label("empty").watch, None);
    }

    #[test]
    fn glob_matching_rules() {
        assert!(glob_match("**/*.rs", "src/main.rs"));
        assert!(glob_match("**/*.rs", "main.rs"));
        assert!(!glob_match("**/*.rs", "src/main.toml"));
        assert!(
            glob_match("src/**/*.rs", "src/main.rs"),
            "** is zero segments"
        );
        assert!(glob_match("src/**/*.rs", "src/a/b/main.rs"));
        assert!(!glob_match("src/*.rs", "src/a/main.rs"));
        assert!(glob_match("src/*.rs", "src/main.rs"));
        assert!(glob_match("*.rs", "deep/nested/main.rs"), "basename rule");
        assert!(glob_match("Cargo.toml", "crates/app/Cargo.toml"));
        assert!(glob_match("**/*.{ts,tsx}", "src/app.tsx"));
        assert!(!glob_match("**/*.{ts,tsx}", "src/app.css"));
        assert!(glob_match("src/", "src/anything/at/all.txt"));
        assert!(glob_match("src/**", "src/a/b.txt"));
        assert!(glob_match("file?.txt", "file1.txt"));
        assert!(!glob_match("file?.txt", "file12.txt"));
        assert!(!glob_match("", "src/main.rs"));
        assert!(glob_match("**/*", "a/b/c"));
    }

    #[test]
    fn should_fire_debounce_logic() {
        assert!(should_fire(None, 0, 300));
        assert!(should_fire(Some(100), 100, 0), "zero debounce always fires");
        assert!(!should_fire(Some(100), 399, 300));
        assert!(should_fire(Some(100), 400, 300));
        assert!(
            !should_fire(Some(500), 100, 300),
            "clock skew does not fire"
        );
    }

    #[test]
    fn file_watcher_detects_changes_with_debounce() {
        let root = temp_root("watcher");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("notes.txt"), "hi\n").unwrap();
        std::fs::write(root.join("target/gen.rs"), "// gen\n").unwrap();

        let spec = WatchSpec::new(vec!["**/*.rs".to_string()]).with_debounce_ms(300);
        let mut watcher = FileWatcher::from_spec(&root, &spec);
        assert_eq!(watcher.watched_count(), 1, "target/ is excluded");
        assert!(
            watcher.poll_at(1_000).is_empty(),
            "initial snapshot is quiet"
        );

        // Non-matching and excluded changes stay quiet.
        std::fs::write(root.join("notes.txt"), "changed, longer\n").unwrap();
        std::fs::write(root.join("target/gen.rs"), "// regenerated, longer\n").unwrap();
        assert!(watcher.poll_at(1_100).is_empty());

        // Modify (size change) + create fire immediately (leading edge).
        std::fs::write(root.join("src/main.rs"), "fn main() { println!(\"x\"); }\n").unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n").unwrap();
        let changed = watcher.poll_at(2_000);
        assert_eq!(
            changed,
            vec![root.join("src/lib.rs"), root.join("src/main.rs")],
            "sorted created+modified"
        );
        assert_eq!(watcher.last_fire_ms(), Some(2_000));

        // Inside the debounce window changes are held, then coalesce.
        std::fs::write(root.join("src/lib.rs"), "pub fn f() { g(); }\n").unwrap();
        assert!(watcher.poll_at(2_100).is_empty());
        assert!(watcher.has_pending());
        assert_eq!(watcher.pending().len(), 1);
        assert_eq!(watcher.pending()[0], root.join("src/lib.rs"));
        assert_eq!(watcher.poll_at(2_300), vec![root.join("src/lib.rs")]);
        assert!(!watcher.has_pending());

        // Deletion counts as a change.
        std::fs::remove_file(root.join("src/lib.rs")).unwrap();
        assert_eq!(watcher.poll_at(3_000), vec![root.join("src/lib.rs")]);

        // reset() re-snapshots quietly.
        std::fs::write(root.join("src/main.rs"), "fn main() { other(); }\n").unwrap();
        watcher.reset();
        assert!(watcher.poll_at(4_000).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn builtin_tasks_carry_watch_defaults() {
        let root = temp_root("builtin-watch");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        let tasks = builtin_tasks(&root);
        let build = tasks.iter().find(|t| t.label == "cargo build").unwrap();
        assert!(build.is_watchable());
        assert_eq!(
            build.watch.as_ref().unwrap().globs,
            vec!["**/*.rs", "Cargo.toml"]
        );
        assert!(!build.is_background);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn output_channel_ring_buffer_and_streaming() {
        let mut channel = TaskOutputChannel::with_capacity("build", "$rustc", 3);
        assert_eq!(channel.name(), "build");
        assert_eq!(channel.capacity(), 3);
        assert!(channel.is_empty());

        channel.mark_started();
        assert!(channel.is_running());
        for i in 1..=5 {
            channel.push_line(format!("line {i}"));
        }
        assert_eq!(channel.lines(), vec!["line 3", "line 4", "line 5"]);
        assert_eq!(channel.total_lines(), 5);
        assert_eq!(channel.dropped_lines(), 2);

        // Streaming chunks: partial lines buffer, then complete.
        channel.clear();
        assert!(channel.is_empty());
        assert_eq!(channel.total_lines(), 0);
        channel.push("error[E0308]: mismatched types\n  --> src/main.rs:10:5\nwarn");
        assert_eq!(channel.line_count(), 3, "partial line is visible");
        assert_eq!(channel.lines()[2], "warn");
        channel.push("ing: unused\n");
        assert_eq!(channel.lines()[2], "warning: unused");

        let problems = channel.problems();
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0].path, "src/main.rs");
        assert_eq!(channel.error_count(), 1);
        assert_eq!(channel.warning_count(), 1);

        channel.mark_finished(Some(101));
        assert_eq!(channel.state(), TaskRunState::Failed);
        assert_eq!(channel.exit_code(), Some(101));
        assert!(!channel.is_running());

        channel.mark_started();
        channel.push("partial without newline");
        channel.mark_finished(Some(0));
        assert_eq!(channel.state(), TaskRunState::Succeeded);
        assert_eq!(
            channel.lines().last().copied(),
            Some("partial without newline")
        );
    }

    #[test]
    fn output_channel_for_task() {
        let task = Task {
            problem_matcher: "$gcc".to_string(),
            ..Task::new("make: all", "make")
        };
        let mut channel = TaskOutputChannel::for_task(&task);
        assert_eq!(channel.name(), "make: all");
        assert_eq!(channel.problem_matcher(), "$gcc");
        assert_eq!(channel.capacity(), DEFAULT_TASK_OUTPUT_CAPACITY);
        channel.push_line("src/main.c:10:5: error: boom");
        assert_eq!(channel.error_count(), 1);
        assert_eq!(channel.text(), "src/main.c:10:5: error: boom\n");
    }

    #[test]
    fn panel_model_windows_status_and_problems() {
        let mut channel = TaskOutputChannel::with_capacity("build", "$rustc", 3);
        // Empty state is a notice row, not a blank panel.
        let model = channel.panel_model_tail(10);
        assert_eq!(model.rows.len(), 1);
        assert_eq!(model.rows[0].kind, TaskPanelRowKind::Notice);
        assert!(model.status_line.contains("idle"), "{}", model.status_line);
        assert!(model.at_bottom);

        channel.mark_started();
        for i in 1..=5 {
            channel.push_line(format!("line {i}"));
        }
        channel.push("error[E0308]: mismatched types\n  --> src/main.rs:10:5\n");
        channel.mark_finished(Some(101));

        // Tail window: last rows, dropped notice only at the top.
        let tail = channel.panel_model_tail(2);
        assert_eq!(tail.total_lines, 3, "ring buffer keeps 3 of 7 lines");
        assert_eq!(tail.first_line, 1);
        assert!(tail.at_bottom);
        assert_eq!(tail.rows.len(), 2);
        assert_eq!(tail.rows[0].line_index, Some(1));
        assert!(tail.rows.iter().all(|r| r.kind == TaskPanelRowKind::Output));
        assert_eq!(tail.error_count, 1);
        assert_eq!(tail.problems[0].path, "src/main.rs");
        assert!(
            tail.status_line.contains("failed (exit 101)"),
            "{}",
            tail.status_line
        );
        assert!(
            tail.status_line.contains("1 error(s)"),
            "{}",
            tail.status_line
        );

        // Scrolled to top: dropped-lines notice leads, not at bottom.
        let top = channel.panel_model(0, 2);
        assert_eq!(top.rows[0].kind, TaskPanelRowKind::Notice);
        assert!(top.rows[0].text.contains("dropped"), "{}", top.rows[0].text);
        assert_eq!(top.rows[1].text, "line 5");
        assert!(!top.at_bottom);
        assert_eq!(top.dropped_lines, 4);
    }
}

// ---------------------------------------------------------------------------
// UE-340 (round 41): watch/background runs feed the output channel
// directly — spawned process, streamed pipes, painted panel rows.
// ---------------------------------------------------------------------------

impl TaskOutputChannel {
    /// Paint-ready list rows (label, hint, payload) for both surfaces'
    /// panel: status header, problem rows (payload `path:line:col`
    /// for click-to-jump), then the tail window of output. Built from
    /// [`TaskOutputChannel::panel_model_tail`] so TUI list and desktop
    /// panel paint identical content.
    pub fn panel_rows(&self, max_rows: usize) -> Vec<(String, String, String)> {
        let model = self.panel_model_tail(max_rows);
        let mut rows = vec![(
            format!("☰ {}", model.status_line),
            format!(
                "{} line(s){} — Enter copies a line / jumps to a problem",
                model.total_lines,
                if model.dropped_lines > 0 {
                    format!(", {} dropped", model.dropped_lines)
                } else {
                    String::new()
                }
            ),
            String::new(),
        )];
        for problem in &model.problems {
            rows.push((
                format!(
                    "{} {}:{}:{} {}",
                    if problem.is_error() { "✗" } else { "⚠" },
                    problem.path,
                    problem.line,
                    problem.column,
                    problem.message
                ),
                problem.severity.clone(),
                format!("{}:{}:{}", problem.path, problem.line, problem.column),
            ));
        }
        for row in &model.rows {
            rows.push((row.text.clone(), String::new(), row.text.clone()));
        }
        rows
    }
}

enum TaskRunEvent {
    Chunk(String),
    Eof,
    Exit(Option<i32>),
}

/// One task run streaming into its [`TaskOutputChannel`]: the shell
/// line (already quoted by [`shell_line`]) runs under `sh -c`
/// (`cmd /C` on Windows), stdout+stderr lines feed the channel as
/// they arrive, and `poll` (UI tick, never blocks) records the exit
/// state. Watch re-runs replace the previous run (killing it first
/// if still going) and clear the channel, so the panel always shows
/// the latest run — the terminal is no longer in this path.
pub struct TaskChannelRun {
    channel: TaskOutputChannel,
    rx: std::sync::mpsc::Receiver<TaskRunEvent>,
    child: std::sync::Arc<std::sync::Mutex<Option<std::process::Child>>>,
    eofs: usize,
    exit_code: Option<Option<i32>>,
}

impl TaskChannelRun {
    pub fn spawn_shell(
        label: &str,
        problem_matcher: &str,
        shell_line: &str,
        cwd: &Path,
    ) -> Result<Self, String> {
        let (program, flag) = if cfg!(windows) {
            ("cmd", "/C")
        } else {
            ("sh", "-c")
        };
        let mut child = std::process::Command::new(program)
            .args([flag, shell_line])
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        let (tx, rx) = std::sync::mpsc::channel::<TaskRunEvent>();
        for pipe in [
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                use std::io::BufRead;
                for line in std::io::BufReader::new(pipe).lines() {
                    match line {
                        Ok(line) => {
                            if tx.send(TaskRunEvent::Chunk(format!("{line}\n"))).is_err() {
                                return;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = tx.send(TaskRunEvent::Eof);
            });
        }
        let child = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
        {
            let child = std::sync::Arc::clone(&child);
            std::thread::spawn(move || loop {
                let status = {
                    let mut guard = child.lock().unwrap_or_else(|p| p.into_inner());
                    match guard.as_mut() {
                        Some(c) => c.try_wait(),
                        None => return,
                    }
                };
                match status {
                    Ok(Some(status)) => {
                        let _ = tx.send(TaskRunEvent::Exit(status.code()));
                        return;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
                    Err(_) => {
                        let _ = tx.send(TaskRunEvent::Exit(None));
                        return;
                    }
                }
            });
        }
        let mut channel = TaskOutputChannel::new(label, problem_matcher);
        channel.mark_started();
        channel.push_line(format!("▶ task '{label}'"));
        channel.push_line(format!("$ {shell_line}"));
        Ok(TaskChannelRun {
            channel,
            rx,
            child,
            eofs: 0,
            exit_code: None,
        })
    }

    /// Drain available output into the channel; on completion record
    /// exit state. True when anything changed (repaint the panel).
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            changed = true;
            match event {
                TaskRunEvent::Chunk(chunk) => self.channel.push(&chunk),
                TaskRunEvent::Eof => self.eofs += 1,
                TaskRunEvent::Exit(code) => self.exit_code = Some(code),
            }
        }
        if self.is_finished() && self.channel.is_running() {
            self.channel.mark_finished(self.exit_code.flatten());
            changed = true;
        }
        changed
    }

    pub fn is_finished(&self) -> bool {
        self.exit_code.is_some() && self.eofs >= 2
    }

    pub fn channel(&self) -> &TaskOutputChannel {
        &self.channel
    }

    pub fn kill(&mut self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(child) = guard.as_mut()
        {
            let _ = child.kill();
        }
    }
}

#[cfg(test)]
mod tests_r41_channel_run {
    use super::*;

    #[test]
    fn panel_rows_carry_status_problems_and_output() {
        let mut channel = TaskOutputChannel::new("build", "$rustc");
        channel.mark_started();
        channel.push("error[E0308]: mismatched types\n  --> src/main.rs:4:9\nhello\n");
        let rows = channel.panel_rows(50);
        assert!(rows[0].0.contains("build — running"), "{:?}", rows[0]);
        assert!(
            rows.iter().any(|r| r.2 == "src/main.rs:4:9"),
            "problem payload for jump: {rows:?}"
        );
        assert!(rows.iter().any(|r| r.0 == "hello"));
    }

    #[test]
    fn spawn_shell_streams_into_channel_and_records_exit() {
        let mut run = TaskChannelRun::spawn_shell(
            "echoer",
            "",
            "printf 'one\\ntwo\\n'; exit 5",
            Path::new("."),
        )
        .expect("spawn sh fixture");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !run.is_finished() {
            run.poll();
            assert!(std::time::Instant::now() < deadline, "run never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        run.poll();
        let channel = run.channel();
        assert_eq!(channel.state(), TaskRunState::Failed);
        assert_eq!(channel.exit_code(), Some(5));
        let lines = channel.lines();
        assert!(lines.contains(&"one") && lines.contains(&"two"), "{lines:?}");
        assert!(channel.panel_rows(50)[0].0.contains("failed (exit 5)"));
    }
}
