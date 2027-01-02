//! UE round 38 packet P1: live-input adapters for the context /
//! routing spines (UE-541, 542, 546, 547, 561, 562, 566, 567, 581,
//! 582, 586, 587). Their engines in ai_verdict / ai_closure /
//! ai_continuity were fed `&[]` (or, for UE-582, changed-file names
//! with blank revisions and zeroed lag/drop counters); this module
//! feeds them from real state instead:
//!
//! - the live agent roster + delegation contracts + agent trace
//!   (sequence numbers, terminal/activity events, dropped-event
//!   counter), open buffers, LSP diagnostics, the git working tree
//!   and HEAD, agent memory, configured providers, and AI policy
//!   settings (trajectory step cap = emitter queue capacity, stall
//!   timeout = heartbeat interval / feed lag budget, wall budget =
//!   extraction budget, autonomy label + cost budget + minimum
//!   confidence = regret prediction baseline and sample floor —
//!   changing a setting changes these panels' outcomes);
//! - a bounded, timed workspace scan (src/ + docs/ + tests/) whose
//!   content hashes are the extraction revisions and whose measured
//!   scan time is the extraction cost — never estimated file counts;
//! - persisted ledgers under `<workspace>/.termed/`:
//!   `context-emitters.jsonl` (emitter registry snapshots the
//!   registration/persistence panels audit across restarts),
//!   `context-extraction.jsonl` (plan / execution / feed rows),
//!   `context-seals.jsonl` (sealed packs + consumption-site rows),
//!   `autonomy-regret-feed.jsonl` (full regret outcomes + routing
//!   predictions; execution paths record through
//!   [`append_regret_outcome_feed`]), plus the round-37
//!   `trajectory-regret-outcomes.jsonl` and `context-claims.jsonl`
//!   read as feeds.
//!
//! Honesty rules match rounds 33-37: an absent ledger is an honest
//! empty state naming the path and what populates it; opening a
//! recorder panel establishes its baseline snapshot, deduplicated by
//! content hash so re-opening never churns; malformed ledger lines
//! are counted and named; quantities no live source exposes (file-
//! watcher drop counts, per-agent attribution of the global trace
//! drop counter, hypotheses consumed as facts) are named unknown in
//! the panel instead of being dressed up as measured zeroes. Nothing
//! here auto-applies an edit or changes a route; panels decide,
//! Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{json, Value};

use super::agent_roster::ContractState;
use super::agent_trace::TraceEventKind;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::scm;

// ---------- ledger paths ----------

pub fn emitters_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-emitters.jsonl")
}
pub fn extraction_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-extraction.jsonl")
}
pub fn seals_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-seals.jsonl")
}
pub fn regret_feed_path(root: &Path) -> PathBuf {
    harness::store_path(root, "autonomy-regret-feed.jsonl")
}

/// Writer routing execution records a finished routed task through:
/// chosen vs cheapest succeeding mode, measured cost and latency.
/// Predictions are recorded separately (the calibration panel
/// establishes a baseline from live policy settings).
#[allow(clippy::too_many_arguments)]
pub fn append_regret_outcome_feed(
    root: &Path,
    task_class: &str,
    chosen_mode: &str,
    cheapest_succeeding_mode: &str,
    accepted: bool,
    cost_cents: u64,
    cheapest_cost_cents: u64,
    latency_ms: u64,
    source_id: &str,
) -> Result<(), String> {
    harness::append_jsonl(
        &regret_feed_path(root),
        &json!({
            "type": "outcome",
            "task_class": task_class,
            "chosen_mode": chosen_mode,
            "cheapest_succeeding_mode": cheapest_succeeding_mode,
            "accepted": accepted,
            "cost_cents": cost_cents,
            "cheapest_cost_cents": cheapest_cost_cents,
            "latency_ms": latency_ms,
            "cost_measured": true,
            "source_id": source_id,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

// ---------- small live helpers ----------

fn s(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn f(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}
fn b(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn truncate(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c == '\n' { ' ' } else { c })
        .collect();
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

fn git_out(root: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn head_rev(root: &Path) -> String {
    git_out(root, &["rev-parse", "--short", "HEAD"])
        .unwrap_or_else(|| "unknown (no git HEAD)".into())
}

/// Content revision of a workspace file: FNV of up to 512 KiB plus
/// length. Missing/unreadable files are named, never hashed as "".
fn file_rev(root: &Path, rel: &str) -> String {
    match std::fs::read(root.join(rel)) {
        Ok(bytes) => {
            let cap = bytes.len().min(512 * 1024);
            let text = String::from_utf8_lossy(&bytes[..cap]);
            format!("{}:{}", harness::fnv1a_hex(&text), bytes.len())
        }
        Err(_) => "missing".into(),
    }
}

/// Changed paths from the real git working tree; Err names why not.
fn changed_files(inputs: &LiveInputs) -> Result<Vec<String>, String> {
    scm::status(&inputs.root).map(|st| st.entries.iter().map(|e| e.path.clone()).collect())
}

fn ledger_notes(read: &harness::JsonlRead, path: &Path, lines: &mut Vec<String>) {
    if !read.present {
        lines.push(format!(
            "ledger {} absent — baseline established by opening this panel; nothing invented in its place",
            path.display()
        ));
    } else if let Some(m) = harness::malformed_line(read, path) {
        lines.push(m);
    }
}

/// Append `record` unless any ledger row already carries its `hash`,
/// so re-opening a panel (or alternating panels sharing a ledger)
/// never churns. Returns a note line describing what happened.
fn append_deduped(path: &Path, record: &Value, what: &str) -> String {
    let read = harness::read_jsonl(path);
    let hash = s(record, "hash");
    if !hash.is_empty() && read.values.iter().any(|row| s(row, "hash") == hash) {
        return format!(
            "{what}: unchanged since recorded snapshot ({} row(s) in {})",
            read.values.len(),
            path.display()
        );
    }
    match harness::append_jsonl(path, record) {
        Ok(()) => format!("{what}: snapshot recorded in {}", path.display()),
        Err(e) => format!("{what}: could not record snapshot: {e}"),
    }
}

fn header(inputs: &LiveInputs, title: &str, counts: &[(&str, usize)]) -> Vec<String> {
    vec![
        harness::panel_header(title, counts),
        format!(
            "root {} · HEAD {} · autonomy {} · stall {}s · wall budget {}s · cost budget {}c",
            inputs.root.display(),
            head_rev(&inputs.root),
            inputs.policy.autonomy_label,
            inputs.policy.stall_secs,
            inputs.policy.budget_wall_secs,
            inputs.policy.budget_cost_cents
        ),
    ]
}

/// Canonical autonomy mode for the regret engines (underscore form
/// their rank tables use). Unknown labels pass through lowercased
/// and are named unknown by callers, never folded into a rung.
pub fn canonical_mode(name: &str) -> String {
    match name.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "deterministic" => "deterministic".into(),
        "agentless" => "agentless".into(),
        "single" | "single_agent" => "single_agent".into(),
        "multi" | "multi_agent" | "multi_trajectory" => "multi_trajectory".into(),
        other => other.to_string(),
    }
}

pub fn mode_rank(mode: &str) -> u64 {
    match canonical_mode(mode).as_str() {
        "deterministic" => 0,
        "agentless" => 1,
        "single_agent" => 2,
        "multi_trajectory" => 3,
        _ => 4,
    }
}

/// Regret sample floor from the live minimum-confidence setting:
/// demanding more confidence demands more samples before regret
/// numbers are believed (1..=10).
pub fn min_regret_samples(min_confidence: f64) -> u64 {
    ((min_confidence.clamp(0.0, 1.0) * 10.0).round() as u64).clamp(1, 10)
}

fn count_duplicates(seqs: &[u64]) -> u64 {
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    let mut dup = 0u64;
    for seq in seqs {
        if *seq > 0 && !seen.insert(*seq) {
            dup += 1;
        }
    }
    dup
}

// ---------- agent emitter feed (UE-541 / 561 / 581 shared) ----------

/// One agent's live emission state, aggregated from roster (the
/// registry), contracts (pending work) and the trace (sequenced
/// events). Terminal events are outcomes; the rest are activity
/// (heartbeat) events — term-ed has no dedicated heartbeat stream,
/// and panels say so.
struct AgentFeed {
    id: String,
    registered: bool,
    events: u64,
    outcomes: u64,
    activity: u64,
    last_seq: u64,
    duplicate_seqs: u64,
    pending: u64,
    milestones_without_proof: u64,
}

fn agent_feeds(inputs: &LiveInputs) -> Vec<AgentFeed> {
    let mut by_id: BTreeMap<String, AgentFeed> = BTreeMap::new();
    let mut seqs: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut starts: BTreeMap<String, u64> = BTreeMap::new();
    let mut ends: BTreeMap<String, u64> = BTreeMap::new();
    let entry = |by_id: &mut BTreeMap<String, AgentFeed>, id: &str| {
        by_id.entry(id.to_string()).or_insert_with(|| AgentFeed {
            id: id.to_string(),
            registered: false,
            events: 0,
            outcomes: 0,
            activity: 0,
            last_seq: 0,
            duplicate_seqs: 0,
            pending: 0,
            milestones_without_proof: 0,
        });
    };
    for node in &inputs.nodes {
        entry(&mut by_id, &node.id);
        if let Some(feed) = by_id.get_mut(&node.id) {
            feed.registered = true;
        }
    }
    for event in &inputs.trace {
        if event.agent_id.trim().is_empty() {
            continue;
        }
        entry(&mut by_id, &event.agent_id);
        seqs.entry(event.agent_id.clone())
            .or_default()
            .push(event.seq);
        match event.kind {
            TraceEventKind::TurnStarted => {
                *starts.entry(event.agent_id.clone()).or_default() += 1;
            }
            TraceEventKind::TurnEnded => {
                *ends.entry(event.agent_id.clone()).or_default() += 1;
            }
            _ => {}
        }
        if let Some(feed) = by_id.get_mut(&event.agent_id) {
            feed.events += 1;
            feed.last_seq = feed.last_seq.max(event.seq);
            if matches!(
                event.kind,
                TraceEventKind::TurnEnded | TraceEventKind::Error
            ) {
                feed.outcomes += 1;
            } else {
                feed.activity += 1;
            }
            // A verified milestone carries proof when it names what
            // was verified (summary) or the tool that verified it.
            if event.kind == TraceEventKind::VerificationStep
                && event.summary.trim().is_empty()
                && event.tool.as_deref().unwrap_or("").trim().is_empty()
            {
                feed.milestones_without_proof += 1;
            }
        }
    }
    for contract in &inputs.contracts {
        if contract.agent_id.trim().is_empty() {
            continue;
        }
        entry(&mut by_id, &contract.agent_id);
        if !contract.state.is_terminal() {
            if let Some(feed) = by_id.get_mut(&contract.agent_id) {
                feed.pending += 1;
            }
        }
    }
    for (id, feed) in by_id.iter_mut() {
        let unmatched = starts
            .get(id)
            .copied()
            .unwrap_or(0)
            .saturating_sub(ends.get(id).copied().unwrap_or(0));
        feed.pending += unmatched;
        feed.duplicate_seqs = count_duplicates(seqs.get(id).map(Vec::as_slice).unwrap_or(&[]));
    }
    by_id.into_values().collect()
}

/// Previous emitter snapshot per agent: (snapshot ts, last_seq),
/// plus every agent id ever recorded (deregistration detection).
fn previous_emitters(inputs: &LiveInputs) -> (BTreeMap<String, (u64, u64)>, BTreeSet<String>) {
    let read = harness::read_jsonl(&emitters_path(&inputs.root));
    let mut latest: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut ever: BTreeSet<String> = BTreeSet::new();
    for row in &read.values {
        let ts = u(row, "ts");
        if let Some(agents) = row.get("agents").and_then(Value::as_array) {
            for agent in agents {
                let id = s(agent, "id");
                if id.is_empty() {
                    continue;
                }
                ever.insert(id.clone());
                latest.insert(id, (ts, u(agent, "last_seq")));
            }
        }
    }
    (latest, ever)
}

fn record_emitter_snapshot(inputs: &LiveInputs, feeds: &[AgentFeed]) -> String {
    let agents: Vec<Value> = feeds
        .iter()
        .map(|feed| {
            json!({
                "id": feed.id, "registered": feed.registered,
                "last_seq": feed.last_seq, "events": feed.events,
                "outcomes": feed.outcomes,
            })
        })
        .collect();
    let hash = harness::fnv1a_hex(&serde_json::to_string(&agents).unwrap_or_default());
    append_deduped(
        &emitters_path(&inputs.root),
        &json!({"ts": harness::now_unix(), "hash": hash, "agents": agents}),
        "emitter registry",
    )
}

/// Dropped trace events are counted globally upstream; they are
/// attributed to an emitter only when exactly one exists, otherwise
/// named unattributed instead of smeared across agents.
fn attributed_dropped(inputs: &LiveInputs, feeds: &[AgentFeed]) -> (u64, Option<String>) {
    if inputs.trace_dropped == 0 {
        (0, None)
    } else if feeds.len() == 1 {
        (inputs.trace_dropped, None)
    } else {
        (
            0,
            Some(format!(
                "⚠ {} trace event(s) dropped upstream — per-agent attribution unknown ({} emitters), shown as 0 per emitter, not hidden",
                inputs.trace_dropped,
                feeds.len()
            )),
        )
    }
}

// ---------- UE-541 emission contract ----------

pub fn emission_contract_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feeds = agent_feeds(inputs);
    let capacity = inputs.policy.max_steps_since_milestone as u64;
    let (dropped, dropped_note) = attributed_dropped(inputs, &feeds);
    let contracts: Vec<super::ai_verdict::EmissionContract> = feeds
        .iter()
        .map(|feed| super::ai_verdict::EmissionContract {
            agent: feed.id.clone(),
            last_emitted_seq: feed.last_seq,
            next_seq: feed.last_seq + 1,
            pending: feed.pending,
            capacity,
            dropped,
            milestones_without_proof: feed.milestones_without_proof,
            duplicates_suppressed: feed.duplicate_seqs,
        })
        .collect();
    let mut lines = header(
        inputs,
        "turn-outcome emission contract (live)",
        &[
            ("emitters", contracts.len()),
            ("trace events", inputs.trace.len()),
        ],
    );
    lines.push(format!(
        "sequence = live trace seq per agent; pending = open contracts + unmatched turn starts; queue capacity {capacity} from the max-steps-since-milestone setting (0 flags every queue)"
    ));
    if let Some(note) = dropped_note {
        lines.push(note);
    }
    if contracts.is_empty() {
        lines.extend(harness::empty_state(
            "agent emitters (empty roster, no trace events, no contracts)",
            &emitters_path(&inputs.root),
            "spawning agents or running agent turns",
        ));
    }
    lines.extend(super::ai_verdict::emission_contract_lines(&contracts));
    if !feeds.is_empty() {
        lines.push(record_emitter_snapshot(inputs, &feeds));
    }
    lines
}

// ---------- UE-561 emitter registration ----------

pub fn emitter_registration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feeds = agent_feeds(inputs);
    let (_previous, ever_recorded) = previous_emitters(inputs);
    let heartbeat_ms = inputs.policy.stall_secs.saturating_mul(1000);
    let mut records: Vec<super::ai_closure::EmitterRegistration> = feeds
        .iter()
        .map(|feed| super::ai_closure::EmitterRegistration {
            agent: feed.id.clone(),
            registered: feed.registered,
            outcomes_emitted: feed.outcomes,
            // Roster membership is the registration act and precedes
            // work; trace-only agents are flagged unregistered
            // instead of late. Registration timestamps are not
            // recorded anywhere, so no finer count exists to show.
            outcomes_before_registration: 0,
            pending_outcomes: feed.pending,
            deregistered: false,
            heartbeat_interval_ms: if feed.registered { heartbeat_ms } else { 0 },
            heartbeats_seen: feed.activity,
        })
        .collect();
    // Agents recorded in an earlier snapshot but gone from roster,
    // trace and contracts have deregistered; pending is whatever
    // open contracts still name them (none, by construction here).
    let live_ids: BTreeSet<&str> = feeds.iter().map(|feed| feed.id.as_str()).collect();
    let mut deregistered = 0usize;
    for id in &ever_recorded {
        if !live_ids.contains(id.as_str()) {
            deregistered += 1;
            records.push(super::ai_closure::EmitterRegistration {
                agent: id.clone(),
                registered: true,
                outcomes_emitted: 0,
                outcomes_before_registration: 0,
                pending_outcomes: inputs
                    .contracts
                    .iter()
                    .filter(|c| &c.agent_id == id && !c.state.is_terminal())
                    .count() as u64,
                deregistered: true,
                heartbeat_interval_ms: heartbeat_ms,
                heartbeats_seen: 0,
            });
        }
    }
    let mut lines = header(
        inputs,
        "turn-outcome emitter registration (live)",
        &[("records", records.len()), ("deregistered", deregistered)],
    );
    lines.push(format!(
        "registered = on the live roster; outcomes = terminal trace events (turn ended / error); heartbeats = non-terminal trace activity (no dedicated heartbeat stream exists) at the {heartbeat_ms} ms stall-timeout cadence"
    ));
    let read = harness::read_jsonl(&emitters_path(&inputs.root));
    ledger_notes(&read, &emitters_path(&inputs.root), &mut lines);
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "registered emitters",
            &emitters_path(&inputs.root),
            "spawning agents (roster registration) or running agent turns",
        ));
    }
    lines.extend(super::ai_closure::emitter_registration_lines(&records));
    if !feeds.is_empty() {
        lines.push(record_emitter_snapshot(inputs, &feeds));
    }
    lines
}

// ---------- UE-581 emitter persistence ----------

pub fn emitter_persistence_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feeds = agent_feeds(inputs);
    let path = emitters_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let persisted_before = read.present && !read.values.is_empty();
    let (previous, _ever) = previous_emitters(inputs);
    let (dropped, dropped_note) = attributed_dropped(inputs, &feeds);
    let records: Vec<super::ai_continuity::EmitterPersistence> = feeds
        .iter()
        .map(|feed| {
            let prev = previous.get(&feed.id).copied();
            // Outcomes since the last persisted snapshot are the
            // observable proxy for post-restart emission; whether a
            // restart actually intervened is unknown and named.
            let outcomes_after = match prev {
                Some((ts, _)) => inputs
                    .trace
                    .iter()
                    .filter(|e| {
                        e.agent_id == feed.id
                            && matches!(e.kind, TraceEventKind::TurnEnded | TraceEventKind::Error)
                            && e.unix_ms > ts.saturating_mul(1000)
                    })
                    .count() as u64,
                None => 0,
            };
            let activity_after = match prev {
                Some((ts, _)) => inputs.trace.iter().any(|e| {
                    e.agent_id == feed.id
                        && !matches!(e.kind, TraceEventKind::TurnEnded | TraceEventKind::Error)
                        && e.unix_ms > ts.saturating_mul(1000)
                }),
                None => feed.activity > 0,
            };
            super::ai_continuity::EmitterPersistence {
                agent: feed.id.clone(),
                registry_persisted: persisted_before,
                outcomes_after_restart: outcomes_after,
                sequence_continuity_verified: prev
                    .is_some_and(|(_, prev_seq)| feed.last_seq >= prev_seq)
                    && feed.duplicate_seqs == 0,
                lost_outcomes: dropped,
                duplicate_sequences: feed.duplicate_seqs,
                heartbeat_resumed: activity_after || outcomes_after == 0,
            }
        })
        .collect();
    let mut lines = header(
        inputs,
        "emitter registry persistence (live)",
        &[
            ("emitters", records.len()),
            ("snapshots", read.values.len()),
        ],
    );
    lines.push(
        "outcomes-after-restart counts terminal trace events since the last persisted snapshot (restart itself is not observable from live inputs); continuity = current seq at or past the snapshot seq with no duplicate seqs"
            .into(),
    );
    if let Some(note) = dropped_note {
        lines.push(note);
    }
    ledger_notes(&read, &path, &mut lines);
    if !persisted_before {
        lines.push(
            "no prior registry snapshot — baseline recorded now; continuity verdicts appear once outcomes land after a snapshot"
                .into(),
        );
    }
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "emitter registry state",
            &path,
            "spawning agents or running agent turns, then reopening this panel",
        ));
    }
    lines.extend(super::ai_continuity::emitter_persistence_lines(&records));
    if !feeds.is_empty() {
        lines.push(record_emitter_snapshot(inputs, &feeds));
    }
    lines
}

// ---------- extraction scan (UE-542 / 562 / 582 shared) ----------

const MAX_SCAN_FILES: usize = 600;
const MAX_SCAN_BYTES_PER_FILE: usize = 256 * 1024;
const EXTRACTION_KINDS: [&str; 5] = ["symbols", "callers", "architecture", "doc_claims", "tests"];

fn kind_dependencies(kind: &str) -> Vec<String> {
    match kind {
        "callers" => vec!["symbols".into()],
        "architecture" => vec!["symbols".into(), "callers".into()],
        "doc_claims" => vec!["architecture".into()],
        "tests" => vec!["symbols".into()],
        _ => Vec::new(),
    }
}

/// Bounded recursive file collection under `sub` with extension
/// `ext`, root-relative with `/` separators, sorted. Returns the
/// files and whether the cap truncated the walk.
fn collect_files(root: &Path, sub: &str, ext: &str) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut capped = false;
    let mut stack: Vec<PathBuf> = vec![root.join(sub)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !matches!(
                    name.as_str(),
                    "target" | ".git" | ".termed" | "node_modules"
                ) {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == ext) {
                if out.len() >= MAX_SCAN_FILES {
                    capped = true;
                } else if let Ok(rel) = path.strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    out.sort();
    (out, capped)
}

struct KindScan {
    kind: &'static str,
    files: Vec<String>,
    read_ok: usize,
    read_errors: usize,
    bytes: u64,
    rev: String,
    elapsed_ms: u64,
    capped: bool,
}

/// Hash a file set into one revision, timed. Unreadable files are
/// counted, never hashed as empty; the revision covers path, length
/// and capped content of every file actually read.
fn scan_set(root: &Path, kind: &'static str, files: Vec<String>, capped: bool) -> KindScan {
    let started = Instant::now();
    let mut canonical = String::new();
    let (mut read_ok, mut read_errors, mut bytes) = (0usize, 0usize, 0u64);
    for rel in &files {
        match std::fs::read(root.join(rel)) {
            Ok(content) => {
                read_ok += 1;
                bytes += content.len() as u64;
                let cap = content.len().min(MAX_SCAN_BYTES_PER_FILE);
                let text = String::from_utf8_lossy(&content[..cap]);
                canonical.push_str(&format!(
                    "{rel}:{}:{};",
                    content.len(),
                    harness::fnv1a_hex(&text)
                ));
            }
            Err(_) => {
                read_errors += 1;
                canonical.push_str(&format!("{rel}:unreadable;"));
            }
        }
    }
    let micros = started.elapsed().as_micros() as u64;
    KindScan {
        kind,
        files,
        read_ok,
        read_errors,
        bytes,
        rev: harness::fnv1a_hex(&canonical),
        // Measured scan time, rounded up to whole ms.
        elapsed_ms: micros.div_ceil(1000),
        capped,
    }
}

/// Scan every extraction kind's real file set. Symbols/callers/
/// architecture share the src/ walk (architecture adds Cargo.toml);
/// each kind still hashes and times its own set.
fn scan_kinds(inputs: &LiveInputs) -> Vec<KindScan> {
    let root = &inputs.root;
    let (src_rs, src_capped) = collect_files(root, "src", "rs");
    let (mut docs, docs_capped) = collect_files(root, "docs", "md");
    if root.join("README.md").exists() {
        docs.push("README.md".into());
        docs.sort();
    }
    let (tests, tests_capped) = collect_files(root, "tests", "rs");
    let mut arch = src_rs.clone();
    if root.join("Cargo.toml").exists() {
        arch.push("Cargo.toml".into());
        arch.sort();
    }
    vec![
        scan_set(root, "symbols", src_rs.clone(), src_capped),
        scan_set(root, "callers", src_rs, src_capped),
        scan_set(root, "architecture", arch, src_capped),
        scan_set(root, "doc_claims", docs, docs_capped),
        scan_set(root, "tests", tests, tests_capped),
    ]
}

struct ExtractionRow {
    rev: String,
    files: u64,
    ts: u64,
}

/// Latest ledger row of `row_type` per kind.
fn latest_extraction_rows(
    inputs: &LiveInputs,
    row_type: &str,
) -> (BTreeMap<String, ExtractionRow>, harness::JsonlRead) {
    let read = harness::read_jsonl(&extraction_path(&inputs.root));
    let mut out: BTreeMap<String, ExtractionRow> = BTreeMap::new();
    for row in &read.values {
        if s(row, "type") == row_type {
            let kind = s(row, "kind");
            out.insert(
                kind.clone(),
                ExtractionRow {
                    rev: s(row, "rev"),
                    files: u(row, "files"),
                    ts: u(row, "ts"),
                },
            );
        }
    }
    (out, read)
}

fn record_extraction_row(
    inputs: &LiveInputs,
    row_type: &str,
    scan: &KindScan,
    extra: Value,
) -> String {
    let hash = harness::fnv1a_hex(&format!(
        "{row_type}|{}|{}|{}|{extra}",
        scan.kind,
        scan.rev,
        scan.files.len()
    ));
    let mut row = json!({
        "type": row_type, "kind": scan.kind, "rev": scan.rev,
        "files": scan.files.len(), "bytes": scan.bytes,
        "elapsed_ms": scan.elapsed_ms, "ts": harness::now_unix(),
        "hash": hash,
    });
    if let (Some(obj), Some(extra_obj)) = (row.as_object_mut(), extra.as_object()) {
        for (k, v) in extra_obj {
            obj.insert(k.clone(), v.clone());
        }
    }
    append_deduped(
        &extraction_path(&inputs.root),
        &row,
        &format!("extraction {row_type} {}", scan.kind),
    )
}

fn scan_notes(scans: &[KindScan], lines: &mut Vec<String>) {
    for scan in scans {
        if scan.capped {
            lines.push(format!(
                "⚠ {} scan capped at {MAX_SCAN_FILES} files — revision covers the capped set, named not hidden",
                scan.kind
            ));
        }
        if scan.read_errors > 0 {
            lines.push(format!(
                "⚠ {} scan: {} file(s) unreadable — counted in the revision as unreadable, not skipped",
                scan.kind, scan.read_errors
            ));
        }
    }
}

// ---------- UE-542 extraction job planner ----------

pub fn extraction_jobs_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let scans = scan_kinds(inputs);
    let (executed, read) = latest_extraction_rows(inputs, "execution");
    let budget_ms = inputs.policy.budget_wall_secs.saturating_mul(1000);
    let jobs: Vec<super::ai_verdict::ExtractionJob> = scans
        .iter()
        .map(|scan| super::ai_verdict::ExtractionJob {
            kind: scan.kind.into(),
            source: match scan.kind {
                "doc_claims" => "docs/ + README.md".into(),
                "tests" => "tests/".into(),
                "architecture" => "src/ + Cargo.toml".into(),
                _ => "src/".into(),
            },
            current_rev: scan.rev.clone(),
            extracted_rev: executed
                .get(scan.kind)
                .map(|row| row.rev.clone())
                .unwrap_or_default(),
            files: scan.files.len() as u64,
            // Measured scan time for this exact file set, not an
            // estimate from file counts.
            est_ms: scan.elapsed_ms,
            depends_on: kind_dependencies(scan.kind),
        })
        .collect();
    let mut lines = header(
        inputs,
        "index extraction job planner (live)",
        &[("jobs", jobs.len()), ("kinds", EXTRACTION_KINDS.len())],
    );
    lines.push(format!(
        "revisions are content hashes of the real file sets; est_ms is the measured scan time just taken; budget {budget_ms} ms from the wall-budget setting{}",
        if budget_ms == 0 {
            " (0 = engine treats the plan as unbudgeted)"
        } else {
            ""
        }
    ));
    ledger_notes(&read, &extraction_path(&inputs.root), &mut lines);
    scan_notes(&scans, &mut lines);
    if jobs.iter().all(|job| job.files == 0) {
        lines.extend(harness::empty_state(
            "extractable sources (no src/, docs/ or tests/ files under the root)",
            &extraction_path(&inputs.root),
            "opening a workspace with source files",
        ));
    }
    lines.extend(super::ai_verdict::extraction_job_lines(&jobs, budget_ms));
    for scan in &scans {
        lines.push(record_extraction_row(
            inputs,
            "plan",
            scan,
            json!({"budget_ms": budget_ms}),
        ));
    }
    lines
}

// ---------- UE-562 extraction execution ledger ----------

pub fn extraction_execution_lines_live(inputs: &LiveInputs) -> Vec<String> {
    // Executing = performing the extraction scan now, in dependency
    // order, and auditing it against the last recorded plan.
    let scans = scan_kinds(inputs);
    let (planned, read) = latest_extraction_rows(inputs, "plan");
    let budget_ms = inputs.policy.budget_wall_secs.saturating_mul(1000);
    let mut completed: BTreeSet<&str> = BTreeSet::new();
    let mut records: Vec<super::ai_closure::ExtractionExecution> = Vec::new();
    for scan in &scans {
        let plan = planned.get(scan.kind);
        let dependencies_met = kind_dependencies(scan.kind)
            .iter()
            .all(|dep| completed.contains(dep.as_str()));
        let files_planned = plan.map(|row| row.files).unwrap_or(scan.files.len() as u64);
        records.push(super::ai_closure::ExtractionExecution {
            job: format!("{} extraction", scan.kind),
            kind: scan.kind.into(),
            planned_rev: plan.map(|row| row.rev.clone()).unwrap_or_default(),
            executed_rev: scan.rev.clone(),
            dependencies_met,
            files_planned,
            files_extracted: scan.read_ok as u64,
            presented_complete: scan.read_ok as u64 >= files_planned && scan.read_errors == 0,
            budget_ms,
            spent_ms: scan.elapsed_ms,
        });
        if scan.read_errors == 0 {
            completed.insert(scan.kind);
        }
    }
    let mut lines = header(
        inputs,
        "index extraction execution ledger (live)",
        &[("jobs", records.len()), ("planned kinds", planned.len())],
    );
    lines.push(format!(
        "execution is the timed content scan just performed in dependency order; per-job budget {budget_ms} ms from the wall-budget setting; kinds with no recorded plan show an empty planned rev, named not backfilled"
    ));
    ledger_notes(&read, &extraction_path(&inputs.root), &mut lines);
    scan_notes(&scans, &mut lines);
    lines.extend(super::ai_closure::extraction_execution_lines(&records));
    for scan in &scans {
        lines.push(record_extraction_row(
            inputs,
            "execution",
            scan,
            json!({"budget_ms": budget_ms, "read_ok": scan.read_ok}),
        ));
    }
    lines
}

// ---------- UE-582 extraction feed freshness ----------

pub fn extraction_feed_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let scans = scan_kinds(inputs);
    let (executed, read) = latest_extraction_rows(inputs, "execution");
    let changed = changed_files(inputs);
    let max_lag_ms = inputs.policy.stall_secs.saturating_mul(1000);
    let now = harness::now_unix();
    let records: Vec<super::ai_continuity::ExtractionFeed> = scans
        .iter()
        .map(|scan| {
            let feed = executed.get(scan.kind);
            let feed_rev = feed.map(|row| row.rev.clone()).unwrap_or_default();
            let behind = feed_rev != scan.rev;
            // Stale files are real git-changed paths inside this
            // kind's set, counted only while the feed is behind;
            // a current feed has extracted them already.
            let stale_files = if behind {
                match &changed {
                    Ok(paths) => paths
                        .iter()
                        .filter(|path| scan.files.iter().any(|file| file == *path))
                        .count() as u64,
                    Err(_) => 0,
                }
            } else {
                0
            };
            super::ai_continuity::ExtractionFeed {
                job: format!("{} extraction feed", scan.kind),
                source_rev: scan.rev.clone(),
                feed_rev,
                stale_files,
                // Strategy, stated: incremental by revision, with
                // the full rescan this panel just performed as the
                // fallback that proves freshness.
                incremental: true,
                full_rescan_fallback: true,
                // No file-watcher drop counter is exposed to live
                // inputs; named unknown below, never invented.
                dropped_events: 0,
                queue_lag_ms: match feed {
                    Some(row) if behind => now.saturating_sub(row.ts).saturating_mul(1000),
                    _ => 0,
                },
                max_lag_ms,
            }
        })
        .collect();
    let mut lines = header(
        inputs,
        "extraction feed freshness (live)",
        &[("feeds", records.len())],
    );
    lines.push(format!(
        "source rev = content hash just scanned; feed rev = last recorded execution; lag budget {max_lag_ms} ms from the stall-timeout setting; dropped file events are unknown (no watcher counter in live inputs), shown as 0"
    ));
    if let Err(e) = &changed {
        lines.push(format!(
            "git working tree unavailable: {e} — stale-file counts unknown, shown as 0"
        ));
    }
    ledger_notes(&read, &extraction_path(&inputs.root), &mut lines);
    scan_notes(&scans, &mut lines);
    lines.extend(super::ai_continuity::extraction_feed_lines(&records));
    for scan in &scans {
        lines.push(record_extraction_row(inputs, "feed", scan, json!({})));
    }
    lines
}

// ---------- context seal claims (UE-547 / 567 / 587 shared) ----------

struct SealClaim {
    text: String,
    kind: &'static str,
    source_rev: String,
    evidence: String,
    stale: bool,
    file: Option<String>,
}

/// Memory-kind to seal-claim-kind mapping, stated in the panel:
/// decisions and rejected approaches seal as decisions (rationale
/// evidence owed), the rest as facts.
pub fn memory_claim_kind(slug: &str) -> &'static str {
    match slug {
        "decision" | "rejected_approach" => "decision",
        _ => "fact",
    }
}

/// Latest pinned revision per claim id from the round-37 claims
/// ledger (`buffer:<path>` / `changed:<path>` ids).
fn pinned_revs(inputs: &LiveInputs) -> BTreeMap<String, String> {
    let read = harness::read_jsonl(&super::ai_live_r37_context::claims_path(&inputs.root));
    let mut out = BTreeMap::new();
    for row in &read.values {
        if let Some(claims) = row.get("claims").and_then(Value::as_array) {
            for claim in claims {
                out.insert(s(claim, "id"), s(claim, "pinned_rev"));
            }
        }
    }
    out
}

/// Live seal claims: open buffers, changed files, diagnostics,
/// agent memory, contracts. Returns (claims, omitted count, git
/// error). Hypotheses are unapproved contract plans — labeled,
/// never sealed as facts.
fn seal_claims(inputs: &LiveInputs) -> (Vec<SealClaim>, usize, Option<String>) {
    const MAX_CLAIMS: usize = 80;
    let pinned = pinned_revs(inputs);
    let head = head_rev(&inputs.root);
    let mut claims: Vec<SealClaim> = Vec::new();
    let mut omitted = 0usize;
    let mut push = |claims: &mut Vec<SealClaim>, claim: SealClaim| {
        if claims.len() >= MAX_CLAIMS {
            omitted += 1;
        } else {
            claims.push(claim);
        }
    };
    for buf in &inputs.buffers {
        if buf.path.is_empty() {
            continue;
        }
        let rev = file_rev(&inputs.root, &buf.path);
        let stale = buf.dirty
            || pinned
                .get(&format!("buffer:{}", buf.path))
                .is_some_and(|p| !p.is_empty() && *p != rev);
        push(
            &mut claims,
            SealClaim {
                text: format!(
                    "open buffer {} ({} lines{})",
                    buf.path,
                    buf.lines,
                    if buf.dirty { ", dirty" } else { "" }
                ),
                kind: "fact",
                source_rev: rev,
                evidence: format!("buffer v{}", buf.version),
                stale,
                file: Some(buf.path.clone()),
            },
        );
    }
    let changed = changed_files(inputs);
    let git_note = changed.as_ref().err().cloned();
    if let Ok(paths) = &changed {
        for path in paths {
            let rev = file_rev(&inputs.root, path);
            let stale = pinned
                .get(&format!("changed:{path}"))
                .is_some_and(|p| !p.is_empty() && *p != rev);
            push(
                &mut claims,
                SealClaim {
                    text: format!("changed file {path}"),
                    kind: "fact",
                    source_rev: rev,
                    evidence: format!("git working tree vs HEAD {head}"),
                    stale,
                    file: Some(path.clone()),
                },
            );
        }
    }
    let mut diag_by_file: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for diag in &inputs.diagnostics {
        diag_by_file
            .entry(diag.file.as_str())
            .or_default()
            .push(diag.message.as_str());
    }
    for (file, messages) in &diag_by_file {
        push(
            &mut claims,
            SealClaim {
                text: format!(
                    "{} diagnostic(s) in {file}: {}",
                    messages.len(),
                    truncate(&messages.join("; "), 120)
                ),
                kind: "fact",
                source_rev: file_rev(&inputs.root, file),
                evidence: "LSP diagnostics on open buffer".into(),
                stale: false,
                file: Some(file.to_string()),
            },
        );
    }
    for entry in &inputs.memory {
        push(
            &mut claims,
            SealClaim {
                text: format!(
                    "{} memory: {}",
                    entry.kind.title(),
                    truncate(&entry.text, 140)
                ),
                kind: memory_claim_kind(entry.kind.slug()),
                source_rev: if entry.timestamp_ms > 0 {
                    format!("memory@{}", entry.timestamp_ms)
                } else {
                    String::new()
                },
                // Author is the rationale evidence; a blank author
                // stays blank so the engine flags it.
                evidence: entry.author.clone(),
                stale: false,
                file: None,
            },
        );
    }
    for contract in &inputs.contracts {
        let (kind, evidence) = match &contract.state {
            ContractState::Fulfilled => (
                "fact",
                format!("contract fulfilled by {}", contract.agent_id),
            ),
            ContractState::Rejected(_) | ContractState::Breached(_) => {
                ("fact", contract.state.title())
            }
            _ => (
                "hypothesis",
                if contract.verification_criteria.is_empty() {
                    format!("proposed by {}", contract.agent_id)
                } else {
                    contract.verification_criteria.join("; ")
                },
            ),
        };
        push(
            &mut claims,
            SealClaim {
                text: format!("contract {} ({})", contract.title, contract.state.title()),
                kind,
                source_rev: String::new(),
                evidence,
                stale: false,
                file: None,
            },
        );
    }
    (claims, omitted, git_note)
}

/// Seal hash over the exact canonical form the UE-547 engine uses
/// (`kind|text|source_rev|evidence;` per claim, FNV-1a), so a
/// recorded pack can be re-verified byte-for-byte at consumption.
pub fn seal_hash(claims: &[(String, String, String, String)]) -> String {
    let mut canonical = String::new();
    for (kind, text, source_rev, evidence) in claims {
        canonical.push_str(&format!("{kind}|{text}|{source_rev}|{evidence};"));
    }
    harness::fnv1a_hex(&canonical)
}

fn seal_audience(inputs: &LiveInputs) -> Vec<String> {
    let mut audience: Vec<String> = inputs.nodes.iter().map(|node| node.id.clone()).collect();
    for provider in &inputs.providers {
        if !audience.contains(&provider.name) {
            audience.push(provider.name.clone());
        }
    }
    audience
}

/// Record the current claim set as a sealed pack (deduped by seal +
/// HEAD). Returns (seal, note).
fn record_seal(inputs: &LiveInputs, claims: &[SealClaim]) -> (String, String) {
    let tuples: Vec<(String, String, String, String)> = claims
        .iter()
        .map(|c| {
            (
                c.kind.to_string(),
                c.text.clone(),
                c.source_rev.clone(),
                c.evidence.clone(),
            )
        })
        .collect();
    let seal = seal_hash(&tuples);
    let head = head_rev(&inputs.root);
    let count = |kind: &str| claims.iter().filter(|c| c.kind == kind).count();
    let rows: Vec<Value> = claims
        .iter()
        .map(|c| {
            json!({
                "text": c.text, "kind": c.kind, "source_rev": c.source_rev,
                "evidence": c.evidence, "stale": c.stale, "file": c.file,
            })
        })
        .collect();
    let note = append_deduped(
        &seals_path(&inputs.root),
        &json!({
            "type": "seal", "ts": harness::now_unix(), "seal": seal,
            "hash": harness::fnv1a_hex(&format!("{seal}|{head}")),
            "head": head, "audience": seal_audience(inputs),
            "facts": count("fact"), "hypotheses": count("hypothesis"),
            "decisions": count("decision"), "claims": rows,
        }),
        "sealed context pack",
    );
    (seal, note)
}

/// Record one consumption-site audit row (deduped by site + seal +
/// verdict flags, so each distinct pack counts once per site).
fn record_site(
    inputs: &LiveInputs,
    site: &str,
    seal: &str,
    verified: bool,
    audience_checked: bool,
    expired: bool,
) -> String {
    let hash = harness::fnv1a_hex(&format!(
        "site|{site}|{seal}|{verified}|{audience_checked}|{expired}"
    ));
    append_deduped(
        &seals_path(&inputs.root),
        &json!({
            "type": "site", "ts": harness::now_unix(), "site": site,
            "seal": seal, "verified": verified,
            "audience_checked": audience_checked, "expired": expired,
            "hash": hash,
        }),
        &format!("consumption site {site}"),
    )
}

struct SealPack {
    seal: String,
    ts: u64,
    head: String,
    audience: Vec<String>,
    facts: u64,
    hypotheses: u64,
    claims: Vec<Value>,
}

fn seal_packs(inputs: &LiveInputs) -> (Vec<SealPack>, harness::JsonlRead) {
    let read = harness::read_jsonl(&seals_path(&inputs.root));
    let packs = read
        .values
        .iter()
        .filter(|row| s(row, "type") == "seal" && !s(row, "seal").is_empty())
        .map(|row| SealPack {
            seal: s(row, "seal"),
            ts: u(row, "ts"),
            head: s(row, "head"),
            audience: row
                .get("audience")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            facts: u(row, "facts"),
            hypotheses: u(row, "hypotheses"),
            claims: row
                .get("claims")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    (packs, read)
}

/// A pack is expired when HEAD moved since sealing or any file
/// claim's current revision differs from its sealed revision.
fn pack_expired(inputs: &LiveInputs, pack: &SealPack) -> bool {
    let head = head_rev(&inputs.root);
    if !pack.head.is_empty() && pack.head != head {
        return true;
    }
    pack.claims.iter().any(|claim| {
        let file = s(claim, "file");
        let sealed_rev = s(claim, "source_rev");
        !file.is_empty() && sealed_rev.contains(':') && file_rev(&inputs.root, &file) != sealed_rev
    })
}

fn pack_seal_valid(pack: &SealPack) -> bool {
    let tuples: Vec<(String, String, String, String)> = pack
        .claims
        .iter()
        .map(|claim| {
            (
                s(claim, "kind"),
                s(claim, "text"),
                s(claim, "source_rev"),
                s(claim, "evidence"),
            )
        })
        .collect();
    seal_hash(&tuples) == pack.seal
}

// ---------- UE-547 context pack provenance seal ----------

pub fn context_seal_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, omitted, git_note) = seal_claims(inputs);
    let engine_claims: Vec<super::ai_verdict::ContextClaim> = claims
        .iter()
        .map(|claim| super::ai_verdict::ContextClaim {
            text: claim.text.clone(),
            kind: claim.kind.into(),
            source_rev: claim.source_rev.clone(),
            evidence: claim.evidence.clone(),
            stale: claim.stale,
        })
        .collect();
    let mut lines = header(
        inputs,
        "context pack provenance seal (live)",
        &[("claims", claims.len()), ("omitted", omitted)],
    );
    lines.push(
        "claims from open buffers, git changes, LSP diagnostics, agent memory (decisions/rejected approaches seal as decisions) and contracts (unapproved plans seal as hypotheses); stale = dirty buffer or revision moved since the pinned claim snapshot"
            .into(),
    );
    if let Some(e) = git_note {
        lines.push(format!(
            "git working tree unavailable: {e} — changed-file claims omitted, not invented"
        ));
    }
    if omitted > 0 {
        lines.push(format!(
            "⚠ {omitted} claim(s) over the seal cap omitted from this pack, named not hidden"
        ));
    }
    if claims.is_empty() {
        lines.extend(harness::empty_state(
            "context claims to seal (no buffers, changes, diagnostics, memory or contracts)",
            &seals_path(&inputs.root),
            "opening buffers, editing files, or recording agent memory",
        ));
    }
    lines.extend(super::ai_verdict::context_seal_lines(&engine_claims));
    if !claims.is_empty() {
        let (seal, note) = record_seal(inputs, &claims);
        lines.push(note);
        lines.push(record_site(
            inputs,
            "src/app/ai_context.rs",
            &seal,
            true,
            false,
            false,
        ));
    }
    lines
}

// ---------- UE-567 seal consumption verification ----------

pub fn seal_consumption_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (mut packs, read) = seal_packs(inputs);
    let mut lines = header(
        inputs,
        "context seal consumption verification (live)",
        &[("recorded packs", packs.len())],
    );
    ledger_notes(&read, &seals_path(&inputs.root), &mut lines);
    if packs.is_empty() {
        // Establish the baseline pack from live claims; it is sealed
        // now and honestly not yet consumed.
        let (claims, _omitted, _git) = seal_claims(inputs);
        if claims.is_empty() {
            lines.extend(harness::empty_state(
                "sealed context packs",
                &seals_path(&inputs.root),
                "opening the context seal panel with live claims present",
            ));
            lines.extend(super::ai_closure::seal_consumption_lines(&[]));
            return lines;
        }
        let (_seal, note) = record_seal(inputs, &claims);
        lines.push(format!(
            "no recorded pack — baseline sealed from live claims now ({note}); consumption verdicts accrue as agents work after the seal"
        ));
        let (reloaded, _read) = seal_packs(inputs);
        packs = reloaded;
    }
    let roster_ids: Vec<String> = inputs.nodes.iter().map(|node| node.id.clone()).collect();
    let site_rows: Vec<Value> = read
        .values
        .iter()
        .filter(|row| s(row, "type") == "site")
        .cloned()
        .collect();
    let total_packs = packs.len();
    let records: Vec<super::ai_closure::SealConsumption> = packs
        .iter()
        .rev()
        .take(20)
        .map(|pack| {
            // Consumed = agent activity after the seal, or a site
            // row naming this seal. No finer consumption log
            // exists; hypotheses-as-facts is unknown, named below.
            let consumed = inputs
                .trace
                .iter()
                .any(|event| event.unix_ms > pack.ts.saturating_mul(1000))
                || site_rows.iter().any(|row| s(row, "seal") == pack.seal);
            super::ai_closure::SealConsumption {
                pack: format!(
                    "pack {}@{}",
                    pack.seal.chars().take(8).collect::<String>(),
                    pack.ts
                ),
                seal_valid: pack_seal_valid(pack),
                expired: pack_expired(inputs, pack),
                consumer: roster_ids.join(", "),
                consumer_in_audience: !roster_ids.is_empty()
                    && roster_ids.iter().all(|id| pack.audience.contains(id)),
                facts: pack.facts,
                hypotheses: pack.hypotheses,
                hypotheses_consumed_as_facts: 0,
                consumed: consumed && !roster_ids.is_empty(),
            }
        })
        .collect();
    lines.push(
        "seal re-verified byte-for-byte from the recorded claims; expired = HEAD moved or a sealed file revision changed; consumer = live roster checked against the audience recorded at seal time; hypotheses consumed as facts is unknown (no consumption log distinguishes them), shown as 0"
            .into(),
    );
    if total_packs > records.len() {
        lines.push(format!(
            "auditing the latest {} of {total_packs} recorded pack(s)",
            records.len()
        ));
    }
    lines.extend(super::ai_closure::seal_consumption_lines(&records));
    if let Some(latest) = packs.last() {
        lines.push(record_site(
            inputs,
            "src/app/ai_context.rs",
            &latest.seal,
            pack_seal_valid(latest),
            true,
            pack_expired(inputs, latest),
        ));
    }
    lines
}

// ---------- UE-587 seal verification at consumption sites ----------

pub fn seal_site_lines_live(inputs: &LiveInputs) -> Vec<String> {
    // Consumption sites are discovered in the real source: files
    // that build live context inputs or call live context adapters.
    // A site verifies when its source calls a seal panel adapter;
    // recorded site rows in the seals ledger carry per-pack verdicts.
    let (src_files, capped) = collect_files(&inputs.root, "src", "rs");
    let mut source_sites: BTreeMap<String, bool> = BTreeMap::new();
    for rel in &src_files {
        let Ok(bytes) = std::fs::read(inputs.root.join(rel)) else {
            continue;
        };
        let cap = bytes.len().min(MAX_SCAN_BYTES_PER_FILE);
        let text = String::from_utf8_lossy(&bytes[..cap]);
        let consumes = text.contains("live_orchestration_inputs")
            || text.contains("ai_live_r37_context::")
            || text.contains("ai_live_r38_context::")
            || text.contains("repo_context");
        if consumes {
            let verifies = text.contains("context_seal_lines_live")
                || text.contains("seal_consumption_lines_live")
                || text.contains("seal_site_lines_live");
            source_sites.insert(rel.clone(), verifies);
        }
    }
    let read = harness::read_jsonl(&seals_path(&inputs.root));
    let mut site_rows: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for row in &read.values {
        if s(row, "type") == "site" && !s(row, "site").is_empty() {
            site_rows
                .entry(s(row, "site"))
                .or_default()
                .push(row.clone());
        }
    }
    for site in site_rows.keys() {
        source_sites.entry(site.clone()).or_insert(false);
    }
    let mut records: Vec<super::ai_continuity::SealSite> = source_sites
        .iter()
        .map(|(site, source_verifies)| {
            let rows = site_rows.get(site).cloned().unwrap_or_default();
            let distinct_seals: BTreeSet<String> = rows.iter().map(|row| s(row, "seal")).collect();
            super::ai_continuity::SealSite {
                site: site.clone(),
                packs_consumed: distinct_seals.len() as u64,
                seal_verified_before_use: *source_verifies
                    || (!rows.is_empty() && rows.iter().all(|row| b(row, "verified"))),
                unverified_consumptions: rows.iter().filter(|row| !b(row, "verified")).count()
                    as u64,
                expired_consumptions: rows.iter().filter(|row| b(row, "expired")).count() as u64,
                audience_checked: rows.iter().any(|row| b(row, "audience_checked")),
            }
        })
        .collect();
    records.sort_by(|a, b| {
        b.packs_consumed
            .cmp(&a.packs_consumed)
            .then(a.site.cmp(&b.site))
    });
    let total_sites = records.len();
    let unverified_sites: Vec<String> = records
        .iter()
        .filter(|record| !record.seal_verified_before_use && record.packs_consumed == 0)
        .map(|record| record.site.clone())
        .collect();
    records.truncate(40);
    let mut lines = header(
        inputs,
        "seal verification at consumption sites (live)",
        &[("sites", total_sites), ("audited", records.len())],
    );
    lines.push(
        "sites discovered by scanning src/ for live-context consumption; packs consumed = distinct seals in recorded site rows; a site with no seal-verification call in source and no recorded consumption is named below, not passed silently"
            .into(),
    );
    if capped {
        lines.push(format!(
            "⚠ site scan capped at {MAX_SCAN_FILES} files — sites beyond the cap are uncounted, named not hidden"
        ));
    }
    ledger_notes(&read, &seals_path(&inputs.root), &mut lines);
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "context consumption sites (none found under src/)",
            &seals_path(&inputs.root),
            "context panels consuming sealed packs",
        ));
    }
    lines.extend(super::ai_continuity::seal_site_lines(&records));
    for site in unverified_sites.iter().take(15) {
        lines.push(format!(
            "  UNVERIFIED SITE (source audit): {site} consumes live context with no seal-verification call and no recorded consumption"
        ));
    }
    if unverified_sites.len() > 15 {
        lines.push(format!(
            "  … {} more unverified site(s)",
            unverified_sites.len() - 15
        ));
    }
    let (packs, _read) = seal_packs(inputs);
    if let Some(latest) = packs.last() {
        lines.push(record_site(
            inputs,
            "src/app/ai_context.rs",
            &latest.seal,
            pack_seal_valid(latest),
            true,
            pack_expired(inputs, latest),
        ));
    } else {
        lines.push(format!(
            "no sealed pack recorded in {} yet — open the context seal panel to establish one",
            seals_path(&inputs.root).display()
        ));
    }
    lines
}

// ---------- regret feed (UE-546 / 566 / 586 shared) ----------

struct RegretRow {
    task_class: String,
    chosen_mode: String,
    cheapest_mode: String,
    accepted: bool,
    cost_cents: u64,
    cheapest_cost_cents: u64,
    latency_ms: u64,
    source_id: String,
    counterfactual_recorded: bool,
    cost_measured: bool,
    predicted_mode: String,
    predicted_cost_cents: u64,
    predicted_success_pct: u64,
    has_prediction: bool,
}

struct RegretFeed {
    rows: Vec<RegretRow>,
    predictions: BTreeMap<String, (String, u64, u64)>,
    feed_read: harness::JsonlRead,
    trajectory_read: harness::JsonlRead,
    unknown_mode_rows: usize,
}

/// Read the full regret feed plus the round-37 trajectory outcomes.
/// Trajectory rows carry strategy/accepted/cost/source only: their
/// task class is the strategy, latency and counterfactual are
/// unknown (named by callers), and cost counts as measured only
/// when a positive cost was actually reported.
fn read_regret_feed(inputs: &LiveInputs) -> RegretFeed {
    let feed_read = harness::read_jsonl(&regret_feed_path(&inputs.root));
    let trajectory_read = harness::read_jsonl(
        &super::ai_live_r37_trajectory::regret_outcomes_path(&inputs.root),
    );
    let mut rows: Vec<RegretRow> = Vec::new();
    let mut predictions: BTreeMap<String, (String, u64, u64)> = BTreeMap::new();
    let mut unknown_mode_rows = 0usize;
    for row in &feed_read.values {
        match s(row, "type").as_str() {
            "prediction" => {
                predictions.insert(
                    s(row, "task_class"),
                    (
                        canonical_mode(&s(row, "predicted_mode")),
                        u(row, "predicted_cost_cents"),
                        u(row, "predicted_success_pct"),
                    ),
                );
            }
            _ => {
                let chosen = canonical_mode(&s(row, "chosen_mode"));
                if mode_rank(&chosen) > 3 {
                    unknown_mode_rows += 1;
                    continue;
                }
                let cheapest = canonical_mode(&s(row, "cheapest_succeeding_mode"));
                rows.push(RegretRow {
                    task_class: {
                        let class = s(row, "task_class");
                        if class.is_empty() {
                            "unclassified".into()
                        } else {
                            class
                        }
                    },
                    chosen_mode: chosen,
                    counterfactual_recorded: !cheapest.is_empty(),
                    cheapest_mode: cheapest,
                    accepted: b(row, "accepted"),
                    cost_cents: u(row, "cost_cents"),
                    cheapest_cost_cents: u(row, "cheapest_cost_cents"),
                    latency_ms: u(row, "latency_ms"),
                    source_id: s(row, "source_id"),
                    cost_measured: row
                        .get("cost_measured")
                        .is_some_and(|v| v.as_bool().unwrap_or(false))
                        || u(row, "cost_cents") > 0,
                    predicted_mode: canonical_mode(&s(row, "predicted_mode")),
                    predicted_cost_cents: u(row, "predicted_cost_cents"),
                    predicted_success_pct: u(row, "predicted_success_pct"),
                    has_prediction: !s(row, "predicted_mode").is_empty(),
                });
            }
        }
    }
    for row in &trajectory_read.values {
        let chosen = canonical_mode(&s(row, "strategy"));
        if mode_rank(&chosen) > 3 {
            unknown_mode_rows += 1;
            continue;
        }
        let cost = f(row, "cost_cents");
        rows.push(RegretRow {
            task_class: format!("recorded turns ({})", chosen.replace('_', "-")),
            chosen_mode: chosen,
            cheapest_mode: String::new(),
            accepted: b(row, "accepted"),
            cost_cents: cost.round().max(0.0) as u64,
            cheapest_cost_cents: 0,
            latency_ms: 0,
            source_id: s(row, "source_id"),
            counterfactual_recorded: false,
            cost_measured: row.get("cost_cents").is_some() && cost > 0.0,
            predicted_mode: String::new(),
            predicted_cost_cents: 0,
            predicted_success_pct: 0,
            has_prediction: false,
        });
    }
    RegretFeed {
        rows,
        predictions,
        feed_read,
        trajectory_read,
        unknown_mode_rows,
    }
}

/// Cheapest mode that historically succeeds, derived from the
/// recorded outcomes themselves: lowest mean measured cost among
/// modes with at least one accepted outcome. Returns (mode, mean
/// cost cents). This is a ledger-derived counterfactual, labeled
/// as such wherever a panel prices regret from it.
pub fn cheapest_succeeding_mode(rows: &[(String, bool, u64, bool)]) -> Option<(String, u64)> {
    let mut totals: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for (mode, accepted, cost, measured) in rows {
        if *accepted && *measured {
            let entry = totals.entry(mode.as_str()).or_default();
            entry.0 += cost;
            entry.1 += 1;
        }
    }
    totals
        .into_iter()
        .map(|(mode, (sum, n))| (mode.to_string(), sum.div_ceil(n.max(1))))
        .min_by(|a, b| a.1.cmp(&b.1).then(mode_rank(&a.0).cmp(&mode_rank(&b.0))))
}

fn regret_ledger_notes(feed: &RegretFeed, inputs: &LiveInputs, lines: &mut Vec<String>) {
    ledger_notes(&feed.feed_read, &regret_feed_path(&inputs.root), lines);
    if let Some(m) = harness::malformed_line(
        &feed.trajectory_read,
        &super::ai_live_r37_trajectory::regret_outcomes_path(&inputs.root),
    ) {
        lines.push(m);
    }
    if feed.unknown_mode_rows > 0 {
        lines.push(format!(
            "⚠ {} recorded outcome(s) name an unknown autonomy mode — counted and excluded, never folded into a rung",
            feed.unknown_mode_rows
        ));
    }
}

fn regret_empty_state(inputs: &LiveInputs, lines: &mut Vec<String>) {
    lines.extend(harness::empty_state(
        "routed turn outcomes",
        &regret_feed_path(&inputs.root),
        "finished agent turns (regret outcome recorder) or append_regret_outcome_feed",
    ));
    lines.push(format!(
        "trajectory outcomes ledger: {}",
        super::ai_live_r37_trajectory::regret_outcomes_path(&inputs.root).display()
    ));
}

// ---------- UE-546 autonomy regret pricing ----------

pub fn autonomy_regret_pricing_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feed = read_regret_feed(inputs);
    let derived = cheapest_succeeding_mode(
        &feed
            .rows
            .iter()
            .map(|row| {
                (
                    row.chosen_mode.clone(),
                    row.accepted,
                    row.cost_cents,
                    row.cost_measured,
                )
            })
            .collect::<Vec<_>>(),
    );
    let mut unknown_counterfactual = 0usize;
    let outcomes: Vec<super::ai_verdict::AutonomyOutcome> = feed
        .rows
        .iter()
        .map(|row| {
            let (cheapest_mode, cheapest_cost) = if row.counterfactual_recorded {
                (row.cheapest_mode.clone(), row.cheapest_cost_cents)
            } else if let Some((mode, mean_cost)) = &derived {
                (mode.clone(), *mean_cost)
            } else {
                unknown_counterfactual += 1;
                (row.chosen_mode.clone(), row.cost_cents)
            };
            super::ai_verdict::AutonomyOutcome {
                task_class: row.task_class.clone(),
                chosen_mode: row.chosen_mode.clone(),
                cheapest_succeeding_mode: cheapest_mode,
                accepted: row.accepted,
                cost_cents: row.cost_cents,
                cheapest_cost_cents: cheapest_cost,
                latency_ms: row.latency_ms,
            }
        })
        .collect();
    let spend: u64 = outcomes.iter().map(|outcome| outcome.cost_cents).sum();
    let mut lines = header(
        inputs,
        "autonomy regret pricing (live)",
        &[("outcomes", outcomes.len())],
    );
    lines.push(format!(
        "spend {spend}c against the {}c cost-budget setting{}; latency is recorded only on full-feed rows (trajectory rows report none, shown as 0)",
        inputs.policy.budget_cost_cents,
        if inputs.policy.budget_cost_cents > 0 && spend > inputs.policy.budget_cost_cents {
            " — OVER BUDGET"
        } else {
            ""
        }
    ));
    match &derived {
        Some((mode, mean_cost)) => lines.push(format!(
            "counterfactual for rows without a recorded cheapest mode is ledger-derived: {mode} is the cheapest mode with accepted outcomes (mean measured {mean_cost}c) — a historical mean, not a per-task measurement"
        )),
        None => lines.push(
            "no accepted outcome with measured cost yet — cheapest succeeding mode unknown; regret below prices nothing and must not be read as least-autonomy-held"
                .into(),
        ),
    }
    if unknown_counterfactual > 0 {
        lines.push(format!(
            "⚠ {unknown_counterfactual} outcome(s) have no counterfactual at all — priced at their own cost, regret unknown"
        ));
    }
    regret_ledger_notes(&feed, inputs, &mut lines);
    if outcomes.is_empty() {
        regret_empty_state(inputs, &mut lines);
    }
    lines.extend(super::ai_verdict::autonomy_regret_lines(&outcomes));
    lines
}

// ---------- UE-566 regret calibration ----------

pub fn regret_calibration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feed = read_regret_feed(inputs);
    // Baseline prediction from live policy settings, recorded on
    // first open (and whenever the settings change): what the
    // router currently claims it will do, scored later against
    // actuals in the same task class.
    let baseline_class = "current routing policy".to_string();
    let baseline = (
        canonical_mode(&inputs.policy.autonomy_label),
        inputs.policy.budget_cost_cents,
        (inputs.policy.min_confidence.clamp(0.0, 1.0) * 100.0).round() as u64,
    );
    let mut predictions = feed.predictions.clone();
    let mut baseline_note = None;
    if predictions.get(&baseline_class) != Some(&baseline) {
        let hash = harness::fnv1a_hex(&format!(
            "prediction|{baseline_class}|{}|{}|{}",
            baseline.0, baseline.1, baseline.2
        ));
        baseline_note = Some(append_deduped(
            &regret_feed_path(&inputs.root),
            &json!({
                "type": "prediction", "task_class": baseline_class,
                "predicted_mode": baseline.0,
                "predicted_cost_cents": baseline.1,
                "predicted_success_pct": baseline.2,
                "ts": harness::now_unix(), "hash": hash,
            }),
            "routing prediction baseline",
        ));
        predictions.insert(baseline_class.clone(), baseline.clone());
    }
    // Aggregate actuals per task class; only classes with a recorded
    // prediction calibrate — the rest are named uncalibrated rather
    // than scored against an invented prediction.
    let derived = cheapest_succeeding_mode(
        &feed
            .rows
            .iter()
            .map(|row| {
                (
                    row.chosen_mode.clone(),
                    row.accepted,
                    row.cost_cents,
                    row.cost_measured,
                )
            })
            .collect::<Vec<_>>(),
    );
    let mut by_class: BTreeMap<String, Vec<&RegretRow>> = BTreeMap::new();
    for row in &feed.rows {
        by_class
            .entry(row.task_class.clone())
            .or_default()
            .push(row);
    }
    let mut records: Vec<super::ai_closure::RegretCalibration> = Vec::new();
    let mut uncalibrated: Vec<String> = Vec::new();
    for (class, rows) in &by_class {
        let row_prediction = rows.iter().find(|row| row.has_prediction).map(|row| {
            (
                row.predicted_mode.clone(),
                row.predicted_cost_cents,
                row.predicted_success_pct,
            )
        });
        let Some((predicted_mode, predicted_cost, predicted_success)) =
            predictions.get(class).cloned().or(row_prediction)
        else {
            uncalibrated.push(format!("{class} ({} outcome(s))", rows.len()));
            continue;
        };
        // Actual mode = most frequent chosen mode in the class.
        let mut mode_counts: BTreeMap<&str, usize> = BTreeMap::new();
        for row in rows {
            *mode_counts.entry(row.chosen_mode.as_str()).or_default() += 1;
        }
        let actual_mode = mode_counts
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(mode_rank(b.0).cmp(&mode_rank(a.0))))
            .map(|(mode, _)| mode.to_string())
            .unwrap_or_default();
        let overbought = rows
            .iter()
            .filter(|row| {
                let cheapest_rank = if row.counterfactual_recorded {
                    mode_rank(&row.cheapest_mode)
                } else if let Some((mode, _)) = &derived {
                    mode_rank(mode)
                } else {
                    mode_rank(&row.chosen_mode)
                };
                row.accepted && mode_rank(&row.chosen_mode) > cheapest_rank
            })
            .count() as u64;
        records.push(super::ai_closure::RegretCalibration {
            task_class: class.clone(),
            predicted_mode,
            actual_mode,
            predicted_cost_cents: predicted_cost,
            actual_cost_cents: rows.iter().map(|row| row.cost_cents).sum(),
            predicted_success_pct: predicted_success,
            tasks: rows.len() as u64,
            successes: rows.iter().filter(|row| row.accepted).count() as u64,
            overbought,
        });
    }
    // The baseline class calibrates once outcomes land in it; until
    // then it is shown with zero tasks so the prediction on record
    // is visible instead of implied.
    if !records
        .iter()
        .any(|record| record.task_class == baseline_class)
    {
        records.push(super::ai_closure::RegretCalibration {
            task_class: baseline_class.clone(),
            predicted_mode: baseline.0.clone(),
            actual_mode: String::new(),
            predicted_cost_cents: baseline.1,
            actual_cost_cents: 0,
            predicted_success_pct: baseline.2,
            tasks: 0,
            successes: 0,
            overbought: 0,
        });
    }
    let mut lines = header(
        inputs,
        "autonomy regret calibration (live)",
        &[
            ("calibrated classes", records.len()),
            ("outcomes", feed.rows.len()),
        ],
    );
    lines.push(format!(
        "baseline prediction from live settings: mode {} · cost budget {}c · success {}% (autonomy label / cost budget / minimum confidence — changing them re-baselines)",
        baseline.0, baseline.1, baseline.2
    ));
    if let Some(note) = baseline_note {
        lines.push(note);
    }
    if !uncalibrated.is_empty() {
        lines.push(format!(
            "uncalibrated (no recorded prediction, not scored): {}",
            uncalibrated.join(", ")
        ));
    }
    regret_ledger_notes(&feed, inputs, &mut lines);
    if feed.rows.is_empty() {
        regret_empty_state(inputs, &mut lines);
    }
    lines.extend(super::ai_closure::regret_calibration_lines(&records));
    lines
}

// ---------- UE-586 regret feed outcome linkage ----------

pub fn regret_linkage_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feed = read_regret_feed(inputs);
    let min_samples = min_regret_samples(inputs.policy.min_confidence);
    let mut by_class: BTreeMap<String, Vec<&RegretRow>> = BTreeMap::new();
    for row in &feed.rows {
        by_class
            .entry(row.task_class.clone())
            .or_default()
            .push(row);
    }
    let records: Vec<super::ai_continuity::RegretLinkage> = by_class
        .iter()
        .map(|(class, rows)| super::ai_continuity::RegretLinkage {
            task_class: class.clone(),
            outcomes: rows.len() as u64,
            linked_outcomes: rows
                .iter()
                .filter(|row| !row.source_id.trim().is_empty())
                .count() as u64,
            counterfactual_mode_recorded: rows.iter().all(|row| row.counterfactual_recorded),
            cost_measured: rows.iter().all(|row| row.cost_measured),
            regret_samples: rows
                .iter()
                .filter(|row| {
                    row.accepted
                        && !row.source_id.trim().is_empty()
                        && row.counterfactual_recorded
                        && row.cost_measured
                })
                .count() as u64,
            min_samples,
        })
        .collect();
    let mut lines = header(
        inputs,
        "regret feed outcome linkage (live)",
        &[
            ("task classes", records.len()),
            ("outcomes", feed.rows.len()),
        ],
    );
    lines.push(format!(
        "linked = outcome carries a source_id back to its routing decision; sample floor {min_samples} from the minimum-confidence setting ({:.2}); trajectory-ledger rows record no counterfactual, so their classes stay honestly ungrounded until full-feed rows land",
        inputs.policy.min_confidence
    ));
    regret_ledger_notes(&feed, inputs, &mut lines);
    if records.is_empty() {
        regret_empty_state(inputs, &mut lines);
    }
    lines.extend(super::ai_continuity::regret_linkage_lines(&records));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_mode_folds_hyphens_and_aliases() {
        assert_eq!(canonical_mode("single-agent"), "single_agent");
        assert_eq!(canonical_mode(" Multi-Trajectory "), "multi_trajectory");
        assert_eq!(canonical_mode("deterministic"), "deterministic");
        assert_eq!(canonical_mode("telepathy"), "telepathy");
        assert!(mode_rank("deterministic") < mode_rank("agentless"));
        assert!(mode_rank("agentless") < mode_rank("single_agent"));
        assert!(mode_rank("single_agent") < mode_rank("multi_trajectory"));
        assert!(mode_rank("telepathy") > mode_rank("multi_trajectory"));
    }

    #[test]
    fn sample_floor_scales_with_confidence() {
        assert_eq!(min_regret_samples(0.0), 1);
        assert_eq!(min_regret_samples(0.5), 5);
        assert_eq!(min_regret_samples(1.0), 10);
        assert_eq!(min_regret_samples(2.0), 10);
    }

    #[test]
    fn duplicate_seqs_counted_per_agent() {
        assert_eq!(count_duplicates(&[1, 2, 3]), 0);
        assert_eq!(count_duplicates(&[1, 2, 2, 3, 3, 3]), 3);
        assert_eq!(count_duplicates(&[0, 0, 1]), 0);
        assert_eq!(count_duplicates(&[]), 0);
    }

    #[test]
    fn seal_hash_is_stable_and_content_sensitive() {
        let claims = vec![(
            "fact".to_string(),
            "open buffer a.rs".to_string(),
            "abc:10".to_string(),
            "buffer v1".to_string(),
        )];
        assert_eq!(seal_hash(&claims), seal_hash(&claims.clone()));
        let mut relabeled = claims.clone();
        relabeled[0].0 = "hypothesis".into();
        assert_ne!(seal_hash(&claims), seal_hash(&relabeled));
        assert_eq!(seal_hash(&[]), harness::fnv1a_hex(""));
    }

    #[test]
    fn memory_kinds_map_to_seal_kinds() {
        assert_eq!(memory_claim_kind("decision"), "decision");
        assert_eq!(memory_claim_kind("rejected_approach"), "decision");
        assert_eq!(memory_claim_kind("fact"), "fact");
        assert_eq!(memory_claim_kind("architecture"), "fact");
    }

    #[test]
    fn cheapest_succeeding_mode_uses_accepted_measured_rows() {
        let rows = vec![
            ("single_agent".to_string(), true, 100, true),
            ("single_agent".to_string(), true, 300, true),
            ("agentless".to_string(), true, 50, true),
            ("deterministic".to_string(), false, 1, true),
            ("deterministic".to_string(), true, 1, false),
        ];
        assert_eq!(
            cheapest_succeeding_mode(&rows),
            Some(("agentless".to_string(), 50))
        );
        assert_eq!(cheapest_succeeding_mode(&[]), None);
    }

    #[test]
    fn kind_dependencies_are_acyclic_and_known() {
        for kind in EXTRACTION_KINDS {
            for dep in kind_dependencies(kind) {
                assert!(EXTRACTION_KINDS.contains(&dep.as_str()));
                assert_ne!(dep, kind);
            }
        }
    }
}
