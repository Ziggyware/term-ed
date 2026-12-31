//! Settings profiles and workspace trust (UE-300, shared core).
//!
//! Two related pieces of editor state live here:
//!
//! * [`ProfileStore`] — named, ordered sets of `key = value` settings
//!   (theme, font size, tab width, ...) with one active profile, so a
//!   user can keep e.g. "Default", "Presentation" and "Battery Saver"
//!   configurations and switch between them atomically. Profiles can
//!   be diffed for a review UI before switching.
//! * [`TrustStore`] — per-workspace trust decisions
//!   (trusted / restricted / unknown) in the VS Code Workspace Trust
//!   sense: an untrusted workspace must not run tasks, launch debug
//!   configurations, auto-run macros, or execute plugin commands
//!   (see [`restricted_capabilities`]). A decision recorded for a
//!   parent folder applies to everything under it unless a closer
//!   (longer-prefix) decision overrides it.
//!
//! Both stores use the house line format from `core::macros`: one
//! directive per line, free-text fields hex-encoded UTF-8 so spaces,
//! tabs, newlines and arbitrary unicode round-trip exactly.
//!
//! Profiles format (v1):
//!
//! ```text
//! # term-ed profiles v1
//! active <hex(profile-name)>
//! profile <hex(name)> <setting-count>
//! setting <hex(key)> <hex(value)>
//! ...
//! ```
//!
//! Trust format (v1):
//!
//! ```text
//! # term-ed workspace trust v1
//! trust <hex(root-path)> trusted|restricted|unknown
//! ```

use std::path::{Path, PathBuf};

/// Maximum profile name length, in characters.
pub const MAX_PROFILE_NAME_CHARS: usize = 64;
/// Maximum settings in one profile.
pub const MAX_SETTINGS: usize = 10_000;
/// Name of the profile a fresh/default store starts with.
pub const DEFAULT_PROFILE: &str = "Default";

// ---------------------------------------------------------------- profiles

/// One named, ordered set of settings. Order is preserved for display
/// and serialization; keys are unique within a profile (upserting a
/// duplicate key replaces its value in place).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub settings: Vec<(String, String)>,
}

impl Profile {
    pub fn new(name: impl Into<String>, settings: Vec<(String, String)>) -> Self {
        Self {
            name: name.into(),
            settings: dedupe_settings(settings),
        }
    }

    /// Look up one setting by key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.settings
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Set one setting, replacing in place when the key already exists.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let key = key.into();
        if let Some(existing) = self.settings.iter_mut().find(|(k, _)| *k == key) {
            existing.1 = value.into();
        } else {
            self.settings.push((key, value.into()));
        }
    }

    /// Remove one setting. Returns true if it was present.
    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.settings.len();
        self.settings.retain(|(k, _)| k != key);
        self.settings.len() != before
    }

    pub fn len(&self) -> usize {
        self.settings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
    }
}

fn dedupe_settings(settings: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(settings.len());
    for (key, value) in settings {
        if let Some(existing) = out.iter_mut().find(|(k, _)| *k == key) {
            existing.1 = value;
        } else {
            out.push((key, value));
        }
    }
    out
}

/// The user's settings profiles, in insertion order, with exactly one
/// active profile. Invariant: `active` always names an existing
/// profile — a fresh store contains one empty `"Default"` profile,
/// the active profile cannot be deleted, and deserialization rejects
/// an `active` line naming a missing profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileStore {
    pub profiles: Vec<Profile>,
    pub active: String,
    /// UE-326: set by `load` when the on-disk file failed to parse and
    /// was quarantined to this path (the store then starts empty).
    /// The app should toast this so the user knows their original
    /// file was preserved, not discarded. `None` on a clean load.
    pub last_quarantine: Option<PathBuf>,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self {
            profiles: vec![Profile::new(DEFAULT_PROFILE, Vec::new())],
            active: DEFAULT_PROFILE.to_string(),
            last_quarantine: None,
        }
    }
}

impl ProfileStore {
    /// A store holding only the empty `"Default"` profile, active.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a profile (keeping its position when it
    /// already exists). Validates: name non-empty and at most
    /// [`MAX_PROFILE_NAME_CHARS`] characters; at most
    /// [`MAX_SETTINGS`] settings; no empty keys. Duplicate keys keep
    /// the last value. The active profile is unchanged, except that
    /// upserting into an (invariant-breaking) empty store activates
    /// the new profile.
    pub fn upsert(&mut self, name: &str, settings: Vec<(String, String)>) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("profile name must not be empty".to_string());
        }
        if name.chars().count() > MAX_PROFILE_NAME_CHARS {
            return Err(format!(
                "profile name is {} characters; maximum is {MAX_PROFILE_NAME_CHARS}",
                name.chars().count()
            ));
        }
        if settings.len() > MAX_SETTINGS {
            return Err(format!(
                "profile has {} settings; maximum is {MAX_SETTINGS}",
                settings.len()
            ));
        }
        if settings.iter().any(|(k, _)| k.trim().is_empty()) {
            return Err("profile settings must not contain empty keys".to_string());
        }
        let profile = Profile::new(name, settings);
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.name == name) {
            *existing = profile;
        } else {
            let was_empty = self.profiles.is_empty();
            self.profiles.push(profile);
            // Only fill in a missing active name; never clobber one
            // already recorded (deserialize reads `active` before the
            // profiles it names).
            if was_empty && self.active.is_empty() {
                self.active = name.to_string();
            }
        }
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    /// The currently active profile, if the invariant holds.
    pub fn active_profile(&self) -> Option<&Profile> {
        self.get(&self.active)
    }

    /// Delete a profile by name. Returns false when it does not exist
    /// or is the active profile (switch away first — the store must
    /// always have an active profile).
    pub fn delete(&mut self, name: &str) -> bool {
        if name == self.active {
            return false;
        }
        let before = self.profiles.len();
        self.profiles.retain(|p| p.name != name);
        self.profiles.len() != before
    }

    /// Profile names in insertion order (for palettes/menus).
    pub fn names(&self) -> Vec<String> {
        self.profiles.iter().map(|p| p.name.clone()).collect()
    }

    pub fn len(&self) -> usize {
        self.profiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    /// Make `name` the active profile.
    pub fn set_active(&mut self, name: &str) -> Result<(), String> {
        if self.get(name).is_none() {
            return Err(format!("no profile named '{name}'"));
        }
        self.active = name.to_string();
        Ok(())
    }

    /// Serialize to the v1 text format described in the module docs.
    pub fn serialize(&self) -> String {
        let mut out = String::from("# term-ed profiles v1\n");
        out.push_str(&format!("active {}\n", hex_encode(&self.active)));
        for profile in &self.profiles {
            out.push_str(&format!(
                "profile {} {}\n",
                hex_encode(&profile.name),
                profile.settings.len()
            ));
            for (key, value) in &profile.settings {
                out.push_str(&format!(
                    "setting {} {}\n",
                    hex_encode(key),
                    hex_encode(value)
                ));
            }
        }
        out
    }

    /// Parse the v1 text format. Blank lines and `#` comments are
    /// skipped. An empty/comment-only document yields the default
    /// store; a document with profiles but no `active` line activates
    /// the first profile. Any malformed line, truncated profile,
    /// invalid profile (per [`upsert`](ProfileStore::upsert)
    /// validation), or `active` naming a missing profile is an `Err`
    /// naming the line; nothing is partially returned.
    pub fn deserialize(text: &str) -> Result<ProfileStore, String> {
        let mut store = ProfileStore {
            profiles: Vec::new(),
            active: String::new(),
            last_quarantine: None,
        };
        let mut active_line: Option<usize> = None;
        // (name, expected settings, settings so far, header line)
        let mut pending: Option<(String, usize, Vec<(String, String)>, usize)> = None;

        fn finish(
            store: &mut ProfileStore,
            pending: &mut Option<(String, usize, Vec<(String, String)>, usize)>,
        ) -> Result<(), String> {
            if let Some((name, expected, settings, line)) = pending.take() {
                if settings.len() != expected {
                    return Err(format!(
                        "line {line}: profile '{name}' declares {expected} settings but has {}",
                        settings.len()
                    ));
                }
                store
                    .upsert(&name, settings)
                    .map_err(|e| format!("line {line}: {e}"))?;
            }
            Ok(())
        }

        for (idx, raw) in text.lines().enumerate() {
            let line_no = idx + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("active") => {
                    let name_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: active missing profile name"))?;
                    if parts.next().is_some() {
                        return Err(format!("line {line_no}: unexpected extra fields"));
                    }
                    store.active = hex_decode(name_hex)
                        .map_err(|e| format!("line {line_no}: bad active profile: {e}"))?;
                    active_line = Some(line_no);
                }
                Some("profile") => {
                    finish(&mut store, &mut pending)?;
                    let name_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: profile header missing name"))?;
                    let count_s = parts.next().ok_or_else(|| {
                        format!("line {line_no}: profile header missing setting count")
                    })?;
                    if parts.next().is_some() {
                        return Err(format!("line {line_no}: unexpected extra fields"));
                    }
                    let name = hex_decode(name_hex)
                        .map_err(|e| format!("line {line_no}: bad profile name: {e}"))?;
                    let count: usize = count_s
                        .parse()
                        .map_err(|_| format!("line {line_no}: bad setting count '{count_s}'"))?;
                    if count > MAX_SETTINGS {
                        return Err(format!(
                            "line {line_no}: setting count {count} exceeds maximum {MAX_SETTINGS}"
                        ));
                    }
                    pending = Some((name, count, Vec::new(), line_no));
                }
                Some("setting") => {
                    let key_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: setting missing key"))?;
                    let value_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: setting missing value"))?;
                    if parts.next().is_some() {
                        return Err(format!("line {line_no}: unexpected extra fields"));
                    }
                    let key = hex_decode(key_hex)
                        .map_err(|e| format!("line {line_no}: bad setting key: {e}"))?;
                    let value = hex_decode(value_hex)
                        .map_err(|e| format!("line {line_no}: bad setting value: {e}"))?;
                    match &mut pending {
                        Some((_, expected, settings, _)) => {
                            if settings.len() >= *expected {
                                return Err(format!(
                                    "line {line_no}: more settings than the profile header declares"
                                ));
                            }
                            settings.push((key, value));
                        }
                        None => {
                            return Err(format!("line {line_no}: setting outside any profile"));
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

        if store.profiles.is_empty() {
            return Ok(ProfileStore::default());
        }
        if store.active.is_empty() {
            store.active = store.profiles[0].name.clone();
        } else if store.get(&store.active).is_none() {
            let line = active_line.unwrap_or(1);
            return Err(format!(
                "line {line}: active profile '{}' does not exist",
                store.active
            ));
        }
        Ok(store)
    }

    /// Write the store to `path` atomically (temp file + rename,
    /// UE-326), creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.serialize())
    }

    /// Load a store from `path`. A missing file yields the default
    /// store (one empty `"Default"` profile, active). A corrupt file
    /// (unparseable, or not valid UTF-8) is quarantined to
    /// `<path>.corrupt-<unix_secs>` — never deleted or overwritten by
    /// a later save — the default store is returned, and the
    /// quarantine path is recorded in
    /// [`last_quarantine`](ProfileStore::last_quarantine) for the app
    /// to toast. This never panics and never errors, so a damaged
    /// profiles file can never block editor startup.
    pub fn load(path: &Path) -> ProfileStore {
        match std::fs::read_to_string(path) {
            Ok(text) => match ProfileStore::deserialize(&text) {
                Ok(store) => store,
                Err(_) => {
                    let mut store = ProfileStore::default();
                    store.last_quarantine = quarantine_corrupt(path);
                    store
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ProfileStore::default(),
            Err(_) => {
                let mut store = ProfileStore::default();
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

/// Human-readable diff from profile `a` to profile `b`, one line per
/// difference in profile order, plus a summary line:
///
/// ```text
/// ~ theme: dark -> light
/// - font.size = 13
/// + tab.width = 4
/// 1 added, 1 removed, 1 changed, 2 unchanged
/// ```
pub fn diff_profiles(a: &Profile, b: &Profile) -> Vec<String> {
    let mut lines = Vec::new();
    let (mut added, mut removed, mut changed, mut unchanged) = (0, 0, 0, 0);
    for (key, a_value) in &a.settings {
        match b.get(key) {
            None => {
                removed += 1;
                lines.push(format!("- {key} = {a_value}"));
            }
            Some(b_value) if b_value != a_value => {
                changed += 1;
                lines.push(format!("~ {key}: {a_value} -> {b_value}"));
            }
            Some(_) => unchanged += 1,
        }
    }
    for (key, b_value) in &b.settings {
        if a.get(key).is_none() {
            added += 1;
            lines.push(format!("+ {key} = {b_value}"));
        }
    }
    lines.push(format!(
        "{added} added, {removed} removed, {changed} changed, {unchanged} unchanged"
    ));
    lines
}

// ---------------------------------------------------------- workspace trust

/// A workspace-trust decision. `Unknown` means no decision has been
/// recorded (or it was reset) — the UI should ask before enabling
/// anything in [`restricted_capabilities`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    Restricted,
    #[default]
    Unknown,
}

impl Trust {
    /// Stable lowercase name used in serialization and UI copy.
    pub fn as_str(&self) -> &'static str {
        match self {
            Trust::Trusted => "trusted",
            Trust::Restricted => "restricted",
            Trust::Unknown => "unknown",
        }
    }

    /// Parse [`as_str`](Trust::as_str) output (case-insensitive).
    pub fn parse(s: &str) -> Option<Trust> {
        match s.trim().to_ascii_lowercase().as_str() {
            "trusted" => Some(Trust::Trusted),
            "restricted" => Some(Trust::Restricted),
            "unknown" => Some(Trust::Unknown),
            _ => None,
        }
    }

    /// True only for an explicit trusted decision.
    pub fn is_trusted(&self) -> bool {
        matches!(self, Trust::Trusted)
    }
}

/// Recorded trust decisions keyed by workspace root path, in the
/// order they were first recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    pub entries: Vec<(String, Trust)>,
    /// UE-326: set by `load` when the on-disk file failed to parse and
    /// was quarantined to this path (the store then starts empty).
    /// The app should toast this so the user knows their original
    /// file was preserved, not discarded. `None` on a clean load.
    pub last_quarantine: Option<PathBuf>,
}

impl TrustStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// The effective decision for `root`: the entry whose path is
    /// `root` itself or a parent of `root`, with the longest matching
    /// path winning (so `~/work` trusted + `~/work/client-x`
    /// restricted restricts only that subtree). Matching is by path
    /// components, so `/home/u/work` never matches `/home/u/work2`.
    /// No matching entry yields [`Trust::Unknown`].
    pub fn decision(&self, root: &Path) -> Trust {
        let mut best: Option<(usize, Trust)> = None;
        for (entry_path, trust) in &self.entries {
            let entry = Path::new(entry_path);
            if root == entry || root.starts_with(entry) {
                // Longest (most components, then longest string) wins;
                // a later entry wins an exact-length tie.
                let score = entry.components().count() * 4096 + entry_path.len();
                if best.map(|(s, _)| score >= s).unwrap_or(true) {
                    best = Some((score, *trust));
                }
            }
        }
        best.map(|(_, trust)| trust).unwrap_or(Trust::Unknown)
    }

    /// Record (or replace) the decision for exactly `root`.
    pub fn set(&mut self, root: &Path, trust: Trust) {
        let key = root.to_string_lossy().into_owned();
        if let Some(existing) = self.entries.iter_mut().find(|(p, _)| *p == key) {
            existing.1 = trust;
        } else {
            self.entries.push((key, trust));
        }
    }

    /// Forget the decision recorded for exactly `root` (parent
    /// decisions still apply). Returns true if one was removed.
    pub fn forget(&mut self, root: &Path) -> bool {
        let key = root.to_string_lossy().into_owned();
        let before = self.entries.len();
        self.entries.retain(|(p, _)| *p != key);
        self.entries.len() != before
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Human lines for a trust-management UI: a counts header, then
    /// one `path: decision` line per entry in recorded order.
    pub fn summary_lines(&self) -> Vec<String> {
        if self.entries.is_empty() {
            return vec!["No workspace trust decisions recorded.".to_string()];
        }
        let trusted = self
            .entries
            .iter()
            .filter(|(_, t)| *t == Trust::Trusted)
            .count();
        let restricted = self
            .entries
            .iter()
            .filter(|(_, t)| *t == Trust::Restricted)
            .count();
        let unknown = self.entries.len() - trusted - restricted;
        let mut lines = vec![format!(
            "{} workspace trust decisions: {trusted} trusted, {restricted} restricted, {unknown} unknown",
            self.entries.len()
        )];
        for (path, trust) in &self.entries {
            lines.push(format!("{path}: {}", trust.as_str()));
        }
        lines
    }

    /// Serialize to the v1 text format described in the module docs.
    pub fn serialize(&self) -> String {
        let mut out = String::from("# term-ed workspace trust v1\n");
        for (path, trust) in &self.entries {
            out.push_str(&format!("trust {} {}\n", hex_encode(path), trust.as_str()));
        }
        out
    }

    /// Parse the v1 text format. Blank lines and `#` comments are
    /// skipped; duplicate roots keep the last decision. Any malformed
    /// line is an `Err` naming the line.
    pub fn deserialize(text: &str) -> Result<TrustStore, String> {
        let mut store = TrustStore::default();
        for (idx, raw) in text.lines().enumerate() {
            let line_no = idx + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("trust") => {
                    let path_hex = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: trust missing root path"))?;
                    let trust_s = parts
                        .next()
                        .ok_or_else(|| format!("line {line_no}: trust missing decision"))?;
                    if parts.next().is_some() {
                        return Err(format!("line {line_no}: unexpected extra fields"));
                    }
                    let path = hex_decode(path_hex)
                        .map_err(|e| format!("line {line_no}: bad root path: {e}"))?;
                    if path.trim().is_empty() {
                        return Err(format!("line {line_no}: root path must not be empty"));
                    }
                    let trust = Trust::parse(trust_s).ok_or_else(|| {
                        format!("line {line_no}: unknown trust decision '{trust_s}'")
                    })?;
                    store.set(Path::new(&path), trust);
                }
                Some(other) => {
                    return Err(format!("line {line_no}: unknown directive '{other}'"));
                }
                None => unreachable!("non-empty line has a first token"),
            }
        }
        Ok(store)
    }

    /// Write the store to `path` atomically (temp file + rename,
    /// UE-326), creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.serialize())
    }

    /// Load a store from `path`. A missing file yields an empty store
    /// (every workspace `Unknown`, so the UI asks). A corrupt file
    /// (unparseable, or not valid UTF-8) is quarantined to
    /// `<path>.corrupt-<unix_secs>` — never deleted or overwritten by
    /// a later save — an empty store is returned, and the quarantine
    /// path is recorded in
    /// [`last_quarantine`](TrustStore::last_quarantine) for the app to
    /// toast. This never panics and never errors.
    pub fn load(path: &Path) -> TrustStore {
        match std::fs::read_to_string(path) {
            Ok(text) => match TrustStore::deserialize(&text) {
                Ok(store) => store,
                Err(_) => {
                    let mut store = TrustStore::default();
                    store.last_quarantine = quarantine_corrupt(path);
                    store
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => TrustStore::default(),
            Err(_) => {
                let mut store = TrustStore::default();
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

/// What restricted (untrusted) mode blocks, as UI-ready copy. The
/// enforcement points check [`TrustStore::decision`] before running
/// any of these; everything else (editing, search, git status, LSP
/// read-only queries) stays available in restricted mode.
pub fn restricted_capabilities() -> Vec<&'static str> {
    vec![
        "Running workspace tasks (build/test/run commands from workspace config)",
        "Launching debug configurations",
        "Auto-running macros on workspace open",
        "Executing plugin/extension commands",
        "Running workspace-provided formatters, linters and code generators",
        "Applying AI/agent edits without per-change approval",
    ]
}

// ------------------------------------------------------------------ helpers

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

// Hex codec mirrored from core::macros (house style): free-text fields
// are hex-encoded UTF-8, so no escaping edge cases exist.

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
    use std::path::PathBuf;

    fn settings(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn default_store_has_default_profile_active() {
        let store = ProfileStore::new();
        assert_eq!(store.names(), vec!["Default".to_string()]);
        assert_eq!(store.active, "Default");
        assert!(store.active_profile().unwrap().is_empty());
    }

    #[test]
    fn upsert_get_set_active_delete() {
        let mut store = ProfileStore::new();
        store
            .upsert("Presentation", settings(&[("font.size", "20")]))
            .unwrap();
        store
            .upsert("Presentation", settings(&[("font.size", "22")]))
            .unwrap();
        assert_eq!(store.len(), 2);
        assert_eq!(
            store.get("Presentation").unwrap().get("font.size"),
            Some("22")
        );
        assert!(store.set_active("Presentation").is_ok());
        assert_eq!(store.active, "Presentation");
        assert!(store.set_active("Nope").is_err());
        // The active profile cannot be deleted; others can.
        assert!(!store.delete("Presentation"));
        assert!(store.delete("Default"));
        assert!(!store.delete("Default"));
        assert_eq!(store.names(), vec!["Presentation".to_string()]);
    }

    #[test]
    fn upsert_validates_and_dedupes_keys() {
        let mut store = ProfileStore::new();
        assert!(store.upsert("", Vec::new()).is_err());
        assert!(store.upsert("  ", Vec::new()).is_err());
        assert!(
            store
                .upsert(&"n".repeat(MAX_PROFILE_NAME_CHARS + 1), Vec::new())
                .is_err()
        );
        assert!(store.upsert("ok", settings(&[("", "v")])).is_err());
        store
            .upsert("dup", settings(&[("a", "1"), ("b", "2"), ("a", "3")]))
            .unwrap();
        let profile = store.get("dup").unwrap();
        assert_eq!(profile.len(), 2);
        assert_eq!(profile.get("a"), Some("3"));
        assert_eq!(profile.settings[0].0, "a"); // first position kept
    }

    #[test]
    fn profile_serialize_round_trip_with_unicode() {
        let mut store = ProfileStore::new();
        store
            .upsert(
                "sp ace\ttab ☃",
                settings(&[("theme", "dark\nmode"), ("path", "C:\\ünïcode ✓")]),
            )
            .unwrap();
        store.set_active("sp ace\ttab ☃").unwrap();
        let back = ProfileStore::deserialize(&store.serialize()).unwrap();
        assert_eq!(back, store);
        assert_eq!(back.active, "sp ace\ttab ☃");
    }

    #[test]
    fn profile_deserialize_edge_cases() {
        // Empty document -> default store.
        assert_eq!(
            ProfileStore::deserialize("# term-ed profiles v1\n").unwrap(),
            ProfileStore::default()
        );
        // No active line -> first profile becomes active.
        let text = format!(
            "profile {} 0\nprofile {} 0\n",
            hex_encode("First"),
            hex_encode("Second")
        );
        assert_eq!(ProfileStore::deserialize(&text).unwrap().active, "First");
        // Active naming a missing profile is an error.
        let text = format!(
            "active {}\nprofile {} 0\n",
            hex_encode("Ghost"),
            hex_encode("Real")
        );
        assert!(
            ProfileStore::deserialize(&text)
                .unwrap_err()
                .contains("does not exist")
        );
        // Truncated profile and garbage lines name their line.
        let text = format!(
            "profile {} 2\nsetting {} {}\n",
            hex_encode("P"),
            hex_encode("k"),
            hex_encode("v")
        );
        assert!(
            ProfileStore::deserialize(&text)
                .unwrap_err()
                .contains("declares 2 settings")
        );
        assert!(ProfileStore::deserialize("bogus\n").is_err());
        assert!(ProfileStore::deserialize("setting 61 62\n").is_err());
    }

    #[test]
    fn diff_profiles_reports_each_kind() {
        let a = Profile::new(
            "A",
            settings(&[("theme", "dark"), ("font.size", "13"), ("wrap", "on")]),
        );
        let b = Profile::new(
            "B",
            settings(&[("theme", "light"), ("wrap", "on"), ("tab.width", "4")]),
        );
        let lines = diff_profiles(&a, &b);
        assert!(lines.contains(&"~ theme: dark -> light".to_string()));
        assert!(lines.contains(&"- font.size = 13".to_string()));
        assert!(lines.contains(&"+ tab.width = 4".to_string()));
        assert_eq!(
            lines.last().unwrap(),
            "1 added, 1 removed, 1 changed, 1 unchanged"
        );
        // Identical profiles diff to just the summary.
        assert_eq!(
            diff_profiles(&a, &a),
            vec!["0 added, 0 removed, 0 changed, 3 unchanged".to_string()]
        );
    }

    #[test]
    fn profile_save_load_round_trip_and_missing_default() {
        let dir =
            std::env::temp_dir().join(format!("term-ed-profiles-test-{}", std::process::id()));
        let path = dir.join("nested").join("profiles.txt");
        let mut store = ProfileStore::new();
        store
            .upsert("Work", settings(&[("theme", "studio")]))
            .unwrap();
        store.set_active("Work").unwrap();
        store.save(&path).unwrap();
        assert_eq!(ProfileStore::load(&path), store);
        let _ = std::fs::remove_dir_all(&dir);

        let missing = std::env::temp_dir().join("term-ed-profiles-definitely-missing-xyz.txt");
        assert_eq!(ProfileStore::load(&missing), ProfileStore::default());
        assert_eq!(ProfileStore::load(&missing).active, "Default");
    }

    #[test]
    fn trust_longest_prefix_wins() {
        let mut store = TrustStore::new();
        store.set(Path::new("/home/u/work"), Trust::Trusted);
        store.set(Path::new("/home/u/work/client-x"), Trust::Restricted);
        assert_eq!(store.decision(Path::new("/home/u/work")), Trust::Trusted);
        assert_eq!(
            store.decision(Path::new("/home/u/work/project-a")),
            Trust::Trusted
        );
        assert_eq!(
            store.decision(Path::new("/home/u/work/client-x")),
            Trust::Restricted
        );
        assert_eq!(
            store.decision(Path::new("/home/u/work/client-x/sub")),
            Trust::Restricted
        );
        // Component-boundary matching: work2 is not under work.
        assert_eq!(store.decision(Path::new("/home/u/work2")), Trust::Unknown);
        assert_eq!(store.decision(Path::new("/elsewhere")), Trust::Unknown);
        // Replacing and forgetting.
        store.set(Path::new("/home/u/work/client-x"), Trust::Trusted);
        assert_eq!(
            store.decision(Path::new("/home/u/work/client-x")),
            Trust::Trusted
        );
        assert!(store.forget(Path::new("/home/u/work/client-x")));
        assert_eq!(
            store.decision(Path::new("/home/u/work/client-x")),
            Trust::Trusted // parent decision applies again
        );
    }

    #[test]
    fn trust_serialize_round_trip_and_summary() {
        let mut store = TrustStore::new();
        store.set(&PathBuf::from("/home/u/my proj ☃"), Trust::Trusted);
        store.set(Path::new("/tmp/untrusted"), Trust::Restricted);
        let back = TrustStore::deserialize(&store.serialize()).unwrap();
        assert_eq!(back, store);
        let lines = store.summary_lines();
        assert!(lines[0].contains("2 workspace trust decisions"));
        assert!(lines[0].contains("1 trusted, 1 restricted, 0 unknown"));
        assert!(lines.iter().any(|l| l.ends_with(": trusted")));
        assert_eq!(
            TrustStore::new().summary_lines(),
            vec!["No workspace trust decisions recorded.".to_string()]
        );
        assert!(TrustStore::deserialize("trust zz trusted\n").is_err());
        assert!(TrustStore::deserialize(&format!("trust {} maybe\n", hex_encode("/x"))).is_err());
        assert_eq!(Trust::parse(" Trusted "), Some(Trust::Trusted));
        assert_eq!(Trust::parse("bogus"), None);
    }

    #[test]
    fn trust_save_load_and_restricted_capabilities() {
        let dir = std::env::temp_dir().join(format!("term-ed-trust-test-{}", std::process::id()));
        let path = dir.join("trust.txt");
        let mut store = TrustStore::new();
        store.set(Path::new("/home/u/work"), Trust::Restricted);
        store.save(&path).unwrap();
        assert_eq!(TrustStore::load(&path), store);
        let _ = std::fs::remove_dir_all(&dir);

        let missing = std::env::temp_dir().join("term-ed-trust-definitely-missing-xyz.txt");
        assert!(TrustStore::load(&missing).is_empty());

        let blocked = restricted_capabilities();
        assert!(blocked.iter().any(|s| s.contains("tasks")));
        assert!(blocked.iter().any(|s| s.contains("debug")));
        assert!(blocked.iter().any(|s| s.contains("macros")));
        assert!(blocked.iter().any(|s| s.contains("plugin")));
    }

    #[test]
    fn profile_corrupt_load_quarantines_and_save_is_atomic() {
        let dir =
            std::env::temp_dir().join(format!("term-ed-profiles-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profiles.txt");
        // Missing file: default store, no quarantine, nothing created.
        let loaded = ProfileStore::load(&path);
        assert_eq!(loaded, ProfileStore::default());
        assert_eq!(loaded.last_quarantine, None);
        assert!(!path.exists());
        // Corrupt file: quarantined, default store, bytes preserved.
        std::fs::write(&path, "bogus directive here").unwrap();
        let mut loaded = ProfileStore::load(&path);
        assert_eq!(loaded.names(), vec!["Default".to_string()]);
        let quarantined = loaded.take_last_quarantine().expect("quarantined");
        assert_eq!(loaded.last_quarantine, None, "take clears the field");
        assert!(
            quarantined
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".corrupt-")
        );
        assert!(!path.exists(), "original moved aside, not copied");
        assert_eq!(
            std::fs::read_to_string(&quarantined).unwrap(),
            "bogus directive here"
        );
        // Atomic save (create + overwrite): no temp leftovers, and the
        // quarantined original is never touched.
        let mut store = ProfileStore::new();
        store
            .upsert("Work", settings(&[("theme", "studio")]))
            .unwrap();
        store.save(&path).unwrap();
        store.set_active("Work").unwrap();
        store.save(&path).unwrap();
        assert_eq!(ProfileStore::load(&path), store);
        assert_eq!(
            std::fs::read_to_string(&quarantined).unwrap(),
            "bogus directive here"
        );
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "store + quarantine only: {names:?}");
        assert!(names.iter().any(|n| n == "profiles.txt"));
        assert!(names.iter().any(|n| n.contains(".corrupt-")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trust_corrupt_load_quarantines_and_save_is_atomic() {
        let dir = std::env::temp_dir().join(format!("term-ed-trust-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trust.txt");
        // Missing file: empty store, no quarantine, nothing created.
        let loaded = TrustStore::load(&path);
        assert!(loaded.is_empty());
        assert_eq!(loaded.last_quarantine, None);
        assert!(!path.exists());
        // Corrupt file: quarantined, empty store, bytes preserved.
        std::fs::write(&path, "trust zz trusted").unwrap();
        let mut loaded = TrustStore::load(&path);
        assert!(loaded.is_empty());
        let quarantined = loaded.take_last_quarantine().expect("quarantined");
        assert!(
            quarantined
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".corrupt-")
        );
        assert!(!path.exists(), "original moved aside, not copied");
        assert_eq!(
            std::fs::read_to_string(&quarantined).unwrap(),
            "trust zz trusted"
        );
        // Atomic save (create + overwrite): no temp leftovers, and the
        // quarantined original is never touched.
        let mut store = TrustStore::new();
        store.set(Path::new("/home/u/work"), Trust::Trusted);
        store.save(&path).unwrap();
        store.set(Path::new("/home/u/work"), Trust::Restricted);
        store.save(&path).unwrap();
        assert_eq!(TrustStore::load(&path), store);
        assert_eq!(
            std::fs::read_to_string(&quarantined).unwrap(),
            "trust zz trusted"
        );
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), 2, "store + quarantine only: {names:?}");
        assert!(names.iter().any(|n| n == "trust.txt"));
        assert!(names.iter().any(|n| n.contains(".corrupt-")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
