//! Capability, audit, replay, transaction, and failure-containment controls.

use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::context::redact_value;

/// Tool-level least privilege.  An empty allowlist means "all tools not
/// explicitly denied"; read-only mode always wins over that default.
#[derive(Clone, Debug)]
pub struct CapabilityPolicy {
    pub read_only: bool,
    pub allowed_tools: BTreeSet<String>,
    pub denied_tools: BTreeSet<String>,
    pub allowed_roots: Vec<PathBuf>,
}

impl CapabilityPolicy {
    pub fn new(read_only: bool) -> Self {
        Self {
            read_only,
            allowed_tools: BTreeSet::new(),
            denied_tools: BTreeSet::new(),
            allowed_roots: Vec::new(),
        }
    }

    pub fn with_rules(allowed: &[&str], denied: &[&str]) -> Self {
        let mut policy = Self::new(false);
        policy.allowed_tools = allowed.iter().map(|s| (*s).to_string()).collect();
        policy.denied_tools = denied.iter().map(|s| (*s).to_string()).collect();
        policy
    }

    pub fn is_mutating(tool: &str) -> bool {
        matches!(
            tool,
            "edit_file"
                | "write_file"
                | "append_file"
                | "run_command"
                | "run_code"
                | "run_plugin"
                | "local_inference"
                | "delegate_task"
                | "cancel_task"
                | "ai_patch"
                | "ai_fix_diagnostic"
                | "ai_test_gen"
                | "ai_conflict_resolve" // define_function/call_function are session-scoped declarative
                                        // text/JSON/regex/template ops with no workspace effect, and
                                        // dispatch already allows them read-only; keep policy in sync.
        )
    }

    /// Authorize a tool and, when supplied, a path.  Paths are resolved by the
    /// same workspace-safe function as native file tools, including symlink
    /// and private-credential checks.
    pub fn authorize(&self, tool: &str, path: Option<&Path>, root: &Path) -> Result<(), String> {
        if tool.trim().is_empty() || tool.len() > 128 {
            return Err("invalid tool name".into());
        }
        if self.denied_tools.contains(tool) || self.denied_tools.contains("*") {
            return Err(format!("tool {tool} is denied by capability policy"));
        }
        if !self.allowed_tools.is_empty()
            && !self.allowed_tools.contains(tool)
            && !self.allowed_tools.contains("*")
        {
            return Err(format!("tool {tool} is outside the granted capability set"));
        }
        if self.read_only && Self::is_mutating(tool) {
            return Err(format!("tool {tool} is unavailable in read-only mode"));
        }
        if let Some(path) = path {
            let resolved = crate::config::workspace_path(root, &path.to_string_lossy())?;
            if !self.allowed_roots.is_empty()
                && !self
                    .allowed_roots
                    .iter()
                    .any(|allowed| resolved.starts_with(allowed))
            {
                return Err("path is outside the granted capability roots".into());
            }
        }
        Ok(())
    }

    /// Delegate only a subset of the parent's capabilities.  Empty child
    /// allowlists inherit the parent set; an empty intersection stays empty
    /// rather than accidentally becoming "allow all".
    pub fn intersect(parent: &Self, child: &Self) -> Self {
        let allowed_tools = if parent.allowed_tools.is_empty() {
            child.allowed_tools.clone()
        } else if child.allowed_tools.is_empty() {
            parent.allowed_tools.clone()
        } else {
            parent
                .allowed_tools
                .intersection(&child.allowed_tools)
                .cloned()
                .collect()
        };
        let denied_tools = parent
            .denied_tools
            .union(&child.denied_tools)
            .cloned()
            .collect();
        let allowed_roots = if parent.allowed_roots.is_empty() {
            child.allowed_roots.clone()
        } else if child.allowed_roots.is_empty() {
            parent.allowed_roots.clone()
        } else {
            parent
                .allowed_roots
                .iter()
                .filter(|root| {
                    child
                        .allowed_roots
                        .iter()
                        .any(|other| root.starts_with(other) || other.starts_with(root))
                })
                .cloned()
                .collect()
        };
        Self {
            read_only: parent.read_only || child.read_only,
            allowed_tools,
            denied_tools,
            allowed_roots,
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// FNV-1a is used as a small, dependency-free integrity checksum, not as a
/// claim of cryptographic authenticity.  The chain makes accidental edits
/// and replay across exports visible; a hostile writer with filesystem access
/// must still be protected by OS permissions.
fn checksum(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn event_hash(event: &AuditEvent) -> String {
    let material = serde_json::to_vec(&(
        event.sequence,
        event.timestamp_ms,
        &event.kind,
        &event.actor,
        &event.payload,
        &event.previous_hash,
    ))
    .unwrap_or_default();
    checksum(&material)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuditEvent {
    pub sequence: u64,
    pub timestamp_ms: u64,
    pub kind: String,
    pub actor: String,
    pub payload: Value,
    pub previous_hash: String,
    pub hash: String,
}

/// Bounded, append-only, hash-chained event log.  When the bound is reached
/// it refuses new events instead of silently deleting the evidence chain.
pub struct AuditLog {
    events: Vec<AuditEvent>,
    limit: usize,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self::new(4096)
    }
}

impl AuditLog {
    pub fn new(limit: usize) -> Self {
        Self {
            events: Vec::new(),
            limit: limit.clamp(1, 100_000),
        }
    }

    pub fn append(
        &mut self,
        kind: &str,
        actor: &str,
        payload: Value,
    ) -> Result<AuditEvent, String> {
        if kind.trim().is_empty()
            || kind.len() > 128
            || actor.trim().is_empty()
            || actor.len() > 256
        {
            return Err("audit event kind and actor must be bounded and nonempty".into());
        }
        if self.events.len() >= self.limit {
            return Err("audit log is full; export and rotate it before continuing".into());
        }
        let previous_hash = self
            .events
            .last()
            .map(|event| event.hash.clone())
            .unwrap_or_else(|| "0".repeat(16));
        let mut event = AuditEvent {
            sequence: self.events.len() as u64 + 1,
            timestamp_ms: now_ms(),
            kind: kind.into(),
            actor: actor.into(),
            payload: redact_value(&payload, &[]),
            previous_hash,
            hash: String::new(),
        };
        event.hash = event_hash(&event);
        self.events.push(event.clone());
        Ok(event)
    }

    pub fn verify(&self) -> bool {
        let mut previous = "0".repeat(16);
        for (index, event) in self.events.iter().enumerate() {
            if event.sequence != index as u64 + 1 || event.previous_hash != previous {
                return false;
            }
            if event.hash != event_hash(event) {
                return false;
            }
            previous = event.hash.clone();
        }
        true
    }

    pub fn events(&self) -> &[AuditEvent] {
        &self.events
    }

    pub fn export(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.events).map_err(|e| e.to_string())
    }
}

/// Same-turn replay protection for non-idempotent tool calls.  The key is a
/// stable hash of tool name + canonical JSON arguments; cached values are
/// bounded and expire.  A caller must still authorize the call before asking
/// for a replay, so deduplication cannot bypass policy.
pub struct IdempotencyGuard {
    entries: HashMap<String, (u64, String)>,
    ttl: Duration,
}

impl IdempotencyGuard {
    pub fn new(ttl: Duration) -> Self {
        Self {
            entries: HashMap::new(),
            ttl,
        }
    }

    pub fn fingerprint(tool: &str, arguments: &Value) -> String {
        let material = serde_json::to_vec(&(tool, arguments)).unwrap_or_default();
        checksum(&material)
    }

    /// Return a cached result, or `None` when this is a new call.  Expired
    /// entries are removed rather than replayed after a workspace changed.
    pub fn replay(&mut self, tool: &str, arguments: &Value) -> Option<String> {
        let key = Self::fingerprint(tool, arguments);
        let now = now_ms();
        let ttl_ms = self.ttl.as_millis() as u64;
        let expired = self
            .entries
            .get(&key)
            .is_some_and(|(created, _)| now.saturating_sub(*created) > ttl_ms);
        if expired {
            self.entries.remove(&key);
            return None;
        }
        self.entries.get(&key).map(|(_, result)| result.clone())
    }

    pub fn remember(&mut self, tool: &str, arguments: &Value, result: String) {
        self.entries
            .insert(Self::fingerprint(tool, arguments), (now_ms(), result));
        if self.entries.len() > 256 {
            // Keep the guard bounded without allowing an unbounded model loop.
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (created, _))| *created)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePatch {
    pub path: String,
    pub old_text: String,
    pub new_text: String,
    /// True only for creation of a previously missing file.
    #[serde(default)]
    pub create: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchPreview {
    pub updated: BTreeMap<String, String>,
    pub changed: Vec<String>,
}

/// Exact, all-or-nothing multi-file patch planning.  No disk write occurs
/// during preview, and duplicate paths are rejected so order cannot change
/// the result.
pub struct PatchTransaction;

impl PatchTransaction {
    fn validate_path(path: &str) -> Result<(), String> {
        let candidate = Path::new(path);
        if path.is_empty()
            || path.len() > 4096
            || candidate.is_absolute()
            || !candidate
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(format!("unsafe patch path {path:?}"));
        }
        Ok(())
    }

    pub fn preview(
        files: &BTreeMap<String, String>,
        patches: &[FilePatch],
    ) -> Result<PatchPreview, String> {
        if patches.is_empty() || patches.len() > 256 {
            return Err("a patch transaction needs 1–256 file patches".into());
        }
        let mut updated = files.clone();
        let mut changed = Vec::new();
        let mut seen = BTreeSet::new();
        for patch in patches {
            Self::validate_path(&patch.path)?;
            if !seen.insert(patch.path.clone()) {
                return Err(format!("duplicate patch path {}", patch.path));
            }
            if patch.new_text.len() > 8 * 1024 * 1024 || patch.old_text.len() > 8 * 1024 * 1024 {
                return Err("patch content exceeds 8 MiB".into());
            }
            if patch.create {
                if updated.contains_key(&patch.path) || !patch.old_text.is_empty() {
                    return Err(format!("cannot create existing file {}", patch.path));
                }
                updated.insert(patch.path.clone(), patch.new_text.clone());
            } else {
                let current = updated
                    .get(&patch.path)
                    .ok_or_else(|| format!("cannot edit missing file {}", patch.path))?;
                if patch.old_text.is_empty() {
                    return Err(format!("edit for {} needs nonempty old_text", patch.path));
                }
                let count = current.matches(patch.old_text.as_str()).count();
                if count != 1 {
                    return Err(format!(
                        "old_text for {} matched {count} times; it must be unique",
                        patch.path
                    ));
                }
                let replacement =
                    current.replacen(patch.old_text.as_str(), patch.new_text.as_str(), 1);
                updated.insert(patch.path.clone(), replacement);
            }
            changed.push(patch.path.clone());
        }
        Ok(PatchPreview { updated, changed })
    }

    pub fn apply(
        files: &mut BTreeMap<String, String>,
        patches: &[FilePatch],
    ) -> Result<PatchPreview, String> {
        let preview = Self::preview(files, patches)?;
        *files = preview.updated.clone();
        Ok(preview)
    }

    /// Preview disk patches without writing.  Only UTF-8 text files are
    /// accepted; binary files fail explicitly instead of being corrupted.
    pub fn preview_disk(root: &Path, patches: &[FilePatch]) -> Result<PatchPreview, String> {
        let mut files = BTreeMap::new();
        for patch in patches {
            Self::validate_path(&patch.path)?;
            let path = crate::config::workspace_path(root, &patch.path)?;
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let text = String::from_utf8(bytes)
                        .map_err(|_| format!("{} is not UTF-8 text", patch.path))?;
                    files.insert(patch.path.clone(), text);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound && patch.create => {
                    files.insert(patch.path.clone(), String::new());
                }
                Err(error) => return Err(format!("cannot read {}: {error}", patch.path)),
            }
        }
        // A create patch must see a missing file, not an empty map entry.
        let mut existing = BTreeMap::new();
        for patch in patches {
            if patch.create {
                let path = crate::config::workspace_path(root, &patch.path)?;
                if path.exists() {
                    return Err(format!("cannot create existing file {}", patch.path));
                }
            } else if let Some(text) = files.remove(&patch.path) {
                existing.insert(patch.path.clone(), text);
            }
        }
        Self::preview(&existing, patches)
    }

    /// Apply a disk transaction with best-effort rollback of already written
    /// files if a later atomic write fails.  The preview is completed before
    /// the first write, so stale/ambiguous patches cannot partially apply.
    pub fn apply_disk(root: &Path, patches: &[FilePatch]) -> Result<PatchPreview, String> {
        let preview = Self::preview_disk(root, patches)?;
        let mut written: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
        for path in &preview.changed {
            let target = crate::config::workspace_path(root, path)?;
            let previous = std::fs::read(&target).ok();
            let content = preview
                .updated
                .get(path)
                .ok_or_else(|| format!("missing planned content for {path}"))?;
            if let Err(error) = super::write_atomic(&target, content.as_bytes()) {
                for (path, previous) in written.iter().rev() {
                    match previous {
                        Some(bytes) => {
                            let _ = super::write_atomic(path, bytes);
                        }
                        None => {
                            let _ = std::fs::remove_file(path);
                        }
                    }
                }
                return Err(format!(
                    "patch write failed for {path}: {error}; earlier writes rolled back"
                ));
            }
            written.push((target, previous));
        }
        Ok(preview)
    }
}

/// Failure containment with a cooldown.  A circuit opens only after a
/// configurable number of consecutive failures; success closes it.
pub struct CircuitBreaker {
    threshold: usize,
    consecutive: usize,
    cooldown: Duration,
    opened_until: Option<Instant>,
}

impl Default for CircuitBreaker {
    fn default() -> Self {
        Self::new(5, Duration::from_secs(30))
    }
}

impl CircuitBreaker {
    pub fn new(threshold: usize, cooldown: Duration) -> Self {
        Self {
            threshold: threshold.clamp(1, 100),
            consecutive: 0,
            cooldown,
            opened_until: None,
        }
    }

    pub fn check(&mut self) -> Result<(), String> {
        if let Some(until) = self.opened_until {
            if Instant::now() < until {
                return Err(
                    "agent circuit is open; wait for cooldown or inspect the failure evidence"
                        .into(),
                );
            }
            self.opened_until = None;
            self.consecutive = 0;
        }
        Ok(())
    }

    pub fn record_failure(&mut self) -> bool {
        self.consecutive = self.consecutive.saturating_add(1);
        if self.consecutive >= self.threshold {
            self.opened_until = Some(Instant::now() + self.cooldown);
            true
        } else {
            false
        }
    }

    pub fn record_success(&mut self) {
        self.consecutive = 0;
        self.opened_until = None;
    }

    pub fn is_open(&mut self) -> bool {
        self.check().is_err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_policy_fails_closed_and_intersection_narrows() {
        let root_buf =
            std::env::temp_dir().join(format!("termed-ai-capability-{}", std::process::id()));
        std::fs::create_dir_all(&root_buf).unwrap();
        let root = root_buf.as_path();
        let mut policy =
            CapabilityPolicy::with_rules(&["read_file", "write_file"], &["write_file"]);
        assert!(
            policy
                .authorize("read_file", Some(Path::new("a.rs")), root)
                .is_ok()
        );
        assert!(
            policy
                .authorize("write_file", Some(Path::new("a.rs")), root)
                .is_err()
        );
        assert!(policy.authorize("run_command", None, root).is_err());
        policy.read_only = true;
        assert!(
            policy
                .authorize("write_file", Some(Path::new("a.rs")), root)
                .is_err()
        );
        let parent = CapabilityPolicy::with_rules(&["read_file", "write_file"], &[]);
        let child = CapabilityPolicy::with_rules(&["read_file"], &[]);
        let narrowed = CapabilityPolicy::intersect(&parent, &child);
        assert!(narrowed.allowed_tools.contains("read_file"));
        assert!(!narrowed.allowed_tools.contains("write_file"));
    }

    #[test]
    fn audit_chain_detects_tampering_and_redacts_payloads() {
        let mut log = AuditLog::new(10);
        log.append("tool", "builtin", json!({"password":"hunter2", "ok":true}))
            .unwrap();
        log.append("tool", "builtin", json!({"ok":true})).unwrap();
        assert!(log.verify());
        assert!(!log.export().unwrap().contains("hunter2"));
        // Mutate through a reconstructed log to test the verifier without
        // exposing a mutable events API to production callers.
        let mut events: Vec<AuditEvent> = serde_json::from_str(&log.export().unwrap()).unwrap();
        events[0].payload = json!({"changed":true});
        let mut copy = AuditLog::new(10);
        copy.events = events;
        assert!(!copy.verify());
    }

    #[test]
    fn idempotency_replays_only_matching_arguments() {
        let mut guard = IdempotencyGuard::new(Duration::from_secs(60));
        let args = json!({"path":"a.rs", "content":"x"});
        assert_eq!(guard.replay("write_file", &args), None);
        guard.remember("write_file", &args, "written".into());
        assert_eq!(
            guard.replay("write_file", &args).as_deref(),
            Some("written")
        );
        assert_eq!(guard.replay("write_file", &json!({"path":"b.rs"})), None);
        guard.clear();
        assert_eq!(guard.len(), 0);
    }

    #[test]
    fn patch_preview_is_atomic_and_disk_rollback_is_safe() {
        let mut files = BTreeMap::from([("a.rs".into(), "one".into())]);
        let patches = vec![
            FilePatch {
                path: "a.rs".into(),
                old_text: "one".into(),
                new_text: "two".into(),
                create: false,
            },
            FilePatch {
                path: "b.rs".into(),
                old_text: "missing".into(),
                new_text: "new".into(),
                create: false,
            },
        ];
        assert!(PatchTransaction::apply(&mut files, &patches).is_err());
        assert_eq!(files.get("a.rs").map(String::as_str), Some("one"));
        let root = std::env::temp_dir().join(format!("termed-ai-patch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rs"), "one").unwrap();
        let preview = PatchTransaction::preview_disk(
            &root,
            &[FilePatch {
                path: "a.rs".into(),
                old_text: "one".into(),
                new_text: "two".into(),
                create: false,
            }],
        )
        .unwrap();
        assert_eq!(preview.updated.get("a.rs").map(String::as_str), Some("two"));
        assert_eq!(std::fs::read_to_string(root.join("a.rs")).unwrap(), "one");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn circuit_breaker_opens_and_recovers_after_cooldown() {
        let mut breaker = CircuitBreaker::new(2, Duration::from_secs(60));
        assert!(!breaker.record_failure());
        assert!(breaker.record_failure());
        assert!(breaker.is_open());
        breaker.record_success();
        assert!(!breaker.is_open());
    }
}
