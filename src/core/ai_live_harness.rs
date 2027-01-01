//! Shared live-input harness (feature-velocity, 2027-01-01).
//!
//! Rounds 33-35 each hand-wrote an `ai_live_*.rs` module and each
//! re-implemented the same spine: `.termed/` paths, JSONL ledger
//! reads with malformed-line honesty, append helpers, atomic
//! write-with-rotation + quarantine, FNV checksum, panel header /
//! honest-empty-state lines. Future live-input modules call this
//! harness instead of rewriting that spine — a new panel becomes
//! "gather real inputs, format rows", nothing else.
//!
//! Honesty rules carried over from ai_live_mcp/a2a/orchestration:
//! absent file = honest empty state naming the path and what will
//! populate it; malformed lines are counted and named, never
//! silently dropped; corrupt stores are quarantined, never
//! overwritten; unknown quantities are named unknown.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn fnv1a_hex(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// `<workspace>/.termed/` — every persisted live-input store lives here.
pub fn termed_dir(root: &Path) -> PathBuf {
    root.join(".termed")
}

pub fn store_path(root: &Path, file_name: &str) -> PathBuf {
    termed_dir(root).join(file_name)
}

/// Result of reading a JSONL store: parsed values plus the honesty
/// counters panels must surface instead of hiding.
#[derive(Debug, Default)]
pub struct JsonlRead {
    pub values: Vec<serde_json::Value>,
    pub malformed: usize,
    pub present: bool,
}

pub fn read_jsonl(path: &Path) -> JsonlRead {
    let Ok(text) = std::fs::read_to_string(path) else {
        return JsonlRead::default();
    };
    let mut out = JsonlRead {
        present: true,
        ..Default::default()
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str(line) {
            Ok(v) => out.values.push(v),
            Err(_) => out.malformed += 1,
        }
    }
    out
}

/// Append one JSON value as a line, creating `.termed/` as needed.
pub fn append_jsonl(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    writeln!(f, "{value}").map_err(|e| format!("append {}: {e}", path.display()))
}

/// Atomically replace `path` with `content`: shift `.1..=.keep`
/// backups, write temp in the same directory, fsync, rename.
/// Identical content is a no-op (returns Ok(false)) so opening a
/// panel never churns backups. Returns Ok(true) when written.
pub fn atomic_write_rotated(path: &Path, content: &str, keep: usize) -> Result<bool, String> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(false);
    }
    let parent = path.parent().ok_or("store path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    for i in (1..keep).rev() {
        let from = backup_path(path, i);
        if from.exists() {
            let _ = std::fs::rename(&from, backup_path(path, i + 1));
        }
    }
    if path.exists() && keep >= 1 {
        std::fs::rename(path, backup_path(path, 1)).map_err(|e| format!("rotate backup: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| format!("create temp: {e}"))?;
        f.write_all(content.as_bytes())
            .map_err(|e| format!("write temp: {e}"))?;
        f.sync_all().map_err(|e| format!("fsync temp: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("rename into place: {e}"))?;
    Ok(true)
}

fn backup_path(path: &Path, n: usize) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(format!(".{n}"));
    PathBuf::from(s)
}

/// Move a corrupt store aside as evidence (never overwrite it).
/// Returns the quarantine path.
pub fn quarantine(path: &Path) -> Result<PathBuf, String> {
    let q = backup_path(path, now_unix() as usize);
    let q = q.with_extension("quarantine");
    std::fs::rename(path, &q).map_err(|e| format!("quarantine {}: {e}", path.display()))?;
    Ok(q)
}

// ---------- panel line formatting ----------

/// Standard panel header: title + the computed counts that make the
/// panel information-dense at a glance.
pub fn panel_header(title: &str, counts: &[(&str, usize)]) -> String {
    let mut line = title.to_string();
    if !counts.is_empty() {
        let parts: Vec<String> = counts.iter().map(|(k, v)| format!("{k} {v}")).collect();
        line.push_str(&format!("  [{}]", parts.join(" · ")));
    }
    line
}

/// Honest empty state: what is absent, where it would live, what
/// populates it. Never a fake row.
pub fn empty_state(what: &str, path: &Path, populated_by: &str) -> Vec<String> {
    vec![
        format!("No {what} yet."),
        format!("Store: {}", path.display()),
        format!("Populated by: {populated_by}"),
    ]
}

/// Malformed-line warning line, or None when the store parsed clean.
pub fn malformed_line(read: &JsonlRead, path: &Path) -> Option<String> {
    (read.malformed > 0).then(|| {
        format!(
            "⚠ {} malformed line(s) in {} — counted, not dropped silently",
            read.malformed,
            path.display()
        )
    })
}

/// `key: value` rows aligned to the widest key.
pub fn kv_lines(rows: &[(&str, String)]) -> Vec<String> {
    let width = rows.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
    rows.iter()
        .map(|(k, v)| format!("{k:<width$}  {v}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonl_counts_malformed() {
        let dir = std::env::temp_dir().join(format!("termed-harness-{}", now_unix()));
        let path = dir.join("x.jsonl");
        append_jsonl(&path, &serde_json::json!({"a": 1})).unwrap();
        std::fs::write(&path, "{\"a\":1}\nnot json\n\n{\"b\":2}\n").unwrap();
        let read = read_jsonl(&path);
        assert!(read.present);
        assert_eq!(read.values.len(), 2);
        assert_eq!(read.malformed, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_write_rotates_and_noops() {
        let dir = std::env::temp_dir().join(format!("termed-harness-rot-{}", now_unix()));
        let path = dir.join("store.txt");
        assert!(atomic_write_rotated(&path, "one", 2).unwrap());
        assert!(!atomic_write_rotated(&path, "one", 2).unwrap());
        assert!(atomic_write_rotated(&path, "two", 2).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(
            std::fs::read_to_string(backup_path(&path, 1)).unwrap(),
            "one"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
