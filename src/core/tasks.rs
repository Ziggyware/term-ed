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
//!
//! This module never spawns processes; it describes argv/shell lines and
//! parses output, leaving execution and permission prompts to the surfaces.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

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
}
