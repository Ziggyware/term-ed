//! Macro recording and playback storage (shared core).
//!
//! A macro is an ordered list of command ids captured while recording.
//! Playback is the caller's job: it re-dispatches each step's command id
//! through the normal command registry, so macros inherit the same
//! permission/approval flow as typing the commands by hand. This module
//! only owns capture ([`MacroRecorder`]) and named persistence
//! ([`MacroStore`]); it never executes anything itself.
//!
//! On-disk format (v1), one directive per line:
//!
//! ```text
//! # term-ed macros v1
//! macro <hex(name)> <step-count>
//! step <hex(command-id)>
//! ...
//! ```
//!
//! Names and steps are hex-encoded UTF-8, so spaces, tabs, newlines and
//! arbitrary unicode round-trip exactly with no escaping edge cases.

use std::path::{Path, PathBuf};

/// Command ids that must never be captured into a macro: recording the
/// macro controls themselves would make playback recurse or stop itself.
/// [`MacroRecorder::record`] ignores any id starting with `macro.`, which
/// covers these and any future macro-control commands.
pub const EXCLUDED: &[&str] = &[
    "macro.record",
    "macro.stop",
    "macro.play-last",
    "macro.play",
    "macro.save",
    "macro.delete",
    "macro.list",
];

/// UE-294: step prefix for captured typed text. A macro step is a
/// command id, except text steps (`text:<hex>`) and argument steps
/// (`arg:<hex(command-id)>:<hex(argument)>`), which carry the exact
/// text/argument the user typed — command ids alone cannot replay
/// typing, since typed characters never dispatch a command. Playback
/// (coordinator, `app/core.rs::play_macro`) must decode these via
/// [`decode_text_step`] / [`decode_arg_step`] and insert/run them;
/// capture wiring is `record_text` from the typed-char/paste path
/// and `record_with_arg` from prompt-argument commands.
pub const TEXT_STEP_PREFIX: &str = "text:";
/// UE-294: step prefix for a command captured with its argument.
pub const ARG_STEP_PREFIX: &str = "arg:";

/// Encode typed text as a macro step (hex, so any text round-trips).
pub fn encode_text_step(text: &str) -> String {
    format!("{TEXT_STEP_PREFIX}{}", hex_encode(text))
}

/// Decode a text step back to the typed text; `None` for other steps.
pub fn decode_text_step(step: &str) -> Option<String> {
    hex_decode(step.strip_prefix(TEXT_STEP_PREFIX)?).ok()
}

/// Encode a command id + argument as one macro step.
pub fn encode_arg_step(command_id: &str, argument: &str) -> String {
    format!(
        "{ARG_STEP_PREFIX}{}:{}",
        hex_encode(command_id),
        hex_encode(argument)
    )
}

/// Decode an argument step to `(command_id, argument)`.
pub fn decode_arg_step(step: &str) -> Option<(String, String)> {
    let rest = step.strip_prefix(ARG_STEP_PREFIX)?;
    let (id, arg) = rest.split_once(':')?;
    Some((hex_decode(id).ok()?, hex_decode(arg).ok()?))
}

/// Maximum macro name length, in characters.
pub const MAX_NAME_CHARS: usize = 64;
/// Maximum number of steps in one macro.
pub const MAX_STEPS: usize = 10_000;

/// A named, ordered sequence of command ids.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Macro {
    pub name: String,
    pub steps: Vec<String>,
}

impl Macro {
    pub fn new(name: impl Into<String>, steps: Vec<String>) -> Self {
        Self {
            name: name.into(),
            steps,
        }
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Captures command ids between [`start`](MacroRecorder::start) and
/// [`stop`](MacroRecorder::stop). Feed it every dispatched command id;
/// it ignores ids while not recording and always ignores macro-control
/// ids (anything starting with `macro.`).
#[derive(Clone, Debug, Default)]
pub struct MacroRecorder {
    recording: bool,
    current: Vec<String>,
}

impl MacroRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Begin recording, discarding any previously captured steps.
    pub fn start(&mut self) {
        self.recording = true;
        self.current.clear();
    }

    /// Stop recording and return the captured steps. Calling `stop`
    /// when not recording returns whatever was captured (usually empty)
    /// and leaves the recorder empty.
    pub fn stop(&mut self) -> Vec<String> {
        self.recording = false;
        std::mem::take(&mut self.current)
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Capture one dispatched command id. No-op when not recording, for
    /// empty ids, and for macro-control ids (`macro.*`, see [`EXCLUDED`]).
    pub fn record(&mut self, command_id: &str) {
        if !self.recording || command_id.is_empty() || command_id.starts_with("macro.") {
            return;
        }
        if self.current.len() < MAX_STEPS {
            self.current.push(command_id.to_string());
        }
    }

    /// UE-294: capture typed/pasted text. Consecutive text coalesces
    /// into one step, so typing a word is one replayable insertion,
    /// not one step per character. No-op when not recording or empty.
    pub fn record_text(&mut self, text: &str) {
        if !self.recording || text.is_empty() {
            return;
        }
        if let Some(last) = self.current.last_mut()
            && let Some(existing) = decode_text_step(last)
        {
            *last = encode_text_step(&format!("{existing}{text}"));
            return;
        }
        if self.current.len() < MAX_STEPS {
            self.current.push(encode_text_step(text));
        }
    }

    /// UE-294: capture a command together with the argument it was
    /// run with (prompt input, chosen path, …), so playback replays
    /// the same invocation instead of re-prompting or running bare.
    pub fn record_with_arg(&mut self, command_id: &str, argument: &str) {
        if !self.recording || command_id.is_empty() || command_id.starts_with("macro.") {
            return;
        }
        if self.current.len() < MAX_STEPS {
            self.current.push(encode_arg_step(command_id, argument));
        }
    }

    /// Number of steps captured so far in the current recording.
    pub fn len(&self) -> usize {
        self.current.len()
    }

    pub fn is_empty(&self) -> bool {
        self.current.is_empty()
    }

    /// The steps captured so far, without stopping the recording.
    pub fn peek(&self) -> &[String] {
        &self.current
    }
}

/// The user's named macros, in insertion order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MacroStore {
    pub macros: Vec<Macro>,
    /// UE-326: set by `load` when the on-disk file failed to parse and
    /// was quarantined to this path (the store then starts empty).
    /// The app should toast this so the user knows their original
    /// file was preserved, not discarded. `None` on a clean load.
    pub last_quarantine: Option<PathBuf>,
}

impl MacroStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a macro, replacing any existing macro with the same name
    /// (keeping its position in the list). Validates: name non-empty
    /// and at most [`MAX_NAME_CHARS`] characters; steps non-empty, at
    /// most [`MAX_STEPS`], and free of empty command ids.
    pub fn add(&mut self, name: &str, steps: Vec<String>) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("macro name must not be empty".to_string());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!(
                "macro name is {} characters; maximum is {MAX_NAME_CHARS}",
                name.chars().count()
            ));
        }
        if steps.is_empty() {
            return Err("macro must contain at least one step".to_string());
        }
        if steps.len() > MAX_STEPS {
            return Err(format!(
                "macro has {} steps; maximum is {MAX_STEPS}",
                steps.len()
            ));
        }
        if steps.iter().any(|s| s.trim().is_empty()) {
            return Err("macro steps must not contain empty command ids".to_string());
        }
        if let Some(existing) = self.macros.iter_mut().find(|m| m.name == name) {
            existing.steps = steps;
        } else {
            self.macros.push(Macro::new(name, steps));
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Macro> {
        self.macros.iter().find(|m| m.name == name)
    }

    /// Remove a macro by name. Returns true if one was removed.
    pub fn delete(&mut self, name: &str) -> bool {
        let before = self.macros.len();
        self.macros.retain(|m| m.name != name);
        self.macros.len() != before
    }

    /// Macro names in insertion order (for palettes/menus).
    pub fn names(&self) -> Vec<String> {
        self.macros.iter().map(|m| m.name.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.macros.len()
    }

    pub fn is_empty(&self) -> bool {
        self.macros.is_empty()
    }

    /// Serialize to the v1 text format described in the module docs.
    pub fn serialize(&self) -> String {
        let mut out = String::from("# term-ed macros v1\n");
        for m in &self.macros {
            out.push_str(&format!(
                "macro {} {}\n",
                hex_encode(&m.name),
                m.steps.len()
            ));
            for step in &m.steps {
                out.push_str(&format!("step {}\n", hex_encode(step)));
            }
        }
        out
    }

    /// Parse the v1 text format. Blank lines and `#` comments are
    /// skipped. Any malformed line, truncated macro, or invalid macro
    /// (per [`add`](MacroStore::add) validation) is an `Err` naming the
    /// line; nothing is partially returned.
    pub fn deserialize(text: &str) -> Result<MacroStore, String> {
        let mut store = MacroStore::default();
        // (name, expected steps, steps so far, header line number)
        let mut pending: Option<(String, usize, Vec<String>, usize)> = None;

        let finish = |store: &mut MacroStore,
                      pending: &mut Option<(String, usize, Vec<String>, usize)>|
         -> Result<(), String> {
            if let Some((name, expected, steps, line)) = pending.take() {
                if steps.len() != expected {
                    return Err(format!(
                        "line {line}: macro '{name}' declares {expected} steps but has {}",
                        steps.len()
                    ));
                }
                store
                    .add(&name, steps)
                    .map_err(|e| format!("line {line}: {e}"))?;
            }
            Ok(())
        };

        for (idx, raw) in text.lines().enumerate() {
            let line_no = idx + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("macro") => {
                    finish(&mut store, &mut pending)?;
                    let name_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: macro header missing name"))?;
                    let count_s = parts.next().ok_or_else(|| {
                        format!("line {line_no}: macro header missing step count")
                    })?;
                    if parts.next().is_some() {
                        return Err(format!("line {line_no}: unexpected extra fields"));
                    }
                    let name = hex_decode(name_hex)
                        .map_err(|e| format!("line {line_no}: bad macro name: {e}"))?;
                    let count: usize = count_s
                        .parse()
                        .map_err(|_| format!("line {line_no}: bad step count '{count_s}'"))?;
                    if count > MAX_STEPS {
                        return Err(format!(
                            "line {line_no}: step count {count} exceeds maximum {MAX_STEPS}"
                        ));
                    }
                    pending = Some((name, count, Vec::new(), line_no));
                }
                Some("step") => {
                    let step_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: step missing command id"))?;
                    if parts.next().is_some() {
                        return Err(format!("line {line_no}: unexpected extra fields"));
                    }
                    let step = hex_decode(step_hex)
                        .map_err(|e| format!("line {line_no}: bad step: {e}"))?;
                    match &mut pending {
                        Some((_, expected, steps, _)) => {
                            if steps.len() >= *expected {
                                return Err(format!(
                                    "line {line_no}: more steps than the macro header declares"
                                ));
                            }
                            steps.push(step);
                        }
                        None => {
                            return Err(format!("line {line_no}: step outside any macro"));
                        }
                    }
                }
                Some(other) => {
                    return Err(format!("line {line_no}: unknown directive '{other}'"));
                }
                None => unreachable!("non-empty line has a first token"),
            }
        }
        finish(&mut store, &mut pending)?;
        Ok(store)
    }

    /// Write the store to `path` atomically (temp file + rename,
    /// UE-326), creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.serialize())
    }

    /// Load a store from `path`. A missing file yields an empty store.
    /// A corrupt file (unparseable, or not valid UTF-8) is quarantined
    /// to `<path>.corrupt-<unix_secs>` — never deleted or overwritten
    /// by a later save — the store starts empty, and the quarantine
    /// path is recorded in [`last_quarantine`](MacroStore::last_quarantine)
    /// for the app to toast. This never panics and never errors, so a
    /// damaged macros file can never block editor startup.
    pub fn load(path: &Path) -> MacroStore {
        match std::fs::read_to_string(path) {
            Ok(text) => match MacroStore::deserialize(&text) {
                Ok(store) => store,
                Err(_) => {
                    let mut store = MacroStore::default();
                    store.last_quarantine = quarantine_corrupt(path);
                    store
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => MacroStore::default(),
            Err(_) => {
                let mut store = MacroStore::default();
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

fn hex_encode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(s: &str) -> Result<String, String> {
    let bytes = s.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err("odd-length hex".to_string());
    }
    let nibble = |b: u8| -> Result<u8, String> {
        match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            b'A'..=b'F' => Ok(b - b'A' + 10),
            _ => Err(format!("invalid hex character '{}'", b as char)),
        }
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    String::from_utf8(out).map_err(|_| "decoded bytes are not valid UTF-8".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn recorder_captures_between_start_and_stop() {
        let mut r = MacroRecorder::default();
        r.record("edit.copy"); // not recording yet: ignored
        assert!(!r.is_recording());
        r.start();
        assert!(r.is_recording());
        r.record("edit.copy");
        r.record("edit.paste");
        assert_eq!(r.len(), 2);
        assert_eq!(r.peek(), steps(&["edit.copy", "edit.paste"]).as_slice());
        let captured = r.stop();
        assert_eq!(captured, steps(&["edit.copy", "edit.paste"]));
        assert!(!r.is_recording());
        assert_eq!(r.len(), 0);
    }

    #[test]
    fn recorder_ignores_macro_control_ids() {
        let mut r = MacroRecorder::default();
        r.start();
        for id in EXCLUDED {
            r.record(id);
        }
        r.record("macro.anything-else");
        r.record("edit.cut");
        assert_eq!(r.stop(), steps(&["edit.cut"]));
    }

    #[test]
    fn recorder_start_discards_previous_capture() {
        let mut r = MacroRecorder::default();
        r.start();
        r.record("edit.copy");
        r.start();
        assert_eq!(r.len(), 0);
        r.record("edit.paste");
        assert_eq!(r.stop(), steps(&["edit.paste"]));
    }

    #[test]
    fn recorder_stop_when_idle_is_empty() {
        let mut r = MacroRecorder::default();
        assert!(r.stop().is_empty());
        assert!(r.is_empty());
    }

    #[test]
    fn store_add_get_names_delete() {
        let mut s = MacroStore::default();
        s.add("tidy", steps(&["edit.select-all", "format.document"]))
            .unwrap();
        s.add("shout", steps(&["edit.uppercase"])).unwrap();
        assert_eq!(s.names(), vec!["tidy".to_string(), "shout".to_string()]);
        assert_eq!(s.get("tidy").unwrap().steps.len(), 2);
        assert!(s.get("missing").is_none());
        assert!(s.delete("tidy"));
        assert!(!s.delete("tidy"));
        assert_eq!(s.names(), vec!["shout".to_string()]);
    }

    #[test]
    fn store_add_replaces_same_name_in_place() {
        let mut s = MacroStore::default();
        s.add("a", steps(&["one"])).unwrap();
        s.add("b", steps(&["two"])).unwrap();
        s.add("a", steps(&["three", "four"])).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s.names(), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(s.get("a").unwrap().steps, steps(&["three", "four"]));
    }

    #[test]
    fn store_add_validates_name_and_steps() {
        let mut s = MacroStore::default();
        assert!(s.add("", steps(&["x"])).is_err());
        assert!(s.add("   ", steps(&["x"])).is_err());
        assert!(
            s.add(&"n".repeat(MAX_NAME_CHARS + 1), steps(&["x"]))
                .is_err()
        );
        assert!(s.add(&"n".repeat(MAX_NAME_CHARS), steps(&["x"])).is_ok());
        assert!(s.add("empty", vec![]).is_err());
        assert!(s.add("huge", vec!["x".to_string(); MAX_STEPS + 1]).is_err());
        assert!(s.add("blank-step", steps(&["ok", " "])).is_err());
    }

    #[test]
    fn serialize_deserialize_round_trip() {
        let mut s = MacroStore::default();
        s.add("tidy up", steps(&["edit.select-all", "format.document"]))
            .unwrap();
        s.add("second", steps(&["git.commit"])).unwrap();
        let text = s.serialize();
        let back = MacroStore::deserialize(&text).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn round_trip_spaces_tabs_newlines_and_unicode() {
        let mut s = MacroStore::default();
        s.add(
            "sp ace\ttab\nnewline ☃ é",
            steps(&["cmd with spaces", "cmd\twith\ttabs", "ünïcode.✓"]),
        )
        .unwrap();
        let back = MacroStore::deserialize(&s.serialize()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.macros[0].name, "sp ace\ttab\nnewline ☃ é");
    }

    #[test]
    fn deserialize_empty_and_comment_only() {
        assert_eq!(MacroStore::deserialize("").unwrap(), MacroStore::default());
        assert_eq!(
            MacroStore::deserialize("# term-ed macros v1\n\n  # note\n").unwrap(),
            MacroStore::default()
        );
    }

    #[test]
    fn deserialize_rejects_garbage_with_line_numbers() {
        assert!(
            MacroStore::deserialize("bogus line\n")
                .unwrap_err()
                .contains("line 1")
        );
        assert!(
            MacroStore::deserialize("step 61\n")
                .unwrap_err()
                .contains("line 1")
        );
        // Header declares 2 steps, only 1 present.
        let truncated = format!("macro {} 2\nstep {}\n", hex_encode("m"), hex_encode("x"));
        assert!(
            MacroStore::deserialize(&truncated)
                .unwrap_err()
                .contains("declares 2 steps")
        );
        // Bad hex.
        assert!(MacroStore::deserialize("macro zz 1\nstep 61\n").is_err());
        // More steps than declared.
        let extra = format!(
            "macro {} 1\nstep {}\nstep {}\n",
            hex_encode("m"),
            hex_encode("x"),
            hex_encode("y")
        );
        assert!(MacroStore::deserialize(&extra).is_err());
    }

    #[test]
    fn deserialize_duplicate_names_replace() {
        let text = format!(
            "macro {n} 1\nstep {a}\nmacro {n} 1\nstep {b}\n",
            n = hex_encode("m"),
            a = hex_encode("first"),
            b = hex_encode("second")
        );
        let s = MacroStore::deserialize(&text).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s.get("m").unwrap().steps, steps(&["second"]));
    }

    #[test]
    fn save_and_load_round_trip_creates_parents() {
        let dir = std::env::temp_dir().join(format!("term-ed-macros-test-{}", std::process::id()));
        let path = dir.join("nested").join("macros.txt");
        let mut s = MacroStore::default();
        s.add("persisted", steps(&["edit.copy"])).unwrap();
        s.save(&path).unwrap();
        assert_eq!(MacroStore::load(&path), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_is_default_and_corrupt_is_quarantined() {
        let missing = std::env::temp_dir().join("term-ed-macros-definitely-missing-xyz.txt");
        let loaded = MacroStore::load(&missing);
        assert_eq!(loaded, MacroStore::default());
        assert_eq!(loaded.last_quarantine, None);
        assert!(!missing.exists(), "load must not create the file");

        let dir =
            std::env::temp_dir().join(format!("term-ed-macros-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("macros.txt");
        std::fs::write(&path, "not a macro file at all {{{").unwrap();
        let mut loaded = MacroStore::load(&path);
        assert!(loaded.is_empty());
        let quarantined = loaded
            .take_last_quarantine()
            .expect("corrupt file is quarantined");
        assert_eq!(loaded.last_quarantine, None, "take clears the field");
        assert!(
            quarantined
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".corrupt-"),
            "quarantine name: {}",
            quarantined.display()
        );
        assert!(!path.exists(), "original moved aside, not copied");
        assert_eq!(
            std::fs::read_to_string(&quarantined).unwrap(),
            "not a macro file at all {{{",
            "original bytes preserved for recovery"
        );
        // A later save writes a fresh file and must not touch the
        // quarantined original.
        let mut fresh = MacroStore::default();
        fresh.add("recovered", steps(&["edit.copy"])).unwrap();
        fresh.save(&path).unwrap();
        assert_eq!(MacroStore::load(&path), fresh);
        assert_eq!(
            std::fs::read_to_string(&quarantined).unwrap(),
            "not a macro file at all {{{"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_is_atomic_and_leaves_no_temp_files() {
        let dir =
            std::env::temp_dir().join(format!("term-ed-macros-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("macros.txt");
        let mut s = MacroStore::default();
        s.add("one", steps(&["edit.copy"])).unwrap();
        s.save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), s.serialize());
        // Overwrite in place: new contents, still no temp leftovers.
        s.add("two", steps(&["edit.paste"])).unwrap();
        s.save(&path).unwrap();
        assert_eq!(MacroStore::load(&path), s);
        let names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["macros.txt".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hex_codec_round_trip_and_errors() {
        for s in ["", "a", "hello world", "☃✓", "\n\t"] {
            assert_eq!(hex_decode(&hex_encode(s)).unwrap(), s);
        }
        assert!(hex_decode("abc").is_err()); // odd length
        assert!(hex_decode("zz").is_err()); // bad chars
        assert!(hex_decode("ff").is_err()); // invalid UTF-8
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-294): macro step editing, repeat planning, import/export.
// ---------------------------------------------------------------------------

impl Macro {
    /// Remove step at `index`; returns it when in range.
    pub fn remove_step(&mut self, index: usize) -> Option<String> {
        if index < self.steps.len() {
            Some(self.steps.remove(index))
        } else {
            None
        }
    }

    /// Move a step up/down by one; false at the edges.
    pub fn move_step(&mut self, index: usize, delta: i64) -> bool {
        let target = index as i64 + delta;
        if index >= self.steps.len() || target < 0 || target as usize >= self.steps.len() {
            return false;
        }
        self.steps.swap(index, target as usize);
        true
    }

    /// Duplicate a step in place (insert copy after it).
    pub fn duplicate_step(&mut self, index: usize) -> bool {
        if index >= self.steps.len() || self.steps.len() >= MAX_STEPS {
            return false;
        }
        let step = self.steps[index].clone();
        self.steps.insert(index + 1, step);
        true
    }

    /// Numbered step listing for the editor surface. Text/argument
    /// steps are shown decoded (what will actually be typed/run),
    /// never as raw hex.
    pub fn step_lines(&self) -> Vec<String> {
        self.steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let shown = if let Some(text) = decode_text_step(s) {
                    format!("type {text:?}")
                } else if let Some((id, arg)) = decode_arg_step(s) {
                    format!("{id} {arg:?}")
                } else {
                    s.clone()
                };
                format!("{:>3}. {shown}", i + 1)
            })
            .collect()
    }
}

/// UE-294: expand steps for repeat-N playback, capped so a repeat can
/// never run away (total executed steps ≤ MAX_STEPS).
pub fn repeat_plan(steps: &[String], times: usize) -> Vec<String> {
    if steps.is_empty() || times == 0 {
        return Vec::new();
    }
    let reps = times.min(MAX_STEPS / steps.len().max(1)).max(1);
    let mut out = Vec::with_capacity(steps.len() * reps);
    for _ in 0..reps {
        out.extend(steps.iter().cloned());
    }
    out
}

impl MacroStore {
    /// UE-294: export one macro as portable JSON.
    pub fn export_json(&self, name: &str) -> Option<String> {
        let m = self.get(name)?;
        let steps: Vec<String> = m.steps.iter().map(|s| format!("{:?}", s)).collect();
        Some(format!(
            "{{\n  \"name\": {:?},\n  \"steps\": [{}]\n}}\n",
            m.name,
            steps.join(", ")
        ))
    }

    /// UE-294: import a macro from JSON (`{"name":..,"steps":[..]}`).
    /// Hand-rolled tolerant extraction (std-only module): finds the
    /// name string and every quoted step in the steps array.
    pub fn import_json(&mut self, text: &str) -> Result<String, String> {
        fn quoted_after(text: &str, key: &str) -> Option<String> {
            let idx = text.find(key)?;
            let rest = &text[idx + key.len()..];
            let start = rest.find('"')? + 1;
            let mut out = String::new();
            let mut chars = rest[start..].chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => return Some(out),
                    '\\' => match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some(other) => out.push(other),
                        None => return None,
                    },
                    _ => out.push(c),
                }
            }
            None
        }
        let name = quoted_after(text, "\"name\"")
            .ok_or_else(|| "macro JSON has no \"name\"".to_string())?;
        let steps_at = text
            .find("\"steps\"")
            .ok_or_else(|| "macro JSON has no \"steps\"".to_string())?;
        let array = &text[steps_at..];
        let open = array.find('[').ok_or("steps is not an array")?;
        let close = array.rfind(']').ok_or("steps array is unclosed")?;
        let inner = &array[open + 1..close];
        let mut steps = Vec::new();
        let mut rest = inner;
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let mut step = String::new();
            let mut consumed = None;
            let mut chars = after.char_indices();
            while let Some((i, c)) = chars.next() {
                match c {
                    '"' => {
                        consumed = Some(i);
                        break;
                    }
                    '\\' => {
                        if let Some((_, esc)) = chars.next() {
                            step.push(esc);
                        }
                    }
                    _ => step.push(c),
                }
            }
            let Some(end) = consumed else { break };
            if !step.is_empty() {
                steps.push(step);
            }
            rest = &after[end + 1..];
        }
        if steps.is_empty() {
            return Err("macro JSON has no steps".to_string());
        }
        self.add(&name, steps)?;
        Ok(name)
    }
}

#[cfg(test)]
mod tests_r15 {
    use super::*;

    #[test]
    fn step_editing_and_repeat_cap() {
        let mut m = Macro::new("x", vec!["a".into(), "b".into(), "c".into()]);
        assert!(m.move_step(2, -1));
        assert_eq!(m.steps, vec!["a", "c", "b"]);
        assert!(m.duplicate_step(0));
        assert_eq!(m.remove_step(0).as_deref(), Some("a"));
        assert_eq!(repeat_plan(&m.steps, 2).len(), 6);
        assert!(repeat_plan(&m.steps, usize::MAX).len() <= MAX_STEPS);
    }

    #[test]
    fn recorder_captures_typed_text_and_arguments() {
        let mut r = MacroRecorder::new();
        r.record_text("ignored"); // not recording
        r.start();
        r.record("edit.end");
        r.record_text("h");
        r.record_text("i\n");
        r.record_with_arg("goto.line", "42");
        r.record_text("!");
        let steps = r.stop();
        assert_eq!(steps.len(), 4, "consecutive typing coalesces: {steps:?}");
        assert_eq!(steps[0], "edit.end");
        assert_eq!(decode_text_step(&steps[1]).as_deref(), Some("hi\n"));
        assert_eq!(
            decode_arg_step(&steps[2]),
            Some(("goto.line".to_string(), "42".to_string()))
        );
        assert_eq!(decode_text_step(&steps[3]).as_deref(), Some("!"));
        assert_eq!(decode_text_step("edit.end"), None);
        assert_eq!(decode_arg_step("edit.end"), None);
        // Text steps survive named persistence exactly.
        let mut store = MacroStore::new();
        store.add("typed", steps).unwrap();
        let back = MacroStore::deserialize(&store.serialize()).unwrap();
        assert_eq!(back, store);
        assert!(store.get("typed").unwrap().step_lines()[1].contains("hi"));
    }

    #[test]
    fn export_import_round_trip() {
        let mut store = MacroStore::new();
        store
            .add("demo", vec!["save".into(), "format".into()])
            .unwrap();
        let json = store.export_json("demo").unwrap();
        let mut other = MacroStore::new();
        let name = other.import_json(&json).unwrap();
        assert_eq!(name, "demo");
        assert_eq!(other.get("demo").unwrap().steps, vec!["save", "format"]);
        assert!(other.import_json("{}").is_err());
    }
}
