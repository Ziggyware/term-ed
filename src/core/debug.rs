//! Flagship debugger foundation (shared core): breakpoints, launch configs,
//! and the Debug Adapter Protocol (DAP) wire framing / request builders.
//!
//! This module is intentionally surface-agnostic: the TUI and the desktop
//! UI both render breakpoint gutters, launch pickers, and debug controls
//! from the types defined here, and both speak to adapters through the
//! framing helpers below. No process is spawned from this module; the
//! session driver (a later layer) owns adapter I/O and feeds bytes through
//! [`dap_frame`] / [`parse_dap_frame`].
//!
//! Line numbers are 0-based everywhere in this module (editor convention).
//! Conversion to DAP's 1-based lines happens exactly once, inside
//! [`set_breakpoints_request`].

use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Breakpoints
// ---------------------------------------------------------------------------

/// A single breakpoint in a source file.
///
/// `line` is 0-based. A breakpoint may carry a `condition` (adapter-side
/// expression that must be true to stop) and/or a `log_message`
/// (a "logpoint": the adapter logs the interpolated message instead of
/// stopping). Disabled breakpoints are kept in the store but are not sent
/// to the adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    pub path: String,
    /// 0-based line number.
    pub line: usize,
    pub condition: Option<String>,
    pub log_message: Option<String>,
    pub enabled: bool,
}

impl Breakpoint {
    /// Short human-readable label, e.g. `main.rs:42`, `main.rs:42 (if x > 1)`,
    /// `main.rs:42 (log: hit {x})`, with ` [disabled]` appended when off.
    /// The line shown is 1-based, as a human reads it in the gutter.
    pub fn label(&self) -> String {
        let file = Path::new(&self.path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.clone());
        let mut out = format!("{}:{}", file, self.line + 1);
        if let Some(cond) = &self.condition {
            out.push_str(&format!(" (if {cond})"));
        }
        if let Some(msg) = &self.log_message {
            out.push_str(&format!(" (log: {msg})"));
        }
        if !self.enabled {
            out.push_str(" [disabled]");
        }
        out
    }
}

/// The workspace-wide set of breakpoints, keyed implicitly by `(path, line)`.
///
/// At most one breakpoint exists per `(path, line)` pair: toggling an
/// existing pair removes it, and setting a condition/log message on an
/// existing pair edits it in place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BreakpointStore {
    pub breakpoints: Vec<Breakpoint>,
    /// UE-326: set by `load` when the on-disk file failed to parse and
    /// was quarantined to this path (the store then starts empty).
    /// The app should toast this so the user knows their original
    /// file was preserved, not discarded. `None` on a clean load.
    pub last_quarantine: Option<PathBuf>,
}

impl BreakpointStore {
    fn index_of(&self, path: &str, line: usize) -> Option<usize> {
        self.breakpoints
            .iter()
            .position(|b| b.path == path && b.line == line)
    }

    /// Toggle a breakpoint at `(path, line)`. Returns `true` if a breakpoint
    /// is now set there, `false` if one was removed.
    pub fn toggle(&mut self, path: &str, line: usize) -> bool {
        if let Some(i) = self.index_of(path, line) {
            self.breakpoints.remove(i);
            false
        } else {
            self.breakpoints.push(Breakpoint {
                path: path.to_string(),
                line,
                condition: None,
                log_message: None,
                enabled: true,
            });
            true
        }
    }

    /// Set (or clear, with `None`) the condition on the breakpoint at
    /// `(path, line)`, creating an enabled breakpoint there if absent.
    pub fn set_condition(&mut self, path: &str, line: usize, cond: Option<String>) {
        match self.index_of(path, line) {
            Some(i) => self.breakpoints[i].condition = cond,
            None => self.breakpoints.push(Breakpoint {
                path: path.to_string(),
                line,
                condition: cond,
                log_message: None,
                enabled: true,
            }),
        }
    }

    /// Set (or clear, with `None`) the log message on the breakpoint at
    /// `(path, line)`, creating an enabled breakpoint there if absent.
    pub fn set_log_message(&mut self, path: &str, line: usize, msg: Option<String>) {
        match self.index_of(path, line) {
            Some(i) => self.breakpoints[i].log_message = msg,
            None => self.breakpoints.push(Breakpoint {
                path: path.to_string(),
                line,
                condition: None,
                log_message: msg,
                enabled: true,
            }),
        }
    }

    /// The breakpoint at `(path, line)`, if any.
    pub fn get(&self, path: &str, line: usize) -> Option<&Breakpoint> {
        self.index_of(path, line).map(|i| &self.breakpoints[i])
    }

    /// All breakpoints in `path`, sorted ascending by line.
    pub fn for_file(&self, path: &str) -> Vec<&Breakpoint> {
        let mut v: Vec<&Breakpoint> = self.breakpoints.iter().filter(|b| b.path == path).collect();
        v.sort_by_key(|b| b.line);
        v
    }

    /// Remove every breakpoint; returns how many were removed.
    pub fn clear_all(&mut self) -> usize {
        let n = self.breakpoints.len();
        self.breakpoints.clear();
        n
    }

    /// Serialize to JSON. Conditions and log messages round-trip verbatim,
    /// including spaces and unicode.
    pub fn serialize(&self) -> String {
        let arr: Vec<serde_json::Value> = self
            .breakpoints
            .iter()
            .map(|b| {
                serde_json::json!({
                    "path": b.path,
                    "line": b.line,
                    "condition": b.condition,
                    "logMessage": b.log_message,
                    "enabled": b.enabled,
                })
            })
            .collect();
        serde_json::Value::Array(arr).to_string()
    }

    /// Parse a store previously produced by [`BreakpointStore::serialize`].
    pub fn deserialize(text: &str) -> Result<BreakpointStore, String> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("invalid breakpoint data: {e}"))?;
        let arr = value
            .as_array()
            .ok_or_else(|| "invalid breakpoint data: expected a JSON array".to_string())?;
        let mut breakpoints = Vec::with_capacity(arr.len());
        for (i, item) in arr.iter().enumerate() {
            let obj = item
                .as_object()
                .ok_or_else(|| format!("invalid breakpoint data: entry {i} is not an object"))?;
            let path = obj
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("invalid breakpoint data: entry {i} has no string 'path'"))?
                .to_string();
            let line = obj.get("line").and_then(|v| v.as_u64()).ok_or_else(|| {
                format!("invalid breakpoint data: entry {i} has no non-negative 'line'")
            })? as usize;
            let opt_string = |key: &str| -> Result<Option<String>, String> {
                match obj.get(key) {
                    None | Some(serde_json::Value::Null) => Ok(None),
                    Some(v) => v.as_str().map(|s| Some(s.to_string())).ok_or_else(|| {
                        format!("invalid breakpoint data: entry {i} '{key}' is not a string")
                    }),
                }
            };
            let enabled = match obj.get("enabled") {
                None | Some(serde_json::Value::Null) => true,
                Some(v) => v.as_bool().ok_or_else(|| {
                    format!("invalid breakpoint data: entry {i} 'enabled' is not a boolean")
                })?,
            };
            breakpoints.push(Breakpoint {
                path,
                line,
                condition: opt_string("condition")?,
                log_message: opt_string("logMessage")?,
                enabled,
            });
        }
        Ok(BreakpointStore {
            breakpoints,
            last_quarantine: None,
        })
    }

    /// Write the serialized store to `path` atomically (temp file +
    /// rename, UE-326), creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.serialize())
    }

    /// Load a store from `path`. A missing file yields an empty store.
    /// A corrupt file (unparseable, or not valid UTF-8) is quarantined
    /// to `<path>.corrupt-<unix_secs>` — never deleted or overwritten
    /// by a later save — the store starts empty, and the quarantine
    /// path is recorded in
    /// [`last_quarantine`](BreakpointStore::last_quarantine) for the
    /// app to toast. Breakpoints are a convenience, never a startup
    /// blocker, so this never panics and never errors.
    pub fn load(path: &Path) -> BreakpointStore {
        match std::fs::read_to_string(path) {
            Ok(text) => match BreakpointStore::deserialize(&text) {
                Ok(store) => store,
                Err(_) => {
                    let mut store = BreakpointStore::default();
                    store.last_quarantine = quarantine_corrupt(path);
                    store
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BreakpointStore::default(),
            Err(_) => {
                let mut store = BreakpointStore::default();
                store.last_quarantine = quarantine_corrupt(path);
                store
            }
        }
    }

    /// UE-326: take the quarantine path recorded by [`load`](Self::load)
    /// (see the `last_quarantine` field), clearing it so the app toasts
    /// about a given corrupt file exactly once.
    pub fn take_last_quarantine(&mut self) -> Option<PathBuf> {
        self.last_quarantine.take()
    }
}

/// UE-326: move a corrupt store file aside to
/// `<path>.corrupt-<unix_secs>` (with a `-N` suffix if that name is
/// already taken, e.g. two quarantines in the same second) so the
/// original bytes survive for manual recovery instead of being
/// overwritten by the next save. Never deletes anything; returns the
/// quarantine path, or `None` when `path` is not a regular file or
/// the rename fails.
fn quarantine_corrupt(path: &Path) -> Option<PathBuf> {
    if !path.is_file() {
        return None;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut base = path.as_os_str().to_os_string();
    base.push(format!(".corrupt-{secs}"));
    let mut candidate = PathBuf::from(&base);
    let mut n = 1u32;
    while candidate.exists() {
        let mut name = base.clone();
        name.push(format!("-{n}"));
        candidate = PathBuf::from(name);
        n += 1;
    }
    std::fs::rename(path, &candidate).ok().map(|()| candidate)
}

/// UE-326: write `contents` to `path` atomically: write a temp file in
/// the same directory, fsync it, then rename over `path`, so a crash
/// mid-save can never leave a truncated store behind. Parent
/// directories are created as needed. On failure the temp file is
/// removed and the previous file (if any) is left untouched.
fn write_atomic(path: &Path, contents: &str) -> Result<(), String> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    let dir: &Path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "term-ed-store".to_string());
    let tmp = dir.join(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));
    let write_tmp = |tmp: &Path| -> Result<(), String> {
        let mut file = std::fs::File::create(tmp)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        file.write_all(contents.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    if let Err(e) = write_tmp(&tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot write {}: {e}", path.display())
    })
}

// ---------------------------------------------------------------------------
// Launch configurations (.vscode/launch.json shape)
// ---------------------------------------------------------------------------

/// One debug launch configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchConfig {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub stop_on_entry: bool,
    /// Environment variables as name/value pairs.
    pub env: Vec<(String, String)>,
}

/// Strip `//` line comments that appear outside JSON strings, so real-world
/// `launch.json` files (JSONC) parse. Escaped quotes inside strings are
/// honoured; `/* */` block comments are not stripped.
fn strip_line_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            out.push(b);
            if b == b'\\' && i + 1 < bytes.len() {
                out.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
        } else if b == b'"' {
            in_string = true;
            out.push(b);
            i += 1;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            // Skip to (but not past) the newline.
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else {
            out.push(b);
            i += 1;
        }
    }
    // Input was &str and we only removed ASCII comment bytes, so the result
    // is still valid UTF-8.
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// Parse launch configurations from VS Code-ish JSON.
///
/// Accepts either an object with a `"configurations"` array or a bare array
/// of configuration objects. Each configuration reads `name`, `program`,
/// `args` (array of strings), `cwd`, `stopOnEntry`, and `env` (object of
/// string values); unknown fields are ignored. `//` line comments outside
/// strings are stripped before parsing. Errors are human-readable and name
/// the offending configuration where possible.
pub fn parse_launch(text: &str) -> Result<Vec<LaunchConfig>, String> {
    let cleaned = strip_line_comments(text);
    let value: serde_json::Value =
        serde_json::from_str(&cleaned).map_err(|e| format!("invalid launch JSON: {e}"))?;
    let arr = match &value {
        serde_json::Value::Array(a) => a.clone(),
        serde_json::Value::Object(map) => match map.get("configurations") {
            Some(serde_json::Value::Array(a)) => a.clone(),
            Some(_) => {
                return Err("invalid launch file: 'configurations' must be an array".to_string());
            }
            None => {
                return Err(
                    "invalid launch file: expected a 'configurations' array or a bare array"
                        .to_string(),
                );
            }
        },
        _ => {
            return Err(
                "invalid launch file: expected an object or an array at the top level".to_string(),
            );
        }
    };

    let mut configs = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| {
            format!(
                "invalid launch file: configuration {} is not an object",
                i + 1
            )
        })?;
        let name = match obj.get("name") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => {
                return Err(format!(
                    "invalid launch file: configuration {} 'name' must be a string",
                    i + 1
                ));
            }
            None => format!("Configuration {}", i + 1),
        };
        let program = match obj.get("program") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => {
                return Err(format!(
                    "invalid launch file: '{name}' 'program' must be a string"
                ));
            }
            None => {
                return Err(format!(
                    "invalid launch file: '{name}' is missing required 'program'"
                ));
            }
        };
        let args = match obj.get("args") {
            None | Some(serde_json::Value::Null) => Vec::new(),
            Some(serde_json::Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for a in items {
                    match a.as_str() {
                        Some(s) => out.push(s.to_string()),
                        None => {
                            return Err(format!(
                                "invalid launch file: '{name}' 'args' must contain only strings"
                            ));
                        }
                    }
                }
                out
            }
            Some(_) => {
                return Err(format!(
                    "invalid launch file: '{name}' 'args' must be an array of strings"
                ));
            }
        };
        let cwd = match obj.get("cwd") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(_) => {
                return Err(format!(
                    "invalid launch file: '{name}' 'cwd' must be a string"
                ));
            }
        };
        let stop_on_entry = match obj.get("stopOnEntry") {
            None | Some(serde_json::Value::Null) => false,
            Some(serde_json::Value::Bool(b)) => *b,
            Some(_) => {
                return Err(format!(
                    "invalid launch file: '{name}' 'stopOnEntry' must be a boolean"
                ));
            }
        };
        let env = match obj.get("env") {
            None | Some(serde_json::Value::Null) => Vec::new(),
            Some(serde_json::Value::Object(map)) => {
                let mut out = Vec::with_capacity(map.len());
                for (k, v) in map {
                    match v.as_str() {
                        Some(s) => out.push((k.clone(), s.to_string())),
                        None => {
                            return Err(format!(
                                "invalid launch file: '{name}' env '{k}' must be a string"
                            ));
                        }
                    }
                }
                out
            }
            Some(_) => {
                return Err(format!(
                    "invalid launch file: '{name}' 'env' must be an object of strings"
                ));
            }
        };
        configs.push(LaunchConfig {
            name,
            program,
            args,
            cwd,
            stop_on_entry,
            env,
        });
    }
    Ok(configs)
}

// ---------------------------------------------------------------------------
// DAP wire framing + request builders
// ---------------------------------------------------------------------------

/// Frame a JSON message for the DAP wire:
/// `Content-Length: N\r\n\r\n` followed by the UTF-8 JSON bytes.
pub fn dap_frame(json: &str) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", json.len()).into_bytes();
    out.extend_from_slice(json.as_bytes());
    out
}

/// Parse one DAP frame from the front of `bytes`.
///
/// Returns `(json, bytes_consumed)` where `bytes_consumed` covers the header
/// plus body, so a streaming reader can drain exactly that many bytes and
/// parse the next frame. Returns `None` if the header is incomplete or
/// invalid, or if the full body has not arrived yet. Additional headers
/// (e.g. `Content-Type`) are tolerated and ignored; header names are matched
/// case-insensitively.
pub fn parse_dap_frame(bytes: &[u8]) -> Option<(String, usize)> {
    // Find the header/body separator.
    let sep = bytes.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header = std::str::from_utf8(&bytes[..sep]).ok()?;
    let mut content_length: Option<usize> = None;
    for line in header.split("\r\n") {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            content_length = Some(value.trim().parse::<usize>().ok()?);
        }
    }
    let len = content_length?;
    let body_start = sep + 4;
    let body_end = body_start.checked_add(len)?;
    if bytes.len() < body_end {
        return None; // Body not fully arrived yet.
    }
    let json = std::str::from_utf8(&bytes[body_start..body_end]).ok()?;
    Some((json.to_string(), body_end))
}

/// The DAP `initialize` request that opens every adapter session.
pub fn initialize_request(seq: u64) -> String {
    serde_json::json!({
        "seq": seq,
        "type": "request",
        "command": "initialize",
        "arguments": {
            "adapterID": "term-ed",
            "pathFormat": "path",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "supportsVariableType": true,
            "supportsRunInTerminalRequest": true,
        }
    })
    .to_string()
}

/// The DAP `setBreakpoints` request for one source file.
///
/// Only enabled breakpoints are sent. Editor 0-based lines become DAP
/// 1-based lines; `condition` and `logMessage` are included when present.
pub fn set_breakpoints_request(seq: u64, path: &str, bps: &[&Breakpoint]) -> String {
    let breakpoints: Vec<serde_json::Value> = bps
        .iter()
        .filter(|b| b.enabled)
        .map(|b| {
            let mut obj = serde_json::json!({ "line": b.line + 1 });
            if let Some(cond) = &b.condition {
                obj["condition"] = serde_json::Value::String(cond.clone());
            }
            if let Some(msg) = &b.log_message {
                obj["logMessage"] = serde_json::Value::String(msg.clone());
            }
            obj
        })
        .collect();
    serde_json::json!({
        "seq": seq,
        "type": "request",
        "command": "setBreakpoints",
        "arguments": {
            "source": { "path": path },
            "breakpoints": breakpoints,
            "sourceModified": false,
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_sets_then_removes() {
        let mut store = BreakpointStore::default();
        assert!(store.toggle("/src/main.rs", 10));
        assert!(store.get("/src/main.rs", 10).is_some());
        assert!(!store.toggle("/src/main.rs", 10));
        assert!(store.get("/src/main.rs", 10).is_none());
        assert!(store.breakpoints.is_empty());
    }

    #[test]
    fn label_shows_file_one_based_line_and_flags() {
        let bp = Breakpoint {
            path: "/home/u/proj/src/main.rs".into(),
            line: 41,
            condition: Some("x > 1".into()),
            log_message: None,
            enabled: true,
        };
        assert_eq!(bp.label(), "main.rs:42 (if x > 1)");
        let log = Breakpoint {
            condition: None,
            log_message: Some("hit {x}".into()),
            enabled: false,
            ..bp
        };
        assert_eq!(log.label(), "main.rs:42 (log: hit {x}) [disabled]");
    }

    #[test]
    fn set_condition_creates_then_edits_in_place() {
        let mut store = BreakpointStore::default();
        store.set_condition("/a.rs", 3, Some("n == 0".into()));
        assert_eq!(store.breakpoints.len(), 1);
        assert_eq!(
            store.get("/a.rs", 3).unwrap().condition.as_deref(),
            Some("n == 0")
        );
        store.set_condition("/a.rs", 3, None);
        assert_eq!(store.breakpoints.len(), 1);
        assert_eq!(store.get("/a.rs", 3).unwrap().condition, None);
    }

    #[test]
    fn set_log_message_creates_then_edits_in_place() {
        let mut store = BreakpointStore::default();
        store.set_log_message("/a.rs", 7, Some("value is {v}".into()));
        assert_eq!(store.breakpoints.len(), 1);
        assert!(store.get("/a.rs", 7).unwrap().enabled);
        store.set_log_message("/a.rs", 7, Some("again {v}".into()));
        assert_eq!(store.breakpoints.len(), 1);
        assert_eq!(
            store.get("/a.rs", 7).unwrap().log_message.as_deref(),
            Some("again {v}")
        );
    }

    #[test]
    fn for_file_is_sorted_and_scoped() {
        let mut store = BreakpointStore::default();
        store.toggle("/a.rs", 30);
        store.toggle("/b.rs", 1);
        store.toggle("/a.rs", 5);
        store.toggle("/a.rs", 12);
        let lines: Vec<usize> = store.for_file("/a.rs").iter().map(|b| b.line).collect();
        assert_eq!(lines, vec![5, 12, 30]);
        assert!(store.for_file("/missing.rs").is_empty());
    }

    #[test]
    fn clear_all_reports_count() {
        let mut store = BreakpointStore::default();
        store.toggle("/a.rs", 1);
        store.toggle("/a.rs", 2);
        store.toggle("/b.rs", 1);
        assert_eq!(store.clear_all(), 3);
        assert_eq!(store.clear_all(), 0);
    }

    #[test]
    fn serialize_round_trips_spaces_and_unicode() {
        let mut store = BreakpointStore::default();
        store.set_condition(
            "/sp ace/ü.rs",
            9,
            Some("name == \"héllo wörld\" && n > 2".into()),
        );
        store.set_log_message("/sp ace/ü.rs", 10, Some("log: {x} → ✓".into()));
        store.toggle("/plain.rs", 0);
        store.breakpoints[2].enabled = false;
        let text = store.serialize();
        let back = BreakpointStore::deserialize(&text).expect("round-trip parses");
        assert_eq!(back, store);
    }

    #[test]
    fn deserialize_rejects_garbage_with_message() {
        assert!(BreakpointStore::deserialize("not json").is_err());
        assert!(BreakpointStore::deserialize("{}").is_err());
        assert!(BreakpointStore::deserialize("[{\"line\":1}]").is_err());
        assert!(BreakpointStore::deserialize("[{\"path\":\"/a.rs\",\"line\":-1}]").is_err());
        assert_eq!(
            BreakpointStore::deserialize("[]").unwrap(),
            BreakpointStore::default()
        );
    }

    #[test]
    fn save_and_load_round_trip_and_tolerate_missing() {
        let dir = std::env::temp_dir().join(format!("term-ed-debug-test-{}", std::process::id()));
        let file = dir.join("nested").join("breakpoints.json");
        let mut store = BreakpointStore::default();
        store.set_condition("/a.rs", 4, Some("x".into()));
        store.save(&file).expect("save works");
        assert_eq!(BreakpointStore::load(&file), store);
        assert_eq!(
            BreakpointStore::load(&dir.join("does-not-exist.json")),
            BreakpointStore::default()
        );
        std::fs::write(&file, "corrupt{{{").unwrap();
        let mut loaded = BreakpointStore::load(&file);
        assert!(loaded.breakpoints.is_empty());
        let quarantined = loaded
            .take_last_quarantine()
            .expect("corrupt file is quarantined");
        assert!(!file.exists(), "original moved aside, not copied");
        assert_eq!(std::fs::read_to_string(&quarantined).unwrap(), "corrupt{{{");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_load_quarantines_and_save_is_atomic() {
        let dir = std::env::temp_dir().join(format!("term-ed-debug-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("breakpoints.json");
        // Missing file: empty store, no quarantine, nothing created.
        let loaded = BreakpointStore::load(&file);
        assert_eq!(loaded, BreakpointStore::default());
        assert_eq!(loaded.last_quarantine, None);
        assert!(!file.exists());
        // Corrupt file: quarantined with bytes preserved.
        std::fs::write(&file, "[{bad json").unwrap();
        let mut loaded = BreakpointStore::load(&file);
        assert!(loaded.breakpoints.is_empty());
        let quarantined = loaded.take_last_quarantine().expect("quarantined");
        assert!(
            quarantined
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".corrupt-")
        );
        assert_eq!(std::fs::read_to_string(&quarantined).unwrap(), "[{bad json");
        // Atomic save (twice: create + overwrite) leaves only the
        // store file and the quarantine file — no temp leftovers —
        // and never touches the quarantined original.
        let mut store = BreakpointStore::default();
        store.toggle("/a.rs", 1);
        store.save(&file).unwrap();
        store.toggle("/a.rs", 2);
        store.save(&file).unwrap();
        assert_eq!(BreakpointStore::load(&file), store);
        assert_eq!(std::fs::read_to_string(&quarantined).unwrap(), "[{bad json");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "store + quarantine only: {names:?}");
        assert!(names.iter().any(|n| n == "breakpoints.json"));
        assert!(names.iter().any(|n| n.contains(".corrupt-")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_launch_object_form() {
        let text = r#"{
            "version": "0.2.0",
            "configurations": [
                {
                    "name": "Debug app",
                    "type": "lldb",
                    "request": "launch",
                    "program": "${workspaceFolder}/target/debug/app",
                    "args": ["--port", "8080"],
                    "cwd": "${workspaceFolder}",
                    "stopOnEntry": true,
                    "env": { "RUST_LOG": "debug" }
                }
            ]
        }"#;
        let configs = parse_launch(text).expect("parses");
        assert_eq!(configs.len(), 1);
        let c = &configs[0];
        assert_eq!(c.name, "Debug app");
        assert_eq!(c.args, vec!["--port".to_string(), "8080".to_string()]);
        assert_eq!(c.cwd.as_deref(), Some("${workspaceFolder}"));
        assert!(c.stop_on_entry);
        assert_eq!(c.env, vec![("RUST_LOG".to_string(), "debug".to_string())]);
    }

    #[test]
    fn parse_launch_bare_array_and_defaults() {
        let configs = parse_launch(r#"[{"program": "/bin/app"}]"#).expect("parses");
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].name, "Configuration 1");
        assert!(configs[0].args.is_empty());
        assert_eq!(configs[0].cwd, None);
        assert!(!configs[0].stop_on_entry);
        assert!(configs[0].env.is_empty());
    }

    #[test]
    fn parse_launch_strips_line_comments_outside_strings() {
        let text = r#"{
            // leading comment
            "configurations": [
                { "name": "A // not a comment", "program": "/bin/app" } // trailing
            ]
        }"#;
        let configs = parse_launch(text).expect("parses with comments");
        assert_eq!(configs[0].name, "A // not a comment");
    }

    #[test]
    fn parse_launch_errors_are_readable() {
        assert!(parse_launch("nope").unwrap_err().contains("invalid launch"));
        assert!(parse_launch("{}").unwrap_err().contains("configurations"));
        assert!(
            parse_launch(r#"[{"name":"x"}]"#)
                .unwrap_err()
                .contains("program")
        );
        assert!(
            parse_launch(r#"[{"program":"/bin/app","args":[1]}]"#)
                .unwrap_err()
                .contains("args")
        );
    }

    #[test]
    fn dap_frame_and_parse_round_trip() {
        let json = r#"{"seq":1,"type":"request"}"#;
        let framed = dap_frame(json);
        let expected_header = format!("Content-Length: {}\r\n\r\n", json.len());
        assert!(framed.starts_with(expected_header.as_bytes()));
        let (parsed, consumed) = parse_dap_frame(&framed).expect("parses");
        assert_eq!(parsed, json);
        assert_eq!(consumed, framed.len());
    }

    #[test]
    fn parse_dap_frame_handles_partial_and_pipelined_input() {
        let framed = dap_frame("{\"a\":1}");
        // Header only, and truncated body: incomplete.
        assert_eq!(parse_dap_frame(&framed[..10]), None);
        assert_eq!(parse_dap_frame(&framed[..framed.len() - 1]), None);
        // Two frames back to back: consume exactly the first.
        let mut two = framed.clone();
        two.extend_from_slice(&dap_frame("{\"b\":2}"));
        let (first, consumed) = parse_dap_frame(&two).expect("first parses");
        assert_eq!(first, "{\"a\":1}");
        let (second, _) = parse_dap_frame(&two[consumed..]).expect("second parses");
        assert_eq!(second, "{\"b\":2}");
    }

    #[test]
    fn parse_dap_frame_rejects_invalid_headers() {
        assert_eq!(parse_dap_frame(b"garbage\r\n\r\n{}"), None);
        assert_eq!(parse_dap_frame(b"Content-Length: nope\r\n\r\n{}"), None);
        assert_eq!(parse_dap_frame(b"Content-Type: text/plain\r\n\r\n{}"), None);
        // Extra headers and case-insensitive names are fine.
        let ok = b"content-length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}";
        assert_eq!(parse_dap_frame(ok).unwrap().0, "{}");
    }

    #[test]
    fn initialize_request_shape() {
        let v: serde_json::Value = serde_json::from_str(&initialize_request(7)).unwrap();
        assert_eq!(v["seq"], 7);
        assert_eq!(v["type"], "request");
        assert_eq!(v["command"], "initialize");
        assert_eq!(v["arguments"]["adapterID"], "term-ed");
        assert_eq!(v["arguments"]["pathFormat"], "path");
        assert_eq!(v["arguments"]["linesStartAt1"], true);
    }

    #[test]
    fn set_breakpoints_request_is_one_based_and_skips_disabled() {
        let on = Breakpoint {
            path: "/a.rs".into(),
            line: 0,
            condition: Some("x > 0".into()),
            log_message: None,
            enabled: true,
        };
        let log = Breakpoint {
            path: "/a.rs".into(),
            line: 9,
            condition: None,
            log_message: Some("hit".into()),
            enabled: true,
        };
        let off = Breakpoint {
            path: "/a.rs".into(),
            line: 20,
            condition: None,
            log_message: None,
            enabled: false,
        };
        let text = set_breakpoints_request(3, "/a.rs", &[&on, &log, &off]);
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["command"], "setBreakpoints");
        assert_eq!(v["arguments"]["source"]["path"], "/a.rs");
        let bps = v["arguments"]["breakpoints"].as_array().unwrap();
        assert_eq!(bps.len(), 2, "disabled breakpoint must not be sent");
        assert_eq!(bps[0]["line"], 1);
        assert_eq!(bps[0]["condition"], "x > 0");
        assert!(bps[0].get("logMessage").is_none());
        assert_eq!(bps[1]["line"], 10);
        assert_eq!(bps[1]["logMessage"], "hit");
    }
}
