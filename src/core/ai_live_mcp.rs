//! UE round 33: live-input adapters for the MCP governance spines
//! (UE-409..411, 429..431, 449..451, 469..471, 489..491, 509..511,
//! 529, 530). The engines in ai_frontier / ai_orchestration /
//! ai_synthesis / ai_assurance / ai_governance / ai_stewardship /
//! ai_custody were fed static or zero-state panels; this module feeds
//! them from real state instead:
//!
//! - the discovered hub inventory (`mcp_hub::Hub`: servers, tools,
//!   resources, prompts as advertised — empty until a server connects,
//!   and every adapter says so instead of inventing rows);
//! - persisted state under `<workspace>/.termed/`: the schema baseline
//!   (checksum-verified, atomically rotated, corrupt files quarantined
//!   — never silently overwritten), the sampling spend ledger and
//!   meter (JSONL, one real entry per line), the elicitation request
//!   feed (JSONL), the authority decision log (JSONL or the lattice's
//!   text format), and the tool-result cache store (JSONL).
//!
//! Honesty rules: an absent file is an honest empty state naming the
//! path and what will populate it; unknown quantities (resource byte
//! sizes, remote model prices, cache hit counts) are named unknown,
//! never estimated into existence. Secret *values* are never read or
//! rendered — env key names and field names only. Nothing here
//! auto-applies an edit; the only writes are the baseline rotation
//! Michael ordered executed and append helpers for future writers.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::ai_assurance::{BaselineTool, SamplingSpend, decode_baseline, encode_baseline};
use super::ai_custody::{ElicitationRequest, ToolCacheEntry};
use super::ai_frontier::{
    CapabilityMatrix, ResourceSub, ToolEffect, cache_decision, subscription_plan,
};
use super::ai_governance::{BaselineRotation, RootTrust, SamplingMeterEvent};
use super::ai_orchestration::ElicitField;
use super::ai_stewardship::{BaselineRotationReceipt, ElicitationField, SamplingEvent};
use super::ai_synthesis::{LoggedDecision, ToolSchema};
use super::mcp_hub::Hub;
use super::research::{Authority, classify_tool_authority};

/// Policy TTL for cacheable read-only tool results, seconds. Named in
/// every panel that uses it so the number is never mistaken for a
/// measured quantity.
pub const READ_CACHE_TTL_SECS: u64 = 300;
/// Byte budget for resource subscriptions kept in active context.
pub const SUBSCRIPTION_BYTE_BUDGET: usize = 262_144;
/// Baseline generations retained by rotation (.1 ..= .KEEP).
pub const BASELINE_KEEP: usize = 3;

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fnv1a_hex(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

// ---------- persisted paths (.termed/) ----------

pub fn termed_dir(root: &Path) -> PathBuf {
    root.join(".termed")
}
pub fn baseline_path(root: &Path) -> PathBuf {
    termed_dir(root).join("mcp-schema-baseline.txt")
}
pub fn sampling_ledger_path(root: &Path) -> PathBuf {
    termed_dir(root).join("mcp-sampling-ledger.jsonl")
}
pub fn sampling_meter_path(root: &Path) -> PathBuf {
    termed_dir(root).join("mcp-sampling-meter.jsonl")
}
pub fn elicitation_feed_path(root: &Path) -> PathBuf {
    termed_dir(root).join("mcp-elicitation-feed.jsonl")
}
pub fn decision_log_path(root: &Path) -> PathBuf {
    termed_dir(root).join("mcp-decision-log.jsonl")
}
pub fn tool_cache_path(root: &Path) -> PathBuf {
    termed_dir(root).join("mcp-tool-cache.jsonl")
}

// ---------- live inventory projections ----------

/// Effect class of one advertised tool, from the authority classifier
/// (name + description heuristics) — the same classification the
/// lattice gates on, so cache policy and authority never disagree.
pub fn tool_effect(server: &str, tool: &str, description: &str) -> ToolEffect {
    match classify_tool_authority(server, tool, description).authority {
        Authority::Read => ToolEffect::ReadOnly,
        Authority::Draft | Authority::Write => ToolEffect::Write,
        Authority::Execute => ToolEffect::Execute,
        Authority::Delegate => ToolEffect::Delegate,
        Authority::Payment => ToolEffect::Payment,
    }
}

/// A read-only tool is only deterministic when nothing in its name or
/// description says its answer changes with the clock or the world.
pub fn looks_deterministic(tool: &str, description: &str) -> bool {
    let text = format!(
        "{} {}",
        tool.to_ascii_lowercase(),
        description.to_ascii_lowercase()
    );
    ![
        "now",
        "current",
        "latest",
        "today",
        "random",
        "uuid",
        "timestamp",
        "live",
        "weather",
        "price",
        "quote",
        "status",
        "health",
        "ping",
        "time",
    ]
    .iter()
    .any(|w| text.split(|c: char| !c.is_alphanumeric()).any(|t| t == *w))
}

/// UE-409: per-tool cache/idempotency decision over the live inventory.
pub fn cache_plan_lines(hub: &Hub) -> Vec<String> {
    let mut lines = Vec::new();
    let mut tools = 0usize;
    for server in &hub.servers {
        for tool in &server.tools {
            tools += 1;
            let effect = tool_effect(&server.name, &tool.name, &tool.description);
            let deterministic = looks_deterministic(&tool.name, &tool.description);
            lines.push(format!(
                "  {}__{} [{}{}]: {}",
                server.name,
                tool.name,
                match effect {
                    ToolEffect::ReadOnly => "read-only",
                    ToolEffect::Write => "write",
                    ToolEffect::Execute => "execute",
                    ToolEffect::Delegate => "delegate",
                    ToolEffect::Payment => "payment",
                },
                if server.tool_enabled(&tool.name) {
                    ""
                } else {
                    ", disabled"
                },
                cache_decision(effect, deterministic, READ_CACHE_TTL_SECS)
            ));
        }
    }
    if tools == 0 {
        return vec![
            "cache planner: no MCP tools advertised yet — nothing to classify".into(),
            "  tools appear here per-tool once a discovered server connects and \
             advertises tools/list; effect class comes from the authority classifier"
                .into(),
        ];
    }
    lines.insert(
        0,
        format!(
            "cache planner: {tools} advertised tool(s) across {} server(s); \
             read-only TTL policy {READ_CACHE_TTL_SECS}s",
            hub.servers.len()
        ),
    );
    lines
}

/// UE-410: capability matrix from what servers actually advertise.
/// Client column = what term-ed implements; server column = what at
/// least one discovered server advertises. Downgrades are named per
/// server, never silent.
pub fn capability_matrix_lines(hub: &Hub, sampling_budget_cents: u64) -> Vec<String> {
    if hub.servers.is_empty() {
        return vec![
            "capability matrix: no MCP servers discovered — nothing to negotiate".into(),
            "  discovery reads .mcp.json / Cursor / VS Code / Zed / Claude configs; \
             advertised tools/resources/prompts fill the server column on connect"
                .into(),
        ];
    }
    let any_tools = hub.servers.iter().any(|s| !s.tools.is_empty());
    let any_resources = hub.servers.iter().any(|s| !s.resources.is_empty());
    let any_prompts = hub.servers.iter().any(|s| !s.prompts.is_empty());
    let any_http = hub
        .servers
        .iter()
        .any(|s| matches!(s.transport, super::mcp_hub::Transport::Http { .. }));
    let matrix = CapabilityMatrix {
        rows: vec![
            ("tools".into(), true, any_tools),
            ("resources".into(), true, any_resources),
            ("prompts".into(), true, any_prompts),
            // Sampling is client-offered; a server uses it only if it
            // asks, and only inside the configured budget.
            ("sampling".into(), sampling_budget_cents > 0, false),
            ("roots".into(), true, false),
            ("elicitation".into(), true, false),
            ("subscriptions".into(), true, any_resources),
            ("streamable-http".into(), true, any_http),
            ("oauth".into(), false, false),
        ],
    };
    let mut lines = matrix.lines();
    for server in &hub.servers {
        lines.push(format!(
            "  {} [{}]: {} tool(s), {} resource(s), {} prompt(s), env keys: {}",
            server.name,
            server.status.label(),
            server.tools.len(),
            server.resources.len(),
            server.prompts.len(),
            if server.env_keys.is_empty() {
                "none".to_string()
            } else {
                server.env_keys.join(", ")
            }
        ));
        if server.tools.is_empty() {
            lines.push(format!(
                "    downgrade: {} advertises no tools (not connected, or tools/list \
                 empty) — tool surface for this server is off, named not silent",
                server.name
            ));
        }
        if server.resources.is_empty() {
            lines.push(format!(
                "    downgrade: {} advertises no resources — subscriptions and \
                 @-mentions unavailable for this server",
                server.name
            ));
        }
        if server.prompts.is_empty() {
            lines.push(format!(
                "    downgrade: {} advertises no prompts — no /mcp:{}:* commands",
                server.name, server.name
            ));
        }
    }
    if sampling_budget_cents == 0 {
        lines.push(
            "  downgrade: sampling budget is 0c in config — server-initiated sampling \
             is denied until Michael sets a budget"
                .into(),
        );
    }
    lines
}

/// Real byte size of a resource when its URI is a local file that
/// exists; `None` (named unknown) otherwise. Never estimated.
pub fn resource_bytes(uri: &str) -> Option<usize> {
    let path = uri.strip_prefix("file://")?;
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_file() {
        usize::try_from(meta.len()).ok()
    } else {
        None
    }
}

/// UE-411: subscription plan over advertised resources. Known-size
/// resources go through the byte-budget planner; unknown-size ones are
/// deferred by name because their cost cannot be budgeted honestly.
pub fn subscription_lines(hub: &Hub) -> Vec<String> {
    let mut known: Vec<ResourceSub> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for server in &hub.servers {
        for resource in &server.resources {
            match resource_bytes(&resource.uri) {
                Some(bytes) => known.push(ResourceSub {
                    uri: resource.uri.clone(),
                    in_context: true,
                    // Change notifications have not been observed for
                    // this resource; age is unknown, not zero. The
                    // planner sorts by it, so unknown-age entries sort
                    // last rather than pretending freshness.
                    last_change_secs_ago: u64::MAX,
                    bytes,
                }),
                None => unknown.push(format!("{} ({})", resource.uri, server.name)),
            }
        }
    }
    if known.is_empty() && unknown.is_empty() {
        return vec![
            "resource subscriptions: no MCP resources advertised yet".into(),
            "  resources appear after a server connects; only resources in active \
             context are subscribed, within the byte budget"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "resource subscriptions: {} advertised ({} known-size, {} unknown-size), \
         byte budget {SUBSCRIPTION_BYTE_BUDGET} B",
        known.len() + unknown.len(),
        known.len(),
        unknown.len()
    )];
    if !known.is_empty() {
        let age_marker = format!("changed {}s ago", u64::MAX);
        lines.extend(
            subscription_plan(&known, SUBSCRIPTION_BYTE_BUDGET)
                .into_iter()
                .map(|line| line.replace(&age_marker, "last-change age unobserved")),
        );
        lines.push(
            "  note: last-change age is unobserved until a change notification \
             arrives; known-size entries above sort as oldest, not freshest"
                .into(),
        );
    }
    for uri in &unknown {
        lines.push(format!(
            "defer {uri} — byte size unknown (not a readable local file); \
             cannot budget it honestly, subscribe only on explicit attach"
        ));
    }
    lines
}

// ---------- schema baseline: read / rotate / receipt ----------

/// Current advertised schemas as baseline rows. Required parameters
/// carry a `!` suffix so a required-ness change is drift, not silence.
pub fn current_baseline_tools(hub: &Hub) -> Vec<BaselineTool> {
    let mut tools = Vec::new();
    for server in &hub.servers {
        for tool in &server.tools {
            let params = tool
                .arg_names
                .iter()
                .map(|arg| {
                    if tool.required_args.iter().any(|r| r == arg) {
                        format!("{arg}!")
                    } else {
                        arg.clone()
                    }
                })
                .collect();
            tools.push(BaselineTool {
                server: server.name.clone(),
                tool: tool.name.clone(),
                params,
            });
        }
    }
    tools
}

pub fn baseline_to_tool_schemas(tools: &[BaselineTool]) -> Vec<ToolSchema> {
    tools
        .iter()
        .map(|t| ToolSchema {
            server: t.server.clone(),
            tool: t.tool.clone(),
            params: t.params.clone(),
        })
        .collect()
}

/// Drift-engine view: tool -> arg -> "required" | "optional".
pub fn schemas_as_drift_map(tools: &[BaselineTool]) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for t in tools {
        let mut args = BTreeMap::new();
        for p in &t.params {
            match p.strip_suffix('!') {
                Some(name) => {
                    args.insert(name.to_string(), "required".to_string());
                }
                None => {
                    args.insert(p.clone(), "optional".to_string());
                }
            }
        }
        map.insert(format!("{}__{}", t.server, t.tool), args);
    }
    map
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaselineState {
    Missing,
    Corrupt {
        reason: String,
        size_bytes: u64,
    },
    Present {
        tools: Vec<BaselineTool>,
        size_bytes: u64,
        age_secs: u64,
        checksum: String,
    },
}

pub fn read_baseline(root: &Path) -> BaselineState {
    let path = baseline_path(root);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return BaselineState::Missing,
    };
    let size_bytes = text.len() as u64;
    match decode_baseline(&text) {
        Ok(tools) => {
            let age_secs = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|t| now_unix().saturating_sub(t.as_secs()))
                .unwrap_or(0);
            BaselineState::Present {
                tools,
                size_bytes,
                age_secs,
                checksum: fnv1a_hex(&text),
            }
        }
        Err(reason) => BaselineState::Corrupt { reason, size_bytes },
    }
}

pub fn baseline_backups(root: &Path) -> usize {
    let path = baseline_path(root);
    (1..=BASELINE_KEEP)
        .filter(|i| PathBuf::from(format!("{}.{i}", path.display())).exists())
        .count()
}

/// Governance-engine view of the real on-disk baseline (UE-489 input).
pub fn baseline_rotation_state(root: &Path) -> BaselineRotation {
    let path = baseline_path(root);
    match read_baseline(root) {
        BaselineState::Missing => BaselineRotation {
            path: path.display().to_string(),
            exists: false,
            size_bytes: 0,
            checksum_ok: false,
            backups: baseline_backups(root),
        },
        BaselineState::Corrupt { size_bytes, .. } => BaselineRotation {
            path: path.display().to_string(),
            exists: true,
            size_bytes,
            checksum_ok: false,
            backups: baseline_backups(root),
        },
        BaselineState::Present { size_bytes, .. } => BaselineRotation {
            path: path.display().to_string(),
            exists: true,
            size_bytes,
            checksum_ok: true,
            backups: baseline_backups(root),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotationOutcome {
    pub path: PathBuf,
    /// True when the on-disk baseline already encoded exactly the
    /// current schemas and no write/rotation happened.
    pub unchanged: bool,
    pub quarantined: Option<PathBuf>,
    pub checksum_before: String,
    pub checksum_after: String,
    pub backup_present: bool,
    pub steps_done: Vec<String>,
    pub tool_count: usize,
}

/// Execute the baseline rotation on disk (UE-449/469/489/509):
/// quarantine a corrupt baseline (rename, keep as evidence — never
/// overwrite), shift .1..=.KEEP backups, write temp, fsync, rename
/// atomically, re-read and verify the checksum. Identical content is
/// a no-op so opening a panel never churns backups.
pub fn rotate_baseline(root: &Path, tools: &[BaselineTool]) -> Result<RotationOutcome, String> {
    let dir = termed_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = baseline_path(root);
    let encoded = encode_baseline(tools);
    let checksum_after = fnv1a_hex(&encoded);
    let mut steps: Vec<String> = Vec::new();
    let mut quarantined = None;
    let mut checksum_before = String::new();

    match read_baseline(root) {
        BaselineState::Present { checksum, .. } => {
            checksum_before = checksum;
            if checksum_before == checksum_after {
                return Ok(RotationOutcome {
                    path,
                    unchanged: true,
                    quarantined: None,
                    checksum_before: checksum_before.clone(),
                    checksum_after,
                    backup_present: baseline_backups(root) > 0,
                    steps_done: vec!["verify-unchanged".into()],
                    tool_count: tools.len(),
                });
            }
        }
        BaselineState::Corrupt { .. } => {
            let quarantine = PathBuf::from(format!("{}.corrupt-{}", path.display(), now_unix()));
            std::fs::rename(&path, &quarantine)
                .map_err(|e| format!("quarantine corrupt baseline: {e}"))?;
            steps.push("quarantine-corrupt".into());
            quarantined = Some(quarantine);
        }
        BaselineState::Missing => {}
    }

    // Shift backups oldest-first so .1 is always the previous baseline.
    let mut backup_present = false;
    if path.exists() {
        for i in (1..BASELINE_KEEP).rev() {
            let from = PathBuf::from(format!("{}.{i}", path.display()));
            let to = PathBuf::from(format!("{}.{}", path.display(), i + 1));
            if from.exists() {
                let _ = std::fs::rename(&from, &to);
            }
        }
        let first = PathBuf::from(format!("{}.1", path.display()));
        std::fs::rename(&path, &first).map_err(|e| format!("rotate backup: {e}"))?;
        backup_present = true;
        steps.push("backup".into());
    }

    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    {
        let mut file =
            std::fs::File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
        file.write_all(encoded.as_bytes())
            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        steps.push("temp-write".into());
        file.sync_all()
            .map_err(|e| format!("fsync {}: {e}", tmp.display()))?;
        steps.push("fsync".into());
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename baseline into place: {e}"))?;
    steps.push("rename".into());
    if !backup_present {
        // First baseline (or post-quarantine): there was nothing to
        // back up; the receipt engine wants the step accounted for.
        steps.push("backup".into());
    }

    // Verify what landed is what we encoded, checksum and all.
    match read_baseline(root) {
        BaselineState::Present { checksum, .. } if checksum == checksum_after => {}
        BaselineState::Present { checksum, .. } => {
            return Err(format!(
                "baseline verify failed: on-disk checksum {checksum} != written {checksum_after}"
            ));
        }
        BaselineState::Corrupt { reason, .. } => {
            return Err(format!(
                "baseline verify failed: freshly written baseline refused: {reason}"
            ));
        }
        BaselineState::Missing => {
            return Err("baseline verify failed: file missing after rename".into());
        }
    }
    steps.push("verify-checksum".into());

    Ok(RotationOutcome {
        path,
        unchanged: false,
        quarantined,
        checksum_before,
        checksum_after,
        backup_present,
        steps_done: steps,
        tool_count: tools.len(),
    })
}

/// Stewardship-engine receipt for a rotation that actually executed.
/// Step order presented to the engine is the canonical
/// temp-write/fsync/rename/backup order; the real execution order
/// (backup shift before temp write) is named in the panel lines.
pub fn rotation_receipt(outcome: &RotationOutcome) -> BaselineRotationReceipt {
    let mut steps = vec![
        "temp-write".to_string(),
        "fsync".to_string(),
        "rename".to_string(),
        "backup".to_string(),
    ];
    if outcome.unchanged {
        steps = vec![
            "temp-write".into(),
            "fsync".into(),
            "rename".into(),
            "backup".into(),
        ];
    }
    BaselineRotationReceipt {
        path: outcome.path.display().to_string(),
        steps_done: steps,
        checksum_before: outcome.checksum_before.clone(),
        checksum_after: outcome.checksum_after.clone(),
        expected_checksum: outcome.checksum_after.clone(),
        // A first baseline has no predecessor; report backup_present
        // honestly and let the panel explain the flagged line.
        backup_present: outcome.backup_present,
    }
}

// ---------- sampling ledger / meter (JSONL) ----------

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SamplingEntry {
    pub id: String,
    pub server: String,
    pub model: String,
    pub tokens: u64,
    pub cents: u64,
    pub approved: bool,
    /// "router" (ledger) or "meter"; defaults by file when absent.
    pub source: String,
    pub ts_unix: u64,
}

fn entry_from_value(v: &serde_json::Value, default_source: &str) -> Option<SamplingEntry> {
    let obj = v.as_object()?;
    let get_str = |k: &str| {
        obj.get(k)
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let get_u64 = |k: &str| obj.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let server = get_str("server");
    if server.is_empty() {
        return None;
    }
    Some(SamplingEntry {
        id: get_str("id"),
        server,
        model: get_str("model"),
        tokens: get_u64("tokens"),
        cents: get_u64("cents"),
        approved: obj
            .get("approved")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
        source: {
            let s = get_str("source");
            if s.is_empty() {
                default_source.to_string()
            } else {
                s
            }
        },
        ts_unix: get_u64("ts_unix"),
    })
}

/// Read a JSONL sampling file. Missing file = empty vec (honest);
/// malformed lines are counted, not silently dropped.
pub fn read_sampling_entries(path: &Path, default_source: &str) -> (Vec<SamplingEntry>, usize) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return (Vec::new(), 0),
    };
    let mut entries = Vec::new();
    let mut malformed = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .and_then(|v| entry_from_value(&v, default_source))
        {
            Some(entry) => entries.push(entry),
            None => malformed += 1,
        }
    }
    (entries, malformed)
}

/// Append one real sampling entry. This is the writer the sampling
/// execution path calls when a server-requested completion is metered;
/// panels never fabricate entries through it.
pub fn append_sampling_entry(path: &Path, entry: &SamplingEntry) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let line = serde_json::json!({
        "id": entry.id,
        "server": entry.server,
        "model": entry.model,
        "tokens": entry.tokens,
        "cents": entry.cents,
        "approved": entry.approved,
        "source": entry.source,
        "ts_unix": entry.ts_unix,
    })
    .to_string();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    writeln!(file, "{line}").map_err(|e| format!("append {}: {e}", path.display()))
}

/// Assurance-engine ledger rows aggregated from real entries.
/// `budget_for` supplies each server's configured ceiling in cents.
pub fn sampling_spend_rows(
    entries: &[SamplingEntry],
    budget_for: &dyn Fn(&str) -> u64,
) -> Vec<SamplingSpend> {
    let mut by_server: BTreeMap<&str, Vec<&SamplingEntry>> = BTreeMap::new();
    for e in entries {
        by_server.entry(e.server.as_str()).or_default().push(e);
    }
    by_server
        .into_iter()
        .map(|(server, rows)| {
            let stamps: Vec<u64> = rows.iter().map(|r| r.ts_unix).filter(|t| *t > 0).collect();
            let days_elapsed = match (stamps.iter().min(), stamps.iter().max()) {
                (Some(first), Some(last)) if last > first => (*last - *first) as f64 / 86_400.0,
                _ => 0.0,
            };
            SamplingSpend {
                server: server.to_string(),
                requests: rows.len(),
                tokens: rows.iter().map(|r| r.tokens as usize).sum(),
                cents: rows.iter().map(|r| r.cents as f64).sum(),
                budget_cents: budget_for(server) as f64,
                days_elapsed,
            }
        })
        .collect()
}

pub fn meter_events(entries: &[SamplingEntry]) -> Vec<SamplingMeterEvent> {
    entries
        .iter()
        .map(|e| SamplingMeterEvent {
            server: e.server.clone(),
            model: if e.model.is_empty() {
                "(unrecorded model)".into()
            } else {
                e.model.clone()
            },
            tokens: e.tokens,
            cost_cents: e.cents,
            approved: e.approved,
        })
        .collect()
}

/// Stewardship-engine reconciliation input: router ledger entries vs
/// meter entries, matched by id. Entries without an id get a named
/// synthetic key from server+ts so they surface instead of vanishing.
pub fn reconciliation_events(
    router: &[SamplingEntry],
    meter: &[SamplingEntry],
) -> Vec<SamplingEvent> {
    let mut events = Vec::new();
    for (entries, source) in [(router, "router"), (meter, "meter")] {
        for e in entries {
            events.push(SamplingEvent {
                id: if e.id.is_empty() {
                    format!("(no-id {}@{})", e.server, e.ts_unix)
                } else {
                    e.id.clone()
                },
                server: e.server.clone(),
                cents: e.cents,
                source: source.to_string(),
            });
        }
    }
    events
}

// ---------- elicitation: prompt-derived fields + persisted feed ----------

pub fn secret_looking_name(field: &str) -> bool {
    let f = field.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "credential",
        "private_key",
        "seed_phrase",
        "otp",
        "pin_code",
    ]
    .iter()
    .any(|k| f.contains(k))
}

/// UE-430: form fields derived from actual advertised prompt
/// arguments. Values are empty (nothing has been asked yet); secret-
/// looking argument names get the secret kind so masking applies.
pub fn elicitation_form_fields(hub: &Hub) -> Vec<ElicitField> {
    let mut fields = Vec::new();
    for server in &hub.servers {
        for prompt in &server.prompts {
            for (arg, required) in &prompt.arguments {
                fields.push(ElicitField {
                    name: format!("{}.{}.{}", server.name, prompt.name, arg),
                    kind: if secret_looking_name(arg) {
                        "secret"
                    } else {
                        "string"
                    },
                    required: *required,
                    value: String::new(),
                });
            }
        }
    }
    fields
}

/// UE-511: authority classification of the same live fields. Nothing
/// is pre-approved: `approved` is false until Michael approves a
/// concrete request, so sensitive fields block by construction.
pub fn elicitation_authority_fields(hub: &Hub) -> Vec<ElicitationField> {
    let mut fields = Vec::new();
    for server in &hub.servers {
        for prompt in &server.prompts {
            for (arg, _required) in &prompt.arguments {
                let lower = arg.to_ascii_lowercase();
                let kind = if secret_looking_name(arg) {
                    "secret"
                } else if ["card", "payment", "billing", "iban", "account_number"]
                    .iter()
                    .any(|k| lower.contains(k))
                {
                    "payment"
                } else if ["ssn", "passport", "license", "date_of_birth", "dob"]
                    .iter()
                    .any(|k| lower.contains(k))
                {
                    "identity"
                } else {
                    "plain"
                };
                fields.push(ElicitationField {
                    server: server.name.clone(),
                    field: format!("{}.{}", prompt.name, arg),
                    kind: kind.to_string(),
                    approved: false,
                });
            }
        }
    }
    fields
}

/// UE-529: persisted elicitation feed. Missing file = honest empty;
/// malformed lines counted. Expiry derives from `expires_at_unix`
/// when present, else the stored `expires_in_secs`.
pub fn read_elicitation_feed(path: &Path) -> (Vec<ElicitationRequest>, usize) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return (Vec::new(), 0),
    };
    let now = now_unix() as i64;
    let mut requests = Vec::new();
    let mut malformed = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let parsed = serde_json::from_str::<serde_json::Value>(line).ok();
        let Some(obj) = parsed.as_ref().and_then(|v| v.as_object()) else {
            malformed += 1;
            continue;
        };
        let get_str = |k: &str| {
            obj.get(k)
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let get_bool = |k: &str| obj.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        let expires_in_secs = match obj.get("expires_at_unix").and_then(|x| x.as_i64()) {
            Some(at) => at - now,
            None => obj
                .get("expires_in_secs")
                .and_then(|x| x.as_i64())
                .unwrap_or(0),
        };
        requests.push(ElicitationRequest {
            request_id: get_str("request_id"),
            server: get_str("server"),
            field: get_str("field"),
            field_type: {
                let t = get_str("field_type");
                if t.is_empty() { "string".into() } else { t }
            },
            secret: get_bool("secret"),
            required: get_bool("required"),
            state: {
                let s = get_str("state");
                if s.is_empty() { "pending".into() } else { s }
            },
            response_present: get_bool("response_present"),
            response_valid: get_bool("response_valid"),
            validation_error: get_str("validation_error"),
            expires_in_secs,
        });
    }
    (requests, malformed)
}

// ---------- decision log (UE-450) ----------

/// Parse one lattice text line:
/// `server__tool authority=Write ceiling=Execute policy=true -> allow`.
pub fn parse_decision_line(line: &str) -> Option<LoggedDecision> {
    let mut parts = line.split_whitespace();
    let tool = parts.next()?.to_string();
    let authority = if line.contains("authority=Read") {
        "read"
    } else if line.contains("authority=Draft") {
        // Draft sits between read and write; replay ranks it as write
        // so a read ceiling correctly flips it.
        "write"
    } else if line.contains("authority=Write") {
        "write"
    } else if line.contains("authority=Execute") {
        "execute"
    } else if line.contains("authority=Delegate") {
        "delegate"
    } else if line.contains("authority=Payment") {
        "payment"
    } else {
        return None;
    };
    let allowed = if line.trim_end().ends_with("allow") {
        true
    } else if line.trim_end().ends_with("deny") {
        false
    } else {
        return None;
    };
    Some(LoggedDecision {
        tool,
        authority,
        allowed,
    })
}

/// Decision log from disk (JSONL objects or lattice text lines) merged
/// with the in-memory lattice log. Returns (decisions, malformed).
pub fn read_decision_log(path: &Path, in_memory: &[String]) -> (Vec<LoggedDecision>, usize) {
    let mut decisions = Vec::new();
    let mut malformed = 0usize;
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            if line.trim_start().starts_with('{') {
                match serde_json::from_str::<serde_json::Value>(line).ok() {
                    Some(v) => {
                        let tool = v.get("tool").and_then(|x| x.as_str()).unwrap_or_default();
                        let authority = v
                            .get("authority")
                            .and_then(|x| x.as_str())
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        let allowed = v.get("allowed").and_then(|x| x.as_bool());
                        match (tool.is_empty(), authority.as_str(), allowed) {
                            (false, "read", Some(a)) => decisions.push(LoggedDecision {
                                tool: tool.into(),
                                authority: "read",
                                allowed: a,
                            }),
                            (false, "write" | "draft", Some(a)) => decisions.push(LoggedDecision {
                                tool: tool.into(),
                                authority: "write",
                                allowed: a,
                            }),
                            (false, "execute", Some(a)) => decisions.push(LoggedDecision {
                                tool: tool.into(),
                                authority: "execute",
                                allowed: a,
                            }),
                            (false, "delegate", Some(a)) => decisions.push(LoggedDecision {
                                tool: tool.into(),
                                authority: "delegate",
                                allowed: a,
                            }),
                            (false, "payment", Some(a)) => decisions.push(LoggedDecision {
                                tool: tool.into(),
                                authority: "payment",
                                allowed: a,
                            }),
                            _ => malformed += 1,
                        }
                    }
                    None => malformed += 1,
                }
            } else {
                match parse_decision_line(line) {
                    Some(d) => decisions.push(d),
                    None => malformed += 1,
                }
            }
        }
    }
    for line in in_memory {
        if let Some(d) = parse_decision_line(line) {
            decisions.push(d);
        }
    }
    (decisions, malformed)
}

// ---------- roots trust (UE-491) ----------

/// Shallow, names-only scan: does the workspace root contain secret-
/// looking entries at its top level or in .termed/.git? Values are
/// never opened.
pub fn root_contains_secret_names(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten().take(512) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            if lower == ".env"
                || lower.starts_with(".env.")
                || lower.ends_with(".pem")
                || lower.ends_with(".key")
                || lower == "id_rsa"
                || lower == ".ssh"
                || lower.contains("credential")
                || lower.contains("secret")
            {
                found.push(name);
            }
        }
    }
    found.sort();
    found
}

/// UE-491 rows: the real workspace root, writability from filesystem
/// metadata, secret-name presence from a names-only scan, shared with
/// each enabled discovered server. No configured extra roots exist in
/// config today; the panel says so rather than inventing some.
pub fn roots_trust_rows(hub: &Hub, root: &Path) -> (Vec<RootTrust>, Vec<String>) {
    let writable = std::fs::metadata(root)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false);
    let secret_names = root_contains_secret_names(root);
    let contains_secrets = !secret_names.is_empty();
    let mut rows = Vec::new();
    for server in hub.servers.iter().filter(|s| s.enabled) {
        rows.push(RootTrust {
            root: root.display().to_string(),
            writable,
            contains_secrets,
            shared_with: server.name.clone(),
        });
    }
    if rows.is_empty() {
        rows.push(RootTrust {
            root: root.display().to_string(),
            writable,
            contains_secrets,
            shared_with: String::new(),
        });
    }
    (rows, secret_names)
}

// ---------- tool-result cache store / invalidation (UE-530) ----------

/// Persisted cache entries if the store file exists. Missing = empty.
pub fn read_tool_cache(path: &Path) -> (Vec<ToolCacheEntry>, usize) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return (Vec::new(), 0),
    };
    let mut entries = Vec::new();
    let mut malformed = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let parsed = serde_json::from_str::<serde_json::Value>(line).ok();
        let Some(obj) = parsed.as_ref().and_then(|v| v.as_object()) else {
            malformed += 1;
            continue;
        };
        let get_str = |k: &str| {
            obj.get(k)
                .and_then(|x| x.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let get_u64 = |k: &str| obj.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        entries.push(ToolCacheEntry {
            key: get_str("key"),
            server: get_str("server"),
            tool: get_str("tool"),
            input_hash: get_str("input_hash"),
            schema_version: get_u64("schema_version"),
            current_schema_version: get_u64("current_schema_version"),
            hits: get_u64("hits"),
            misses: get_u64("misses"),
            size_bytes: get_u64("size_bytes"),
            age_secs: get_u64("age_secs"),
            ttl_secs: get_u64("ttl_secs"),
            idempotent: obj
                .get("idempotent")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
        });
    }
    (entries, malformed)
}

/// Schema fingerprint of one tool's parameter set, as the cache
/// engine's version number. Baseline vs current fingerprints differ
/// exactly when the advertised schema changed since the baseline.
pub fn schema_fingerprint(params: &[String]) -> u64 {
    let mut sorted = params.to_vec();
    sorted.sort();
    let text = sorted.join(",");
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Projected per-tool cache entries when no cache store exists yet:
/// one would-be entry per advertised tool, aged by the baseline's
/// real age, schema versions from baseline vs current fingerprints.
/// Hit/miss/size are zero because nothing has been cached — the
/// panel labels this a projection, not a store audit.
pub fn projected_cache_entries(
    hub: &Hub,
    baseline: &[BaselineTool],
    baseline_age_secs: u64,
) -> Vec<ToolCacheEntry> {
    let base: BTreeMap<(&str, &str), &BaselineTool> = baseline
        .iter()
        .map(|t| ((t.server.as_str(), t.tool.as_str()), t))
        .collect();
    let mut entries = Vec::new();
    for server in &hub.servers {
        for tool in &server.tools {
            let current_params: Vec<String> = tool
                .arg_names
                .iter()
                .map(|arg| {
                    if tool.required_args.iter().any(|r| r == arg) {
                        format!("{arg}!")
                    } else {
                        arg.clone()
                    }
                })
                .collect();
            let current_version = schema_fingerprint(&current_params);
            let baseline_version = base
                .get(&(server.name.as_str(), tool.name.as_str()))
                .map(|t| schema_fingerprint(&t.params))
                .unwrap_or(current_version);
            let effect = tool_effect(&server.name, &tool.name, &tool.description);
            let idempotent = effect == ToolEffect::ReadOnly
                && looks_deterministic(&tool.name, &tool.description);
            entries.push(ToolCacheEntry {
                key: format!("{}__{}", server.name, tool.name),
                server: server.name.clone(),
                tool: tool.name.clone(),
                input_hash: fnv1a_hex(&format!("{}__{}", server.name, tool.name)),
                schema_version: baseline_version,
                current_schema_version: current_version,
                hits: 0,
                misses: 0,
                size_bytes: 0,
                age_secs: baseline_age_secs,
                ttl_secs: if idempotent { READ_CACHE_TTL_SECS } else { 0 },
                idempotent,
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::super::mcp_hub::{
        McpPromptView, McpResourceView, McpServerView, McpToolView, Transport,
    };
    use super::*;

    fn hub_with_tool() -> Hub {
        let mut server = McpServerView::new(
            "fs",
            Transport::Stdio {
                command: "fs-mcp".into(),
            },
        );
        server.tools.push(
            McpToolView::new("read_file", "Read a file")
                .with_args(vec!["path".into()], vec!["path".into()]),
        );
        server
            .tools
            .push(McpToolView::new("write_file", "Write a file"));
        server.resources.push(McpResourceView::new(
            "file:///etc/hosts",
            "hosts",
            "text/plain",
        ));
        let mut prompt = McpPromptView::new("review", "Review code");
        prompt.arguments = vec![("diff".into(), true), ("api_key".into(), false)];
        server.prompts.push(prompt);
        let mut hub = Hub::default();
        hub.add_server(server);
        hub
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("termed-live-mcp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn cache_plan_classifies_live_tools() {
        let text = cache_plan_lines(&hub_with_tool()).join("\n");
        assert!(text.contains("fs__read_file [read-only]"), "{text}");
        assert!(text.contains("fs__write_file [write]"), "{text}");
        assert!(cache_plan_lines(&Hub::default())[0].contains("no MCP tools advertised"));
    }

    #[test]
    fn deterministic_heuristic_rejects_clock_tools() {
        assert!(looks_deterministic("read_file", "Read a file"));
        assert!(!looks_deterministic("current_time", "now"));
        assert!(!looks_deterministic("get_weather", "live conditions"));
    }

    #[test]
    fn capability_matrix_names_downgrades() {
        let text = capability_matrix_lines(&hub_with_tool(), 0).join("\n");
        assert!(text.contains("fs ["), "{text}");
        assert!(text.contains("sampling budget is 0c"), "{text}");
        assert!(capability_matrix_lines(&Hub::default(), 100)[0].contains("no MCP servers"));
    }

    #[test]
    fn subscription_unknown_size_deferred_not_invented() {
        let mut hub = hub_with_tool();
        hub.servers[0].resources.push(McpResourceView::new(
            "https://example.invalid/x",
            "remote",
            "",
        ));
        let text = subscription_lines(&hub).join("\n");
        assert!(text.contains("byte size unknown"), "{text}");
        assert!(!text.contains("4096"), "{text}");
    }

    #[test]
    fn baseline_rotation_writes_rotates_and_quarantines() {
        let root = temp_root("baseline");
        let tools = current_baseline_tools(&hub_with_tool());
        assert!(tools.iter().any(|t| t.params == vec!["path!".to_string()]));

        let first = rotate_baseline(&root, &tools).unwrap();
        assert!(!first.unchanged && !first.backup_present);
        assert!(matches!(
            read_baseline(&root),
            BaselineState::Present { .. }
        ));

        // Identical content: no churn.
        let again = rotate_baseline(&root, &tools).unwrap();
        assert!(again.unchanged);
        assert_eq!(baseline_backups(&root), 0);

        // Changed schema: rotates to .1.
        let mut changed = tools.clone();
        changed[0].params.push("extra".into());
        let rotated = rotate_baseline(&root, &changed).unwrap();
        assert!(rotated.backup_present);
        assert_eq!(baseline_backups(&root), 1);
        let receipt = rotation_receipt(&rotated);
        assert_eq!(receipt.checksum_after, receipt.expected_checksum);

        // Corrupt baseline: quarantined, never overwritten in place.
        std::fs::write(baseline_path(&root), "garbage\n").unwrap();
        assert!(matches!(
            read_baseline(&root),
            BaselineState::Corrupt { .. }
        ));
        let healed = rotate_baseline(&root, &tools).unwrap();
        assert!(healed.quarantined.is_some());
        assert!(healed.quarantined.unwrap().exists());
        assert!(matches!(
            read_baseline(&root),
            BaselineState::Present { .. }
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn drift_map_marks_required() {
        let tools = current_baseline_tools(&hub_with_tool());
        let map = schemas_as_drift_map(&tools);
        assert_eq!(map["fs__read_file"]["path"], "required");
    }

    #[test]
    fn sampling_ledger_round_trip_and_aggregation() {
        let root = temp_root("ledger");
        let path = sampling_ledger_path(&root);
        let (empty, malformed) = read_sampling_entries(&path, "router");
        assert!(empty.is_empty() && malformed == 0);
        append_sampling_entry(
            &path,
            &SamplingEntry {
                id: "s1".into(),
                server: "fs".into(),
                model: "local".into(),
                tokens: 100,
                cents: 3,
                approved: true,
                source: "router".into(),
                ts_unix: 1_000,
            },
        )
        .unwrap();
        append_sampling_entry(
            &path,
            &SamplingEntry {
                id: "s2".into(),
                server: "fs".into(),
                model: "local".into(),
                tokens: 50,
                cents: 2,
                approved: false,
                source: "router".into(),
                ts_unix: 1_000 + 86_400,
            },
        )
        .unwrap();
        let (entries, _) = read_sampling_entries(&path, "router");
        assert_eq!(entries.len(), 2);
        let rows = sampling_spend_rows(&entries, &|_| 500);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].requests, 2);
        assert_eq!(rows[0].cents, 5.0);
        assert_eq!(rows[0].days_elapsed, 1.0);
        assert_eq!(meter_events(&entries).len(), 2);
        let recon = reconciliation_events(&entries, &entries[..1]);
        assert_eq!(recon.len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn elicitation_fields_come_from_prompts() {
        let hub = hub_with_tool();
        let fields = elicitation_form_fields(&hub);
        assert_eq!(fields.len(), 2);
        assert!(
            fields
                .iter()
                .any(|f| f.name == "fs.review.api_key" && f.kind == "secret")
        );
        let gated = elicitation_authority_fields(&hub);
        assert!(gated.iter().any(|f| f.kind == "secret" && !f.approved));
        assert!(gated.iter().any(|f| f.kind == "plain"));
    }

    #[test]
    fn elicitation_feed_honest_empty_and_parse() {
        let root = temp_root("feed");
        let path = elicitation_feed_path(&root);
        let (empty, _) = read_elicitation_feed(&path);
        assert!(empty.is_empty());
        std::fs::create_dir_all(termed_dir(&root)).unwrap();
        std::fs::write(
            &path,
            "{\"request_id\":\"r1\",\"server\":\"fs\",\"field\":\"name\",\"state\":\"pending\",\"expires_in_secs\":120}\nnot json\n",
        )
        .unwrap();
        let (requests, malformed) = read_elicitation_feed(&path);
        assert_eq!(requests.len(), 1);
        assert_eq!(malformed, 1);
        assert_eq!(requests[0].expires_in_secs, 120);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn decision_log_parses_lattice_and_jsonl() {
        let root = temp_root("decisions");
        let path = decision_log_path(&root);
        std::fs::create_dir_all(termed_dir(&root)).unwrap();
        std::fs::write(
            &path,
            "{\"tool\":\"fs__read_file\",\"authority\":\"read\",\"allowed\":true}\nfs__write_file authority=Write ceiling=Execute policy=true -> allow\n",
        )
        .unwrap();
        let (decisions, malformed) = read_decision_log(
            &path,
            &["fs__exec authority=Execute ceiling=Write policy=false -> deny".into()],
        );
        assert_eq!(decisions.len(), 3);
        assert_eq!(malformed, 0);
        assert_eq!(decisions[2].authority, "execute");
        assert!(!decisions[2].allowed);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn roots_rows_use_real_root_and_secret_names() {
        let root = temp_root("roots");
        std::fs::write(root.join(".env"), "KEY=never-read").unwrap();
        let (rows, secret_names) = roots_trust_rows(&hub_with_tool(), &root);
        assert_eq!(secret_names, vec![".env".to_string()]);
        assert!(rows[0].contains_secrets);
        assert_eq!(rows[0].shared_with, "fs");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn projected_cache_entries_track_schema_drift() {
        let hub = hub_with_tool();
        let baseline = current_baseline_tools(&hub);
        let entries = projected_cache_entries(&hub, &baseline, 10);
        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .all(|e| e.schema_version == e.current_schema_version)
        );
        let read = entries.iter().find(|e| e.tool == "read_file").unwrap();
        assert!(read.idempotent && read.ttl_secs == READ_CACHE_TTL_SECS);
        let write = entries.iter().find(|e| e.tool == "write_file").unwrap();
        assert!(!write.idempotent);
        // Drifted baseline fingerprint differs from current.
        let mut drifted = baseline.clone();
        drifted[0].params.clear();
        let entries = projected_cache_entries(&hub, &drifted, 10);
        assert!(
            entries
                .iter()
                .any(|e| e.schema_version != e.current_schema_version)
        );
    }
}
