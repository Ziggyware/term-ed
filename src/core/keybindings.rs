//! User keybindings (shared core): parse a `keybindings` config file,
//! normalize key chords to a canonical form, detect duplicates and
//! unknown command ids, and look commands up by chord.
//!
//! File format, one binding per line (quotes optional on either side):
//!
//! ```text
//! # comments and blank lines are ignored
//! "ctrl+shift+p" = "palette.open"
//! ctrl+alt+t = terminal.toggle
//! ```
//!
//! Canonical chord form: modifiers first, sorted `ctrl < alt < shift <
//! meta` (`control`→`ctrl`, `option`→`alt`, `cmd`/`super`/`win`→`meta`),
//! then the key lowercased (function keys as `f5`). Multi-chord
//! sequences are space-separated: `ctrl+k ctrl+c`. Parsing never
//! panics; problems are collected as human-readable error strings with
//! line numbers so the UI can show them without blocking startup.

use std::collections::HashMap;
use std::path::Path;

/// One parsed keybinding. `keys` is already in canonical form (see
/// [`normalize_keys`]); `line` is the 1-based source line, for error
/// reporting. Bindings constructed by hand should also use canonical
/// keys — [`lookup`] normalizes both sides, so it is forgiving either
/// way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub keys: String,
    pub command_id: String,
    pub line: usize,
}

/// Modifier rank for canonical ordering: ctrl < alt < shift < meta.
fn modifier_rank(token: &str) -> Option<usize> {
    match token {
        "ctrl" => Some(0),
        "alt" => Some(1),
        "shift" => Some(2),
        "meta" => Some(3),
        _ => None,
    }
}

/// Map a raw token to its canonical spelling: modifier aliases collapse
/// (`control`→`ctrl`, `option`→`alt`, `cmd`/`command`/`super`/`win`/
/// `windows`→`meta`), common key aliases collapse (`esc`→`escape`,
/// `return`→`enter`, `del`→`delete`, `pgup`→`pageup`, `pgdn`→`pagedown`),
/// everything else is lowercased (so `F5`→`f5`, `A`→`a`).
fn canonical_token(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "control" | "ctl" => "ctrl".to_string(),
        "option" | "opt" => "alt".to_string(),
        "cmd" | "command" | "super" | "win" | "windows" => "meta".to_string(),
        "esc" => "escape".to_string(),
        "return" => "enter".to_string(),
        "del" => "delete".to_string(),
        "pgup" => "pageup".to_string(),
        "pgdn" => "pagedown".to_string(),
        "spacebar" => "space".to_string(),
        other => other.to_string(),
    }
}

/// Normalize one chord (no spaces), e.g. `Shift+Control+P` → `ctrl+shift+p`.
fn normalize_chord(chord: &str) -> String {
    // A trailing "++" means the key itself is '+' (e.g. "ctrl++").
    let (body, plus_key) = if chord == "+" {
        ("", true)
    } else if let Some(stripped) = chord.strip_suffix("++") {
        (stripped, true)
    } else {
        (chord, false)
    };

    let mut modifiers: Vec<String> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for raw in body.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let canon = canonical_token(token);
        if modifier_rank(&canon).is_some() {
            if !modifiers.contains(&canon) {
                modifiers.push(canon);
            }
        } else {
            keys.push(canon);
        }
    }
    if plus_key {
        keys.push("+".to_string());
    }
    modifiers.sort_by_key(|m| modifier_rank(m).unwrap_or(usize::MAX));
    modifiers.extend(keys);
    modifiers.join("+")
}

/// Canonical form of a keybinding string: lowercased, aliases collapsed,
/// modifiers sorted `ctrl < alt < shift < meta` and deduplicated,
/// spaces around `+` removed, key lowercased (F-keys as `f5`).
/// Space-separated multi-chord sequences (`ctrl+k ctrl+c`) normalize
/// chord by chord. Empty/whitespace input normalizes to `""`.
pub fn normalize_keys(s: &str) -> String {
    // First drop whitespace adjacent to '+' so "ctrl + k  ctrl + c"
    // becomes the two chords "ctrl+k" and "ctrl+c", while the space
    // separating chords survives.
    let chars: Vec<char> = s.chars().collect();
    let mut compact = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c.is_whitespace() {
            let prev = chars[..i].iter().rev().find(|p| !p.is_whitespace());
            let next = chars[i + 1..].iter().find(|p| !p.is_whitespace());
            if prev == Some(&'+') || next == Some(&'+') {
                continue;
            }
        }
        compact.push(c);
    }
    compact
        .split_whitespace()
        .map(normalize_chord)
        .filter(|c| !c.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// True if every chord in the (normalized) binding has a non-modifier
/// key — `ctrl` alone or `ctrl+shift` can never be pressed as a binding.
fn has_real_key(normalized: &str) -> bool {
    !normalized.is_empty()
        && normalized.split(' ').all(|chord| {
            chord
                .split('+')
                .any(|token| modifier_rank(token).is_none() && !token.is_empty())
        })
}

/// Strip one layer of matching single/double quotes, if present.
fn unquote(s: &str) -> &str {
    let s = s.trim();
    let bytes = s.as_bytes();
    if bytes.len() >= 2
        && (bytes[0] == b'"' || bytes[0] == b'\'')
        && bytes[bytes.len() - 1] == bytes[0]
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Remove a trailing `#` comment that sits outside quotes and is
/// preceded by whitespace (so `ctrl+#` keeps its `#` key).
fn strip_trailing_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'#' && i > 0 && (bytes[i - 1] as char).is_whitespace() => {
                return &line[..i];
            }
            None => {}
        }
    }
    line
}

/// Find the first `=` outside quotes (the key/value separator).
fn separator_index(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'=' => return Some(i),
            None => {}
        }
    }
    None
}

/// Parse keybindings file text into `(bindings, errors)`.
///
/// Each non-comment line is `"keys" = "command.id"` or the unquoted
/// `keys = command.id`. `#` comments (full-line or trailing) and blank
/// lines are skipped. Malformed lines and duplicate normalized keys
/// produce error entries naming the line(s); the first binding for a
/// duplicated chord is kept. Never panics.
pub fn parse(text: &str) -> (Vec<KeyBinding>, Vec<String>) {
    let mut bindings: Vec<KeyBinding> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut first_line_for: HashMap<String, usize> = HashMap::new();

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_trailing_comment(raw_line).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(eq) = separator_index(line) else {
            errors.push(format!(
                "line {line_no}: expected 'keys = command.id', got '{line}'"
            ));
            continue;
        };
        let keys_raw = unquote(&line[..eq]);
        let command_id = unquote(&line[eq + 1..]).trim();

        let keys = normalize_keys(keys_raw);
        if keys.is_empty() {
            errors.push(format!("line {line_no}: empty keybinding"));
            continue;
        }
        if !has_real_key(&keys) {
            errors.push(format!(
                "line {line_no}: '{keys_raw}' has no non-modifier key"
            ));
            continue;
        }
        if command_id.is_empty() {
            errors.push(format!("line {line_no}: missing command id for '{keys}'"));
            continue;
        }
        if command_id.chars().any(char::is_whitespace) {
            errors.push(format!(
                "line {line_no}: command id '{command_id}' must not contain whitespace"
            ));
            continue;
        }
        if let Some(&first) = first_line_for.get(&keys) {
            errors.push(format!(
                "line {line_no}: duplicate keybinding '{keys}' (first defined on line {first})"
            ));
            continue;
        }
        first_line_for.insert(keys.clone(), line_no);
        bindings.push(KeyBinding {
            keys,
            command_id: command_id.to_string(),
            line: line_no,
        });
    }
    (bindings, errors)
}

/// Cross-check bindings against the known command registry: reports
/// unknown command ids and duplicate chords (the latter can only occur
/// for hand-constructed binding lists, since [`parse`] already rejects
/// duplicates). Each report names the source line.
pub fn conflicts(bindings: &[KeyBinding], known_ids: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut first_line_for: HashMap<String, usize> = HashMap::new();
    for binding in bindings {
        let keys = normalize_keys(&binding.keys);
        if let Some(&first) = first_line_for.get(&keys) {
            problems.push(format!(
                "line {}: duplicate keybinding '{keys}' (first defined on line {first})",
                binding.line
            ));
        } else {
            first_line_for.insert(keys, binding.line);
        }
        if !known_ids.contains(&binding.command_id.as_str()) {
            problems.push(format!(
                "line {}: unknown command id '{}'",
                binding.line, binding.command_id
            ));
        }
    }
    problems
}

/// Find the command bound to `keys`. The query is normalized first, so
/// `Shift+Ctrl+P` finds a binding written as `ctrl+shift+p`.
pub fn lookup<'a>(bindings: &'a [KeyBinding], keys: &str) -> Option<&'a str> {
    let query = normalize_keys(keys);
    if query.is_empty() {
        return None;
    }
    bindings
        .iter()
        .find(|b| normalize_keys(&b.keys) == query)
        .map(|b| b.command_id.as_str())
}

/// Load and parse a keybindings file. A missing file is not an error:
/// it yields `(empty, empty)`. Other read failures yield an empty list
/// plus one error entry. Never panics.
pub fn load_file(path: &Path) -> (Vec<KeyBinding>, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), Vec::new()),
        Err(e) => (
            Vec::new(),
            vec![format!("cannot read {}: {e}", path.display())],
        ),
    }
}

/// Starter `keybindings` file content: format documentation plus
/// commented-out examples, so writing it verbatim changes nothing until
/// the user uncomments or adds lines.
pub fn template() -> String {
    "\
# term-ed keybindings
#
# One binding per line:  keys = command.id
# Quotes are optional:   \"ctrl+shift+p\" = \"palette.open\"
#
# Modifiers: ctrl, alt, shift, meta (aliases: control, option, cmd,
# super). Order does not matter; bindings are normalized. Multi-chord
# sequences use spaces:  ctrl+k ctrl+c = edit.comment-line
# Later duplicates of the same keys are reported and ignored (the
# first definition wins). Unknown command ids are reported at load.
#
# Examples (uncomment to enable):
# ctrl+shift+p = palette.open
# ctrl+alt+t = terminal.toggle
# ctrl+s = file.save
# ctrl+shift+f = search.workspace
# f5 = debug.start
# ctrl+k ctrl+c = edit.comment-line
"
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_sorts_modifiers_and_lowercases() {
        assert_eq!(normalize_keys("Shift+Ctrl+P"), "ctrl+shift+p");
        assert_eq!(
            normalize_keys("meta+shift+alt+ctrl+x"),
            "ctrl+alt+shift+meta+x"
        );
        assert_eq!(normalize_keys("CTRL+A"), "ctrl+a");
    }

    #[test]
    fn normalize_aliases() {
        assert_eq!(normalize_keys("control+option+x"), "ctrl+alt+x");
        assert_eq!(normalize_keys("Cmd+Shift+P"), "shift+meta+p");
        assert_eq!(normalize_keys("super+q"), "meta+q");
        assert_eq!(normalize_keys("esc"), "escape");
        assert_eq!(normalize_keys("ctrl+return"), "ctrl+enter");
    }

    #[test]
    fn normalize_spaces_and_f_keys() {
        assert_eq!(normalize_keys("ctrl + shift + F5"), "ctrl+shift+f5");
        assert_eq!(normalize_keys("  F12 "), "f12");
        assert_eq!(normalize_keys(""), "");
        assert_eq!(normalize_keys("   "), "");
    }

    #[test]
    fn normalize_dedupes_modifiers_and_keeps_sequences() {
        assert_eq!(normalize_keys("ctrl+ctrl+k"), "ctrl+k");
        assert_eq!(normalize_keys("Ctrl+K Ctrl+C"), "ctrl+k ctrl+c");
        assert_eq!(normalize_keys("ctrl + k  ctrl + c"), "ctrl+k ctrl+c");
        assert_eq!(normalize_keys("ctrl++"), "ctrl++");
        assert_eq!(normalize_keys("+"), "+");
    }

    #[test]
    fn parse_quoted_and_unquoted() {
        let (bindings, errors) =
            parse("\"ctrl+shift+p\" = \"palette.open\"\nctrl+alt+t = terminal.toggle\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].keys, "ctrl+shift+p");
        assert_eq!(bindings[0].command_id, "palette.open");
        assert_eq!(bindings[0].line, 1);
        assert_eq!(bindings[1].command_id, "terminal.toggle");
        assert_eq!(bindings[1].line, 2);
    }

    #[test]
    fn parse_skips_comments_and_blank_lines() {
        let (bindings, errors) =
            parse("# header\n\n   \nctrl+s = file.save  # save it\n# ctrl+q = app.quit\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].line, 4);
    }

    #[test]
    fn parse_keeps_hash_key() {
        let (bindings, errors) = parse("ctrl+# = edit.comment\n");
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(bindings[0].keys, "ctrl+#");
    }

    #[test]
    fn parse_duplicate_keys_error_names_both_lines_keeps_first() {
        let (bindings, errors) =
            parse("ctrl+x = edit.cut\nShift+Ctrl+X = edit.other\nctrl+x = edit.third\n");
        // Note: shift+ctrl+x is a different chord; line 3 duplicates line 1.
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].command_id, "edit.cut");
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("line 3"), "{}", errors[0]);
        assert!(errors[0].contains("line 1"), "{}", errors[0]);
        assert!(errors[0].contains("ctrl+x"), "{}", errors[0]);
    }

    #[test]
    fn parse_duplicate_via_alias_and_case() {
        let (bindings, errors) = parse("control+P = a.one\nCTRL+p = a.two\n");
        assert_eq!(bindings.len(), 1);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("line 2") && errors[0].contains("line 1"));
    }

    #[test]
    fn parse_collects_errors_without_panicking() {
        let (bindings, errors) = parse(
            "no separator here\n= orphan.command\nctrl+shift = modifier.only\nctrl+y =\nctrl+z = has space\nctrl+ok = fine.command\n",
        );
        assert_eq!(bindings.len(), 1);
        assert_eq!(bindings[0].command_id, "fine.command");
        assert_eq!(errors.len(), 5);
        for (i, err) in errors.iter().enumerate() {
            assert!(err.contains(&format!("line {}", i + 1)), "{err}");
        }
    }

    #[test]
    fn conflicts_reports_unknown_ids() {
        let (bindings, _) = parse("ctrl+a = edit.select-all\nctrl+b = no.such.command\n");
        let problems = conflicts(&bindings, &["edit.select-all", "file.save"]);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("line 2"));
        assert!(problems[0].contains("no.such.command"));
    }

    #[test]
    fn conflicts_reports_hand_built_duplicates() {
        let bindings = vec![
            KeyBinding {
                keys: "ctrl+x".into(),
                command_id: "edit.cut".into(),
                line: 3,
            },
            KeyBinding {
                keys: "Control+X".into(),
                command_id: "edit.cut".into(),
                line: 7,
            },
        ];
        let problems = conflicts(&bindings, &["edit.cut"]);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("line 7") && problems[0].contains("line 3"));
    }

    #[test]
    fn conflicts_clean_when_all_known() {
        let (bindings, errors) = parse("ctrl+a = edit.select-all\n");
        assert!(errors.is_empty());
        assert!(conflicts(&bindings, &["edit.select-all"]).is_empty());
    }

    #[test]
    fn lookup_normalizes_query() {
        let (bindings, _) = parse("ctrl+shift+p = palette.open\nctrl+k ctrl+c = edit.comment\n");
        assert_eq!(lookup(&bindings, "Shift+Control+P"), Some("palette.open"));
        assert_eq!(
            lookup(&bindings, "ctrl + k  ctrl + c"),
            Some("edit.comment")
        );
        assert_eq!(lookup(&bindings, "ctrl+q"), None);
        assert_eq!(lookup(&bindings, ""), None);
        assert_eq!(lookup(&[], "ctrl+p"), None);
    }

    #[test]
    fn load_file_missing_is_empty_and_quiet() {
        let path = std::env::temp_dir().join("term-ed-keybindings-definitely-missing-xyz.txt");
        let (bindings, errors) = load_file(&path);
        assert!(bindings.is_empty());
        assert!(errors.is_empty());
    }

    #[test]
    fn load_file_reads_and_parses() {
        let dir =
            std::env::temp_dir().join(format!("term-ed-keybindings-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keybindings.txt");
        std::fs::write(&path, "ctrl+s = file.save\nbad line\n").unwrap();
        let (bindings, errors) = load_file(&path);
        assert_eq!(bindings.len(), 1);
        assert_eq!(errors.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn template_parses_clean_and_binds_nothing() {
        let (bindings, errors) = parse(&template());
        assert!(errors.is_empty(), "{errors:?}");
        assert!(bindings.is_empty());
        assert!(template().contains("ctrl+shift+p"));
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-293): chord-sequence dispatch + recorder persistence.
// ---------------------------------------------------------------------------

/// Outcome of feeding one chord into a [`ChordDispatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChordOutcome {
    /// No binding matches or prefixes this input.
    NoMatch,
    /// Input is a prefix of a multi-chord binding; waiting for more.
    Pending { prefix: String, candidates: usize },
    /// A binding fired; carries its command id.
    Fired(String),
}

/// UE-293: stateful multi-chord dispatcher (`ctrl+k ctrl+c` style).
/// Feed each pressed chord; exact single-chord bindings fire
/// immediately unless they also prefix a longer sequence, in which
/// case the dispatcher waits — call [`ChordDispatcher::timeout`] when
/// the wait expires to fire the shorter binding.
#[derive(Debug, Default)]
pub struct ChordDispatcher {
    pending: Vec<String>,
}

impl ChordDispatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn pending_prefix(&self) -> String {
        self.pending.join(" ")
    }

    pub fn reset(&mut self) {
        self.pending.clear();
    }

    pub fn feed(&mut self, bindings: &[KeyBinding], chord: &str) -> ChordOutcome {
        let chord = normalize_keys(chord);
        if chord.is_empty() {
            return ChordOutcome::NoMatch;
        }
        self.pending.push(chord);
        let joined = self.pending.join(" ");
        let exact = bindings.iter().find(|b| b.keys == joined);
        let prefix_of_longer = bindings
            .iter()
            .filter(|b| {
                b.keys.len() > joined.len()
                    && b.keys.starts_with(&joined)
                    && b.keys[joined.len()..].starts_with(' ')
            })
            .count();
        if prefix_of_longer > 0 {
            return ChordOutcome::Pending {
                prefix: joined,
                candidates: prefix_of_longer,
            };
        }
        // UE-293: a chord that breaks a pending sequence must not be
        // swallowed — `ctrl+k` then `ctrl+s` should still fire the
        // `ctrl+s` binding, not vanish into the dead sequence.
        let broke_sequence = self.pending.len() > 1 && exact.is_none();
        let last = self.pending.last().cloned().unwrap_or_default();
        self.pending.clear();
        match exact {
            Some(b) => ChordOutcome::Fired(b.command_id.clone()),
            None if broke_sequence => self.feed(bindings, &last),
            None => ChordOutcome::NoMatch,
        }
    }

    /// The pending wait expired: fire an exact binding for the pending
    /// prefix if one exists, else NoMatch. Always clears pending.
    pub fn timeout(&mut self, bindings: &[KeyBinding]) -> ChordOutcome {
        let joined = self.pending.join(" ");
        self.pending.clear();
        match bindings.iter().find(|b| b.keys == joined) {
            Some(b) => ChordOutcome::Fired(b.command_id.clone()),
            None => ChordOutcome::NoMatch,
        }
    }
}

/// UE-293: build a canonical chord from recorder parts, or `None`
/// when there is no real key (modifier-only presses while recording
/// must keep waiting, not bind `ctrl+shift`). `key` is the pressed
/// key's name (`p`, `f5`, `enter`, …); the result is normalized, so
/// the recorder surface and the file format agree by construction.
/// Coordinator wiring: the recorder in `app/input_methods.rs`
/// currently hand-builds `ctrl+alt+shift+<char>` and only accepts
/// char keys — route it through this to also record F-keys and
/// named keys.
pub fn chord_from_parts(ctrl: bool, alt: bool, shift: bool, key: &str) -> Option<String> {
    let key = key.trim().to_ascii_lowercase();
    if key.is_empty() || modifier_rank(&key).is_some() {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    let mut chord = parts.join("+");
    if !chord.is_empty() {
        chord.push('+');
    }
    chord.push_str(&key);
    let normalized = normalize_keys(&chord);
    has_real_key(&normalized).then_some(normalized)
}

/// UE-293: append one binding to keybindings file text, replacing any
/// existing binding for the same normalized keys. Returns new text.
/// Comments, blank lines, and unrelated bindings are preserved
/// verbatim — recording one chord must not rewrite (and strip the
/// comments from) the user's whole keybindings file.
pub fn upsert_binding_text(text: &str, keys: &str, command_id: &str) -> String {
    let normalized = normalize_keys(keys);
    let replacement = format!("\"{normalized}\" = \"{command_id}\"");
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let (bindings, _) = parse(line);
        if bindings.iter().any(|b| b.keys == normalized) {
            if !replaced {
                lines.push(replacement.clone());
                replaced = true;
            }
            // Later duplicates of the same keys are dropped: the
            // recorder's binding is now the single definition.
            continue;
        }
        lines.push(line.to_string());
    }
    if !replaced {
        if lines.is_empty() {
            lines.push("# term-ed user keybindings — \"keys\" = \"command.id\"".to_string());
        }
        lines.push(replacement);
    }
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests_r15 {
    use super::*;

    fn bindings() -> Vec<KeyBinding> {
        parse("\"ctrl+k ctrl+c\" = \"edit.comment\"\n\"ctrl+k\" = \"view.keys\"\n\"ctrl+s\" = \"save\"\n").0
    }

    #[test]
    fn chord_sequence_dispatch() {
        let b = bindings();
        let mut d = ChordDispatcher::new();
        assert_eq!(d.feed(&b, "ctrl+s"), ChordOutcome::Fired("save".into()));
        // ctrl+k prefixes a longer sequence: pending, then fires longer.
        assert!(matches!(d.feed(&b, "ctrl+k"), ChordOutcome::Pending { .. }));
        assert_eq!(
            d.feed(&b, "ctrl+c"),
            ChordOutcome::Fired("edit.comment".into())
        );
        // Timeout fires the shorter binding.
        assert!(matches!(d.feed(&b, "ctrl+k"), ChordOutcome::Pending { .. }));
        assert_eq!(d.timeout(&b), ChordOutcome::Fired("view.keys".into()));
        assert_eq!(d.feed(&b, "ctrl+z"), ChordOutcome::NoMatch);
    }

    #[test]
    fn upsert_replaces_same_keys() {
        let text = upsert_binding_text("\"ctrl+s\" = \"save\"\n", "ctrl+s", "save-all");
        let (b, errors) = parse(&text);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].command_id, "save-all");
    }

    #[test]
    fn broken_sequence_does_not_swallow_the_next_chord() {
        let b = bindings();
        let mut d = ChordDispatcher::new();
        assert!(matches!(d.feed(&b, "ctrl+k"), ChordOutcome::Pending { .. }));
        // ctrl+s breaks ctrl+k …: it fires its own binding instead
        // of vanishing, and the dispatcher is left clean.
        assert_eq!(d.feed(&b, "ctrl+s"), ChordOutcome::Fired("save".into()));
        assert!(!d.is_pending());
    }

    #[test]
    fn upsert_preserves_comments_and_other_bindings() {
        let original = "# my bindings\n\n\"ctrl+s\" = \"save\" # keep\n\"ctrl+q\" = \"quit\"\n";
        let text = upsert_binding_text(original, "ctrl+k ctrl+c", "edit.comment");
        assert!(text.contains("# my bindings"), "{text}");
        assert!(text.contains("\"ctrl+s\" = \"save\" # keep"), "{text}");
        let (b, errors) = parse(&text);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(b.len(), 3);
        // Replacing keeps the rest of the file intact too.
        let text = upsert_binding_text(&text, "ctrl+s", "save-all");
        assert!(text.contains("# my bindings"), "{text}");
        let (b, _) = parse(&text);
        assert_eq!(b.len(), 3);
        assert!(b.iter().any(|x| x.command_id == "save-all"));
    }

    #[test]
    fn chord_from_parts_requires_a_real_key() {
        assert_eq!(
            chord_from_parts(true, false, true, "P").as_deref(),
            Some("ctrl+shift+p")
        );
        assert_eq!(
            chord_from_parts(false, true, false, "f5").as_deref(),
            Some("alt+f5")
        );
        assert_eq!(chord_from_parts(true, false, false, "shift"), None);
        assert_eq!(chord_from_parts(true, false, false, ""), None);
        assert_eq!(chord_from_parts(true, false, false, "control"), None);
    }
}
