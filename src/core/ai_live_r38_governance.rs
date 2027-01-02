//! UE round 38 packet P4: live-input adapters for the A2A governance,
//! warning burn-down, and settings-preset spines (UE-548, 553, 559,
//! 560, 568, 572, 573, 579, 580, 588; top-up UE-592, 593). Their panels were fed `&[]`
//! zero-state (UE-553/559/560/568/572/573/579/580/588) or, for
//! UE-548, the round-34 ledger adapter without the settings/orphan
//! cross-checks. This module feeds the existing engines
//! (`ai_verdict`, `ai_closure`, `ai_continuity`) from real state,
//! reusing round 35's [`LiveInputs`] gathered once by the handler:
//!
//! - configured A2A peers read from the real settings files
//!   (`agent.ai.a2a.peers`: id, name, endpoint, enabled, authority
//!   ceiling, advertised skills) — `LiveInputs` carries no peer list,
//!   so the files the handler already names are the source, and the
//!   source file is named per peer;
//! - agent cards on disk under `<workspace>/.termed/agent-cards/*.json`
//!   (age from file mtime, claimed skills/capabilities from the card
//!   body, signature presence from a `signature`/`signatures` field);
//! - the live roster/contracts and AI policy settings (contract
//!   deadline, stall timeout, approval/subdelegation rows), which
//!   change schedules, budgets, and verdicts below;
//! - real build warnings parsed from recent task output plus the
//!   persisted warnings ledger, against the stored warning-budget
//!   ratchet (`orchestration-warning-budget.json`, UE-459);
//! - real preset definitions: the built-in autonomy / verification /
//!   budget presets in `crate::config`, expanded by actually applying
//!   each preset to a default `AiConfig` and diffing its settings
//!   rows — never a hand-written assignment table — plus any user
//!   presets defined in the settings files (`agent.ai.presets` or a
//!   top-level `presets` object), whose unknown keys are named;
//! - persisted ledgers under `<workspace>/.termed/`, one JSON object
//!   per line: `a2a-drills.jsonl` (UE-548, round 34),
//!   `a2a-agent-cards.jsonl` (card fetch records, UE-553/573),
//!   `a2a-drill-executions.jsonl` (UE-568),
//!   `a2a-heartbeat-drift.jsonl` (measured drift, UE-572) alongside
//!   round 34's `a2a-heartbeats.jsonl` (missed-beat counts),
//!   `a2a-drill-harness.jsonl` (UE-588), and
//!   `warning-burndown.jsonl` (UE-559/579 queue + first-seen
//!   baselines, established on first open like the warning budget).
//!
//! Honesty rules match ai_live_a2a / ai_live_r37_*: an absent ledger
//! is an honest empty state naming the path and what populates it;
//! malformed lines are counted, never dropped silently; quantities
//! nobody measured (card age before any fetch, heartbeat drift/skew
//! before any measurement, a warning class's owner before anyone
//! claims it) are named unknown and fed fail-closed or not fed to
//! the engine at all — never dressed up as measured. Append helpers
//! are the writers delegation execution records through. Nothing
//! here delegates, trusts a card, or applies a preset; panels
//! decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::AgentStatus;
use super::ai_closure::{
    burndown_feed_lines, card_fetch_lines, drill_execution_lines, heartbeat_drift_lines,
    preset_registry_lines, BurndownFeed, CardFetch, DrillExecution, HeartbeatDrift, PresetRegistry,
};
use super::ai_continuity::{
    card_key_rotation_lines, drill_harness_lines, heartbeat_lifecycle_lines, CardKeyRotation,
    DrillHarness, HeartbeatLifecycle,
};
use super::ai_governance::parse_build_warnings;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_verdict::{
    agent_card_lines, preset_compiler_lines, warning_burndown_lines, AgentCard, PresetAssignment,
    WarningQueueItem,
};

/// The five faults every delegation contract must survive (UE-548's
/// engine list, mirrored here for owed-drill accounting).
const DRILL_FAULTS: [&str; 5] = [
    "duplicate_delivery",
    "child_crash",
    "cancellation",
    "budget_exhaustion",
    "approval_expiry",
];

/// Agent-card freshness policy: a fetched card older than this is
/// stale and must be re-fetched before delegation trusts it. Named
/// in every card panel so the constant is never a hidden input.
const CARD_MAX_AGE_HOURS: u64 = 24;

// ---------- persisted ledgers (.termed/) ----------

pub fn agent_cards_path(root: &Path) -> PathBuf {
    harness::store_path(root, "a2a-agent-cards.jsonl")
}
pub fn agent_cards_dir(root: &Path) -> PathBuf {
    harness::termed_dir(root).join("agent-cards")
}
pub fn drill_executions_path(root: &Path) -> PathBuf {
    harness::store_path(root, "a2a-drill-executions.jsonl")
}
pub fn heartbeat_drift_path(root: &Path) -> PathBuf {
    harness::store_path(root, "a2a-heartbeat-drift.jsonl")
}
pub fn drill_harness_path(root: &Path) -> PathBuf {
    harness::store_path(root, "a2a-drill-harness.jsonl")
}
pub fn warning_burndown_path(root: &Path) -> PathBuf {
    harness::store_path(root, "warning-burndown.jsonl")
}

// ---------- ledger writers (delegation execution records here) ----------

/// Record one agent-card fetch verification (UE-553/573 audit these).
/// `record` carries peer, card_url, endpoint_url, signature_valid,
/// key_matches, plaintext, redirected, redirect_origin_matches,
/// trusted, signed, claimed_capabilities, negotiated_capabilities,
/// payment_approved; `fetched_unix` is stamped here.
pub fn record_agent_card_fetch(root: &Path, record: &Value) -> Result<(), String> {
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("fetched_unix".into(), harness::now_unix().into());
    }
    harness::append_jsonl(&agent_cards_path(root), &record)
}

/// Record one delegation drill execution verdict (UE-568).
pub fn record_drill_execution(root: &Path, record: &Value) -> Result<(), String> {
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("ran_unix".into(), harness::now_unix().into());
    }
    harness::append_jsonl(&drill_executions_path(root), &record)
}

/// Record one measured heartbeat-drift sample (UE-572).
pub fn record_heartbeat_drift(root: &Path, record: &Value) -> Result<(), String> {
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("measured_unix".into(), harness::now_unix().into());
    }
    harness::append_jsonl(&heartbeat_drift_path(root), &record)
}

/// Record one drill-harness run report (UE-588).
pub fn record_drill_harness_run(root: &Path, record: &Value) -> Result<(), String> {
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("reported_unix".into(), harness::now_unix().into());
    }
    harness::append_jsonl(&drill_harness_path(root), &record)
}

/// Record a warning burn-down queue entry (UE-559): owner,
/// disposition (wire/delete/keep_with_reason), deadline_days.
pub fn record_warning_queue_entry(root: &Path, record: &Value) -> Result<(), String> {
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("queued_unix".into(), harness::now_unix().into());
    }
    harness::append_jsonl(&warning_burndown_path(root), &record)
}

// ---------- small JSON field readers ----------

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u(row: &Value, key: &str) -> u64 {
    row.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn opt_b(row: &Value, key: &str) -> Option<bool> {
    row.get(key).and_then(Value::as_bool)
}
fn str_list(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Ledger source note: absent / malformed / record count, always
/// naming the path and what populates it. Never a fake row.
fn ledger_note(path: &Path, read: &harness::JsonlRead, populates: &str) -> String {
    if !read.present {
        format!(
            "ledger {} absent — {populates}; nothing invented in its place",
            path.display()
        )
    } else if read.malformed > 0 {
        format!(
            "ledger {}: {} record(s), {} malformed line(s) counted, file left untouched",
            path.display(),
            read.values.len(),
            read.malformed
        )
    } else {
        format!("ledger {}: {} record(s)", path.display(), read.values.len())
    }
}

/// Live settings-row value by id ("" when the row is absent).
fn setting_value<'a>(inputs: &'a LiveInputs, id: &str) -> &'a str {
    inputs
        .settings_rows
        .iter()
        .find(|row| row.id == id)
        .map(|row| row.value.as_str())
        .unwrap_or("")
}

// ---------- configured A2A peers from the real settings files ----------

/// One configured A2A peer as the settings files carry it, with the
/// file it came from named so provenance is never guessed.
#[derive(Clone, Debug, Default)]
struct ConfiguredPeer {
    id: String,
    name: String,
    endpoint: String,
    enabled: bool,
    ceiling: String,
    skills: Vec<String>,
    source: String,
}

/// Peers from `agent.ai.a2a.peers` in each settings file. First file
/// wins per peer id (workspace file precedes the user file in
/// `LiveInputs::settings_files`); later duplicates are named, not
/// silently merged. Unparseable files are named and left untouched.
fn configured_peers(inputs: &LiveInputs) -> (Vec<ConfiguredPeer>, Vec<String>) {
    let mut peers: Vec<ConfiguredPeer> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for path in &inputs.settings_files {
        let Ok(text) = std::fs::read_to_string(path) else {
            notes.push(format!("settings file {} absent", path.display()));
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            notes.push(format!(
                "settings file {} is not valid JSON — left untouched, peers not read from it",
                path.display()
            ));
            continue;
        };
        let Some(list) = value
            .pointer("/agent/ai/a2a/peers")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for entry in list {
            let peer = ConfiguredPeer {
                id: s(entry, "id"),
                name: s(entry, "name"),
                endpoint: s(entry, "endpoint"),
                // A2aPeerConfig defaults enabled=true when absent.
                enabled: entry
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                ceiling: s(entry, "authority_ceiling"),
                skills: str_list(entry, "skills"),
                source: path.display().to_string(),
            };
            if peer.id.trim().is_empty() {
                notes.push(format!(
                    "peer entry with no id in {} — named, not guessed",
                    path.display()
                ));
                continue;
            }
            if peers.iter().any(|p| p.id == peer.id) {
                notes.push(format!(
                    "peer {} also defined in {} — first definition (workspace before user) wins",
                    peer.id, peer.source
                ));
                continue;
            }
            peers.push(peer);
        }
    }
    (peers, notes)
}

/// Latest card-fetch record per peer from `a2a-agent-cards.jsonl`,
/// plus how many older records it superseded.
fn latest_card_fetches(
    inputs: &LiveInputs,
) -> (BTreeMap<String, Value>, usize, harness::JsonlRead) {
    let read = harness::read_jsonl(&agent_cards_path(&inputs.root));
    let mut latest: BTreeMap<String, Value> = BTreeMap::new();
    let mut superseded = 0usize;
    for row in &read.values {
        let peer = s(row, "peer");
        if peer.trim().is_empty() {
            continue;
        }
        if latest.insert(peer, row.clone()).is_some() {
            superseded += 1;
        }
    }
    (latest, superseded, read)
}

/// One agent card found on disk under `.termed/agent-cards/`.
#[derive(Clone, Debug, Default)]
struct DiskCard {
    /// File stem — the peer id the card was saved under.
    peer: String,
    name: String,
    url: String,
    claimed: Vec<String>,
    signed: bool,
    age_hours: u64,
}

/// Scan `.termed/agent-cards/*.json`. Claimed capabilities come from
/// the card body's `skills`/`capabilities` arrays (entries may be
/// strings or objects with `id`/`name`); signature presence from a
/// non-empty `signature`/`signatures` field; age from file mtime.
/// Malformed card files are counted and named, never dropped.
fn disk_cards(inputs: &LiveInputs) -> (Vec<DiskCard>, Vec<String>) {
    let dir = agent_cards_dir(&inputs.root);
    let mut cards = Vec::new();
    let mut notes = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (cards, notes);
    };
    let now = harness::now_unix();
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let peer = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();
        let Ok(text) = std::fs::read_to_string(&path) else {
            notes.push(format!(
                "agent card {} unreadable — counted, skipped",
                path.display()
            ));
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            notes.push(format!(
                "agent card {} is not valid JSON — counted, left untouched",
                path.display()
            ));
            continue;
        };
        let mut claimed = Vec::new();
        for key in ["skills", "capabilities"] {
            if let Some(items) = value.get(key).and_then(Value::as_array) {
                for item in items {
                    match item {
                        Value::String(text) => claimed.push(text.clone()),
                        Value::Object(_) => {
                            let label = s(item, "id");
                            claimed.push(if label.is_empty() {
                                s(item, "name")
                            } else {
                                label
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        claimed.retain(|cap| !cap.trim().is_empty());
        let signed = ["signature", "signatures"]
            .iter()
            .any(|key| match value.get(key) {
                Some(Value::String(text)) => !text.trim().is_empty(),
                Some(Value::Array(items)) => !items.is_empty(),
                Some(Value::Object(map)) => !map.is_empty(),
                _ => false,
            });
        let age_hours = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|since| now.saturating_sub(since.as_secs()) / 3600)
            .unwrap_or(0);
        cards.push(DiskCard {
            peer,
            name: s(&value, "name"),
            url: {
                let url = s(&value, "url");
                if url.is_empty() {
                    s(&value, "endpoint")
                } else {
                    url
                }
            },
            claimed,
            signed,
            age_hours,
        });
    }
    (cards, notes)
}

// ---------- UE-548 delegation failure-injection drills ----------

/// UE-548: drill verdicts from the persisted `a2a-drills.jsonl`
/// (round 34 adapter) plus the cross-checks it lacked: drill records
/// naming contracts that no longer exist (orphans), the exact
/// undrilled fault matrix per live contract, and the settings that
/// govern drilling (contract deadline, approval gate). No drill
/// result is ever fabricated — an empty ledger names every fault
/// still owed per contract.
pub fn failure_drills_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = super::ai_live_a2a::drills_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let live_ids: BTreeSet<&str> = inputs.contracts.iter().map(|c| c.id.as_str()).collect();
    let mut drilled: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut orphans: BTreeSet<String> = BTreeSet::new();
    for row in &read.values {
        let contract = s(row, "contract");
        let fault = s(row, "fault").trim().to_ascii_lowercase();
        if contract.trim().is_empty() {
            continue;
        }
        if !live_ids.contains(contract.as_str()) {
            orphans.insert(contract.clone());
        }
        drilled.entry(contract).or_default().insert(fault);
    }
    let mut lines = vec![harness::panel_header(
        "delegation failure drills (UE-548)",
        &[
            ("contracts", inputs.contracts.len()),
            ("drill records", read.values.len()),
            ("orphan contracts", orphans.len()),
        ],
    )];
    lines.push(format!(
        "settings governing drills: contract deadline {}s, approval gate {}, subdelegation {}",
        inputs.policy.contract_deadline_secs,
        setting_value(inputs, "a2a_approval"),
        setting_value(inputs, "a2a_subdelegation"),
    ));
    for contract in &inputs.contracts {
        let faced = drilled.get(&contract.id);
        let owed: Vec<&str> = DRILL_FAULTS
            .iter()
            .filter(|fault| faced.is_none_or(|set| !set.contains(**fault)))
            .copied()
            .collect();
        if owed.is_empty() {
            lines.push(format!(
                "contract {} ({:?}, agent {}): all {} faults drilled",
                contract.id,
                contract.state,
                contract.agent_id,
                DRILL_FAULTS.len()
            ));
        } else {
            lines.push(format!(
                "contract {} ({:?}, agent {}): owes {} drill(s): {}",
                contract.id,
                contract.state,
                contract.agent_id,
                owed.len(),
                owed.join(", ")
            ));
        }
    }
    if inputs.contracts.is_empty() {
        lines.push(
            "no live contracts — seed a delegation contract and its owed drills list here".into(),
        );
    }
    for orphan in &orphans {
        lines.push(format!(
            "orphan drill record(s) for contract {orphan} — no such live contract; verdict kept, trust not transferred"
        ));
    }
    lines.extend(super::ai_live_a2a::failure_drill_lines(
        &inputs.root,
        &inputs.contracts,
    ));
    lines.push(ledger_note(
        &path,
        &read,
        "failure-injection drill results append here (contract/fault/applied_once/budget_respected/provenance_kept/recovered)",
    ));
    lines
}

// ---------- UE-553 agent-card freshness and trust ----------

/// UE-553: one card row per enabled configured peer, merged from the
/// latest fetch record (age from `fetched_unix`, claimed vs
/// negotiated capabilities, signature, payment approval), else the
/// on-disk card (age from mtime, claimed skills, signature
/// presence), else the settings advertisement alone — in which case
/// age and signature are unknown, fed fail-closed (unsigned, no
/// negotiated capabilities) and named as unknown, never invented.
/// Disabled peers and fetch records for unconfigured peers are
/// named, not judged. A peer whose ceiling claims payment authority
/// needs a recorded payment approval to be trusted.
pub fn agent_cards_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (peers, mut notes) = configured_peers(inputs);
    let (fetches, superseded, fetch_read) = latest_card_fetches(inputs);
    let (disk, disk_notes) = disk_cards(inputs);
    notes.extend(disk_notes);
    let now = harness::now_unix();
    let mut cards: Vec<AgentCard> = Vec::new();
    let mut unknown_age = 0usize;
    for peer in peers.iter().filter(|peer| peer.enabled) {
        let disk_card = disk.iter().find(|card| card.peer == peer.id);
        let (age_hours, claimed, negotiated, signed, payment_approved) =
            if let Some(fetch) = fetches.get(&peer.id) {
                let fetched = u(fetch, "fetched_unix");
                let age = if fetched > 0 {
                    now.saturating_sub(fetched) / 3600
                } else if let Some(card) = disk_card {
                    card.age_hours
                } else {
                    unknown_age += 1;
                    0
                };
                let claimed = {
                    let from_fetch = str_list(fetch, "claimed_capabilities");
                    if from_fetch.is_empty() {
                        peer.skills.clone()
                    } else {
                        from_fetch
                    }
                };
                (
                    age,
                    claimed,
                    str_list(fetch, "negotiated_capabilities"),
                    b(fetch, "signed") || b(fetch, "signature_valid"),
                    b(fetch, "payment_approved"),
                )
            } else if let Some(card) = disk_card {
                (
                    card.age_hours,
                    if card.claimed.is_empty() {
                        peer.skills.clone()
                    } else {
                        card.claimed.clone()
                    },
                    Vec::new(),
                    card.signed,
                    false,
                )
            } else {
                unknown_age += 1;
                (0, peer.skills.clone(), Vec::new(), false, false)
            };
        cards.push(AgentCard {
            agent: if peer.name.trim().is_empty() {
                peer.id.clone()
            } else {
                format!("{} ({})", peer.id, peer.name)
            },
            age_hours,
            max_age_hours: CARD_MAX_AGE_HOURS,
            claimed_capabilities: claimed,
            negotiated_capabilities: negotiated,
            claims_payment_authority: peer.ceiling.eq_ignore_ascii_case("payment"),
            payment_approved,
            signed,
        });
    }
    let disabled: Vec<&str> = peers
        .iter()
        .filter(|peer| !peer.enabled)
        .map(|peer| peer.id.as_str())
        .collect();
    let unconfigured: Vec<&str> = fetches
        .keys()
        .filter(|peer| !peers.iter().any(|p| &p.id == *peer))
        .map(|peer| peer.as_str())
        .collect();
    let mut lines = vec![harness::panel_header(
        "A2A agent-card freshness and trust (UE-553)",
        &[
            ("configured peers", peers.len()),
            ("enabled", cards.len()),
            ("fetch records", fetch_read.values.len()),
            ("cards on disk", disk.len()),
        ],
    )];
    lines.push(format!(
        "freshness policy: card older than {CARD_MAX_AGE_HOURS}h is stale; approval gate {} (settings)",
        setting_value(inputs, "a2a_approval")
    ));
    if peers.is_empty() {
        lines.push(
            "no A2A peers configured — add agent.ai.a2a.peers to a settings file and their cards are judged here; no card is invented"
                .into(),
        );
    }
    for peer in &peers {
        lines.push(format!(
            "peer {} from {}: endpoint {}, ceiling {}, {} advertised skill(s){}",
            peer.id,
            peer.source,
            if peer.endpoint.trim().is_empty() {
                "unknown (none configured)"
            } else {
                peer.endpoint.as_str()
            },
            if peer.ceiling.trim().is_empty() {
                "unknown"
            } else {
                peer.ceiling.as_str()
            },
            peer.skills.len(),
            if peer.enabled { "" } else { ", disabled" }
        ));
    }
    for card in &disk {
        lines.push(format!(
            "card on disk for {}: name {}, url {}, {} claimed capability(ies), {}h old, signature {}",
            card.peer,
            if card.name.trim().is_empty() {
                "unknown"
            } else {
                card.name.as_str()
            },
            if card.url.trim().is_empty() {
                "unknown"
            } else {
                card.url.as_str()
            },
            card.claimed.len(),
            card.age_hours,
            if card.signed { "present" } else { "absent" }
        ));
    }
    if unknown_age > 0 {
        lines.push(format!(
            "{unknown_age} card(s) have unknown age/signature (no fetch record, no card on disk) — fed fail-closed as unsigned with no negotiated capabilities"
        ));
    }
    if !disabled.is_empty() {
        lines.push(format!(
            "disabled peer(s) not judged for trust: {}",
            disabled.join(", ")
        ));
    }
    if !unconfigured.is_empty() {
        lines.push(format!(
            "fetch record(s) for unconfigured peer(s), kept as evidence, not trusted: {}",
            unconfigured.join(", ")
        ));
    }
    if superseded > 0 {
        lines.push(format!(
            "{superseded} older fetch record(s) superseded by the latest per peer"
        ));
    }
    lines.extend(agent_card_lines(&cards));
    lines.extend(notes);
    lines.push(ledger_note(
        &agent_cards_path(&inputs.root),
        &fetch_read,
        "card fetch verifications append here via record_agent_card_fetch",
    ));
    lines.push(format!(
        "cards on disk: {} (save a fetched card as <peer>.json there)",
        agent_cards_dir(&inputs.root).display()
    ));
    lines
}

// ---------- UE-568 delegation drill execution verdict ----------

/// UE-568: execution verdicts from `a2a-drill-executions.jsonl`
/// only — a drill recorded in the UE-548 ledger but with no
/// execution record is named as unverdicted, never promoted to
/// "survived". A record that omits its recovery budget is judged
/// against the stall timeout from settings (named), so the setting
/// changes the verdict. Contracts × faults with neither record are
/// listed as owed.
pub fn drill_execution_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = drill_executions_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let stall_budget_ms = inputs.policy.stall_secs.saturating_mul(1000);
    let mut budget_from_settings = 0usize;
    let records: Vec<DrillExecution> = read
        .values
        .iter()
        .map(|row| {
            let budget = u(row, "recovery_budget_ms");
            if budget == 0 {
                budget_from_settings += 1;
            }
            DrillExecution {
                drill: s(row, "drill"),
                fault: s(row, "fault"),
                injected: b(row, "injected"),
                detected: b(row, "detected"),
                recovered: b(row, "recovered"),
                recovery_ms: u(row, "recovery_ms"),
                recovery_budget_ms: if budget == 0 { stall_budget_ms } else { budget },
                side_effects_leaked: u(row, "side_effects_leaked"),
                ran_in_sandbox: b(row, "ran_in_sandbox"),
            }
        })
        .collect();
    // Cross-reference the UE-548 drill ledger: recorded ≠ executed.
    let drills_read = harness::read_jsonl(&super::ai_live_a2a::drills_path(&inputs.root));
    let executed: BTreeSet<String> = records.iter().map(|r| r.drill.clone()).collect();
    let mut unverdicted: BTreeSet<String> = BTreeSet::new();
    let mut recorded: BTreeSet<(String, String)> = BTreeSet::new();
    for row in &drills_read.values {
        let contract = s(row, "contract");
        let fault = s(row, "fault").trim().to_ascii_lowercase();
        if contract.trim().is_empty() {
            continue;
        }
        recorded.insert((contract.clone(), fault.clone()));
        let key = format!("{contract}:{fault}");
        if !executed.contains(&key) && !executed.contains(&contract) {
            unverdicted.insert(key);
        }
    }
    let mut lines = vec![harness::panel_header(
        "delegation drill execution verdict (UE-568)",
        &[
            ("execution records", records.len()),
            ("drill records (UE-548)", drills_read.values.len()),
            ("contracts", inputs.contracts.len()),
        ],
    )];
    if budget_from_settings > 0 {
        lines.push(format!(
            "{budget_from_settings} record(s) carried no recovery budget — judged against the stall timeout {}s from settings",
            inputs.policy.stall_secs
        ));
    }
    for key in &unverdicted {
        lines.push(format!(
            "unverdicted: {key} has a UE-548 drill record but no execution verdict — planned/recorded is not survived"
        ));
    }
    let mut owed = 0usize;
    for contract in &inputs.contracts {
        for fault in DRILL_FAULTS {
            if !recorded.contains(&(contract.id.clone(), fault.to_string())) {
                owed += 1;
            }
        }
    }
    if owed > 0 {
        lines.push(format!(
            "{owed} contract fault(s) have neither a drill record nor an execution verdict (see UE-548 owed matrix)"
        ));
    }
    if records.is_empty() {
        lines.push(
            "no drill executions recorded yet — run a drill in the sandbox and record its verdict; nothing is marked survived without one"
                .into(),
        );
    }
    lines.extend(drill_execution_lines(&records));
    lines.push(ledger_note(
        &path,
        &read,
        "drill execution verdicts append here via record_drill_execution (drill/fault/injected/detected/recovered/recovery_ms/side_effects_leaked/ran_in_sandbox)",
    ));
    lines
}

// ---------- UE-572 heartbeat timer drift and escalation ----------

/// UE-572: measured drift records from `a2a-heartbeat-drift.jsonl`
/// are the only rows fed to the engine — drift and clock skew nobody
/// measured are named unknown, never zero-filled into an "OK".
/// Peers/roster agents without a measurement are listed with their
/// real schedule (expected interval = stall timeout / 3 from
/// settings, the UE-552 rule) and real missed-beat counts from
/// round 34's `a2a-heartbeats.jsonl`. A measured record that omits
/// its escalation threshold is judged at stall/interval beats; one
/// that omits its skew bound at half the scheduled interval (both
/// named, both settings-derived).
pub fn heartbeat_drift_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = heartbeat_drift_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let scheduled_ms = (inputs.policy.stall_secs.saturating_mul(1000) / 3).max(1);
    let mut derived_thresholds = 0usize;
    let records: Vec<HeartbeatDrift> = read
        .values
        .iter()
        .map(|row| {
            let scheduled = {
                let value = u(row, "scheduled_interval_ms");
                if value == 0 {
                    scheduled_ms
                } else {
                    value
                }
            };
            let threshold = u(row, "escalation_threshold");
            if threshold == 0 {
                derived_thresholds += 1;
            }
            let max_skew = u(row, "max_skew_ms");
            HeartbeatDrift {
                peer: s(row, "peer"),
                scheduled_interval_ms: scheduled,
                actual_interval_ms: u(row, "actual_interval_ms"),
                missed_beats: u(row, "missed_beats"),
                escalation_threshold: if threshold == 0 {
                    (inputs.policy.stall_secs.saturating_mul(1000) / scheduled).max(1)
                } else {
                    threshold
                },
                escalation_fired: b(row, "escalation_fired"),
                clock_skew_ms: u(row, "clock_skew_ms"),
                max_skew_ms: if max_skew == 0 {
                    (scheduled / 2).max(1)
                } else {
                    max_skew
                },
                consecutive_misses: u(row, "consecutive_misses"),
                backoff_applied: b(row, "backoff_applied"),
            }
        })
        .collect();
    // Real missed-beat counts from the round-34 heartbeat ledger,
    // latest row per peer.
    let beats_read = harness::read_jsonl(&super::ai_live_a2a::heartbeats_path(&inputs.root));
    let mut missed: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for row in &beats_read.values {
        let peer = s(row, "peer");
        if !peer.trim().is_empty() {
            missed.insert(peer, (u(row, "beats_missed"), s(row, "state")));
        }
    }
    let measured: BTreeSet<&str> = records.iter().map(|r| r.peer.as_str()).collect();
    let (peers, peer_notes) = configured_peers(inputs);
    let mut lines = vec![harness::panel_header(
        "A2A heartbeat timer drift and escalation (UE-572)",
        &[
            ("measured peers", records.len()),
            ("configured peers", peers.len()),
            ("heartbeat records", beats_read.values.len()),
        ],
    )];
    lines.push(format!(
        "schedule from settings: stall timeout {}s, expected interval = stall/3 = {scheduled_ms} ms; contract deadline {}s",
        inputs.policy.stall_secs, inputs.policy.contract_deadline_secs
    ));
    if derived_thresholds > 0 {
        lines.push(format!(
            "{derived_thresholds} measured record(s) carried no escalation threshold — derived as stall/interval from settings; skew bound defaulted to half the interval where absent"
        ));
    }
    // Unmeasured subjects: enabled peers + working roster agents.
    let mut unmeasured: Vec<String> = Vec::new();
    for peer in peers.iter().filter(|peer| peer.enabled) {
        if !measured.contains(peer.id.as_str()) {
            let (missed_beats, state) = missed
                .get(&peer.id)
                .cloned()
                .unwrap_or((0, "unknown".to_string()));
            unmeasured.push(format!(
                "unmeasured: peer {} — drift/skew unknown (no measurement recorded); scheduled {scheduled_ms} ms, {missed_beats} missed beat(s) on record, state {state}",
                peer.id
            ));
        }
    }
    for node in inputs
        .nodes
        .iter()
        .filter(|node| matches!(node.status, AgentStatus::Working))
    {
        if !measured.contains(node.id.as_str()) {
            unmeasured.push(format!(
                "unmeasured: roster agent {} is working — drift/skew unknown; scheduled {scheduled_ms} ms from settings",
                node.id
            ));
        }
    }
    if records.is_empty() && unmeasured.is_empty() {
        lines.push(
            "no enabled peers and no working roster agents — configure a peer or start delegated work and its heartbeat schedule lists here; drift is measured, never assumed"
                .into(),
        );
    }
    lines.extend(unmeasured);
    lines.extend(heartbeat_drift_lines(&records));
    lines.extend(peer_notes);
    lines.push(ledger_note(
        &path,
        &read,
        "measured drift samples append here via record_heartbeat_drift (peer/scheduled_interval_ms/actual_interval_ms/missed_beats/clock_skew_ms/consecutive_misses/backoff_applied/escalation_fired)",
    ));
    lines.push(ledger_note(
        &super::ai_live_a2a::heartbeats_path(&inputs.root),
        &beats_read,
        "task heartbeat reports append here (UE-532)",
    ));
    lines
}

// ---------- UE-573 agent-card fetch verification ----------

/// UE-573: fetch-verification verdicts from the latest
/// `a2a-agent-cards.jsonl` record per peer. Configured peers with
/// no fetch record are named unfetched with their real configured
/// endpoint (plaintext `http://` endpoints are flagged from the URL
/// itself); signature/key outcomes are never asserted for a fetch
/// that did not happen. Fetch records for unconfigured peers are
/// kept as evidence and named.
pub fn card_fetch_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (peers, mut notes) = configured_peers(inputs);
    let (fetches, superseded, fetch_read) = latest_card_fetches(inputs);
    let records: Vec<CardFetch> = fetches
        .iter()
        .map(|(peer, row)| CardFetch {
            peer: peer.clone(),
            card_url: s(row, "card_url"),
            endpoint_url: s(row, "endpoint_url"),
            signature_valid: b(row, "signature_valid"),
            key_matches: b(row, "key_matches"),
            plaintext: b(row, "plaintext"),
            redirected: b(row, "redirected"),
            redirect_origin_matches: b(row, "redirect_origin_matches"),
            trusted: b(row, "trusted"),
        })
        .collect();
    let mut lines = vec![harness::panel_header(
        "A2A agent-card fetch verification (UE-573)",
        &[
            ("configured peers", peers.len()),
            ("fetched peers", records.len()),
            ("fetch records", fetch_read.values.len()),
        ],
    )];
    if peers.is_empty() && records.is_empty() {
        lines.push(
            "no A2A peers configured and no card fetches recorded — add agent.ai.a2a.peers to a settings file; a card is trusted only as fetched and verified"
                .into(),
        );
    }
    for peer in &peers {
        if fetches.contains_key(&peer.id) {
            continue;
        }
        let endpoint = if peer.endpoint.trim().is_empty() {
            "unknown (none configured)".to_string()
        } else {
            peer.endpoint.clone()
        };
        let plaintext = peer
            .endpoint
            .trim()
            .to_ascii_lowercase()
            .starts_with("http://");
        lines.push(format!(
            "unfetched: peer {} ({}) — endpoint {endpoint}{}; signature/key unknown until a fetch is recorded{}",
            peer.id,
            if peer.enabled { "enabled" } else { "disabled" },
            if plaintext {
                " — PLAINTEXT endpoint: a card fetched from it would be attacker-editable"
            } else {
                ""
            },
            if peer.enabled {
                ""
            } else {
                "; disabled peers are not fetched"
            }
        ));
    }
    for peer in fetches.keys() {
        if !peers.iter().any(|p| &p.id == peer) {
            lines.push(format!(
                "fetch record for unconfigured peer {peer} — verdict below is evidence only, the peer is not delegatable"
            ));
        }
    }
    if superseded > 0 {
        lines.push(format!(
            "{superseded} older fetch record(s) superseded by the latest per peer"
        ));
    }
    lines.extend(card_fetch_lines(&records));
    lines.append(&mut notes);
    lines.push(ledger_note(
        &agent_cards_path(&inputs.root),
        &fetch_read,
        "card fetch verifications append here via record_agent_card_fetch (peer/card_url/endpoint_url/signature_valid/key_matches/plaintext/redirected/redirect_origin_matches/trusted)",
    ));
    lines
}

// ---------- UE-588 drill harness isolation and scheduling ----------

/// UE-588: harness reports from `a2a-drill-harness.jsonl` when they
/// exist; otherwise one derived row aggregated from real state —
/// scheduled = live contracts × the five faults, run = distinct
/// (contract, fault) pairs in the UE-548 ledger, real-state contact
/// = leaked side effects summed from UE-568 execution records,
/// isolation verified only when execution records exist and every
/// one ran in a sandbox, report filed only when an execution record
/// exists. The derived row is labeled derived; overdue here means
/// faults still owed, named as such (no cadence clock is invented).
pub fn drill_harness_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = drill_harness_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let drills_read = harness::read_jsonl(&super::ai_live_a2a::drills_path(&inputs.root));
    let exec_read = harness::read_jsonl(&drill_executions_path(&inputs.root));
    let scheduled = (inputs.contracts.len() * DRILL_FAULTS.len()) as u64;
    let run_pairs: BTreeSet<(String, String)> = drills_read
        .values
        .iter()
        .map(|row| {
            (
                s(row, "contract"),
                s(row, "fault").trim().to_ascii_lowercase(),
            )
        })
        .filter(|(contract, fault)| !contract.trim().is_empty() && !fault.is_empty())
        .collect();
    let leaked: u64 = exec_read
        .values
        .iter()
        .map(|row| u(row, "side_effects_leaked"))
        .sum();
    let isolation_verified =
        !exec_read.values.is_empty() && exec_read.values.iter().all(|row| b(row, "ran_in_sandbox"));
    let derived = DrillHarness {
        harness: "term-ed delegation drill harness (derived from ledgers)".into(),
        drills_scheduled: scheduled,
        drills_run: run_pairs.len() as u64,
        isolation_verified,
        real_state_touched: leaked,
        overdue_drills: scheduled.saturating_sub(run_pairs.len() as u64),
        report_filed: !exec_read.values.is_empty(),
    };
    let mut records: Vec<DrillHarness> = read
        .values
        .iter()
        .map(|row| DrillHarness {
            harness: s(row, "harness"),
            drills_scheduled: u(row, "drills_scheduled"),
            drills_run: u(row, "drills_run"),
            isolation_verified: b(row, "isolation_verified"),
            real_state_touched: u(row, "real_state_touched"),
            overdue_drills: u(row, "overdue_drills"),
            report_filed: b(row, "report_filed"),
        })
        .collect();
    let mut lines = vec![harness::panel_header(
        "drill harness isolation and scheduling (UE-588)",
        &[
            ("harness reports", records.len()),
            ("contracts", inputs.contracts.len()),
            ("drills scheduled (derived)", scheduled as usize),
            ("drills run (derived)", run_pairs.len()),
        ],
    )];
    lines.push(format!(
        "settings: contract deadline {}s bounds a drill run; approval gate {}",
        inputs.policy.contract_deadline_secs,
        setting_value(inputs, "a2a_approval")
    ));
    if records.is_empty() {
        lines.push(
            "no harness report filed yet — the row below is derived from the UE-548/568 ledgers (scheduled = contracts × 5 faults; overdue = faults still owed, no cadence clock invented)"
                .into(),
        );
        if inputs.contracts.is_empty() {
            lines.push(
                "no live contracts — nothing is scheduled until a delegation contract exists"
                    .into(),
            );
        }
        records.push(derived);
    } else {
        lines.push(format!(
            "cross-check (derived): {scheduled} fault(s) scheduled across {} contract(s), {} distinct drill(s) recorded, {leaked} leaked side effect(s) in execution records",
            inputs.contracts.len(),
            run_pairs.len()
        ));
    }
    lines.extend(drill_harness_lines(&records));
    lines.push(ledger_note(
        &path,
        &read,
        "harness run reports append here via record_drill_harness_run (harness/drills_scheduled/drills_run/isolation_verified/real_state_touched/overdue_drills/report_filed)",
    ));
    lines
}

// ---------- warnings: UE-559 burn-down queue / UE-579 feed ----------

/// Warning class for one parsed build warning: the rustc lint code
/// when present, else a keyword class from the message, else
/// `uncoded`. Pure and deterministic so queue entries stay stable.
fn warning_class(code: &str, message: &str) -> String {
    let code = code.trim();
    if !code.is_empty() {
        return code.to_string();
    }
    let lower = message.to_ascii_lowercase();
    for (needle, class) in [
        ("unused", "unused"),
        ("never used", "dead_code"),
        ("dead_code", "dead_code"),
        ("deprecated", "deprecated"),
        ("unreachable", "unreachable"),
        ("does not need to be mutable", "unused_mut"),
        ("variable does not need", "unused_mut"),
    ] {
        if lower.contains(needle) {
            return class.to_string();
        }
    }
    "uncoded".to_string()
}

/// Current warning counts per class from real feeds: recent
/// task/build output plus the persisted warnings ledger, deduped by
/// (file, line, code, message) so overlapping feeds count once.
fn current_warning_counts(inputs: &LiveInputs) -> (BTreeMap<String, u64>, harness::JsonlRead) {
    let ledger = harness::read_jsonl(&super::ai_live_orchestration::warnings_path(&inputs.root));
    let mut raw: Vec<String> = inputs.task_output.clone();
    for row in &ledger.values {
        let message = s(row, "message");
        if !message.is_empty() {
            let path = s(row, "path");
            raw.push(if path.is_empty() {
                format!("warning: {message}")
            } else {
                format!("warning: {message} --> {path}")
            });
        }
    }
    let mut seen: BTreeSet<(String, usize, String, String)> = BTreeSet::new();
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    for warning in parse_build_warnings(&raw.join("\n")) {
        let key = (
            warning.file.clone(),
            warning.line,
            warning.code.clone(),
            warning.message.clone(),
        );
        if seen.insert(key) {
            *counts
                .entry(warning_class(&warning.code, &warning.message))
                .or_insert(0) += 1;
        }
    }
    (counts, ledger)
}

/// Burn-down ledger state: first-seen baseline per class and the
/// latest queue entry (owner/disposition/deadline) per class.
struct BurndownState {
    baselines: BTreeMap<String, (u64, u64)>, // class -> (count, first_seen_unix)
    queue: BTreeMap<String, Value>,          // class -> latest queue entry
    read: harness::JsonlRead,
}

fn burndown_state(inputs: &LiveInputs) -> BurndownState {
    let read = harness::read_jsonl(&warning_burndown_path(&inputs.root));
    let mut baselines: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut queue: BTreeMap<String, Value> = BTreeMap::new();
    for row in &read.values {
        let class = s(row, "warning_class");
        if class.trim().is_empty() {
            continue;
        }
        if s(row, "kind") == "baseline" {
            baselines
                .entry(class)
                .or_insert((u(row, "baseline_count"), u(row, "first_seen_unix")));
        } else {
            queue.insert(class, row.clone());
        }
    }
    BurndownState {
        baselines,
        queue,
        read,
    }
}

/// Establish first-seen baselines for classes that have none (the
/// warning-budget precedent: baseline on first open, ratchet after).
/// Returns notes naming what was written or why it could not be.
fn establish_baselines(
    inputs: &LiveInputs,
    counts: &BTreeMap<String, u64>,
    state: &mut BurndownState,
) -> Vec<String> {
    let mut notes = Vec::new();
    let now = harness::now_unix();
    for (class, count) in counts {
        if state.baselines.contains_key(class) {
            continue;
        }
        let record = serde_json::json!({
            "kind": "baseline",
            "warning_class": class,
            "baseline_count": count,
            "first_seen_unix": now,
        });
        match harness::append_jsonl(&warning_burndown_path(&inputs.root), &record) {
            Ok(()) => {
                state.baselines.insert(class.clone(), (*count, now));
                notes.push(format!(
                    "baseline established for {class} at {count} (first open; only ratchets down)"
                ));
            }
            Err(error) => notes.push(format!(
                "baseline for {class} not persisted: {error} — judged against the current count this open"
            )),
        }
    }
    notes
}

/// Stored total warning budget (UE-459 ratchet), when established.
fn stored_warning_budget(inputs: &LiveInputs) -> Option<u64> {
    let path = super::ai_live_orchestration::warning_budget_path(&inputs.root);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("budget").and_then(Value::as_u64))
}

/// UE-559: burn-down queue over real warning classes. Count is the
/// current parsed count; verified-fixed is baseline minus current
/// (never a claimed number); owner/disposition/deadline come only
/// from queue entries in `warning-burndown.jsonl` — a class nobody
/// claimed is honestly unowned with no disposition. Classes that
/// reached zero stay listed as resolved until their baseline is
/// retired. The static-analysis setting and stored budget are named
/// because they gate whether this queue binds.
pub fn warning_burndown_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (counts, warnings_ledger) = current_warning_counts(inputs);
    let mut state = burndown_state(inputs);
    let mut notes = establish_baselines(inputs, &counts, &mut state);
    let now = harness::now_unix();
    let mut classes: BTreeSet<String> = counts.keys().cloned().collect();
    classes.extend(state.baselines.keys().cloned());
    classes.extend(state.queue.keys().cloned());
    let items: Vec<WarningQueueItem> = classes
        .iter()
        .map(|class| {
            let count = counts.get(class).copied().unwrap_or(0);
            let (baseline, first_seen) =
                state.baselines.get(class).copied().unwrap_or((count, now));
            let entry = state.queue.get(class);
            WarningQueueItem {
                warning_class: class.clone(),
                count,
                disposition: entry.map(|row| s(row, "disposition")).unwrap_or_default(),
                owner: entry.map(|row| s(row, "owner")).unwrap_or_default(),
                age_days: now.saturating_sub(first_seen) / 86_400,
                deadline_days: entry.map(|row| u(row, "deadline_days")).unwrap_or(0),
                verified_fixed: baseline.saturating_sub(count),
            }
        })
        .collect();
    let total: u64 = counts.values().sum();
    let mut lines = vec![harness::panel_header(
        "warning burn-down queue (UE-559)",
        &[
            ("classes", items.len()),
            ("current warnings", total as usize),
            ("queue entries", state.queue.len()),
        ],
    )];
    match stored_warning_budget(inputs) {
        Some(budget) => lines.push(format!(
            "stored warning budget {budget} (UE-459 ratchet) vs {total} current warning(s)"
        )),
        None => lines.push(
            "no stored warning budget yet — open the warning-budget governor to establish the ratchet"
                .into(),
        ),
    }
    if !inputs.policy.verify_static {
        lines.push(
            "static analysis is off in verification settings — this queue is advisory until verify_static is on"
                .into(),
        );
    }
    if counts.is_empty() {
        lines.push(
            "no parseable build warnings in recent task output or the warnings ledger — a clean feed, not a fabricated count; run a build and its warnings queue here"
                .into(),
        );
    }
    lines.extend(warning_burndown_lines(&items));
    lines.append(&mut notes);
    lines.push(ledger_note(
        &warning_burndown_path(&inputs.root),
        &state.read,
        "queue entries append here via record_warning_queue_entry (warning_class/owner/disposition/deadline_days); baselines establish on first open",
    ));
    lines.push(ledger_note(
        &super::ai_live_orchestration::warnings_path(&inputs.root),
        &warnings_ledger,
        "build runs record warnings (path/message) here",
    ));
    lines
}

/// UE-579: feed enforcement per warning class — current count vs
/// first-seen baseline (previous), queued = current count for every
/// class the burn-down ledger holds (baseline or queue entry),
/// resolved-still-queued = baseline minus current while a queue
/// entry remains open, ratchet limit = the baseline itself (a class
/// may never exceed its first-seen count). A class with warnings
/// but no ledger presence after baseline establishment is named as
/// unqueued rather than assumed fed.
pub fn burndown_feed_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (counts, warnings_ledger) = current_warning_counts(inputs);
    let mut state = burndown_state(inputs);
    let mut notes = establish_baselines(inputs, &counts, &mut state);
    let mut classes: BTreeSet<String> = counts.keys().cloned().collect();
    classes.extend(state.baselines.keys().cloned());
    classes.extend(state.queue.keys().cloned());
    let records: Vec<BurndownFeed> = classes
        .iter()
        .map(|class| {
            let current = counts.get(class).copied().unwrap_or(0);
            let baseline = state
                .baselines
                .get(class)
                .map(|(count, _)| *count)
                .unwrap_or(current);
            let in_ledger = state.baselines.contains_key(class) || state.queue.contains_key(class);
            BurndownFeed {
                warning_class: class.clone(),
                warnings: current,
                queued: if in_ledger { current } else { 0 },
                previous_count: baseline,
                current_count: current,
                resolved_still_queued: if state.queue.contains_key(class) {
                    baseline.saturating_sub(current)
                } else {
                    0
                },
                ratchet_limit: baseline,
            }
        })
        .collect();
    let total: u64 = counts.values().sum();
    let mut lines = vec![harness::panel_header(
        "warning burn-down feed enforcement (UE-579)",
        &[
            ("classes", records.len()),
            ("current warnings", total as usize),
            ("baselines", state.baselines.len()),
        ],
    )];
    match stored_warning_budget(inputs) {
        Some(budget) => lines.push(format!(
            "stored warning budget {budget} (UE-459 ratchet) vs {total} current warning(s); per-class ratchet limit is the first-seen baseline"
        )),
        None => lines.push(
            "no stored warning budget yet — per-class ratchet limit is the first-seen baseline; open the warning-budget governor for the total ratchet"
                .into(),
        ),
    }
    if counts.is_empty() && records.is_empty() {
        lines.push(
            "no warnings in the feed and no baselines yet — run a build; its warnings establish baselines and feed the queue, nothing is counted before then"
                .into(),
        );
    }
    lines.extend(burndown_feed_lines(&records));
    lines.append(&mut notes);
    lines.push(ledger_note(
        &warning_burndown_path(&inputs.root),
        &state.read,
        "baselines establish on first open; queue entries append via record_warning_queue_entry",
    ));
    lines.push(ledger_note(
        &super::ai_live_orchestration::warnings_path(&inputs.root),
        &warnings_ledger,
        "build runs record warnings (path/message) here",
    ));
    lines
}

// ---------- presets: UE-560 compiler / UE-580 registry ----------

/// One real preset definition: built-ins expanded by applying the
/// preset to a default `AiConfig` and diffing settings rows;
/// user presets parsed from the settings files.
#[derive(Clone, Debug)]
struct PresetDef {
    name: String,
    description: String,
    audience: String,
    assignments: Vec<(String, String)>,
    registered: bool,
    builtin: bool,
    source: String,
}

/// Rows of a config after applying one preset, keyed by row id.
/// The preset-selector row itself is excluded — it names the preset,
/// it is not a setting the preset sets.
fn applied_rows(
    selector: &str,
    apply: impl Fn(&mut crate::config::AiConfig),
) -> BTreeMap<String, String> {
    let mut config = crate::config::AiConfig::default();
    apply(&mut config);
    config
        .rows()
        .into_iter()
        .filter(|row| row.id != selector)
        .map(|row| (row.id.to_string(), row.value))
        .collect()
}

/// Every built-in AI preset definition, expanded from the real
/// config code. A preset's governed keys are the union of rows any
/// variant in its group moves away from default; its expansion is
/// every governed key at the value applying the preset produces —
/// so the default variant (balanced/standard) expands to its full
/// governed set at default values, never to an empty preset.
/// Descriptions are generated from the expansion itself so they can
/// never drift from what the preset sets.
fn builtin_presets() -> Vec<PresetDef> {
    use crate::config::{AutonomyPreset, BudgetPreset, VerificationPreset};
    let defaults: BTreeMap<String, String> = crate::config::AiConfig::default()
        .rows()
        .into_iter()
        .map(|row| (row.id.to_string(), row.value))
        .collect();
    // (group, label, selector, applied rows) per variant.
    let mut variants: Vec<(&str, &str, &str, BTreeMap<String, String>)> = Vec::new();
    for preset in [
        AutonomyPreset::Cautious,
        AutonomyPreset::Balanced,
        AutonomyPreset::Autonomous,
    ] {
        variants.push((
            "autonomy",
            preset.label(),
            "autonomy_preset",
            applied_rows("autonomy_preset", |config| {
                config.apply_autonomy_preset(preset);
            }),
        ));
    }
    for preset in [
        VerificationPreset::Light,
        VerificationPreset::Standard,
        VerificationPreset::Strict,
    ] {
        variants.push((
            "verification",
            preset.label(),
            "verification_preset",
            applied_rows("verification_preset", |config| {
                config.verification.apply_preset(preset);
            }),
        ));
    }
    for preset in [
        BudgetPreset::Frugal,
        BudgetPreset::Balanced,
        BudgetPreset::Deep,
        BudgetPreset::Uncapped,
    ] {
        variants.push((
            "budget",
            preset.label(),
            "budget_preset",
            applied_rows("budget_preset", |config| {
                config.budget.apply_preset(preset);
            }),
        ));
    }
    // Governed keys per selector: rows some variant moves.
    let mut governed: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for (_, _, selector, rows) in &variants {
        for (key, value) in rows {
            if defaults.get(key) != Some(value) {
                governed.entry(selector).or_default().insert(key.clone());
            }
        }
    }
    variants
        .into_iter()
        .map(|(group, label, selector, rows)| {
            let assignments: Vec<(String, String)> = governed
                .get(selector)
                .map(|keys| {
                    keys.iter()
                        .filter_map(|key| rows.get(key).map(|value| (key.clone(), value.clone())))
                        .collect()
                })
                .unwrap_or_default();
            builtin_def(group, label, selector, assignments)
        })
        .collect()
}

fn builtin_def(
    group: &str,
    label: &str,
    selector: &str,
    assignments: Vec<(String, String)>,
) -> PresetDef {
    let keys: Vec<&str> = assignments.iter().map(|(key, _)| key.as_str()).collect();
    PresetDef {
        name: format!("{group}:{label}"),
        description: if assignments.is_empty() {
            format!(
                "{group} preset '{label}' — the default expansion; sets no knob away from default"
            )
        } else {
            format!(
                "{group} preset '{label}' — expands to {} setting(s): {}",
                assignments.len(),
                keys.join(", ")
            )
        },
        audience: format!("AI settings UI ({selector} row)"),
        assignments,
        registered: true,
        builtin: true,
        source: "crate::config preset definition".to_string(),
    }
}

/// User presets from the settings files (`agent.ai.presets` or a
/// top-level `presets` object). Each value is either a flat
/// key→scalar map or `{description, audience, registered,
/// settings: {key: scalar}}`. Every occurrence is kept — the same
/// name in two files is a duplicate the registry must name.
fn user_presets(inputs: &LiveInputs) -> (Vec<PresetDef>, Vec<String>) {
    let mut defs = Vec::new();
    let mut notes = Vec::new();
    for path in &inputs.settings_files {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            notes.push(format!(
                "settings file {} is not valid JSON — left untouched, user presets not read from it",
                path.display()
            ));
            continue;
        };
        let Some(map) = value
            .pointer("/agent/ai/presets")
            .and_then(Value::as_object)
            .or_else(|| value.get("presets").and_then(Value::as_object))
        else {
            continue;
        };
        for (name, definition) in map {
            let (description, audience, registered, settings) =
                if let Some(inner) = definition.get("settings").and_then(Value::as_object) {
                    (
                        s(definition, "description"),
                        s(definition, "audience"),
                        b(definition, "registered"),
                        inner.clone(),
                    )
                } else if let Some(flat) = definition.as_object() {
                    (String::new(), String::new(), false, flat.clone())
                } else {
                    notes.push(format!(
                        "user preset {name} in {} is not an object — named, not compiled",
                        path.display()
                    ));
                    continue;
                };
            let assignments = settings
                .iter()
                .map(|(key, value)| {
                    let rendered = match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    (key.clone(), rendered)
                })
                .collect();
            defs.push(PresetDef {
                name: name.clone(),
                description,
                audience,
                assignments,
                registered,
                builtin: false,
                source: path.display().to_string(),
            });
        }
    }
    (defs, notes)
}

/// Known settings keys: live row ids, else default-row ids.
fn known_setting_keys(inputs: &LiveInputs) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = inputs
        .settings_rows
        .iter()
        .map(|row| row.id.clone())
        .collect();
    keys.extend(
        inputs
            .default_settings_rows
            .iter()
            .map(|row| row.id.clone()),
    );
    if keys.is_empty() {
        keys = crate::config::AiConfig::default()
            .rows()
            .into_iter()
            .map(|row| row.id.to_string())
            .collect();
    }
    keys
}

/// UE-560: compile the currently selected preset combination —
/// autonomy + verification + budget labels from the live settings
/// rows, each expanded from its real config definition — plus any
/// user presets from the settings files. A `custom` selection
/// compiles the live knob values that differ from default (the real
/// expansion of hand-edited knobs). Unknown keys in user presets
/// are refused by name; conflicts between presets are named, never
/// last-write-wins. Changing a preset in settings changes this
/// panel's compiled output.
pub fn preset_compiler_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let builtins = builtin_presets();
    let (users, notes) = user_presets(inputs);
    let known = known_setting_keys(inputs);
    let live = !inputs.settings_rows.is_empty();
    let selected = |selector: &str| -> String {
        let value = setting_value(inputs, selector);
        if !value.trim().is_empty() {
            return value.trim().to_ascii_lowercase();
        }
        crate::config::AiConfig::default()
            .rows()
            .into_iter()
            .find(|row| row.id == selector)
            .map(|row| row.value.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let mut assignments: Vec<PresetAssignment> = Vec::new();
    let mut chosen: Vec<String> = Vec::new();
    let mut custom_groups: Vec<&str> = Vec::new();
    for (group, selector) in [
        ("autonomy", "autonomy_preset"),
        ("verification", "verification_preset"),
        ("budget", "budget_preset"),
    ] {
        let label = selected(selector);
        chosen.push(format!("{group}={label}"));
        if label == "custom" {
            custom_groups.push(group);
            continue;
        }
        let name = format!("{group}:{label}");
        match builtins.iter().find(|def| def.name == name) {
            Some(def) => {
                for (key, value) in &def.assignments {
                    assignments.push(PresetAssignment {
                        preset: def.name.clone(),
                        key: key.clone(),
                        value: value.clone(),
                        known_key: known.contains(key),
                    });
                }
                if def.assignments.is_empty() {
                    chosen.push(format!("{name} is the default expansion (no knob moves)"));
                }
            }
            None => chosen.push(format!(
                "{name} names no built-in preset — selection not compiled, check settings"
            )),
        }
    }
    if !custom_groups.is_empty() {
        // Custom = hand-edited knobs: compile live values that
        // differ from the default rows, once, under one name.
        let defaults: BTreeMap<&str, &str> = inputs
            .default_settings_rows
            .iter()
            .map(|row| (row.id.as_str(), row.value.as_str()))
            .collect();
        let preset_name = format!("custom ({})", custom_groups.join(", "));
        let mut custom_count = 0usize;
        for row in &inputs.settings_rows {
            if row.id.ends_with("_preset") {
                continue;
            }
            if defaults.get(row.id.as_str()) != Some(&row.value.as_str()) {
                custom_count += 1;
                assignments.push(PresetAssignment {
                    preset: preset_name.clone(),
                    key: row.id.clone(),
                    value: row.value.clone(),
                    known_key: known.contains(&row.id),
                });
            }
        }
        chosen.push(format!(
            "{preset_name} compiles {custom_count} live knob(s) differing from default"
        ));
    }
    for def in &users {
        for (key, value) in &def.assignments {
            assignments.push(PresetAssignment {
                preset: def.name.clone(),
                key: key.clone(),
                value: value.clone(),
                known_key: known.contains(key),
            });
        }
    }
    let mut lines = vec![harness::panel_header(
        "settings preset compiler (UE-560)",
        &[
            ("built-in presets", builtins.len()),
            ("user presets", users.len()),
            ("assignments", assignments.len()),
            ("known keys", known.len()),
        ],
    )];
    lines.push(format!(
        "selected {}: {}",
        if live {
            "from live settings rows"
        } else {
            "from AiConfig defaults (no live settings rows supplied)"
        },
        chosen.join("; ")
    ));
    if users.is_empty() {
        lines.push(
            "no user presets defined in the settings files (agent.ai.presets) — built-ins compile from their real config definitions"
                .into(),
        );
    }
    lines.extend(preset_compiler_lines(&assignments));
    lines.extend(notes);
    lines
}

/// UE-580: registry over every real preset definition — the ten
/// built-ins expanded from config code (settings count and unknown
/// count computed against the live settings-row ids, registered
/// because each is selectable from its preset row) plus user
/// presets from the settings files, duplicates and built-in
/// shadowing kept visible for the engine to refuse.
pub fn preset_registry_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let builtins = builtin_presets();
    let (users, notes) = user_presets(inputs);
    let known = known_setting_keys(inputs);
    let builtin_names: BTreeSet<String> = builtins
        .iter()
        .flat_map(|def| {
            [
                def.name.clone(),
                def.name.split(':').nth(1).unwrap_or_default().to_string(),
            ]
        })
        .collect();
    let mut records: Vec<PresetRegistry> = Vec::new();
    let mut lines = vec![harness::panel_header(
        "settings preset definition registry (UE-580)",
        &[
            ("built-in presets", builtins.len()),
            ("user presets", users.len()),
            ("known keys", known.len()),
        ],
    )];
    for def in builtins.iter().chain(users.iter()) {
        let unknown = def
            .assignments
            .iter()
            .filter(|(key, _)| !known.contains(key))
            .count() as u64;
        lines.push(format!(
            "{} {} [{}]: {}",
            if def.builtin { "built-in" } else { "user" },
            def.name,
            def.source,
            def.description
        ));
        records.push(PresetRegistry {
            preset: def.name.clone(),
            description: def.description.clone(),
            audience: def.audience.clone(),
            settings: def.assignments.len() as u64,
            unknown_settings: unknown,
            shadows_builtin: !def.builtin && builtin_names.contains(&def.name),
            registered: def.registered,
        });
    }
    if users.is_empty() {
        lines.push(
            "no user presets defined in the settings files (agent.ai.presets) — registry holds the built-ins only; a user preset registers with description, audience and known keys or is refused by name"
                .into(),
        );
    }
    lines.extend(preset_registry_lines(&records));
    lines.extend(notes);
    lines
}

// ---------- UE-592 heartbeat timer lifecycle ----------

/// Task states after which no further heartbeat may legitimately
/// arrive; beats recorded after one are a measured timer leak.
fn terminal_task_state(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_lowercase().as_str(),
        "completed"
            | "complete"
            | "closed"
            | "fulfilled"
            | "cancelled"
            | "canceled"
            | "failed"
            | "done"
            | "rejected"
            | "breached"
            | "terminated"
    )
}

#[derive(Default)]
struct BeatTask {
    /// Latest recorded state for the task is terminal.
    closed: bool,
    terminal_seen: bool,
    post_terminal_rows: u64,
    /// Latest row's beat counts (rows are per-task snapshots,
    /// so only the latest counts — summing rows double-counts).
    beats_sent: u64,
    beats_acked: u64,
}

/// Per-peer heartbeat lifecycle facts aggregated from ledger rows.
#[derive(Default)]
struct BeatAgg {
    tasks: BTreeMap<String, BeatTask>,
    rows: usize,
    explicit_started: Option<bool>,
    explicit_stopped: Option<bool>,
    explicit_leaked: u64,
    explicit_escalation: Option<bool>,
    last_state: String,
    last_beat_secs_ago: Option<u64>,
}

impl BeatAgg {
    fn leaked_tasks(&self) -> u64 {
        self.tasks
            .values()
            .filter(|task| task.post_terminal_rows > 0)
            .count() as u64
    }
    /// Every task with a recorded state has closed (and at least
    /// one task exists): only then is stop-on-close judgeable.
    fn beats_sent(&self) -> u64 {
        self.tasks.values().map(|task| task.beats_sent).sum()
    }
    fn beats_acked(&self) -> u64 {
        self.tasks.values().map(|task| task.beats_acked).sum()
    }
    fn all_closed(&self) -> bool {
        !self.tasks.is_empty() && self.tasks.values().all(|task| task.closed)
    }
}

/// Aggregate `a2a-heartbeats.jsonl` rows per peer. Beats sent =
/// explicit `beats_sent`, else received + missed; acked = explicit
/// `beats_acked`, else `beats_received`. Explicit lifecycle fields
/// (`timer_started`, `timer_stopped_on_close`, `leaked_timers`,
/// `escalation_armed`) win when a writer records them; otherwise a
/// leak is measured, never assumed: heartbeat rows arriving after
/// a terminal state for the same task.
fn aggregate_heartbeats(rows: &[Value]) -> BTreeMap<String, BeatAgg> {
    let mut peers: BTreeMap<String, BeatAgg> = BTreeMap::new();
    for row in rows {
        let peer = s(row, "peer");
        if peer.trim().is_empty() {
            continue;
        }
        let agg = peers.entry(peer).or_default();
        agg.rows += 1;
        let received = u(row, "beats_received");
        let missed = u(row, "beats_missed");
        let row_sent = match row.get("beats_sent").and_then(Value::as_u64) {
            Some(sent) => sent,
            None => received + missed,
        };
        let row_acked = row
            .get("beats_acked")
            .and_then(Value::as_u64)
            .unwrap_or(received);
        if let Some(v) = opt_b(row, "timer_started") {
            agg.explicit_started = Some(v);
        }
        if let Some(v) = opt_b(row, "timer_stopped_on_close")
            .or_else(|| opt_b(row, "timer_stopped"))
        {
            agg.explicit_stopped = Some(v);
        }
        agg.explicit_leaked = agg.explicit_leaked.max(u(row, "leaked_timers"));
        if let Some(v) = opt_b(row, "escalation_armed") {
            agg.explicit_escalation = Some(v);
        }
        let state = s(row, "state");
        if !state.trim().is_empty() {
            agg.last_state = state.clone();
        }
        if let Some(ago) = row.get("last_beat_secs_ago").and_then(Value::as_u64) {
            agg.last_beat_secs_ago = Some(ago);
        }
        let task_id = {
            let task = s(row, "task");
            if task.trim().is_empty() {
                "(task not recorded)".to_string()
            } else {
                task
            }
        };
        let task = agg.tasks.entry(task_id).or_default();
        task.beats_sent = row_sent;
        task.beats_acked = row_acked;
        if task.terminal_seen {
            task.post_terminal_rows += 1;
        }
        if terminal_task_state(&state) {
            task.terminal_seen = true;
            task.closed = true;
        } else if !state.trim().is_empty() {
            task.closed = false;
        }
    }
    peers
}

/// UE-592: timer lifecycle from the heartbeat + drift ledgers.
/// Only peers whose tasks have all closed (or who carry an explicit
/// stopped flag) are fed to the engine — stop-on-close cannot be
/// judged while a timer legitimately runs, so open peers are named
/// with leak state unknown until close. Escalation is armed only
/// where a drift record or explicit flag proves the mechanism;
/// otherwise unknown, fed fail-closed. The stall timeout from
/// settings decides when an open peer is named silent.
pub fn heartbeat_lifecycle_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let beats_path = super::ai_live_a2a::heartbeats_path(&inputs.root);
    let beats_read = harness::read_jsonl(&beats_path);
    let drift_path = heartbeat_drift_path(&inputs.root);
    let drift_read = harness::read_jsonl(&drift_path);
    let mut escalation: BTreeMap<String, bool> = BTreeMap::new();
    for row in &drift_read.values {
        let peer = s(row, "peer");
        if peer.trim().is_empty() {
            continue;
        }
        let armed = b(row, "escalation_fired") || u(row, "escalation_threshold") > 0;
        let entry = escalation.entry(peer).or_insert(false);
        *entry = *entry || armed;
    }
    let aggs = aggregate_heartbeats(&beats_read.values);
    let (peers, peer_notes) = configured_peers(inputs);
    let mut lines = vec![harness::panel_header(
        "Heartbeat timer lifecycle (UE-592)",
        &[
            ("peers with heartbeat records", aggs.len()),
            ("heartbeat records", beats_read.values.len()),
            ("configured peers", peers.len()),
        ],
    )];
    lines.push(format!(
        "schedule from settings: stall timeout {}s (expected interval stall/3), contract deadline {}s; beats sent = received + missed unless a record states beats_sent",
        inputs.policy.stall_secs, inputs.policy.contract_deadline_secs
    ));
    let mut records: Vec<HeartbeatLifecycle> = Vec::new();
    let mut unknown_escalation = 0usize;
    for (peer, agg) in &aggs {
        let unacked = agg.beats_sent().saturating_sub(agg.beats_acked());
        let armed = match agg.explicit_escalation {
            Some(v) => Some(v),
            None => escalation.get(peer).copied(),
        };
        if agg.all_closed() || agg.explicit_stopped.is_some() {
            if armed.is_none() && unacked > 0 {
                unknown_escalation += 1;
            }
            records.push(HeartbeatLifecycle {
                peer: peer.clone(),
                // Rows exist, so a timer/reporting path ran unless
                // a record explicitly says no timer owned it.
                timer_started: agg.explicit_started.unwrap_or(true),
                timer_stopped_on_close: agg
                    .explicit_stopped
                    .unwrap_or_else(|| agg.leaked_tasks() == 0),
                leaked_timers: agg.explicit_leaked.max(agg.leaked_tasks()),
                beats_sent: agg.beats_sent(),
                beats_acked: agg.beats_acked(),
                escalation_armed: armed.unwrap_or(false),
            });
        } else {
            let silent = agg
                .last_beat_secs_ago
                .filter(|ago| *ago > inputs.policy.stall_secs)
                .map(|ago| {
                    format!(
                        " — SILENT {ago}s, beyond the {}s stall timeout: timer dead or leaked, unknown which, escalation owed",
                        inputs.policy.stall_secs
                    )
                })
                .unwrap_or_default();
            lines.push(format!(
                "open: peer {peer} — {} task(s), last state {}, {} beat(s) sent, {unacked} unacked, escalation {}; leak state unknown until its tasks close{silent}",
                agg.tasks.len(),
                if agg.last_state.is_empty() {
                    "unknown (not recorded)"
                } else {
                    agg.last_state.as_str()
                },
                agg.beats_sent(),
                match armed {
                    Some(true) => "armed (drift record)",
                    Some(false) => "recorded not armed",
                    None => "unknown (no drift record)",
                }
            ));
        }
    }
    for peer in peers.iter().filter(|peer| peer.enabled) {
        if !aggs.contains_key(&peer.id) {
            lines.push(format!(
                "unknown: enabled peer {} has no heartbeat records — timer start/stop/leak state unknown, nothing assumed",
                peer.id
            ));
        }
    }
    for node in inputs
        .nodes
        .iter()
        .filter(|node| matches!(node.status, AgentStatus::Working))
    {
        if !aggs.contains_key(&node.id) {
            lines.push(format!(
                "unknown: roster agent {} is working with no heartbeat records — its timer state is unknown",
                node.id
            ));
        }
    }
    if aggs.is_empty() && records.is_empty() {
        lines.push(
            "no heartbeat timers recorded yet — delegate to a configured peer and its task heartbeats land here; timers are judged on close, never before"
                .into(),
        );
    }
    if unknown_escalation > 0 {
        lines.push(format!(
            "{unknown_escalation} closed peer(s) have unacked beats and no escalation evidence (no drift record, no escalation_armed flag) — escalation unknown, fed fail-closed as not armed"
        ));
    }
    if !records.is_empty() {
        lines.extend(heartbeat_lifecycle_lines(&records));
    }
    lines.extend(peer_notes);
    lines.push(ledger_note(
        &beats_path,
        &beats_read,
        "task heartbeat reports append here (task/peer/beats_received/beats_missed/state; timer_started/timer_stopped_on_close/leaked_timers/escalation_armed when recorded)",
    ));
    lines.push(ledger_note(
        &drift_path,
        &drift_read,
        "measured drift samples append here via record_heartbeat_drift; they prove the escalation mechanism",
    ));
    lines
}

// ---------- UE-593 agent-card signature key rotation ----------

/// Derive one peer's key-rotation record from its full fetch
/// history (ledger order). Rotation is measured from distinct
/// `key_id` values across history (or an explicit flag); an old
/// key is still trusted only where a post-rotation record proves
/// it (trusted under the old key, or the pin still names it).
/// Missing key ids / revocation checks are named unknown in the
/// returned notes, never filled in as proof.
fn derive_key_rotation(peer: &str, history: &[Value]) -> (CardKeyRotation, Vec<String>) {
    let mut notes = Vec::new();
    let latest = history.last().cloned().unwrap_or_default();
    let mut key_ids: Vec<String> = Vec::new();
    for row in history {
        let key = s(row, "key_id");
        if !key.trim().is_empty() && !key_ids.contains(&key) {
            key_ids.push(key);
        }
    }
    let rotated = history.iter().any(|row| b(row, "key_rotated")) || key_ids.len() > 1;
    let old_keys: Vec<&str> = if key_ids.len() > 1 {
        key_ids[..key_ids.len() - 1].iter().map(String::as_str).collect()
    } else {
        Vec::new()
    };
    let trusted_pin = {
        let pin = s(&latest, "trusted_key_id");
        if pin.trim().is_empty() {
            s(&latest, "pinned_key_id")
        } else {
            pin
        }
    };
    let rotation_at = history.iter().position(|row| {
        let key = s(row, "key_id");
        !key.trim().is_empty() && Some(key.as_str()) != key_ids.first().map(String::as_str)
    });
    let old_trusted_after = match rotation_at {
        Some(at) => history[at..].iter().any(|row| {
            old_keys.contains(&s(row, "key_id").as_str()) && b(row, "trusted")
        }),
        None => false,
    };
    let old_key_still_trusted = opt_b(&latest, "old_key_still_trusted").unwrap_or(
        old_trusted_after
            || (!trusted_pin.trim().is_empty() && old_keys.contains(&trusted_pin.trim())),
    );
    let (key_id, trusted_key_id) = {
        let key = s(&latest, "key_id");
        if !key.trim().is_empty() && !trusted_pin.trim().is_empty() {
            (key, trusted_pin.clone())
        } else if !key.trim().is_empty() {
            match opt_b(&latest, "key_matches") {
                Some(true) => (key.clone(), key),
                _ => {
                    notes.push(format!(
                        "{peer}: signing key recorded but no trusted pin — pin unknown, fed fail-closed as untrusted"
                    ));
                    (key, "unknown (no pin recorded)".to_string())
                }
            }
        } else {
            match opt_b(&latest, "key_matches") {
                Some(false) => {
                    notes.push(format!(
                        "{peer}: key ids not recorded; key_matches=false is the evidence — placeholders below name that, not real keys"
                    ));
                    (
                        "unrecorded signing key".to_string(),
                        "pinned key (id not recorded)".to_string(),
                    )
                }
                Some(true) => {
                    notes.push(format!(
                        "{peer}: key match recorded but key ids not recorded — rotation proof unknown until key_id is recorded per fetch"
                    ));
                    (
                        "key id not recorded (match recorded)".to_string(),
                        "key id not recorded (match recorded)".to_string(),
                    )
                }
                None => {
                    notes.push(format!(
                        "{peer}: key identity unknown — no key_id, pin, or key_matches in any fetch record"
                    ));
                    (
                        "unknown (not recorded)".to_string(),
                        "unknown (not recorded)".to_string(),
                    )
                }
            }
        }
    };
    if key_ids.is_empty() && !rotated {
        notes.push(format!(
            "{peer}: rotation unknown — no key_id history to compare; a rotation that records no key ids proves nothing"
        ));
    }
    let signature_verified = match opt_b(&latest, "signature_valid") {
        Some(v) => v,
        None => {
            notes.push(format!(
                "{peer}: signature verification outcome not recorded — unknown, fed fail-closed as unverified (a signature's presence is not verification)"
            ));
            false
        }
    };
    let revocation_checked = match opt_b(&latest, "revocation_checked") {
        Some(v) => v,
        None => {
            let status = s(&latest, "revocation_status");
            if !status.trim().is_empty() && !status.eq_ignore_ascii_case("unchecked") {
                true
            } else {
                notes.push(format!(
                    "{peer}: revocation check unknown — no revocation_checked/status recorded, fed fail-closed as unchecked"
                ));
                false
            }
        }
    };
    (
        CardKeyRotation {
            peer: peer.to_string(),
            signature_verified,
            key_id,
            trusted_key_id,
            key_rotated: rotated,
            old_key_still_trusted,
            revocation_checked,
        },
        notes,
    )
}

/// UE-593: key rotation judged from each peer's full fetch
/// history in `a2a-agent-cards.jsonl`, not just the latest fetch.
/// A verification older than the card-freshness policy is stale
/// proof and is fed as unverified (named), so the policy changes
/// the verdict. Enabled peers with no fetch record are named
/// unknown, never fed as trusted.
pub fn card_key_rotation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = agent_cards_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut history: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for row in &read.values {
        let peer = s(row, "peer");
        if !peer.trim().is_empty() {
            history.entry(peer).or_default().push(row.clone());
        }
    }
    let (peers, peer_notes) = configured_peers(inputs);
    let (disk, disk_notes) = disk_cards(inputs);
    let now = harness::now_unix();
    let mut lines = vec![harness::panel_header(
        "Agent-card signature key rotation (UE-593)",
        &[
            ("peers with fetch history", history.len()),
            ("fetch records", read.values.len()),
            ("configured peers", peers.len()),
        ],
    )];
    lines.push(format!(
        "policy: verification older than {CARD_MAX_AGE_HOURS}h is stale proof; A2A approval gate {} (settings)",
        {
            let gate = setting_value(inputs, "a2a_approval");
            if gate.is_empty() { "unknown" } else { gate }
        }
    ));
    let mut records: Vec<CardKeyRotation> = Vec::new();
    for (peer, rows) in &history {
        let (mut record, notes) = derive_key_rotation(peer, rows);
        let fetched = u(rows.last().unwrap_or(&Value::Null), "fetched_unix");
        if fetched > 0 {
            let age_hours = now.saturating_sub(fetched) / 3600;
            if age_hours > CARD_MAX_AGE_HOURS && record.signature_verified {
                record.signature_verified = false;
                lines.push(format!(
                    "{peer}: latest verification is {age_hours}h old, past the {CARD_MAX_AGE_HOURS}h freshness policy — stale proof fed as unverified until re-fetched"
                ));
            }
        } else {
            lines.push(format!(
                "{peer}: fetch time not recorded — verification age unknown"
            ));
        }
        lines.extend(notes);
        records.push(record);
    }
    for peer in peers.iter().filter(|peer| peer.enabled) {
        if !history.contains_key(&peer.id) {
            let on_disk = disk.iter().find(|card| card.peer == peer.id);
            lines.push(format!(
                "unknown: enabled peer {} has no fetch record{} — signing key, rotation and revocation state unknown, not trusted",
                peer.id,
                match on_disk {
                    Some(card) if card.signed =>
                        " (a signed card sits on disk, but presence is not verification)",
                    Some(_) => " (an unsigned card sits on disk)",
                    None => "",
                }
            ));
        }
    }
    if history.is_empty() && peers.is_empty() {
        lines.push(
            "no A2A peers configured and no card fetches recorded — add agent.ai.a2a.peers to a settings file; keys are judged only from recorded fetches"
                .into(),
        );
    }
    if !records.is_empty() {
        lines.extend(card_key_rotation_lines(&records));
    }
    lines.extend(peer_notes);
    lines.extend(disk_notes);
    lines.push(ledger_note(
        &path,
        &read,
        "card fetch verifications append here via record_agent_card_fetch (peer/signature_valid/key_matches/trusted, plus key_id/trusted_key_id/key_rotated/old_key_still_trusted/revocation_checked for rotation proof)",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent_roster::AgentContract;
    use crate::core::ai_live_orchestration::{LiveSetting, OrchestrationPolicy};

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "termed-r38-{name}-{}-{}",
            std::process::id(),
            harness::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn inputs(root: PathBuf) -> LiveInputs {
        LiveInputs {
            root,
            buffers: Vec::new(),
            diagnostics: Vec::new(),
            nodes: Vec::new(),
            contracts: Vec::new(),
            trace: Vec::new(),
            trace_dropped: 0,
            memory: Vec::new(),
            transactions: Vec::new(),
            providers: Vec::new(),
            settings_rows: Vec::new(),
            default_settings_rows: Vec::new(),
            settings_files: Vec::new(),
            root_files: Vec::new(),
            task_output: Vec::new(),
            tests_passed: 0,
            tests_failed: 0,
            policy: OrchestrationPolicy {
                privacy_required: false,
                autonomy_label: "balanced".into(),
                verification_label: "standard".into(),
                independent_review: false,
                min_confidence: 0.7,
                budget_tokens: 2_000_000,
                budget_cost_cents: 1_000,
                budget_wall_secs: 3_600,
                trajectory_enabled: true,
                max_patch_oscillations: 3,
                max_steps_since_milestone: 25,
                max_repeated_observations: 3,
                budget_ask_fraction: 0.9,
                context_budget_chars: 60_000,
                contract_deadline_secs: 3_600,
                stall_secs: 150,
                verify_regression: true,
                verify_hidden: false,
                verify_property: false,
                verify_mutation: false,
                verify_static: true,
                verify_security: false,
            },
        }
    }

    #[test]
    fn heartbeat_leak_measured_from_post_terminal_rows() {
        let rows = vec![
            serde_json::json!({"peer":"p1","task":"t1","beats_received":3,"beats_missed":1,"state":"working"}),
            serde_json::json!({"peer":"p1","task":"t1","beats_received":4,"beats_missed":1,"state":"completed"}),
            serde_json::json!({"peer":"p1","task":"t1","beats_received":5,"beats_missed":1,"state":"completed"}),
            serde_json::json!({"peer":"p2","task":"t2","beats_received":2,"beats_missed":0,"state":"working"}),
        ];
        let aggs = aggregate_heartbeats(&rows);
        assert_eq!(aggs["p1"].leaked_tasks(), 1);
        assert!(aggs["p1"].all_closed());
        assert_eq!(aggs["p1"].beats_sent(), 6);
        assert_eq!(aggs["p1"].beats_acked(), 5);
        assert!(!aggs["p2"].all_closed());
        assert_eq!(aggs["p2"].leaked_tasks(), 0);
    }

    #[test]
    fn key_rotation_old_key_trusted_after_rotation_named() {
        let history = vec![
            serde_json::json!({"peer":"p","key_id":"k1","trusted_key_id":"k1","signature_valid":true,"trusted":true,"revocation_checked":true}),
            serde_json::json!({"peer":"p","key_id":"k2","trusted_key_id":"k1","signature_valid":true,"trusted":true,"revocation_checked":true}),
        ];
        let (record, _) = derive_key_rotation("p", &history);
        assert!(record.key_rotated);
        assert!(record.old_key_still_trusted);
        assert_eq!(record.key_id, "k2");
        assert_eq!(record.trusted_key_id, "k1");
        // No key ids at all: identity unknown, never invented.
        let bare = vec![serde_json::json!({"peer":"q","trusted":true})];
        let (record, notes) = derive_key_rotation("q", &bare);
        assert_eq!(record.key_id, record.trusted_key_id);
        assert!(!record.signature_verified);
        assert!(!record.revocation_checked);
        assert!(notes.iter().any(|n| n.contains("unknown")), "{notes:?}");
    }

    #[test]
    fn warning_class_prefers_code_then_keywords() {
        assert_eq!(warning_class("dead_code", "anything"), "dead_code");
        assert_eq!(warning_class("", "unused variable: `x`"), "unused");
        assert_eq!(warning_class("", "function `f` is never used"), "dead_code");
        assert_eq!(warning_class("", "something odd happened"), "uncoded");
    }

    #[test]
    fn builtin_presets_expand_from_real_definitions() {
        let defs = builtin_presets();
        assert_eq!(defs.len(), 10);
        let names: BTreeSet<&str> = defs.iter().map(|def| def.name.as_str()).collect();
        assert_eq!(names.len(), 10);
        // Default variants expand to their full governed set, not empty.
        for name in [
            "autonomy:balanced",
            "verification:standard",
            "budget:balanced",
        ] {
            let def = defs.iter().find(|def| def.name == name).unwrap();
            assert!(!def.assignments.is_empty(), "{name} expanded empty");
        }
        let known: BTreeSet<String> = crate::config::AiConfig::default()
            .rows()
            .into_iter()
            .map(|row| row.id.to_string())
            .collect();
        for def in &defs {
            assert!(def.registered && def.builtin);
            assert!(!def.description.is_empty() && !def.audience.is_empty());
            for (key, _) in &def.assignments {
                assert!(known.contains(key), "{} sets unknown key {key}", def.name);
            }
        }
    }

    #[test]
    fn preset_compiler_and_registry_use_real_presets() {
        let root = temp_root("presets");
        let live = inputs(root.clone());
        let compiled = preset_compiler_lines_live(&live).join("\n");
        assert!(compiled.contains("COMPILED"), "{compiled}");
        assert!(compiled.contains("autonomy=balanced"), "{compiled}");
        let registry = preset_registry_lines_live(&live).join("\n");
        assert!(registry.contains("REGISTRY VALID"), "{registry}");
        assert!(
            registry.contains("built-in autonomy:cautious"),
            "{registry}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preset_compiler_names_unknown_user_keys() {
        let root = temp_root("user-preset");
        let settings = root.join("settings.json");
        std::fs::write(
            &settings,
            r#"{"agent":{"ai":{"presets":{"mine":{"no_such_knob":"on","verify_static":"off"}}}}}"#,
        )
        .unwrap();
        let mut live = inputs(root.clone());
        live.settings_files = vec![settings];
        let compiled = preset_compiler_lines_live(&live).join("\n");
        assert!(compiled.contains("UNKNOWN KEY"), "{compiled}");
        assert!(compiled.contains("no_such_knob"), "{compiled}");
        let registry = preset_registry_lines_live(&live).join("\n");
        assert!(registry.contains("REGISTRY INVALID"), "{registry}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn agent_cards_fail_closed_without_fetch() {
        let root = temp_root("cards");
        let settings = root.join("settings.json");
        std::fs::write(
            &settings,
            r#"{"agent":{"ai":{"a2a":{"peers":[{"id":"peer-a","name":"Peer A","endpoint":"http://peer.example/a2a","enabled":true,"authority_ceiling":"payment","skills":["code"]}]}}}}"#,
        )
        .unwrap();
        let mut live = inputs(root.clone());
        live.settings_files = vec![settings];
        let cards = agent_cards_lines_live(&live).join("\n");
        assert!(cards.contains("UNTRUSTED"), "{cards}");
        assert!(cards.contains("unknown age/signature"), "{cards}");
        assert!(cards.contains("payment authority"), "{cards}");
        let fetch = card_fetch_lines_live(&live).join("\n");
        assert!(fetch.contains("unfetched: peer peer-a"), "{fetch}");
        assert!(fetch.contains("PLAINTEXT"), "{fetch}");
        let drift = heartbeat_drift_lines_live(&live).join("\n");
        assert!(drift.contains("unmeasured: peer peer-a"), "{drift}");
        assert!(drift.contains("drift/skew unknown"), "{drift}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn warning_burndown_baselines_then_counts_fixed() {
        let root = temp_root("burndown");
        let mut live = inputs(root.clone());
        live.task_output = vec![
            "warning: unused variable: `a`".into(),
            " --> src/a.rs:1:1".into(),
            "warning: unused variable: `b`".into(),
            " --> src/b.rs:2:1".into(),
        ];
        let first = warning_burndown_lines_live(&live).join("\n");
        assert!(
            first.contains("baseline established for unused at 2"),
            "{first}"
        );
        assert!(warning_burndown_path(&root).exists());
        live.task_output = vec![
            "warning: unused variable: `a`".into(),
            " --> src/a.rs:1:1".into(),
        ];
        let second = warning_burndown_lines_live(&live).join("\n");
        assert!(second.contains("1 verified fixed"), "{second}");
        let feed = burndown_feed_lines_live(&live).join("\n");
        assert!(feed.contains("FEED ENFORCED"), "{feed}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn drills_owed_and_harness_derived_from_contracts() {
        let root = temp_root("drills");
        let mut live = inputs(root.clone());
        live.contracts
            .push(AgentContract::new("contract-1", "coder", "task"));
        live.settings_rows.push(LiveSetting {
            id: "a2a_approval".into(),
            group: "A2A".into(),
            label: "Approval".into(),
            value: "on".into(),
        });
        let drills = failure_drills_lines_live(&live).join("\n");
        assert!(drills.contains("owes 5 drill(s)"), "{drills}");
        assert!(drills.contains("duplicate_delivery"), "{drills}");
        let execution = drill_execution_lines_live(&live).join("\n");
        assert!(
            execution.contains("no drill executions recorded"),
            "{execution}"
        );
        let harness_lines = drill_harness_lines_live(&live).join("\n");
        assert!(
            harness_lines.contains("derived from the UE-548/568 ledgers"),
            "{harness_lines}"
        );
        assert!(harness_lines.contains("DRILLS SKIPPED"), "{harness_lines}");
        let _ = std::fs::remove_dir_all(root);
    }
}
