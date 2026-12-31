//! Persistent per-workspace agent memory, shared across agents and
//! sessions (UE-368): the decisions, conventions, rejected approaches,
//! architecture facts, and plain facts every agent working in this
//! workspace should know before it touches anything. Inspectable and
//! editable by Michael; both surfaces render the same [`MemoryStore`]
//! via [`MemoryStore::lines`]. No model calls or rendering here —
//! storage, search, and honest persistence only: a corrupt store file
//! is quarantined to `<path>.corrupt-<unix_secs>`, never silently
//! overwritten (same pattern as `debug.rs`/`macros.rs`, UE-326), and
//! saves are atomic (temp file + fsync + rename).
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Hard cap on stored entries. On overflow the oldest non-`Decision`
/// entry is evicted first (decisions are the memory that must not be
/// lost); only when every entry is a decision is the oldest decision
/// evicted.
pub const MAX_ENTRIES: usize = 500;

/// What kind of memory an entry is. Declaration order is display
/// order in [`MemoryStore::lines`]: decisions first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Decision,
    Convention,
    RejectedApproach,
    Architecture,
    Fact,
}

impl MemoryKind {
    pub const ALL: [MemoryKind; 5] = [
        MemoryKind::Decision,
        MemoryKind::Convention,
        MemoryKind::RejectedApproach,
        MemoryKind::Architecture,
        MemoryKind::Fact,
    ];

    pub fn title(self) -> &'static str {
        match self {
            MemoryKind::Decision => "Decisions",
            MemoryKind::Convention => "Conventions",
            MemoryKind::RejectedApproach => "Rejected approaches",
            MemoryKind::Architecture => "Architecture",
            MemoryKind::Fact => "Facts",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            MemoryKind::Decision => "decision",
            MemoryKind::Convention => "convention",
            MemoryKind::RejectedApproach => "rejected_approach",
            MemoryKind::Architecture => "architecture",
            MemoryKind::Fact => "fact",
        }
    }

    /// Parse a slug, tolerating case, spaces, and hyphens
    /// (`"Rejected Approach"`, `"rejected-approach"` both work).
    pub fn from_slug(slug: &str) -> Option<MemoryKind> {
        let normalized = slug.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        MemoryKind::ALL
            .into_iter()
            .find(|kind| kind.slug() == normalized)
    }
}

/// One remembered thing. `author` is the agent (or human) that
/// recorded it; `timestamp_ms` is Unix epoch milliseconds, supplied
/// by the caller so this module stays clock-free and testable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub kind: MemoryKind,
    pub text: String,
    pub author: String,
    pub timestamp_ms: u64,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl MemoryEntry {
    pub fn new(
        kind: MemoryKind,
        text: impl Into<String>,
        author: impl Into<String>,
        timestamp_ms: u64,
    ) -> Self {
        MemoryEntry {
            kind,
            text: text.into(),
            author: author.into(),
            timestamp_ms,
            tags: Vec::new(),
        }
    }

    pub fn with_tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }

    fn summary_line(&self) -> String {
        let author = if self.author.trim().is_empty() {
            String::new()
        } else {
            format!(" (by {})", self.author.trim())
        };
        let tags = if self.tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", self.tags.join(", "))
        };
        format!("  - {}{author}{tags}", self.text.trim())
    }
}

/// On-disk shape: `{"version":1,"entries":[...]}`. A bare JSON array
/// of entries is also accepted on load.
#[derive(Serialize, Deserialize)]
struct MemoryFile {
    version: u32,
    entries: Vec<MemoryEntry>,
}

/// The workspace's shared agent memory, in insertion order (oldest
/// first). `last_quarantine` is runtime-only state for the app to
/// toast about once; it is never serialized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryStore {
    entries: Vec<MemoryEntry>,
    last_quarantine: Option<PathBuf>,
}

impl MemoryStore {
    pub fn new() -> Self {
        MemoryStore::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[MemoryEntry] {
        &self.entries
    }

    pub fn by_kind(&self, kind: MemoryKind) -> Vec<&MemoryEntry> {
        self.entries.iter().filter(|e| e.kind == kind).collect()
    }

    pub fn count_by_kind(&self, kind: MemoryKind) -> usize {
        self.entries.iter().filter(|e| e.kind == kind).count()
    }

    /// Add an entry. Returns `true` when it was stored. Returns
    /// `false` — storing nothing — when the text is empty or an
    /// entry with the same kind and (trimmed) text already exists;
    /// in the duplicate case any new tags are merged into the
    /// existing entry so re-remembering still enriches it. Text,
    /// author, and tags are trimmed; empty/duplicate tags dropped.
    /// Enforces [`MAX_ENTRIES`] by eviction (see its docs).
    pub fn add(&mut self, mut entry: MemoryEntry) -> bool {
        entry.text = entry.text.trim().to_string();
        entry.author = entry.author.trim().to_string();
        entry.tags = normalize_tags(entry.tags);
        if entry.text.is_empty() {
            return false;
        }
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.kind == entry.kind && e.text == entry.text)
        {
            for tag in entry.tags {
                if !existing.tags.contains(&tag) {
                    existing.tags.push(tag);
                }
            }
            return false;
        }
        self.entries.push(entry);
        self.evict_over_cap();
        true
    }

    fn evict_over_cap(&mut self) {
        while self.entries.len() > MAX_ENTRIES {
            let victim = self
                .entries
                .iter()
                .position(|e| e.kind != MemoryKind::Decision)
                .unwrap_or(0);
            self.entries.remove(victim);
        }
    }

    /// Remove the entry with this kind and (trimmed) text — the
    /// human/agent "forget that" path. Returns whether one existed.
    pub fn forget(&mut self, kind: MemoryKind, text: &str) -> bool {
        let text = text.trim();
        match self
            .entries
            .iter()
            .position(|e| e.kind == kind && e.text == text)
        {
            Some(index) => {
                self.entries.remove(index);
                true
            }
            None => false,
        }
    }

    /// Case-insensitive search. The query splits into whitespace
    /// tokens; every token must match somewhere in the entry — as a
    /// substring of the text or author, a substring of a tag, or the
    /// kind slug — so `"decision mcp"` finds decisions mentioning
    /// MCP. An empty query returns everything. Insertion order.
    pub fn search(&self, query: &str) -> Vec<&MemoryEntry> {
        let tokens: Vec<String> = query
            .split_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .collect();
        if tokens.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|entry| tokens.iter().all(|token| entry_matches(entry, token)))
            .collect()
    }

    /// Grouped rendering shared by TUI and desktop: one section per
    /// non-empty kind, in [`MemoryKind::ALL`] order.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Agent memory ({} {}):",
            self.entries.len(),
            if self.entries.len() == 1 {
                "entry"
            } else {
                "entries"
            }
        )];
        if self.entries.is_empty() {
            lines.push("  (nothing remembered yet)".to_string());
            return lines;
        }
        for kind in MemoryKind::ALL {
            let group = self.by_kind(kind);
            if group.is_empty() {
                continue;
            }
            lines.push(format!("{} ({}):", kind.title(), group.len()));
            lines.extend(group.iter().map(|entry| entry.summary_line()));
        }
        lines
    }

    /// Serialize to the versioned JSON file shape (pretty-printed so
    /// Michael can read/edit it by hand).
    pub fn serialize(&self) -> String {
        let file = MemoryFile {
            version: 1,
            entries: self.entries.clone(),
        };
        // Serializing plain data cannot fail; fall back to an empty
        // store document rather than panicking if it somehow does.
        serde_json::to_string_pretty(&file)
            .unwrap_or_else(|_| "{\"version\":1,\"entries\":[]}".to_string())
    }

    /// Parse a serialized store. Entries are re-validated through
    /// the same rules as [`add`](Self::add) (dedupe, tag cleanup,
    /// cap eviction); an entry with empty text, an unknown kind, or
    /// a newer format version is an error, never a silent partial
    /// load.
    pub fn deserialize(text: &str) -> Result<MemoryStore, String> {
        let parsed: Vec<MemoryEntry> = match serde_json::from_str::<MemoryFile>(text) {
            Ok(file) => {
                if file.version > 1 {
                    return Err(format!(
                        "agent memory format version {} is newer than supported (1)",
                        file.version
                    ));
                }
                file.entries
            }
            Err(wrapper_error) => serde_json::from_str::<Vec<MemoryEntry>>(text)
                .map_err(|_| format!("invalid agent memory data: {wrapper_error}"))?,
        };
        let mut store = MemoryStore::new();
        for (index, entry) in parsed.into_iter().enumerate() {
            if entry.text.trim().is_empty() {
                return Err(format!(
                    "invalid agent memory data: entry {index} has empty text"
                ));
            }
            store.add(entry);
        }
        Ok(store)
    }

    /// Write the store to `path` atomically (temp file + fsync +
    /// rename), creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.serialize())
    }

    /// Load a store from `path`. A missing file yields an empty
    /// store. A corrupt file (unparseable, invalid UTF-8, unreadable)
    /// is quarantined to `<path>.corrupt-<unix_secs>` — never
    /// deleted or overwritten by a later save — the store starts
    /// empty, and the quarantine path is recorded for
    /// [`take_last_quarantine`](Self::take_last_quarantine). Memory
    /// is an aid, never a startup blocker: this never panics.
    pub fn load(path: &Path) -> MemoryStore {
        match std::fs::read_to_string(path) {
            Ok(text) => match MemoryStore::deserialize(&text) {
                Ok(store) => store,
                Err(_) => MemoryStore {
                    entries: Vec::new(),
                    last_quarantine: quarantine_corrupt(path),
                },
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => MemoryStore::default(),
            Err(_) => MemoryStore {
                entries: Vec::new(),
                last_quarantine: quarantine_corrupt(path),
            },
        }
    }

    /// Take the quarantine path recorded by [`load`](Self::load),
    /// clearing it so the app toasts about a corrupt file once.
    pub fn take_last_quarantine(&mut self) -> Option<PathBuf> {
        self.last_quarantine.take()
    }
}

fn entry_matches(entry: &MemoryEntry, token: &str) -> bool {
    entry.text.to_ascii_lowercase().contains(token)
        || entry.author.to_ascii_lowercase().contains(token)
        || entry.kind.slug().contains(token)
        || entry
            .tags
            .iter()
            .any(|tag| tag.to_ascii_lowercase().contains(token))
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_string();
        if !tag.is_empty() && !normalized.contains(&tag) {
            normalized.push(tag);
        }
    }
    normalized
}

/// Move a corrupt store file aside to `<path>.corrupt-<unix_secs>`
/// (with a `-N` suffix if taken) so the original bytes survive for
/// manual recovery. Never deletes; `None` when `path` is not a
/// regular file or the rename fails. Mirrors `debug.rs` (UE-326).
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

/// Write `contents` to `path` atomically: temp file in the same
/// directory, fsync, rename over `path`. Parent directories are
/// created; on failure the temp file is removed and any previous
/// file is left untouched. Mirrors `debug.rs` (UE-326).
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

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: MemoryKind, text: &str) -> MemoryEntry {
        MemoryEntry::new(kind, text, "coder-1", 1_000)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "term-ed-agent-memory-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn add_dedupes_merges_tags_and_rejects_empty() {
        let mut store = MemoryStore::new();
        assert!(store.add(
            entry(MemoryKind::Decision, "  MCP is the capability plane  ").with_tags(vec![
                " mcp ".into(),
                "mcp".into(),
                "".into()
            ])
        ));
        // Same kind + trimmed text: duplicate, but new tags merge in.
        assert!(
            !store.add(
                entry(MemoryKind::Decision, "MCP is the capability plane")
                    .with_tags(vec!["authority".into()])
            )
        );
        // Same text under another kind is a different memory.
        assert!(store.add(entry(MemoryKind::Fact, "MCP is the capability plane")));
        assert!(!store.add(entry(MemoryKind::Fact, "   ")));
        assert_eq!(store.len(), 2);
        assert_eq!(store.entries()[0].text, "MCP is the capability plane");
        assert_eq!(store.entries()[0].tags, vec!["mcp", "authority"]);
        assert!(store.forget(MemoryKind::Fact, "MCP is the capability plane"));
        assert!(!store.forget(MemoryKind::Fact, "MCP is the capability plane"));
    }

    #[test]
    fn search_matches_text_tags_author_kind_and_all_tokens() {
        let mut store = MemoryStore::new();
        store.add(
            entry(MemoryKind::Decision, "Use MCP for tool access")
                .with_tags(vec!["authority".into()]),
        );
        store.add(MemoryEntry::new(
            MemoryKind::Convention,
            "No React anywhere",
            "planner",
            2_000,
        ));
        assert_eq!(store.search("").len(), 2);
        assert_eq!(store.search("mcp").len(), 1);
        assert_eq!(store.search("AUTHORITY").len(), 1); // tag
        assert_eq!(store.search("planner").len(), 1); // author
        assert_eq!(store.search("decision mcp").len(), 1); // kind + text
        assert_eq!(store.search("decision react").len(), 0); // AND, not OR
        assert_eq!(store.search("nonexistent").len(), 0);
    }

    #[test]
    fn cap_evicts_oldest_non_decision_first() {
        let mut store = MemoryStore::new();
        store.add(entry(MemoryKind::Decision, "keep me"));
        for i in 0..MAX_ENTRIES {
            store.add(entry(MemoryKind::Fact, &format!("fact {i}")));
        }
        assert_eq!(store.len(), MAX_ENTRIES);
        assert_eq!(store.count_by_kind(MemoryKind::Decision), 1);
        assert_eq!(store.entries()[0].text, "keep me");
        // Oldest fact evicted, newest kept.
        assert_eq!(store.entries()[1].text, "fact 1");
        assert_eq!(
            store.entries().last().map(|e| e.text.as_str()),
            Some(format!("fact {}", MAX_ENTRIES - 1).as_str())
        );
        // All decisions: oldest decision evicts.
        let mut decisions = MemoryStore::new();
        for i in 0..=MAX_ENTRIES {
            decisions.add(entry(MemoryKind::Decision, &format!("decision {i}")));
        }
        assert_eq!(decisions.len(), MAX_ENTRIES);
        assert_eq!(decisions.entries()[0].text, "decision 1");
    }

    #[test]
    fn lines_group_by_kind_in_order() {
        let mut store = MemoryStore::new();
        assert!(
            store
                .lines()
                .iter()
                .any(|l| l.contains("nothing remembered"))
        );
        store.add(entry(MemoryKind::Fact, "a fact"));
        store.add(entry(MemoryKind::Decision, "a decision").with_tags(vec!["x".into()]));
        let lines = store.lines();
        assert_eq!(lines[0], "Agent memory (2 entries):");
        let decision_at = lines.iter().position(|l| l.starts_with("Decisions"));
        let fact_at = lines.iter().position(|l| l.starts_with("Facts"));
        assert!(decision_at < fact_at);
        assert!(lines.iter().any(|l| l == "  - a decision (by coder-1) [x]"));
        assert_eq!(
            MemoryKind::from_slug("Rejected Approach"),
            Some(MemoryKind::RejectedApproach)
        );
        assert_eq!(MemoryKind::from_slug("nope"), None);
    }

    #[test]
    fn serialize_round_trip_and_rejects_corruption() {
        let mut store = MemoryStore::new();
        store.add(
            entry(
                MemoryKind::RejectedApproach,
                "tried \"quotes\" and\nnewlines",
            )
            .with_tags(vec!["a".into()]),
        );
        let text = store.serialize();
        assert_eq!(MemoryStore::deserialize(&text).expect("round trip"), store);
        // Bare array accepted.
        let bare = r#"[{"kind":"fact","text":"hi","author":"a","timestamp_ms":5}]"#;
        assert_eq!(MemoryStore::deserialize(bare).expect("bare").len(), 1);
        assert!(MemoryStore::deserialize("not json").is_err());
        assert!(MemoryStore::deserialize(r#"{"version":99,"entries":[]}"#).is_err());
        assert!(
            MemoryStore::deserialize(
                r#"[{"kind":"bogus","text":"hi","author":"a","timestamp_ms":5}]"#
            )
            .is_err()
        );
        assert!(
            MemoryStore::deserialize(
                r#"[{"kind":"fact","text":" ","author":"a","timestamp_ms":5}]"#
            )
            .is_err()
        );
    }

    #[test]
    fn save_load_round_trip_and_corrupt_quarantine() {
        let dir = temp_dir("round-trip");
        let path = dir.join("nested/agent-memory.json");
        // Missing file: empty, no quarantine.
        let mut missing = MemoryStore::load(&path);
        assert!(missing.is_empty());
        assert!(missing.take_last_quarantine().is_none());

        let mut store = MemoryStore::new();
        store.add(entry(MemoryKind::Architecture, "shared core, two surfaces"));
        store.save(&path).expect("save");
        assert_eq!(MemoryStore::load(&path), store);
        // No temp file left behind.
        let names: Vec<String> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("read dir")
            .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect();
        assert_eq!(names, vec!["agent-memory.json".to_string()]);

        // Corrupt file: quarantined with bytes preserved, store empty,
        // and a later save does not touch the quarantined copy.
        std::fs::write(&path, "{corrupt").expect("write corrupt");
        let mut loaded = MemoryStore::load(&path);
        assert!(loaded.is_empty());
        let quarantine = loaded.take_last_quarantine().expect("quarantine path");
        assert!(loaded.take_last_quarantine().is_none());
        assert!(
            quarantine
                .file_name()
                .map(|n| n.to_string_lossy().contains(".corrupt-"))
                .unwrap_or(false)
        );
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("quarantined bytes"),
            "{corrupt"
        );
        store.save(&path).expect("save after quarantine");
        assert_eq!(
            std::fs::read_to_string(&quarantine).expect("quarantine intact"),
            "{corrupt"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------
// UE-395: memory consolidation proposals
// ---------------------------------------------------------------------
/// What consolidation proposes for a group of entries. Proposals
/// only — consolidation never deletes or rewrites memory on its
/// own; Michael (or an approved agent contract) applies them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConsolidationAction {
    Keep,
    Merge,
    Supersede,
}
impl ConsolidationAction {
    pub fn title(self) -> &'static str {
        match self {
            ConsolidationAction::Keep => "keep",
            ConsolidationAction::Merge => "merge",
            ConsolidationAction::Supersede => "supersede",
        }
    }
}
/// One consolidation proposal over entry indexes (positions in
/// [`MemoryStore::entries`]). For `Merge`, `proposed_text` is the
/// surviving wording; for `Supersede`, the newer entry that should
/// replace the older; for `Keep`, empty (entries stand as-is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsolidationProposal {
    pub action: ConsolidationAction,
    pub subject: String,
    pub entry_indexes: Vec<usize>,
    pub similarity_percent: u8,
    pub reason: String,
    pub proposed_text: String,
}
impl ConsolidationProposal {
    pub fn line(&self) -> String {
        let indexes: Vec<String> = self.entry_indexes.iter().map(usize::to_string).collect();
        let mut line = format!(
            "[{}] subject {:?} entries [{}] similarity {}% — {}",
            self.action.title(),
            self.subject,
            indexes.join(", "),
            self.similarity_percent,
            self.reason
        );
        if !self.proposed_text.is_empty() {
            line.push_str(&format!("; proposed: {:?}", self.proposed_text));
        }
        line
    }
}
/// Whole-store consolidation scan: near-duplicates to merge,
/// conflicting decisions to supersede, and one aggregated keep
/// proposal for everything untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsolidationReport {
    pub entries_scanned: usize,
    pub proposals: Vec<ConsolidationProposal>,
}
impl ConsolidationReport {
    pub fn count(&self, action: ConsolidationAction) -> usize {
        self.proposals.iter().filter(|p| p.action == action).count()
    }
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "memory consolidation ({} entries scanned): {} merge, {} supersede, {} keep group(s) — proposals only, nothing deleted",
            self.entries_scanned,
            self.count(ConsolidationAction::Merge),
            self.count(ConsolidationAction::Supersede),
            self.count(ConsolidationAction::Keep),
        )];
        if self.proposals.is_empty() {
            lines.push("  (nothing to consolidate)".to_string());
        } else {
            lines.extend(self.proposals.iter().map(|p| format!("  {}", p.line())));
        }
        lines
    }
}
/// Significant tokens of a memory text: lowercase alphanumeric words
/// minus stopwords. Negation words are kept out of the token set
/// and reported separately, so "use X" vs "do not use X" scores as
/// highly similar *and* polarity-opposite — a conflict, not a dup.
fn memory_tokens(text: &str) -> (Vec<String>, bool) {
    const STOPWORDS: &[&str] = &[
        "the", "a", "an", "to", "of", "for", "in", "on", "is", "are", "be", "and", "or", "with",
        "this", "that", "it", "as", "at", "by", "from", "we", "should", "must", "always",
    ];
    const NEGATIONS: &[&str] = &["not", "no", "never", "avoid", "dont", "don", "without"];
    let mut tokens: Vec<String> = Vec::new();
    let mut negated = false;
    for raw in text
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
    {
        if raw.is_empty() {
            continue;
        }
        if NEGATIONS.contains(&raw) {
            negated = true;
            continue;
        }
        if STOPWORDS.contains(&raw) || tokens.iter().any(|t| t == raw) {
            continue;
        }
        tokens.push(raw.to_string());
    }
    (tokens, negated)
}
/// Token-set Jaccard similarity as a percent (0..=100).
pub fn memory_similarity_percent(a: &str, b: &str) -> u8 {
    let (tokens_a, _) = memory_tokens(a);
    let (tokens_b, _) = memory_tokens(b);
    if tokens_a.is_empty() || tokens_b.is_empty() {
        return 0;
    }
    let shared = tokens_a.iter().filter(|t| tokens_b.contains(t)).count();
    let union = tokens_a.len() + tokens_b.len() - shared;
    ((shared * 100) / union.max(1)) as u8
}
/// Subject key of an entry: the explicit `subject:` prefix when the
/// text carries one, else its first three significant tokens.
fn memory_subject(text: &str) -> String {
    if let Some((prefix, _)) = text.split_once(':') {
        let prefix = prefix.trim().to_ascii_lowercase();
        if !prefix.is_empty() && prefix.split_whitespace().count() <= 4 {
            return prefix;
        }
    }
    let (tokens, _) = memory_tokens(text);
    tokens.into_iter().take(3).collect::<Vec<_>>().join(" ")
}
impl MemoryStore {
    /// Consolidation scan at the default 70% near-duplicate
    /// threshold. See [`MemoryStore::consolidation_report_with_threshold`].
    pub fn consolidation_report(&self) -> ConsolidationReport {
        self.consolidation_report_with_threshold(70)
    }
    /// Scan for consolidation opportunities without mutating the
    /// store:
    /// - **Merge**: same-kind entries at or above
    ///   `min_similarity_percent` token similarity with the same
    ///   polarity — near-duplicates saying the same thing twice.
    ///   The newer (then longer) wording survives.
    /// - **Supersede**: conflicting decisions — same explicit
    ///   `subject:` prefix with different bodies, or ≥50% similar
    ///   with opposite negation polarity. The newer entry
    ///   supersedes; the older stays until Michael approves.
    /// - **Keep**: one aggregated proposal listing every entry in
    ///   no merge/supersede pair.
    /// A conflicting pair is never also reported as a merge.
    pub fn consolidation_report_with_threshold(
        &self,
        min_similarity_percent: u8,
    ) -> ConsolidationReport {
        let entries = self.entries();
        let mut proposals: Vec<ConsolidationProposal> = Vec::new();
        let mut involved: Vec<bool> = vec![false; entries.len()];
        for i in 0..entries.len() {
            for j in (i + 1)..entries.len() {
                let (a, b) = (&entries[i], &entries[j]);
                let similarity = memory_similarity_percent(&a.text, &b.text);
                let (_, neg_a) = memory_tokens(&a.text);
                let (_, neg_b) = memory_tokens(&b.text);
                let subject_a = memory_subject(&a.text);
                let subject_b = memory_subject(&b.text);
                let same_explicit_subject = a.text.contains(':')
                    && b.text.contains(':')
                    && !subject_a.is_empty()
                    && subject_a == subject_b;
                let polarity_conflict = neg_a != neg_b && similarity >= 50;
                let subject_conflict = same_explicit_subject
                    && a.kind == MemoryKind::Decision
                    && b.kind == MemoryKind::Decision
                    && similarity < 100;
                if polarity_conflict || subject_conflict {
                    let (older, newer) = if a.timestamp_ms <= b.timestamp_ms {
                        (i, j)
                    } else {
                        (j, i)
                    };
                    proposals.push(ConsolidationProposal {
                        action: ConsolidationAction::Supersede,
                        subject: subject_a.clone(),
                        entry_indexes: vec![older, newer],
                        similarity_percent: similarity,
                        reason: if polarity_conflict {
                            format!(
                                "conflicting decisions on the same subject (opposite polarity): {:?} vs {:?}",
                                entries[older].text, entries[newer].text
                            )
                        } else {
                            format!(
                                "two decisions claim subject {subject_a:?} with different bodies"
                            )
                        },
                        proposed_text: entries[newer].text.clone(),
                    });
                    involved[i] = true;
                    involved[j] = true;
                } else if a.kind == b.kind
                    && neg_a == neg_b
                    && similarity >= min_similarity_percent.max(1)
                {
                    // Survivor: newer wording, tie-broken by longer.
                    let survivor = if b.timestamp_ms > a.timestamp_ms
                        || (b.timestamp_ms == a.timestamp_ms && b.text.len() > a.text.len())
                    {
                        b
                    } else {
                        a
                    };
                    proposals.push(ConsolidationProposal {
                        action: ConsolidationAction::Merge,
                        subject: subject_a.clone(),
                        entry_indexes: vec![i, j],
                        similarity_percent: similarity,
                        reason: format!(
                            "near-duplicate {} entries ({}% token overlap)",
                            a.kind.slug(),
                            similarity
                        ),
                        proposed_text: survivor.text.clone(),
                    });
                    involved[i] = true;
                    involved[j] = true;
                }
            }
        }
        let keep_indexes: Vec<usize> = involved
            .iter()
            .enumerate()
            .filter(|(_, seen)| !**seen)
            .map(|(index, _)| index)
            .collect();
        if !keep_indexes.is_empty() {
            proposals.push(ConsolidationProposal {
                action: ConsolidationAction::Keep,
                subject: "unchanged".to_string(),
                entry_indexes: keep_indexes,
                similarity_percent: 0,
                reason: "no near-duplicate or conflict found; entries stand as-is".to_string(),
                proposed_text: String::new(),
            });
        }
        ConsolidationReport {
            entries_scanned: entries.len(),
            proposals,
        }
    }
}

#[cfg(test)]
mod ue395_tests {
    use super::*;

    #[test]
    fn consolidation_finds_merge_supersede_and_keep_without_deleting() {
        let mut store = MemoryStore::new();
        store.add(MemoryEntry::new(
            MemoryKind::Convention,
            "always run cargo build release before claiming done",
            "coder-1",
            1_000,
        ));
        store.add(MemoryEntry::new(
            MemoryKind::Convention,
            "run cargo build release before claiming work done",
            "coder-2",
            2_000,
        ));
        store.add(MemoryEntry::new(
            MemoryKind::Decision,
            "database: use Postgres for storage",
            "root",
            1_000,
        ));
        store.add(MemoryEntry::new(
            MemoryKind::Decision,
            "database: use SQLite for storage",
            "root",
            3_000,
        ));
        store.add(MemoryEntry::new(
            MemoryKind::Fact,
            "the desktop window uses egui",
            "coder-1",
            1_500,
        ));
        let before = store.len();
        let report = store.consolidation_report();
        assert_eq!(store.len(), before, "consolidation must not delete");
        assert_eq!(report.entries_scanned, 5);
        assert_eq!(
            report.count(ConsolidationAction::Merge),
            1,
            "{:?}",
            report.lines()
        );
        assert_eq!(
            report.count(ConsolidationAction::Supersede),
            1,
            "{:?}",
            report.lines()
        );
        assert_eq!(report.count(ConsolidationAction::Keep), 1);
        let supersede = report
            .proposals
            .iter()
            .find(|p| p.action == ConsolidationAction::Supersede)
            .expect("supersede proposal");
        assert_eq!(supersede.subject, "database");
        assert!(supersede.proposed_text.contains("SQLite"), "newer wins");
        assert!(report.lines()[0].contains("nothing deleted"));
    }

    #[test]
    fn polarity_conflict_is_supersede_not_merge() {
        let mut store = MemoryStore::new();
        store.add(MemoryEntry::new(
            MemoryKind::Decision,
            "use MCP servers for tool access",
            "root",
            1_000,
        ));
        store.add(MemoryEntry::new(
            MemoryKind::Decision,
            "do not use MCP servers for tool access",
            "root",
            2_000,
        ));
        // "do" is not a stopword here, but similarity stays >= 50%.
        assert!(
            memory_similarity_percent(
                "use MCP servers for tool access",
                "do not use MCP servers for tool access"
            ) >= 50
        );
        let report = store.consolidation_report();
        assert_eq!(
            report.count(ConsolidationAction::Supersede),
            1,
            "{:?}",
            report.lines()
        );
        assert_eq!(report.count(ConsolidationAction::Merge), 0);
        // Empty store: clean report, no proposals.
        let empty = MemoryStore::new().consolidation_report();
        assert_eq!(empty.entries_scanned, 0);
        assert!(empty.proposals.is_empty());
        assert!(
            empty
                .lines()
                .iter()
                .any(|l| l.contains("nothing to consolidate"))
        );
    }
}
