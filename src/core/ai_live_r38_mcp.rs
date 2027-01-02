//! Round 38 packet P5: live-input adapters for UE-549/550/551
//! (capability snapshot, sampling budget ledger, roots audit),
//! UE-569/570/571 (snapshot handshake, charge reconciliation, roots
//! provenance), UE-589/590/591 (snapshot ordering, charge source
//! integrity, roots consent chain) and UE-578 (profile ingestion).
//!
//! These panels fed their engines `&[]`. They now compute from real
//! state, gathered once per panel open:
//!
//! - the discovered hub inventory (servers as autodiscovered from
//!   real config files, with advertised tools/resources/prompts,
//!   status, enable/disable and env-key *names* — values never read);
//! - the persisted MCP policy (`McpConfig`: per-server sampling
//!   budget overrides, global budget, approval requirement, model
//!   allowlist, authority ceilings), so changing a setting changes
//!   the verdict;
//! - persisted stores under `<workspace>/.termed/`: the schema
//!   baseline (established/sealed on first open when tools are
//!   advertised, never silently re-sealed over drift), the sampling
//!   router ledger + meter (raw JSONL, so refund/credit/estimated/
//!   disputed/source fields survive), and three new ledgers this
//!   packet introduces — capability snapshots, roots consent, and
//!   profile ingestion (below);
//! - the real workspace root (writability from filesystem metadata,
//!   secret-name scan names-only), roots named in workspace MCP
//!   config files, and profile artifacts actually on disk.
//!
//! Honesty rules (round-37 pattern): absent stores are honest empty
//! states naming the path and what populates it; malformed lines are
//! counted; unknown quantities (negotiated protocol version, server
//! identity from `serverInfo`, consent, charge attribution, profile
//! build/config) are named unknown and surface as engine violations
//! instead of being invented. Opening a panel never manufactures
//! consent, approval, or a connect-time capture: a snapshot sealed
//! here is recorded as panel-sealed, and only a ledger record with
//! `source: "connect"` (written by a future connect hook) counts as
//! captured at connect.
//!
//! New ledgers (JSONL, append-only, deduped by key):
//! - `mcp-capability-snapshots.jsonl` — one record per sealed
//!   snapshot (server, counts, schema hash, source, ts; connect
//!   records may also carry protocol_version / server_identity /
//!   identity_verified).
//! - `mcp-roots-consent.jsonl` — consent records for roots
//!   ({root, server?, consented, write_granted, read_only, source,
//!   consented_root?, ts_unix}); read here, written by whoever
//!   records Michael's consent — never by panel opens.
//! - `profile-ingestion.jsonl` — ingested profiles ({profile,
//!   build_id, config_hash, regressions, misattributed_regressions,
//!   attributed_change, ts_unix}); panel opens ingest on-disk
//!   profile artifacts with unknown build/config left blank.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::ai_closure::{
    ProfileIngestion, RootsProvenance, SamplingCharges, SnapshotHandshake, profile_ingestion_lines,
    roots_provenance_lines, sampling_charges_lines, snapshot_handshake_lines,
};
use super::ai_continuity::{
    RootsConsent, SamplingSource, SnapshotOrdering, roots_consent_lines, sampling_source_lines,
    snapshot_ordering_lines,
};
use super::ai_live_harness as harness;
use super::ai_live_mcp as live;
use super::ai_live_orchestration::LiveInputs;
use super::ai_verdict::{
    McpSnapshot, RootGrant, SamplingCharge, mcp_snapshot_lines, roots_audit_lines,
    sampling_budget_lines,
};
use super::mcp_hub::{Hub, ServerStatus};
use super::research::{Authority, classify_tool_authority};
use crate::config::McpConfig;
use crate::mcp::client::PROTOCOL_VERSION;

// ---------- persisted stores (.termed/) ----------

pub fn snapshot_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "mcp-capability-snapshots.jsonl")
}
pub fn roots_consent_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "mcp-roots-consent.jsonl")
}
pub fn profile_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "profile-ingestion.jsonl")
}

/// Freshness bound for ingested profiles, days. Panel policy, named
/// in the panel so it is never mistaken for a measured quantity.
pub const PROFILE_MAX_AGE_DAYS: u64 = 30;

// ---------- small pure helpers ----------

/// Parse a `format_cents` settings value (`$5.00`) back to cents.
/// Pure; used to cross-check the settings row against live config.
pub fn parse_cents_value(text: &str) -> Option<u64> {
    let text = text.trim().strip_prefix('$')?;
    let (dollars, cents) = text.split_once('.')?;
    if cents.len() != 2 || !dollars.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(dollars.parse::<u64>().ok()? * 100 + cents.parse::<u64>().ok()?)
}

/// Does this path itself name a secret-bearing location? Component
/// match, so `src/credentials.rs` counts and `credentialism/` does
/// not. Pure.
pub fn secret_path(path: &str) -> bool {
    const MARKERS: [&str; 8] = [
        ".ssh",
        ".env",
        "credentials",
        ".aws",
        ".gnupg",
        "id_rsa",
        "id_ed25519",
        ".netrc",
    ];
    path.replace('\\', "/")
        .split('/')
        .any(|part| MARKERS.iter().any(|m| part.eq_ignore_ascii_case(m)))
}

/// Was `root` widened relative to the root that was consented to?
/// Widening means the current root is a strict ancestor of the
/// consented root (more of the filesystem is exposed than agreed).
/// Pure.
pub fn root_widened(root: &str, consented_root: &str) -> bool {
    let root = root.trim_end_matches('/');
    let consented = consented_root.trim_end_matches('/');
    !root.is_empty()
        && root != consented
        && consented
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whole days between two unix timestamps (0 when out of order).
pub fn age_days(now_unix: u64, then_unix: u64) -> u64 {
    now_unix.saturating_sub(then_unix) / 86_400
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u64_field(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn bool_field(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn header(title: &str, counts: &[(&str, usize)]) -> String {
    harness::panel_header(title, counts)
}

fn discovery_lines(hub: &Hub) -> Vec<String> {
    let mut lines = vec![format!(
        "discovery: {} MCP server(s) from real config files (.mcp.json / Cursor / VS Code / Zed / Claude); inventory below is what each has actually advertised",
        hub.servers.len()
    )];
    for server in &hub.servers {
        lines.push(format!(
            "  {} [{}; {}; {}] {} tool(s), {} resource(s), {} prompt(s); env keys present (names only, values never read): {}",
            server.name,
            server.transport.kind(),
            server.status.label(),
            if server.enabled { "enabled" } else { "disabled" },
            server.tools.len(),
            server.resources.len(),
            server.prompts.len(),
            if server.env_keys.is_empty() {
                "none".to_string()
            } else {
                server.env_keys.join(", ")
            }
        ));
    }
    if hub.servers.is_empty() {
        lines.push(
            "  no servers discovered — add one to .mcp.json (or a Cursor/VS Code/Zed/Claude config) and reopen; nothing is invented in the meantime"
                .into(),
        );
    }
    lines
}

// ---------- snapshot gather (UE-549/569/589) ----------

struct SnapshotGather {
    records: Vec<McpSnapshot>,
    handshake: Vec<SnapshotHandshake>,
    ordering: Vec<SnapshotOrdering>,
    lines: Vec<String>,
}

/// Seal/observe capability snapshots from the live inventory.
///
/// First open with advertised tools establishes the persisted schema
/// baseline (the seal); later opens compare against it and never
/// re-seal over drift. Every distinct snapshot is appended once to
/// the snapshot ledger. `captured_at_connect` is true only when the
/// ledger already holds a connect-source record for the same schema
/// hash — panel opens cannot backdate a capture into the handshake.
fn gather_snapshots(inputs: &LiveInputs, hub: &Hub, cfg: &McpConfig) -> SnapshotGather {
    let root = &inputs.root;
    let current = live::current_baseline_tools(hub);
    let mut lines = Vec::new();
    let mut baseline_tools: Vec<super::ai_assurance::BaselineTool> = Vec::new();
    let mut baseline_checksum = String::new();
    let mut baseline_present = false;
    match live::read_baseline(root) {
        live::BaselineState::Missing => {
            if current.is_empty() {
                lines.push(format!(
                    "baseline: none at {} and no tools advertised yet — sealed on first open after a server connects and advertises tools/list",
                    live::baseline_path(root).display()
                ));
            } else {
                match live::rotate_baseline(root, &current) {
                    Ok(outcome) => {
                        lines.push(format!(
                            "baseline established/sealed on this first open at {} ({} tool(s), checksum {}); this is a panel-open seal, not a connect-time capture, and is recorded as such",
                            outcome.path.display(),
                            outcome.tool_count,
                            outcome.checksum_after
                        ));
                        baseline_tools = current.clone();
                        baseline_checksum = outcome.checksum_after;
                        baseline_present = true;
                    }
                    Err(e) => lines.push(format!("baseline seal failed: {e}")),
                }
            }
        }
        live::BaselineState::Corrupt { reason, size_bytes } => {
            lines.push(format!(
                "baseline at {} is corrupt ({reason}, {size_bytes} B) — left untouched as evidence; snapshots below are unsealed until baseline rotation quarantines it",
                live::baseline_path(root).display()
            ));
        }
        live::BaselineState::Present {
            tools,
            age_secs,
            checksum,
            ..
        } => {
            lines.push(format!(
                "baseline: {} tool(s), age {age_secs}s, checksum {checksum} ({})",
                tools.len(),
                live::baseline_path(root).display()
            ));
            baseline_tools = tools;
            baseline_checksum = checksum;
            baseline_present = true;
        }
    }
    if baseline_present {
        let drift = current
            .iter()
            .filter(|t| !baseline_tools.contains(t))
            .count()
            + baseline_tools
                .iter()
                .filter(|t| !current.contains(t))
                .count();
        if drift > 0 {
            lines.push(format!(
                "drift: {drift} tool schema(s) differ from the sealed baseline — not re-sealed here; drift quarantine / baseline rotation owns adopting a new baseline"
            ));
        }
    }

    // Snapshot ledger: prior records (incl. any connect captures).
    let ledger_path = snapshot_ledger_path(root);
    let ledger = harness::read_jsonl(&ledger_path);
    if let Some(line) = harness::malformed_line(&ledger, &ledger_path) {
        lines.push(line);
    }
    let mut known_keys: BTreeSet<String> = BTreeSet::new();
    let mut connect_hashes: BTreeSet<String> = BTreeSet::new();
    let mut ledger_by_server: BTreeMap<String, Value> = BTreeMap::new();
    for value in &ledger.values {
        let server = str_field(value, "server");
        let hash = str_field(value, "schema_hash");
        if server.is_empty() || hash.is_empty() {
            continue;
        }
        known_keys.insert(format!("{server}|{hash}"));
        if str_field(value, "source") == "connect" {
            connect_hashes.insert(format!("{server}|{hash}"));
        }
        ledger_by_server.insert(server, value.clone());
    }

    let mut records = Vec::new();
    let mut handshake = Vec::new();
    let mut ordering = Vec::new();
    for server in &hub.servers {
        let baseline_for: Vec<_> = baseline_tools
            .iter()
            .filter(|t| t.server == server.name)
            .collect();
        let schema_hash = if !baseline_for.is_empty() {
            let canonical = baseline_for
                .iter()
                .map(|t| format!("{}({})", t.tool, t.params.join(",")))
                .collect::<Vec<_>>()
                .join(";");
            harness::fnv1a_hex(&canonical)
        } else if !server.tools.is_empty() {
            let canonical = server
                .tools
                .iter()
                .map(|t| format!("{}({})", t.name, t.arg_names.join(",")))
                .collect::<Vec<_>>()
                .join(";");
            harness::fnv1a_hex(&canonical)
        } else {
            String::new()
        };
        let ceiling = cfg.ceiling(&server.name).to_authority();
        let unclassified_write_tools = server
            .tools
            .iter()
            .filter(|tool| server.tool_enabled(&tool.name))
            .filter(|tool| {
                let authority =
                    classify_tool_authority(&server.name, &tool.name, &tool.description).authority;
                authority >= Authority::Write && authority > ceiling
            })
            .count() as u64;
        if unclassified_write_tools > 0 {
            lines.push(format!(
                "  {}: {unclassified_write_tools} enabled write+ tool(s) classify above the configured '{}' authority ceiling — unclassified for this server until the ceiling or the tool set changes",
                server.name,
                ceiling.label()
            ));
        }
        let key = format!("{}|{schema_hash}", server.name);
        let captured_at_connect = connect_hashes.contains(&key);
        let sealed = baseline_present && !schema_hash.is_empty();
        // Record each distinct sealed snapshot once.
        if sealed && !known_keys.contains(&key) {
            let record = json!({
                "server": server.name,
                "tools": baseline_for.len(),
                "resources": server.resources.len(),
                "prompts": server.prompts.len(),
                "schema_hash": schema_hash,
                "baseline_checksum": baseline_checksum,
                "source": "panel-open",
                "ts_unix": harness::now_unix(),
            });
            match harness::append_jsonl(&ledger_path, &record) {
                Ok(()) => lines.push(format!(
                    "  snapshot recorded for {} in {} (source: panel-open)",
                    server.name,
                    ledger_path.display()
                )),
                Err(e) => lines.push(format!("  snapshot ledger append failed: {e}")),
            }
        }
        records.push(McpSnapshot {
            server: server.name.clone(),
            tools: if baseline_for.is_empty() {
                server.tools.len() as u64
            } else {
                baseline_for.len() as u64
            },
            resources: server.resources.len() as u64,
            prompts: server.prompts.len() as u64,
            schema_hash: schema_hash.clone(),
            unclassified_write_tools,
            captured_at_connect,
        });

        let prior = ledger_by_server.get(&server.name);
        let protocol_version = prior
            .map(|v| str_field(v, "protocol_version"))
            .unwrap_or_default();
        let server_identity = prior
            .map(|v| str_field(v, "server_identity"))
            .unwrap_or_default();
        let identity_verified = prior.is_some_and(|v| bool_field(v, "identity_verified"));
        let inventory_present =
            !server.tools.is_empty() || !server.resources.is_empty() || !server.prompts.is_empty();
        let handshake_complete =
            matches!(server.status, ServerStatus::Connected { .. }) || inventory_present;
        let callable_tools = server
            .tools
            .iter()
            .filter(|tool| server.tool_enabled(&tool.name))
            .count() as u64;
        // Tools are callable now; without a connect-seal record there
        // is no evidence any seal preceded them becoming callable.
        let callable_before_seal = if captured_at_connect {
            0
        } else if handshake_complete {
            callable_tools
        } else {
            0
        };
        handshake.push(SnapshotHandshake {
            server: server.name.clone(),
            protocol_version: protocol_version.clone(),
            expected_version: PROTOCOL_VERSION.to_string(),
            snapshot_sealed: sealed,
            tools_callable_before_seal: callable_before_seal,
            server_identity: server_identity.clone(),
            tools_in_snapshot: baseline_for.len() as u64,
            handshake_complete,
        });
        ordering.push(SnapshotOrdering {
            server: server.name.clone(),
            initialize_completed: handshake_complete,
            snapshot_sealed_before_tools: captured_at_connect,
            tools_listed_before_snapshot: callable_before_seal,
            protocol_version: protocol_version.clone(),
            negotiated_version: prior
                .map(|v| str_field(v, "negotiated_version"))
                .unwrap_or_default(),
            identity_verified,
        });
        if handshake_complete && protocol_version.is_empty() {
            lines.push(format!(
                "  {}: negotiated protocol version and serverInfo identity are unknown — the connect path does not persist them yet (client offers {PROTOCOL_VERSION}); named unknown, not assumed",
                server.name
            ));
        }
    }
    lines.push(format!(
        "snapshot ledger: {} ({} prior record(s)); connect-time captures recorded there with source \"connect\" are the only proof of in-handshake sealing",
        ledger_path.display(),
        ledger.values.len()
    ));
    SnapshotGather {
        records,
        handshake,
        ordering,
        lines,
    }
}

/// UE-549: capability snapshot on connect, from the live inventory
/// and the sealed baseline (established on first open).
pub fn mcp_snapshot_capture_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let gather = gather_snapshots(inputs, hub, cfg);
    let mut lines = vec![header(
        "MCP capability snapshot on connect (UE-549)",
        &[("servers", hub.servers.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(mcp_snapshot_lines(&gather.records));
    lines.extend(gather.lines);
    lines
}

/// UE-569: snapshot capture in the connect handshake.
pub fn mcp_snapshot_handshake_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let gather = gather_snapshots(inputs, hub, cfg);
    let mut lines = vec![header(
        "MCP snapshot capture in connect handshake (UE-569)",
        &[("servers", hub.servers.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(snapshot_handshake_lines(&gather.handshake));
    lines.extend(gather.lines);
    lines
}

/// UE-589: snapshot capture ordering inside initialize.
pub fn mcp_snapshot_ordering_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let gather = gather_snapshots(inputs, hub, cfg);
    let mut lines = vec![header(
        "Snapshot capture ordering in initialize (UE-589)",
        &[("servers", hub.servers.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(snapshot_ordering_lines(&gather.ordering));
    lines.extend(gather.lines);
    lines
}

// ---------- sampling gather (UE-550/570/590) ----------

/// One raw sampling record from the router ledger or meter file,
/// keeping the reconciliation fields `SamplingEntry` drops.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawCharge {
    pub id: String,
    pub server: String,
    pub model: String,
    pub cents: u64,
    pub tokens: u64,
    pub approved: bool,
    pub source: String,
    pub ts_unix: u64,
    pub refund_cents: u64,
    pub credit_cents: u64,
    pub estimated: bool,
    pub disputed: bool,
    pub contains_secret: bool,
    /// Server/task attribution missing or explicitly denied.
    pub unattributed: bool,
}

fn raw_charge(value: &Value, default_source: &str) -> Option<RawCharge> {
    let obj = value.as_object()?;
    let server = str_field(value, "server");
    let unattributed = server.is_empty()
        || server.eq_ignore_ascii_case("unknown")
        || obj.get("attributed").and_then(Value::as_bool) == Some(false);
    Some(RawCharge {
        id: str_field(value, "id"),
        server: if server.is_empty() {
            "unknown (unattributed)".to_string()
        } else {
            server
        },
        model: str_field(value, "model"),
        cents: u64_field(value, "cents"),
        tokens: u64_field(value, "tokens"),
        approved: bool_field(value, "approved"),
        source: {
            let source = str_field(value, "source");
            if source.is_empty() {
                default_source.to_string()
            } else {
                source
            }
        },
        ts_unix: u64_field(value, "ts_unix"),
        refund_cents: u64_field(value, "refund_cents") + u64_field(value, "refunds_cents"),
        credit_cents: u64_field(value, "credit_cents") + u64_field(value, "credits_cents"),
        estimated: bool_field(value, "estimated")
            || str_field(value, "source").eq_ignore_ascii_case("estimate"),
        disputed: bool_field(value, "disputed"),
        contains_secret: bool_field(value, "contains_secret")
            || bool_field(value, "prompt_contains_secret")
            || bool_field(value, "secret_prompt"),
        unattributed,
    })
}

struct SamplingGather {
    router: Vec<RawCharge>,
    meter: Vec<RawCharge>,
    lines: Vec<String>,
}

fn gather_sampling(inputs: &LiveInputs, hub: &Hub, cfg: &McpConfig) -> SamplingGather {
    let root = &inputs.root;
    let router_path = live::sampling_ledger_path(root);
    let meter_path = live::sampling_meter_path(root);
    let router_read = harness::read_jsonl(&router_path);
    let meter_read = harness::read_jsonl(&meter_path);
    let mut lines = Vec::new();
    for (read, path) in [(&router_read, &router_path), (&meter_read, &meter_path)] {
        if let Some(line) = harness::malformed_line(read, path) {
            lines.push(line);
        }
    }
    let collect = |read: &harness::JsonlRead, default_source: &str, lines: &mut Vec<String>| {
        let mut charges = Vec::new();
        let mut non_object = 0usize;
        for value in &read.values {
            match raw_charge(value, default_source) {
                Some(charge) => charges.push(charge),
                None => non_object += 1,
            }
        }
        if non_object > 0 {
            lines.push(format!(
                "⚠ {non_object} non-object record(s) in the {default_source} sampling file — counted, not dropped silently"
            ));
        }
        charges
    };
    let router = collect(&router_read, "router", &mut lines);
    let meter = collect(&meter_read, "meter", &mut lines);
    // Settings cross-check: the rendered settings row must agree with
    // the live config these panels enforce.
    if let Some(row) = inputs
        .settings_rows
        .iter()
        .find(|row| row.id == "mcp_sampling_budget")
    {
        match parse_cents_value(&row.value) {
            Some(cents) if cents == cfg.sampling_budget_cents => lines.push(format!(
                "settings: sampling budget row '{}' agrees with live config ({}c/server global)",
                row.value, cfg.sampling_budget_cents
            )),
            Some(cents) => lines.push(format!(
                "settings: sampling budget row '{}' ({cents}c) disagrees with live config ({}c/server) — config is what the gate enforces",
                row.value, cfg.sampling_budget_cents
            )),
            None => lines.push(format!(
                "settings: sampling budget row '{}' is not a cents value; live config budget is {}c/server",
                row.value, cfg.sampling_budget_cents
            )),
        }
    }
    lines.push(format!(
        "policy: global budget {}c/server, approval {}, model allowlist {}; per-server overrides in config change each server's ceiling",
        cfg.sampling_budget_cents,
        if cfg.sampling_require_approval {
            "required"
        } else {
            "not required (waived by config)"
        },
        if cfg.sampling_allowed_models.is_empty() {
            "empty (= any model)".to_string()
        } else {
            cfg.sampling_allowed_models.join(", ")
        }
    ));
    for server in &hub.servers {
        lines.push(format!(
            "  {}: sampling ceiling {}c{}",
            server.name,
            cfg.sampling_budget_for(&server.name),
            if cfg.servers.contains_key(&server.name) {
                " (per-server config)"
            } else {
                " (global config)"
            }
        ));
    }
    lines.push(format!(
        "sources: router ledger {} ({} record(s)), meter {} ({} record(s)); records append when a server-requested completion is metered through the sampling gate",
        router_path.display(),
        router.len(),
        meter_path.display(),
        meter.len()
    ));
    SamplingGather {
        router,
        meter,
        lines,
    }
}

fn charge_servers(hub: &Hub, router: &[RawCharge], meter: &[RawCharge]) -> Vec<String> {
    let mut servers: Vec<String> = hub.servers.iter().map(|s| s.name.clone()).collect();
    for charge in router.iter().chain(meter.iter()) {
        if !servers.contains(&charge.server) {
            servers.push(charge.server.clone());
        }
    }
    servers
}

/// UE-550: sampling budget ledger — every recorded request priced
/// against its server's configured ceiling and model policy, in
/// ledger order so `spent` is the real running total.
pub fn mcp_sampling_budget_ledger_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let gather = gather_sampling(inputs, hub, cfg);
    let mut spent: BTreeMap<&str, u64> = BTreeMap::new();
    let mut charges: Vec<SamplingCharge> = Vec::new();
    for entry in &gather.router {
        let before = spent.get(entry.server.as_str()).copied().unwrap_or(0);
        charges.push(SamplingCharge {
            server: entry.server.clone(),
            model: if entry.model.is_empty() {
                "unknown (unrecorded model)".to_string()
            } else {
                entry.model.clone()
            },
            allowed_models: cfg.sampling_allowed_models.clone(),
            cost_cents: entry.cents,
            budget_cents: cfg.sampling_budget_for(&entry.server),
            spent_cents: before,
            contains_secret: entry.contains_secret,
            // Config waiving approval is a policy decision, recorded
            // in the policy line — not a per-request approval.
            approved: entry.approved || !cfg.sampling_require_approval,
        });
        *spent.entry(entry.server.as_str()).or_insert(0) += entry.cents;
    }
    let mut lines = vec![header(
        "MCP sampling budget ledger (UE-550)",
        &[
            ("servers", hub.servers.len()),
            ("requests", gather.router.len()),
        ],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(sampling_budget_lines(&charges));
    if gather.router.is_empty() {
        lines.push(
            "no sampling requests recorded yet — the per-server ceilings above are the live policy a first request will be priced against; no request is invented to fill the ledger"
                .into(),
        );
    } else {
        lines.push(
            "spent is the running total of recorded charges in ledger order, priced against each server's current configured ceiling"
                .into(),
        );
    }
    lines.extend(gather.lines);
    lines
}

/// Aggregate router vs meter charges per server for UE-570. Pure
/// over the gathered records; `ceiling_for` supplies each server's
/// configured budget. Net = router gross − refunds − credits;
/// ledger = meter total; duplicates = repeated charge ids in the
/// router ledger; unattributed cents are named, never reassigned.
pub fn aggregate_charges(
    servers: &[String],
    router: &[RawCharge],
    meter: &[RawCharge],
    ceiling_for: &dyn Fn(&str) -> u64,
) -> Vec<SamplingCharges> {
    servers
        .iter()
        .map(|server| {
            let mine: Vec<&RawCharge> = router.iter().filter(|c| &c.server == server).collect();
            let mut ids: BTreeSet<&str> = BTreeSet::new();
            let mut duplicate_charges = 0u64;
            for charge in &mine {
                if !charge.id.is_empty() && !ids.insert(charge.id.as_str()) {
                    duplicate_charges += 1;
                }
            }
            SamplingCharges {
                server: server.clone(),
                charged_cents: mine.iter().map(|c| c.cents).sum(),
                ledger_cents: meter
                    .iter()
                    .filter(|c| &c.server == server)
                    .map(|c| c.cents)
                    .sum(),
                ceiling_cents: ceiling_for(server),
                unattributed_cents: mine
                    .iter()
                    .filter(|c| c.unattributed)
                    .map(|c| c.cents)
                    .sum(),
                duplicate_charges,
                refunds_cents: mine.iter().map(|c| c.refund_cents).sum(),
                credits_applied_cents: mine.iter().map(|c| c.credit_cents).sum(),
            }
        })
        .collect()
}

/// UE-570: sampling charge reconciliation, router vs meter.
pub fn mcp_sampling_charges_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let gather = gather_sampling(inputs, hub, cfg);
    let servers = charge_servers(hub, &gather.router, &gather.meter);
    let records = aggregate_charges(&servers, &gather.router, &gather.meter, &|server| {
        cfg.sampling_budget_for(server)
    });
    let id_less = gather.router.iter().filter(|c| c.id.is_empty()).count();
    let mut lines = vec![header(
        "MCP sampling charge reconciliation (UE-570)",
        &[
            ("servers", servers.len()),
            ("router records", gather.router.len()),
            ("meter records", gather.meter.len()),
        ],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(sampling_charges_lines(&records));
    if id_less > 0 {
        lines.push(format!(
            "{id_less} router charge(s) carry no id — duplicate detection cannot cover them; named unknown, not assumed unique"
        ));
    }
    if gather.router.is_empty() && gather.meter.is_empty() {
        lines.push(
            "nothing charged yet on either record — ceilings above are live config; reconciliation arms with the first metered sampling request"
                .into(),
        );
    }
    lines.extend(gather.lines);
    lines
}

/// UE-590: sampling charge source integrity — who measured each
/// charge, whether it was estimated/disputed, and whether a budget
/// actually stands behind it.
pub fn mcp_sampling_source_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let gather = gather_sampling(inputs, hub, cfg);
    let servers = charge_servers(hub, &gather.router, &gather.meter);
    let aggregated = aggregate_charges(&servers, &gather.router, &gather.meter, &|server| {
        cfg.sampling_budget_for(server)
    });
    let mut records = Vec::new();
    let mut source_lines = Vec::new();
    for (server, totals) in servers.iter().zip(aggregated.iter()) {
        let mine: Vec<&RawCharge> = gather
            .router
            .iter()
            .filter(|c| &c.server == server)
            .collect();
        let net = totals
            .charged_cents
            .saturating_sub(totals.refunds_cents + totals.credits_applied_cents);
        let reconciled = net == totals.ledger_cents
            && (mine.is_empty() || gather.meter.iter().any(|c| &c.server == server));
        records.push(SamplingSource {
            server: server.clone(),
            charges: mine.len() as u64,
            // Router-measured only when every record says so; a
            // server/self-reported or unknown source taints the row.
            sourced_from_router: mine.iter().all(|c| c.source.eq_ignore_ascii_case("router")),
            estimated_charges: mine.iter().filter(|c| c.estimated).count() as u64,
            reconciled,
            disputed_charges: mine.iter().filter(|c| c.disputed).count() as u64,
            budget_enforced: cfg.sampling_budget_for(server) > 0,
        });
        if !mine.is_empty() {
            let mut by_source: BTreeMap<&str, usize> = BTreeMap::new();
            for charge in &mine {
                *by_source.entry(charge.source.as_str()).or_insert(0) += 1;
            }
            source_lines.push(format!(
                "  {server}: charge sources {}",
                by_source
                    .iter()
                    .map(|(source, n)| format!("{source} x{n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if cfg.sampling_budget_for(server) == 0 {
            source_lines.push(format!(
                "  {server}: sampling budget is 0c in config — sampling is off for this server until Michael sets a ceiling"
            ));
        }
    }
    let mut lines = vec![header(
        "Sampling charge source integrity (UE-590)",
        &[("servers", servers.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(sampling_source_lines(&records));
    lines.extend(source_lines);
    lines.extend(gather.lines);
    lines
}

// ---------- roots gather (UE-551/571/591) ----------

struct RootExposure {
    root: String,
    source: String,
    provenance_recorded: bool,
    consented: bool,
    widened: bool,
    exposed: bool,
    writable_fs: bool,
    write_granted: bool,
    read_only_declared: bool,
    loaded_from_config: bool,
    /// Servers this root is exposed to (empty = not exposed).
    servers: Vec<String>,
}

fn fs_writable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| !m.permissions().readonly())
        .unwrap_or(false)
}

/// Roots named in workspace MCP config files: `roots` arrays at the
/// top level or per server, as strings or `{uri|path}` objects.
/// Returns (root, source label, server name if per-server).
fn config_file_roots(root: &Path) -> Vec<(String, String, Option<String>)> {
    let candidates = [
        root.join(".mcp.json"),
        root.join(".cursor").join("mcp.json"),
        root.join(".vscode").join("mcp.json"),
        root.join(".zed").join("settings.json"),
    ];
    let mut out = Vec::new();
    let mut push_roots = |value: &Value, label: &str, server: Option<String>, out: &mut Vec<_>| {
        if let Some(roots) = value.get("roots").and_then(Value::as_array) {
            for entry in roots {
                let path = entry
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| {
                        entry
                            .get("uri")
                            .or_else(|| entry.get("path"))
                            .and_then(Value::as_str)
                            .map(|s| s.strip_prefix("file://").unwrap_or(s).to_string())
                    })
                    .unwrap_or_default();
                if !path.is_empty() {
                    out.push((path, label.to_string(), server.clone()));
                }
            }
        }
    };
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let label = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        push_roots(&value, &label, None, &mut out);
        for key in ["mcpServers", "servers", "context_servers"] {
            if let Some(map) = value.get(key).and_then(Value::as_object) {
                for (name, cfg) in map {
                    push_roots(cfg, &label, Some(name.clone()), &mut out);
                }
            }
        }
    }
    out
}

fn gather_roots(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> (Vec<RootExposure>, Vec<String>) {
    let root = &inputs.root;
    let mut lines = Vec::new();
    let enabled: Vec<String> = hub
        .servers
        .iter()
        .filter(|s| s.enabled && cfg.server_enabled(&s.name))
        .map(|s| s.name.clone())
        .collect();

    // Consent ledger: the only source of consent/write grants.
    let consent_path = roots_consent_ledger_path(root);
    let consent_read = harness::read_jsonl(&consent_path);
    if let Some(line) = harness::malformed_line(&consent_read, &consent_path) {
        lines.push(line);
    }
    #[derive(Default)]
    struct Consent {
        consented: bool,
        write_granted: bool,
        read_only_declared: bool,
        consented_root: String,
        source: String,
    }
    let mut consent: BTreeMap<String, Consent> = BTreeMap::new();
    for value in &consent_read.values {
        let path = str_field(value, "root");
        if path.is_empty() {
            continue;
        }
        let entry = consent.entry(path).or_default();
        entry.consented |= bool_field(value, "consented") || bool_field(value, "approved");
        entry.write_granted |= bool_field(value, "write_granted");
        entry.read_only_declared |= bool_field(value, "read_only");
        let consented_root = str_field(value, "consented_root");
        if !consented_root.is_empty() {
            entry.consented_root = consented_root;
        }
        let source = str_field(value, "source");
        if !source.is_empty() {
            entry.source = source;
        }
    }

    let mut exposures: Vec<RootExposure> = Vec::new();
    let mut upsert = |exposure: RootExposure, exposures: &mut Vec<RootExposure>| {
        if let Some(existing) = exposures.iter_mut().find(|e| e.root == exposure.root) {
            for server in exposure.servers {
                if !existing.servers.contains(&server) {
                    existing.servers.push(server);
                }
            }
            existing.exposed |= exposure.exposed;
        } else {
            exposures.push(exposure);
        }
    };
    let make = |path: String,
                source: String,
                provenance_recorded: bool,
                loaded_from_config: bool,
                servers: Vec<String>,
                consent: &BTreeMap<String, Consent>| {
        let record = consent.get(&path);
        let consented_root = record.map(|c| c.consented_root.clone()).unwrap_or_default();
        RootExposure {
            widened: !consented_root.is_empty() && root_widened(&path, &consented_root),
            consented: record.is_some_and(|c| c.consented),
            write_granted: record.is_some_and(|c| c.write_granted),
            read_only_declared: record.is_some_and(|c| c.read_only_declared),
            writable_fs: fs_writable(Path::new(&path)),
            exposed: !servers.is_empty(),
            root: path,
            source,
            provenance_recorded,
            loaded_from_config,
            servers,
        }
    };

    // The workspace root: advertised to connected servers by the host
    // on connect (mcp_utility installs it as the only root today).
    upsert(
        make(
            root.display().to_string(),
            "workspace".to_string(),
            true,
            true,
            enabled.clone(),
            &consent,
        ),
        &mut exposures,
    );
    // Roots named in workspace MCP config files.
    for (path, label, server) in config_file_roots(root) {
        let servers = match &server {
            Some(name) if enabled.contains(name) => vec![name.clone()],
            Some(_) => Vec::new(),
            None => enabled.clone(),
        };
        upsert(
            make(path, label, true, true, servers, &consent),
            &mut exposures,
        );
    }
    // Ledger-only roots (incl. server suggestions): audited even
    // when nothing currently exposes them.
    for (path, record) in &consent {
        if exposures.iter().any(|e| &e.root == path) {
            continue;
        }
        let source = if record.source.is_empty() {
            "unknown".to_string()
        } else {
            record.source.clone()
        };
        let loaded = source != "server_suggestion" && source != "unknown";
        upsert(
            make(path.clone(), source, true, loaded, Vec::new(), &consent),
            &mut exposures,
        );
    }

    let secret_names = live::root_contains_secret_names(root);
    if secret_names.is_empty() {
        lines.push(
            "secret-name scan of the workspace root (top level, names only): none found".into(),
        );
    } else {
        lines.push(format!(
            "secret-name scan of the workspace root (names only, values never read): {} — these sit inside the exposed root; servers must never be handed them",
            secret_names.join(", ")
        ));
    }
    lines.push(format!(
        "consent ledger: {} ({} record(s)); consent and write grants come only from records there — opening the workspace or enabling a server is not recorded consent, and panel opens never write consent",
        consent_path.display(),
        consent_read.values.len()
    ));
    lines.push(format!(
        "exposure: workspace root is advertised on connect to {} enabled server(s){}; disabling a server in config removes it from exposure",
        enabled.len(),
        if enabled.is_empty() {
            String::new()
        } else {
            format!(" ({})", enabled.join(", "))
        }
    ));
    (exposures, lines)
}

/// UE-551: roots exposure audit — one grant per (root, enabled
/// server), containment judged against the real workspace.
pub fn mcp_roots_audit_lines_live(inputs: &LiveInputs, hub: &Hub, cfg: &McpConfig) -> Vec<String> {
    let (exposures, gather_lines) = gather_roots(inputs, hub, cfg);
    let workspace = inputs.root.display().to_string();
    let mut grants = Vec::new();
    for exposure in &exposures {
        for server in &exposure.servers {
            grants.push(RootGrant {
                server: server.clone(),
                root: exposure.root.clone(),
                workspace: workspace.clone(),
                writable: exposure.writable_fs,
                explicitly_granted: exposure.consented,
            });
        }
    }
    let mut lines = vec![header(
        "MCP roots exposure audit (UE-551)",
        &[("grants", grants.len()), ("roots", exposures.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(roots_audit_lines(&grants));
    if grants.is_empty() {
        lines.push(
            "no root is currently exposed to any enabled server — enable a discovered server and the workspace root grant is audited here"
                .into(),
        );
    }
    lines.extend(gather_lines);
    lines
}

/// UE-571: roots configuration provenance.
pub fn mcp_roots_provenance_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let (exposures, gather_lines) = gather_roots(inputs, hub, cfg);
    let records: Vec<RootsProvenance> = exposures
        .iter()
        .map(|e| RootsProvenance {
            root: e.root.clone(),
            source: e.source.clone(),
            provenance_recorded: e.provenance_recorded,
            approved: e.consented,
            widened_since_approval: e.widened,
            exposed: e.exposed,
        })
        .collect();
    let mut lines = vec![header(
        "MCP roots configuration provenance (UE-571)",
        &[("roots", records.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(roots_provenance_lines(&records));
    for exposure in &exposures {
        lines.push(format!(
            "  {} <- {} ({}; exposed to: {})",
            exposure.root,
            exposure.source,
            if exposure.consented {
                "consent on record"
            } else {
                "no consent on record"
            },
            if exposure.servers.is_empty() {
                "no enabled server".to_string()
            } else {
                exposure.servers.join(", ")
            }
        ));
    }
    lines.extend(gather_lines);
    lines
}

/// UE-591: roots loader consent chain.
pub fn mcp_roots_consent_lines_live(
    inputs: &LiveInputs,
    hub: &Hub,
    cfg: &McpConfig,
) -> Vec<String> {
    let (exposures, gather_lines) = gather_roots(inputs, hub, cfg);
    let records: Vec<RootsConsent> = exposures
        .iter()
        .map(|e| RootsConsent {
            root: e.root.clone(),
            loaded_from_config: e.loaded_from_config,
            user_consented: e.consented,
            widened_since_consent: e.widened,
            secret_path: secret_path(&e.root),
            read_only: e.read_only_declared || !e.writable_fs,
            write_granted: e.write_granted,
        })
        .collect();
    let mut lines = vec![header(
        "Roots loader consent chain (UE-591)",
        &[("roots", records.len())],
    )];
    lines.extend(discovery_lines(hub));
    lines.extend(roots_consent_lines(&records));
    lines.extend(gather_lines);
    lines
}

// ---------- profile ingestion (UE-578) ----------

fn git_head(root: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!head.is_empty()).then_some(head)
}

/// Profile artifacts actually on disk: `.termed/profiles/*`, known
/// profile files at the workspace root, and criterion estimates.
/// Bounded scans only; returns (display path, mtime unix).
fn profile_candidates(inputs: &LiveInputs) -> Vec<(String, u64)> {
    let root = &inputs.root;
    let mut out: Vec<(String, u64)> = Vec::new();
    let mtime = |path: &Path| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    if let Ok(entries) = std::fs::read_dir(harness::store_path(root, "profiles")) {
        for entry in entries.flatten().take(128) {
            let path = entry.path();
            if path.is_file() {
                out.push((
                    format!(".termed/profiles/{}", entry.file_name().to_string_lossy()),
                    mtime(&path),
                ));
            }
        }
    }
    const ROOT_PROFILES: [&str; 6] = [
        "perf.data",
        "flamegraph.svg",
        "profile.json",
        "cpu.cpuprofile",
        "heap.heapprofile",
        "default.profraw",
    ];
    for name in ROOT_PROFILES {
        if inputs.root_files.iter().any(|f| f == name) {
            out.push((name.to_string(), mtime(&root.join(name))));
        }
    }
    if let Ok(entries) = std::fs::read_dir(root.join("target").join("criterion")) {
        for entry in entries.flatten().take(64) {
            let estimates = entry.path().join("new").join("estimates.json");
            if estimates.is_file() {
                out.push((
                    format!(
                        "target/criterion/{}/new/estimates.json",
                        entry.file_name().to_string_lossy()
                    ),
                    mtime(&estimates),
                ));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// UE-578: profile ingestion and regression attribution. On-disk
/// profile artifacts are ingested into the ledger on first open
/// (build/config left unknown unless a record proves them);
/// regressions are read from ledger records, never inferred.
pub fn ai_profile_ingestion_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let root = &inputs.root;
    let ledger_path = profile_ledger_path(root);
    let ledger = harness::read_jsonl(&ledger_path);
    let mut lines = vec![header(
        "Profile ingestion and regression attribution (UE-578)",
        &[("ledger records", ledger.values.len())],
    )];
    if let Some(line) = harness::malformed_line(&ledger, &ledger_path) {
        lines.push(line);
    }
    let current_build = git_head(root).unwrap_or_default();
    let config_canonical = inputs
        .settings_rows
        .iter()
        .map(|row| format!("{}={}", row.id, row.value))
        .collect::<Vec<_>>()
        .join(";");
    let current_config_hash = harness::fnv1a_hex(&config_canonical);
    lines.push(format!(
        "current build: {}; current settings config hash {current_config_hash}; freshness policy {PROFILE_MAX_AGE_DAYS} day(s)",
        if current_build.is_empty() {
            "unknown (git HEAD unavailable)".to_string()
        } else {
            current_build.clone()
        }
    ));

    let mut by_profile: BTreeMap<String, Value> = BTreeMap::new();
    for value in &ledger.values {
        let profile = str_field(value, "profile");
        if !profile.is_empty() {
            by_profile.insert(profile, value.clone());
        }
    }
    let candidates = profile_candidates(inputs);
    let now = harness::now_unix();
    let mut records = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (profile, mtime) in &candidates {
        seen.insert(profile.clone());
        let prior = by_profile.get(profile);
        if prior.is_none() {
            // Ingest on first open: identity fields stay unknown
            // (blank) until a record proves build/config.
            let record = json!({
                "profile": profile,
                "build_id": "",
                "config_hash": "",
                "source": "panel-ingest",
                "mtime_unix": mtime,
                "ts_unix": now,
            });
            match harness::append_jsonl(&ledger_path, &record) {
                Ok(()) => lines.push(format!(
                    "  ingested {profile} into {} (build/config unknown — recorded blank, not assumed current)",
                    ledger_path.display()
                )),
                Err(e) => lines.push(format!("  profile ledger append failed: {e}")),
            }
        }
        let build_id = prior.map(|v| str_field(v, "build_id")).unwrap_or_default();
        let config_hash = prior
            .map(|v| str_field(v, "config_hash"))
            .unwrap_or_default();
        let regressions_known = prior.is_some_and(|v| v.get("regressions").is_some());
        if !regressions_known {
            lines.push(format!(
                "  {profile}: regression count unknown (no ledger record attributes regressions to a change); engine row carries 0 as 'none recorded', not 'none measured'"
            ));
        }
        records.push(ProfileIngestion {
            profile: profile.clone(),
            build_id,
            current_build_id: current_build.clone(),
            age_days: age_days(now, *mtime),
            max_age_days: PROFILE_MAX_AGE_DAYS,
            config_matches: !config_hash.is_empty() && config_hash == current_config_hash,
            regressions: prior.map(|v| u64_field(v, "regressions")).unwrap_or(0),
            misattributed_regressions: prior
                .map(|v| u64_field(v, "misattributed_regressions"))
                .unwrap_or(0),
            ingested: true,
        });
    }
    // Ledger profiles whose artifact is gone: still audited, age
    // from the ingestion timestamp, named as missing on disk.
    for (profile, value) in &by_profile {
        if seen.contains(profile) {
            continue;
        }
        lines.push(format!(
            "  {profile}: in the ingestion ledger but the artifact is not on disk anymore"
        ));
        let config_hash = str_field(value, "config_hash");
        records.push(ProfileIngestion {
            profile: profile.clone(),
            build_id: str_field(value, "build_id"),
            current_build_id: current_build.clone(),
            age_days: age_days(now, u64_field(value, "ts_unix")),
            max_age_days: PROFILE_MAX_AGE_DAYS,
            config_matches: !config_hash.is_empty() && config_hash == current_config_hash,
            regressions: u64_field(value, "regressions"),
            misattributed_regressions: u64_field(value, "misattributed_regressions"),
            ingested: true,
        });
    }
    lines.extend(profile_ingestion_lines(&records));
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "measured profiles",
            &ledger_path,
            "profile artifacts under .termed/profiles/, perf.data / flamegraph.svg / *.cpuprofile at the root, or target/criterion/*/new/estimates.json — ingested here on first open",
        ));
    }
    lines.push(format!(
        "profile ledger: {} ({} prior record(s)); build/config/regression attribution comes only from records there",
        ledger_path.display(),
        ledger.values.len()
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cents_value_round_trips_format() {
        assert_eq!(parse_cents_value("$5.00"), Some(500));
        assert_eq!(parse_cents_value("$0.05"), Some(5));
        assert_eq!(parse_cents_value("5.00"), None);
        assert_eq!(parse_cents_value("$5"), None);
        assert_eq!(parse_cents_value("$x.00"), None);
    }

    #[test]
    fn secret_path_matches_components_only() {
        assert!(secret_path("/home/u/.ssh"));
        assert!(secret_path("/home/u/proj/.env"));
        assert!(secret_path("C:\\Users\\u\\.aws\\credentials"));
        assert!(!secret_path("/home/u/credentialism"));
        assert!(!secret_path("/home/u/proj/src"));
    }

    #[test]
    fn root_widened_only_for_ancestors() {
        assert!(root_widened("/home/u", "/home/u/proj"));
        assert!(root_widened("/home/u/", "/home/u/proj"));
        assert!(!root_widened("/home/u/proj", "/home/u/proj"));
        assert!(!root_widened("/home/u/proj", "/home/u"));
        assert!(!root_widened("/home/u/proj2", "/home/u/proj"));
    }

    #[test]
    fn age_days_whole_days() {
        assert_eq!(age_days(86_400 * 3, 0), 3);
        assert_eq!(age_days(10, 20), 0);
    }

    fn charge(server: &str, id: &str, cents: u64) -> RawCharge {
        RawCharge {
            id: id.to_string(),
            server: server.to_string(),
            cents,
            source: "router".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn aggregate_charges_nets_and_names_duplicates() {
        let mut refunded = charge("fs", "a", 300);
        refunded.refund_cents = 50;
        refunded.credit_cents = 25;
        let mut unattributed = charge("unknown (unattributed)", "", 40);
        unattributed.unattributed = true;
        let router = vec![refunded, charge("fs", "a", 300), unattributed];
        let meter = vec![charge("fs", "a", 525)];
        let servers = vec!["fs".to_string(), "unknown (unattributed)".to_string()];
        let rows = aggregate_charges(&servers, &router, &meter, &|_| 500);
        assert_eq!(rows[0].charged_cents, 600);
        assert_eq!(rows[0].ledger_cents, 525);
        assert_eq!(rows[0].duplicate_charges, 1);
        assert_eq!(rows[0].refunds_cents, 50);
        assert_eq!(rows[0].credits_applied_cents, 25);
        assert_eq!(rows[1].unattributed_cents, 40);
        assert_eq!(rows[1].ceiling_cents, 500);
    }

    #[test]
    fn raw_charge_flags_unattributed_and_secret() {
        let value = json!({"cents": 10, "contains_secret": true, "estimated": true});
        let parsed = raw_charge(&value, "router").unwrap();
        assert_eq!(parsed.server, "unknown (unattributed)");
        assert!(parsed.unattributed);
        assert!(parsed.contains_secret);
        assert!(parsed.estimated);
        assert_eq!(parsed.source, "router");
        assert!(raw_charge(&json!([1, 2]), "router").is_none());
    }
}
