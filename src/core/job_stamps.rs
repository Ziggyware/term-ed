//! File stamps across the background-job boundary (UE-342, round 40).
//!
//! The workspace index is built on the job runner, whose payload is a
//! plain `String` (see `core::jobs`). The build captured per-file
//! `(mtime_secs, mtime_nanos, len)` stamps for incremental refresh
//! (UE-287), but the install path dropped them — the installed index
//! started with empty stamps, so its first incremental refresh
//! rescanned everything. This module is the stamp-carrying codec for
//! that boundary: the job appends [`StampSet::encode_section`] to its
//! payload, the installer splits it back off with
//! [`StampSet::decode_section`] and hands the stamps to the index.
//!
//! Format (one section, safe to append after entry lines):
//!
//! ```text
//! #stamps\tv1\t<count>
//! <escaped path>\t<mtime_secs>\t<mtime_nanos>\t<len>
//! ```
//!
//! Paths are escaped (`\\`, `\t`, `\n`, `\r`) so any filename survives
//! the line format. Corrupt stamp lines are skipped and counted, not
//! fatal: a stamp is an optimisation hint, and a missing stamp only
//! costs a rescan of that file. The tuple conversion matches
//! `workspace_index`'s stamp shape exactly, so wiring is a two-line
//! change at each end (see the round-40 report).

use std::collections::BTreeMap;

/// One file's identity for change detection: modification time plus
/// length. Equal stamps mean "unchanged" for incremental refresh;
/// all-zero means the metadata was unavailable at capture time and
/// the file must be treated as changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileStamp {
    pub mtime_secs: u64,
    pub mtime_nanos: u32,
    pub len: u64,
}

impl FileStamp {
    pub fn new(mtime_secs: u64, mtime_nanos: u32, len: u64) -> Self {
        FileStamp {
            mtime_secs,
            mtime_nanos,
            len,
        }
    }

    /// The `(mtime_secs, mtime_nanos, len)` tuple `workspace_index`
    /// stores per file.
    pub fn to_tuple(self) -> (u64, u32, u64) {
        (self.mtime_secs, self.mtime_nanos, self.len)
    }

    pub fn from_tuple(tuple: (u64, u32, u64)) -> Self {
        FileStamp::new(tuple.0, tuple.1, tuple.2)
    }

    /// Capture from filesystem metadata, matching
    /// `workspace_index::file_stamp`: zeroes when the mtime is
    /// unavailable or before the epoch.
    pub fn from_metadata(meta: &std::fs::Metadata) -> Self {
        let (secs, nanos) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_secs(), d.subsec_nanos()))
            .unwrap_or((0, 0));
        FileStamp::new(secs, nanos, meta.len())
    }

    pub fn is_unknown(&self) -> bool {
        self.mtime_secs == 0 && self.mtime_nanos == 0
    }
}

/// All stamps captured by one index build, keyed by workspace-relative
/// path (the same key `workspace_index` uses).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StampSet {
    stamps: BTreeMap<String, FileStamp>,
}

/// What changed between two stamp sets — the incremental-refresh
/// work list. Paths are sorted (BTreeMap order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StampDiff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl StampDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }

    /// Paths needing a rescan (added + changed; removed need only
    /// their entries dropped).
    pub fn rescan_count(&self) -> usize {
        self.added.len() + self.changed.len()
    }
}

const SECTION_HEADER: &str = "#stamps\tv1\t";

fn escape_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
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

fn unescape_path(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

impl StampSet {
    pub fn new() -> Self {
        StampSet::default()
    }

    pub fn insert(&mut self, path: impl Into<String>, stamp: FileStamp) {
        self.stamps.insert(path.into(), stamp);
    }

    pub fn get(&self, path: &str) -> Option<FileStamp> {
        self.stamps.get(path).copied()
    }

    pub fn len(&self) -> usize {
        self.stamps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stamps.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &FileStamp)> {
        self.stamps.iter()
    }

    /// From `workspace_index`'s stamp map (job side).
    pub fn from_tuples(stamps: &BTreeMap<String, (u64, u32, u64)>) -> Self {
        StampSet {
            stamps: stamps
                .iter()
                .map(|(path, tuple)| (path.clone(), FileStamp::from_tuple(*tuple)))
                .collect(),
        }
    }

    /// Into `workspace_index`'s stamp map (install side).
    pub fn to_tuples(&self) -> BTreeMap<String, (u64, u32, u64)> {
        self.stamps
            .iter()
            .map(|(path, stamp)| (path.clone(), stamp.to_tuple()))
            .collect()
    }

    /// Encode as a payload section the job appends after its entry
    /// lines. Starts with `\n` so it can be pushed onto a payload
    /// that does not end with a newline.
    pub fn encode_section(&self) -> String {
        let mut out = format!("\n{SECTION_HEADER}{}", self.stamps.len());
        for (path, stamp) in &self.stamps {
            out.push_str(&format!(
                "\n{}\t{}\t{}\t{}",
                escape_path(path),
                stamp.mtime_secs,
                stamp.mtime_nanos,
                stamp.len
            ));
        }
        out
    }

    /// Split a stamp section off the end of a job payload. Returns
    /// `(payload_without_section, stamps, corrupt_lines)`. A payload
    /// with no section (older job, truncated) yields empty stamps —
    /// the pre-UE-342 behaviour, not an error.
    pub fn decode_section(payload: &str) -> (String, StampSet, usize) {
        let Some(header_at) = payload.rfind(&format!("\n{SECTION_HEADER}")) else {
            // Also accept a payload that is only the section.
            if payload.starts_with(SECTION_HEADER) {
                let (set, corrupt) = Self::parse_section(payload);
                return (String::new(), set, corrupt);
            }
            return (payload.to_string(), StampSet::new(), 0);
        };
        let (head, section) = payload.split_at(header_at);
        let (set, corrupt) = Self::parse_section(section.trim_start_matches('\n'));
        (head.to_string(), set, corrupt)
    }

    fn parse_section(section: &str) -> (StampSet, usize) {
        let mut set = StampSet::new();
        let mut corrupt = 0usize;
        for (index, line) in section.lines().enumerate() {
            if index == 0 {
                continue; // header; count is advisory, lines are truth
            }
            if line.is_empty() {
                continue;
            }
            let mut parts = line.split('\t');
            let parsed = (|| {
                let path = unescape_path(parts.next()?);
                if path.is_empty() {
                    return None;
                }
                let stamp = FileStamp::new(
                    parts.next()?.parse().ok()?,
                    parts.next()?.parse().ok()?,
                    parts.next()?.parse().ok()?,
                );
                if parts.next().is_some() {
                    return None;
                }
                Some((path, stamp))
            })();
            match parsed {
                Some((path, stamp)) => set.insert(path, stamp),
                None => corrupt += 1,
            }
        }
        (set, corrupt)
    }

    /// Diff `self` (previously installed) against `current` (freshly
    /// captured): what an incremental refresh must rescan or drop.
    /// Unknown stamps (zero mtime) always count as changed — the
    /// capture failed, so freshness cannot be proven.
    pub fn diff(&self, current: &StampSet) -> StampDiff {
        let mut diff = StampDiff::default();
        for (path, stamp) in &current.stamps {
            match self.stamps.get(path) {
                None => diff.added.push(path.clone()),
                Some(old) if old != stamp || stamp.is_unknown() => diff.changed.push(path.clone()),
                Some(_) => {}
            }
        }
        for path in self.stamps.keys() {
            if !current.stamps.contains_key(path) {
                diff.removed.push(path.clone());
            }
        }
        diff
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> StampSet {
        let mut set = StampSet::new();
        set.insert("src/main.rs", FileStamp::new(1_700_000_000, 123, 4096));
        set.insert("weird\tname\\x.rs", FileStamp::new(1_700_000_001, 0, 10));
        set.insert("empty.rs", FileStamp::default());
        set
    }

    #[test]
    fn section_round_trips_through_job_payload() {
        let payload = "3\t8192\nsrc/main.rs\t0\tfn\tmain\tfn main()";
        let wire = format!("{payload}{}", sample().encode_section());
        let (head, decoded, corrupt) = StampSet::decode_section(&wire);
        assert_eq!(head, payload);
        assert_eq!(decoded, sample());
        assert_eq!(corrupt, 0);
        assert_eq!(decoded.get("weird\tname\\x.rs").unwrap().len, 10);
        // Tuple conversion matches workspace_index's shape.
        let tuples = decoded.to_tuples();
        assert_eq!(tuples["src/main.rs"], (1_700_000_000, 123, 4096));
        assert_eq!(StampSet::from_tuples(&tuples), sample());
    }

    #[test]
    fn missing_or_corrupt_section_degrades_to_rescan() {
        // No section: payload untouched, empty stamps (old behaviour).
        let (head, set, corrupt) = StampSet::decode_section("1\t2\nentry");
        assert_eq!(head, "1\t2\nentry");
        assert!(set.is_empty());
        assert_eq!(corrupt, 0);
        // Corrupt lines skipped + counted; good lines still land.
        let wire = "head\n#stamps\tv1\t3\ngood.rs\t10\t20\t30\nbad line\n\t1\t2\t3";
        let (head, set, corrupt) = StampSet::decode_section(wire);
        assert_eq!(head, "head");
        assert_eq!(set.len(), 1);
        assert_eq!(corrupt, 2);
    }

    #[test]
    fn diff_names_added_changed_removed_and_unknown() {
        let before = sample();
        let mut after = StampSet::new();
        after.insert("src/main.rs", FileStamp::new(1_700_000_000, 123, 4096));
        after.insert("weird\tname\\x.rs", FileStamp::new(1_700_000_002, 0, 11));
        after.insert("new.rs", FileStamp::new(1_700_000_003, 0, 1));
        // empty.rs removed; unknown stamp would count as changed.
        let diff = before.diff(&after);
        assert_eq!(diff.added, vec!["new.rs"]);
        assert_eq!(diff.changed, vec!["weird\tname\\x.rs"]);
        assert_eq!(diff.removed, vec!["empty.rs"]);
        assert_eq!(diff.rescan_count(), 2);
        // Unknown (zero-mtime) stamps always count as changed.
        assert_eq!(before.diff(&before.clone()).changed, vec!["empty.rs"]);
        let mut known = StampSet::new();
        known.insert("a.rs", FileStamp::new(5, 5, 5));
        assert!(known.diff(&known.clone()).is_empty());
    }
}
