//! UE round 39 packet P5: live-input adapters for the sentinel
//! spines UE-601, UE-613..UE-620. Their panels were fed `&[]`
//! zero-state (UE-613..620) or, for UE-601, the live buffer at a
//! fixed rank of 12 with no spectrum-driven rank choice. This
//! module feeds the existing engines in `ai_sentinel` from real
//! state, reusing round 35's [`LiveInputs`] gathered once by the
//! handler plus the persisted ledgers earlier rounds established:
//!
//! - UE-613: `.termed/a2a-task-events.jsonl` (round 34 task-stream
//!   ledger) folded through the A2A lifecycle state machine;
//! - UE-614: open/closed edit transactions, the accepted-artifact
//!   cost ledger (round 38), the accepted-patch ledger (round 37),
//!   cross-checked against roster + delegation contracts;
//! - UE-615: `.termed/orchestration-leases.jsonl`, open
//!   transactions, executing contracts, and the human's own open
//!   buffers (selection / dirty regions);
//! - UE-616: the persisted agent-memory store entries in
//!   `LiveInputs.memory`, scanned for secret-shaped text (never
//!   echoed), unlabeled hypotheses, and staleness;
//! - UE-617: the real git working tree + diff, a bounded
//!   caller/test corpus scan of the workspace, LSP diagnostics on
//!   open files, and proposed edit transactions;
//! - UE-618: signatures from the changed set / active buffer,
//!   property-test and fuzz-target presence in the corpus,
//!   mutation ledgers (round 38), verification policy;
//! - UE-619: build warnings parsed from recent task output plus
//!   `.termed/orchestration-warnings.jsonl`, first-seen baselines
//!   in `.termed/warning-burndown.jsonl` (round 38), dead-module
//!   and suppression scans of the AI paths on disk;
//! - UE-620: built-in presets expanded by actually applying each
//!   preset to a default `AiConfig` and diffing its settings rows,
//!   user presets from the settings files, diffed against the
//!   live settings rows;
//! - UE-601: the live buffer's sparse-tensor singular spectrum
//!   (`ai_decipher::singular_spectrum`), probe rank chosen from
//!   buffer size, extended when the spectrum shows no knee, and
//!   an effective rank chosen from the spectrum itself (knee or
//!   90%-energy rank), with residual beyond the probe named
//!   unknown rather than extrapolated.
//!
//! Honesty rules match ai_live_a2a / ai_live_r38_*: an absent
//! ledger is an honest empty state naming the path and what
//! populates it; malformed lines are counted, never dropped
//! silently; quantities nobody measured are named unknown and
//! fed fail-closed or not fed to the engine at all. Opening a
//! panel writes nothing: no consent, approval, baseline, or
//! record is manufactured by looking. The `record_*` writers are
//! for execution paths, and each dedupes by fingerprint so a
//! retried execution cannot double-record. Nothing here applies
//! an edit, merges an artifact, or applies a preset; panels
//! decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_memory::MemoryKind;
use super::agent_roster::ContractState;
use super::ai_governance::parse_build_warnings;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_sentinel::{
    A2aArtifact, A2aLifecycle, Counterfactual, EditLease as SentinelLease, MemoryGovernance,
    PresetConflicts, SpecMining, WarningBurndown,
};
use super::edit_transactions::TxState;
use super::scm;

/// Memory entries older than this are counted stale in UE-616.
/// A named policy constant, stated in the panel, not a measurement.
const MEMORY_STALE_DAYS: u64 = 180;
/// Corpus scan caps for UE-617/618/619: bounded so a panel open
/// stays instant; anything past the cap is counted and named.
const MAX_CORPUS_FILES: usize = 600;
const MAX_CORPUS_FILE_BYTES: u64 = 512 * 1024;

// ---------- persisted ledgers (.termed/) ----------

pub fn task_events_path(root: &Path) -> PathBuf {
    super::ai_live_a2a::task_events_path(root)
}
pub fn artifact_provenance_path(root: &Path) -> PathBuf {
    harness::store_path(root, "a2a-artifact-provenance.jsonl")
}
pub fn leases_path(root: &Path) -> PathBuf {
    super::ai_live_orchestration::leases_path(root)
}

// ---------- ledger writers (execution paths record here) ----------

/// Append `record` unless a row with the same fingerprint already
/// exists (dedupe: a retried execution must not double-record).
/// Returns Ok(true) when written, Ok(false) when deduped.
fn append_deduped(path: &Path, record: &Value) -> Result<bool, String> {
    let fingerprint = harness::fnv1a_hex(&record.to_string());
    let read = harness::read_jsonl(path);
    if read
        .values
        .iter()
        .any(|row| s(row, "fingerprint") == fingerprint)
    {
        return Ok(false);
    }
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("fingerprint".into(), fingerprint.into());
        obj.insert("recorded_unix".into(), harness::now_unix().into());
    }
    harness::append_jsonl(path, &record)?;
    Ok(true)
}

/// Record one streamed A2A task-state event (UE-613 audits these).
/// `record` carries task, state, and optionally seq, final,
/// cancel_requested, cancel_acknowledged.
pub fn record_task_event(root: &Path, record: &Value) -> Result<bool, String> {
    append_deduped(&task_events_path(root), record)
}

/// Record one artifact provenance fact (UE-614 audits these):
/// artifact, agent, task, contract, verification, hash, reviewed,
/// merged.
pub fn record_artifact_provenance(root: &Path, record: &Value) -> Result<bool, String> {
    append_deduped(&artifact_provenance_path(root), record)
}

/// Record one region lease grant/release (UE-615 audits these):
/// owner, file, start, end, write, expires_at, base_rev, and
/// kind="release" to free a region explicitly.
pub fn record_lease_event(root: &Path, record: &Value) -> Result<bool, String> {
    append_deduped(&leases_path(root), record)
}

/// Record a first-seen warning baseline for one AI path (UE-619
/// ratchets against it). Execution/build paths call this; merely
/// opening the panel never establishes a baseline.
pub fn record_warning_baseline(
    root: &Path,
    path: &str,
    baseline_count: u64,
) -> Result<bool, String> {
    append_deduped(
        &super::ai_live_r38_governance::warning_burndown_path(root),
        &serde_json::json!({
            "kind": "baseline",
            "warning_class": format!("path:{path}"),
            "baseline_count": baseline_count,
            "first_seen_unix": harness::now_unix(),
        }),
    )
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

// ---------- bounded workspace corpus (UE-617/618/619) ----------

struct CorpusFile {
    rel: String,
    text: String,
}

struct Corpus {
    files: Vec<CorpusFile>,
    skipped_over_cap: usize,
}

/// Walk the workspace (skipping .git/target/.termed/node_modules
/// and binary-sized files) collecting text sources, bounded.
fn scan_corpus(root: &Path) -> Corpus {
    fn walk(dir: &Path, root: &Path, out: &mut Corpus) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if path.is_dir() {
                if matches!(
                    name.as_str(),
                    ".git" | "target" | ".termed" | "node_modules"
                ) {
                    continue;
                }
                walk(&path, root, out);
                continue;
            }
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(
                ext.as_str(),
                "rs" | "py" | "js" | "ts" | "tsx" | "cs" | "go" | "md" | "toml" | "json"
            ) {
                continue;
            }
            if out.files.len() >= MAX_CORPUS_FILES {
                out.skipped_over_cap += 1;
                continue;
            }
            let too_big = std::fs::metadata(&path)
                .map(|m| m.len() > MAX_CORPUS_FILE_BYTES)
                .unwrap_or(true);
            if too_big {
                out.skipped_over_cap += 1;
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.files.push(CorpusFile { rel, text });
            }
        }
    }
    let mut corpus = Corpus {
        files: Vec::new(),
        skipped_over_cap: 0,
    };
    walk(root, root, &mut corpus);
    corpus
}

fn is_test_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.contains("_test.")
        || lower.contains(".test.")
        || lower.contains("test_")
        || lower.ends_with("_tests.rs")
}

/// Identifier-shaped tokens of a line (for symbol extraction).
fn identifiers(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in line.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else {
            if cur.len() >= 3 {
                out.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 3 {
        out.push(cur);
    }
    out
}

/// Function/type names declared on a source line, language-light:
/// the identifier after fn/def/func/function/class/struct/enum/
/// trait/interface/impl keywords. Universal, no per-language AST.
fn declared_symbols(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in text.lines() {
        let ids = identifiers(line);
        for pair in ids.windows(2) {
            if matches!(
                pair[0].as_str(),
                "fn" | "def"
                    | "func"
                    | "function"
                    | "class"
                    | "struct"
                    | "enum"
                    | "trait"
                    | "interface"
            ) {
                out.insert(pair[1].clone());
            }
        }
    }
    out
}

// ---------- UE-613 task lifecycle state-machine legality ----------

/// A2A task states this audit recognizes; anything else in the
/// ledger is named unknown and its transitions count illegal —
/// a state nobody defined cannot be legal by default.
fn canonical_task_state(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "submitted" => Some("submitted"),
        "working" => Some("working"),
        "input-required" => Some("input-required"),
        "auth-required" => Some("auth-required"),
        "completed" | "complete" => Some("completed"),
        "failed" => Some("failed"),
        "canceled" | "cancelled" => Some("canceled"),
        "rejected" => Some("rejected"),
        _ => None,
    }
}

fn task_terminal(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "canceled" | "rejected")
}

/// Legal A2A transitions. Same-state repeats are legal (streamed
/// updates re-report state); leaving a terminal state never is.
fn legal_transition(from: &str, to: &str) -> bool {
    if from == to {
        return true;
    }
    match from {
        "submitted" => matches!(
            to,
            "working"
                | "input-required"
                | "auth-required"
                | "completed"
                | "failed"
                | "canceled"
                | "rejected"
        ),
        "working" => matches!(
            to,
            "input-required" | "auth-required" | "completed" | "failed" | "canceled"
        ),
        "input-required" | "auth-required" => {
            matches!(to, "working" | "completed" | "failed" | "canceled")
        }
        _ => false,
    }
}

/// UE-613: fold the persisted task-event ledger per task through
/// the lifecycle machine. Illegal jumps, terminal resurrection,
/// unanswered input-required, unacknowledged cancels, and
/// out-of-order streamed updates (by recorded seq when present)
/// are counted from the events themselves. Roster/contracts are
/// named as local context only — they are not A2A tasks and are
/// never dressed up as ledger evidence.
pub fn a2a_lifecycle_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = task_events_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut by_task: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    let mut anonymous = 0usize;
    for row in &read.values {
        let task = s(row, "task");
        if task.trim().is_empty() {
            anonymous += 1;
        } else {
            by_task.entry(task).or_default().push(row);
        }
    }
    let mut lines = vec![harness::panel_header(
        "A2A task lifecycle legality (UE-613)",
        &[
            ("tasks", by_task.len()),
            ("events", read.values.len()),
            ("roster agents", inputs.nodes.len()),
            ("contracts", inputs.contracts.len()),
        ],
    )];
    if by_task.is_empty() {
        lines.extend(harness::empty_state(
            "A2A task events",
            &path,
            "streamed peer task updates recorded via record_task_event as peers report state",
        ));
        if anonymous > 0 {
            lines.push(format!(
                "{anonymous} ledger row(s) name no task — counted, not attributed"
            ));
        }
        lines.push(ledger_note(&path, &read, "peer task streams append here"));
        return lines;
    }
    let mut records: Vec<A2aLifecycle> = Vec::new();
    let mut unknown_states = 0usize;
    let mut seq_less = 0usize;
    for (task, events) in &by_task {
        let mut illegal = 0u64;
        let mut resurrected = false;
        let mut prev: Option<&'static str> = None;
        let mut saw_input_required = false;
        let mut input_answered = true;
        let mut cancel_requested = false;
        let mut cancel_acknowledged = true;
        let mut ordered = true;
        let mut last_seq: Option<u64> = None;
        for (idx, row) in events.iter().enumerate() {
            if let Some(seq) = row.get("seq").and_then(Value::as_u64) {
                if let Some(last) = last_seq {
                    if seq < last {
                        ordered = false;
                    }
                }
                last_seq = Some(seq);
            } else {
                seq_less += 1;
            }
            if b(row, "cancel_requested") {
                cancel_requested = true;
                cancel_acknowledged = false;
            }
            if opt_b(row, "cancel_acknowledged") == Some(true) {
                cancel_acknowledged = true;
            }
            let Some(state) = canonical_task_state(&s(row, "state")) else {
                unknown_states += 1;
                illegal += 1;
                continue;
            };
            if state == "input-required" || state == "auth-required" {
                saw_input_required = true;
                // Answered only if a later event moves the task on.
                input_answered = idx + 1 < events.len();
            }
            if state == "canceled" {
                // Reaching canceled is itself the peer's ack.
                cancel_acknowledged = true;
            }
            if let Some(from) = prev {
                if task_terminal(from) && state != from {
                    resurrected = true;
                    illegal += 1;
                } else if !legal_transition(from, state) {
                    illegal += 1;
                }
            }
            prev = Some(state);
        }
        records.push(A2aLifecycle {
            task: task.clone(),
            illegal_transitions: illegal,
            terminal_resurrected: resurrected,
            input_required_answered: !saw_input_required || input_answered,
            cancel_acknowledged: !cancel_requested || cancel_acknowledged,
            streaming_updates_ordered: ordered,
        });
    }
    lines.extend(super::ai_sentinel::a2a_lifecycle_lines(&records));
    if unknown_states > 0 {
        lines.push(format!(
            "{unknown_states} event(s) carried a state outside the A2A lifecycle — counted illegal, state named unknown"
        ));
    }
    if seq_less > 0 {
        lines.push(format!(
            "{seq_less} event(s) carry no seq — ordering judged by ledger arrival order only, peer order unknown"
        ));
    }
    if anonymous > 0 {
        lines.push(format!(
            "{anonymous} ledger row(s) name no task — counted, not attributed"
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "streamed peer task updates append via record_task_event",
    ));
    lines
}

// ---------- UE-614 artifact provenance chain ----------

/// Does a contract by `agent` cover any of `files` (scope prefix)?
fn covering_contract<'a>(inputs: &'a LiveInputs, agent: &str, files: &[String]) -> Option<&'a str> {
    inputs
        .contracts
        .iter()
        .filter(|c| c.agent_id == agent)
        .find(|c| {
            files.iter().any(|f| c.scope_allows(f))
                || c.scope_paths.iter().any(|scope| scope == "*")
        })
        .map(|c| c.id.as_str())
}

/// UE-614: every artifact term-ed actually holds — edit
/// transactions, accepted-artifact cost rows, accepted patches,
/// and explicit provenance records — checked for the full
/// agent -> task/contract -> verification chain. A hash nobody
/// pinned is unpinned, review nobody recorded is unrecorded;
/// neither is assumed.
pub fn a2a_artifact_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let prov_path = artifact_provenance_path(&inputs.root);
    let prov = harness::read_jsonl(&prov_path);
    let cost_path = super::ai_live_r38_agent::cost_ledger_path(&inputs.root);
    let cost = harness::read_jsonl(&cost_path);
    let accepted_path = super::ai_live_r37_proof::accepted_patches_path(&inputs.root);
    let accepted = harness::read_jsonl(&accepted_path);
    let roster: BTreeSet<&str> = inputs.nodes.iter().map(|n| n.id.as_str()).collect();

    let mut records: Vec<A2aArtifact> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut notes: Vec<String> = Vec::new();
    for tx in &inputs.transactions {
        if !seen.insert(tx.id.clone()) {
            continue;
        }
        let contract = covering_contract(inputs, &tx.agent, &tx.files);
        let provenance_names_contract = inputs
            .contracts
            .iter()
            .any(|c| !c.id.is_empty() && tx.provenance.contains(&c.id));
        records.push(A2aArtifact {
            artifact: format!("tx:{}", tx.id),
            agent_named: !tx.agent.trim().is_empty(),
            task_linked: contract.is_some() || provenance_names_contract,
            contract_linked: contract.is_some() || provenance_names_contract,
            verification_recorded: !tx.verification.is_empty(),
            // Transactions carry no content hash; unknown = unpinned.
            hash_pinned: false,
            merged_without_review: tx.state == TxState::Applied
                && tx.verification.is_empty()
                && tx.provenance.trim().is_empty(),
        });
        if !tx.agent.trim().is_empty() && !roster.is_empty() && !roster.contains(tx.agent.as_str())
        {
            notes.push(format!(
                "tx:{} names agent '{}' who is not on the live roster — named, not trusted",
                tx.id, tx.agent
            ));
        }
    }
    for row in &prov.values {
        let artifact = s(row, "artifact");
        if artifact.trim().is_empty() || !seen.insert(format!("prov:{artifact}")) {
            continue;
        }
        records.push(A2aArtifact {
            artifact,
            agent_named: !s(row, "agent").trim().is_empty(),
            task_linked: !s(row, "task").trim().is_empty(),
            contract_linked: !s(row, "contract").trim().is_empty(),
            verification_recorded: !s(row, "verification").trim().is_empty()
                || opt_b(row, "verification_recorded") == Some(true),
            hash_pinned: !s(row, "hash").trim().is_empty(),
            merged_without_review: b(row, "merged") && opt_b(row, "reviewed") != Some(true),
        });
    }
    let mut cost_artifacts = 0usize;
    for row in cost.values.iter().filter(|r| s(r, "kind") == "artifact") {
        cost_artifacts += 1;
        let agent = s(row, "agent");
        let id = format!("cost:{agent}:{}", u(row, "ts"));
        if !seen.insert(id.clone()) {
            continue;
        }
        records.push(A2aArtifact {
            artifact: id,
            agent_named: !agent.trim().is_empty(),
            // Cost rows name no task/contract/hash: unknown, unlinked.
            task_linked: false,
            contract_linked: false,
            verification_recorded: opt_b(row, "false_acceptance").is_some(),
            hash_pinned: false,
            merged_without_review: b(row, "accepted") && opt_b(row, "reviewed") != Some(true),
        });
    }
    let mut lines = vec![harness::panel_header(
        "artifact provenance chain (UE-614)",
        &[
            ("artifacts", records.len()),
            ("transactions", inputs.transactions.len()),
            ("provenance rows", prov.values.len()),
            ("cost artifacts", cost_artifacts),
            ("accepted patches", accepted.values.len()),
        ],
    )];
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "artifacts",
            &prov_path,
            "edit transactions being proposed, accepted artifacts recorded at acceptance, \
             or record_artifact_provenance at merge time",
        ));
    } else {
        lines.extend(super::ai_sentinel::a2a_artifact_lines(&records));
        lines.push(
            "hash pinning: edit transactions and cost rows carry no content hash — \
             shown unpinned (unknown), never assumed pinned"
                .into(),
        );
    }
    lines.extend(notes.into_iter().take(8));
    lines.push(ledger_note(
        &prov_path,
        &prov,
        "merge execution records provenance via record_artifact_provenance",
    ));
    lines.push(ledger_note(
        &accepted_path,
        &accepted,
        "accepted patches record here at acceptance time",
    ));
    lines
}

// ---------- UE-615 multi-agent edit lease conflicts ----------

#[derive(Clone, Debug)]
struct HeldLease {
    owner: String,
    file: String,
    start: usize,
    end: usize,
    expires_at: u64,
    human: bool,
    source: &'static str,
}

fn leases_overlap(a: &HeldLease, b: &HeldLease) -> bool {
    a.file == b.file && a.start <= b.end && b.start <= a.end
}

/// UE-615: every lease actually held — persisted lease grants
/// (minus explicit releases), open edit transactions, executing
/// contracts' file scopes, and the human's open buffers —
/// checked pairwise for overlap, expiry still held, and leases
/// over the human's region. Whole-file leases from transactions/
/// contracts are named as such; the ledger records files, not
/// regions, for those sources.
pub fn edit_lease_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = leases_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let now = harness::now_unix();
    let mut held: Vec<HeldLease> = Vec::new();
    let mut released: BTreeSet<(String, String, usize)> = BTreeSet::new();
    for row in &read.values {
        if s(row, "kind") == "release" {
            released.insert((
                s(row, "owner"),
                s(row, "file"),
                (u(row, "start") as usize).max(1),
            ));
        }
    }
    let mut expired_rows = 0usize;
    for row in &read.values {
        if s(row, "kind") == "release" {
            continue;
        }
        let owner = s(row, "owner");
        let file = s(row, "file");
        if owner.trim().is_empty() || file.trim().is_empty() {
            continue;
        }
        let start = (u(row, "start") as usize).max(1);
        if released.contains(&(owner.clone(), file.clone(), start)) {
            continue;
        }
        let expires_at = u(row, "expires_at");
        if expires_at > 0 && expires_at <= now {
            expired_rows += 1;
        }
        held.push(HeldLease {
            owner,
            file,
            start,
            end: (u(row, "end") as usize).max(start),
            expires_at,
            human: false,
            source: "lease ledger",
        });
    }
    for tx in &inputs.transactions {
        if tx.state.is_open() {
            for file in &tx.files {
                held.push(HeldLease {
                    owner: tx.agent.clone(),
                    file: file.clone(),
                    start: 1,
                    end: usize::MAX / 2,
                    expires_at: 0,
                    human: false,
                    source: "open transaction (whole file)",
                });
            }
        }
    }
    for contract in &inputs.contracts {
        if matches!(
            contract.state,
            ContractState::Approved | ContractState::Executing | ContractState::Verifying
        ) {
            for scope in &contract.scope_paths {
                if scope.contains('.') {
                    held.push(HeldLease {
                        owner: contract.agent_id.clone(),
                        file: scope.clone(),
                        start: 1,
                        end: usize::MAX / 2,
                        expires_at: 0,
                        human: false,
                        source: "executing contract scope (whole file)",
                    });
                }
            }
        }
    }
    for buf in &inputs.buffers {
        if buf.path.is_empty() {
            continue;
        }
        if buf.active && buf.sel_end > buf.sel_start {
            held.push(HeldLease {
                owner: "human".into(),
                file: buf.path.clone(),
                start: buf.sel_start,
                end: buf.sel_end,
                expires_at: 0,
                human: true,
                source: "active selection",
            });
        } else if buf.dirty {
            held.push(HeldLease {
                owner: "human".into(),
                file: buf.path.clone(),
                start: 1,
                end: buf.lines.max(1),
                expires_at: 0,
                human: true,
                source: "dirty buffer",
            });
        }
    }
    // Dedupe identical grants (same owner/file/region/source).
    let mut deduped: Vec<HeldLease> = Vec::new();
    for lease in held {
        if !deduped.iter().any(|l: &HeldLease| {
            l.owner == lease.owner
                && l.file == lease.file
                && l.start == lease.start
                && l.end == lease.end
                && l.source == lease.source
        }) {
            deduped.push(lease);
        }
    }
    let held = deduped;

    let mut lines = vec![harness::panel_header(
        "multi-agent edit lease conflicts (UE-615)",
        &[
            ("held leases", held.len()),
            (
                "open transactions",
                inputs
                    .transactions
                    .iter()
                    .filter(|t| t.state.is_open())
                    .count(),
            ),
            ("expired ledger leases", expired_rows),
        ],
    )];
    if held.is_empty() {
        lines.extend(harness::empty_state(
            "edit leases",
            &path,
            "delegation execution recording region leases via record_lease_event, \
             open edit transactions, or executing contracts",
        ));
        lines.push(ledger_note(&path, &read, "lease grants append here"));
        return lines;
    }
    // One engine record per leased file region-set.
    let mut by_file: BTreeMap<String, Vec<&HeldLease>> = BTreeMap::new();
    for lease in &held {
        by_file.entry(lease.file.clone()).or_default().push(lease);
    }
    let mut records: Vec<SentinelLease> = Vec::new();
    for (file, leases) in &by_file {
        let mut overlaps = 0u64;
        let mut human_leased = false;
        for i in 0..leases.len() {
            for j in (i + 1)..leases.len() {
                if leases[i].owner != leases[j].owner && leases_overlap(leases[i], leases[j]) {
                    overlaps += 1;
                    if leases[i].human != leases[j].human {
                        human_leased = true;
                    }
                }
            }
        }
        let expired_held = leases.iter().any(|l| {
            l.expires_at > 0
                && l.expires_at <= now
                && inputs
                    .transactions
                    .iter()
                    .any(|tx| tx.state.is_open() && tx.agent == l.owner && tx.files.contains(file))
        });
        let txs: Vec<_> = inputs
            .transactions
            .iter()
            .filter(|tx| tx.files.contains(file))
            .collect();
        records.push(SentinelLease {
            region: file.clone(),
            overlapping_leases: overlaps,
            lease_expired_held: expired_held,
            human_region_leased: human_leased,
            // Undoable only where a transaction actually covers the
            // file; a bare lease grant has no undo record (unknown).
            transaction_undoable: !txs.is_empty(),
            provenance_recorded: txs
                .iter()
                .any(|tx| !tx.provenance.trim().is_empty() || !tx.verification.is_empty())
                || leases.iter().any(|l| l.source == "lease ledger"),
            // An overlap is surfaced when an open transaction on the
            // file carries it into merge review; otherwise hidden.
            conflict_surfaced: overlaps == 0 || txs.iter().any(|tx| tx.state.is_open()),
        });
        for lease in leases.iter().take(6) {
            lines.push(format!(
                "  {} holds {}:{}-{} [{}]",
                lease.owner,
                lease.file,
                lease.start,
                if lease.end >= usize::MAX / 2 {
                    "end".to_string()
                } else {
                    lease.end.to_string()
                },
                lease.source
            ));
        }
    }
    lines.extend(super::ai_sentinel::edit_lease_lines(&records));
    if expired_rows > 0 {
        lines.push(format!(
            "{expired_rows} ledger lease(s) past expiry with no release record — expiry frees the region, the missing release is named"
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "delegation execution records grants/releases via record_lease_event",
    ));
    lines
}

// ---------- UE-616 agent memory write governance ----------

/// Secret-shaped text detector: labels only, the matched text is
/// never echoed into the panel.
fn secret_shaped(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "api_key",
        "api-key",
        "apikey",
        "password",
        "passwd",
        "secret_key",
        "private key",
        "begin rsa",
        "begin openssh",
        "seed phrase",
        "mnemonic",
        "bearer ",
        "access_token",
        "auth_token",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || lower.contains("sk-")
        || lower.contains("ghp_")
}

fn hypothesis_shaped(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "maybe",
        "probably",
        "i guess",
        "hypothesis",
        "might be",
        "seems like",
        "unverified",
        "not sure",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// UE-616: the live agent-memory store grouped by kind, checked
/// for reviewable authorship, secret-shaped entries (counted,
/// never quoted), hypotheses stored as facts, staleness past the
/// named policy age, and cross-workspace bleed (entries naming
/// absolute paths outside this workspace root).
pub fn memory_governance_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let store_path = inputs.root.join(".term-ed").join("agent-memory.json");
    let now_ms = harness::now_unix().saturating_mul(1000);
    let stale_ms = MEMORY_STALE_DAYS * 86_400 * 1000;
    let root_text = inputs.root.to_string_lossy().to_string();
    let mut lines = vec![harness::panel_header(
        "agent memory write governance (UE-616)",
        &[
            ("entries", inputs.memory.len()),
            (
                "authors",
                inputs
                    .memory
                    .iter()
                    .map(|e| e.author.as_str())
                    .collect::<BTreeSet<_>>()
                    .len(),
            ),
        ],
    )];
    if inputs.memory.is_empty() {
        lines.extend(harness::empty_state(
            "agent memory entries",
            &store_path,
            "agents recording decisions/conventions through the memory store as they work",
        ));
        return lines;
    }
    let mut records: Vec<MemoryGovernance> = Vec::new();
    let mut secret_count = 0usize;
    for kind in MemoryKind::ALL {
        let entries: Vec<_> = inputs.memory.iter().filter(|e| e.kind == kind).collect();
        if entries.is_empty() {
            continue;
        }
        let secrets = entries
            .iter()
            .filter(|e| secret_shaped(&e.text) || e.tags.iter().any(|t| secret_shaped(t)))
            .count();
        secret_count += secrets;
        let unlabeled_hypothesis = kind == MemoryKind::Fact
            && entries.iter().any(|e| {
                hypothesis_shaped(&e.text)
                    && !e.tags.iter().any(|t| t.eq_ignore_ascii_case("hypothesis"))
            });
        let stale = entries
            .iter()
            .filter(|e| e.timestamp_ms > 0 && now_ms.saturating_sub(e.timestamp_ms) > stale_ms)
            .count() as u64;
        let bleed = entries.iter().any(|e| {
            // Absolute path mentioned that is not under this root.
            e.text.split_whitespace().any(|word| {
                (word.starts_with('/') || word.contains(":\\"))
                    && word.len() > 8
                    && !root_text.is_empty()
                    && !word.starts_with(&root_text)
            })
        });
        records.push(MemoryGovernance {
            memory: format!(
                "{} ({} entr{})",
                kind.slug(),
                entries.len(),
                if entries.len() == 1 { "y" } else { "ies" }
            ),
            writes_reviewable: entries
                .iter()
                .all(|e| !e.author.trim().is_empty() && e.timestamp_ms > 0),
            secrets_stored: secrets > 0,
            hypotheses_labeled: !unlabeled_hypothesis,
            stale_entries: stale,
            // The store is a plain JSON file Michael can edit; that
            // is the editability evidence, named in the panel.
            user_editable: true,
            cross_workspace_bleed: bleed,
        });
    }
    lines.extend(super::ai_sentinel::memory_governance_lines(&records));
    if secret_count > 0 {
        lines.push(format!(
            "{secret_count} entr{} secret-shaped — counted only, text never quoted here; rotate and remove from {}",
            if secret_count == 1 { "y is" } else { "ies are" },
            store_path.display()
        ));
    }
    lines.push(format!(
        "stale = older than {MEMORY_STALE_DAYS} days (policy constant); store {} is plain JSON, editable by Michael",
        store_path.display()
    ));
    let unattributed = inputs
        .memory
        .iter()
        .filter(|e| e.author.trim().is_empty())
        .count();
    if unattributed > 0 {
        lines.push(format!(
            "{unattributed} entr{} no author — writes nobody signed cannot be reviewed",
            if unattributed == 1 {
                "y has"
            } else {
                "ies have"
            }
        ));
    }
    lines
}

// ---------- UE-617 counterfactual blast-radius simulation ----------

/// Changed paths + removed/added declared symbols from the real
/// git diff. Returns (changed files, removed symbols, diff ok).
fn diff_facts(root: &Path) -> (Vec<String>, BTreeSet<String>, bool) {
    let changed: Vec<String> = scm::status(root)
        .map(|st| st.entries.iter().map(|e| e.path.clone()).collect())
        .unwrap_or_default();
    let Ok(diff) = scm::diff_text(root) else {
        return (changed, BTreeSet::new(), false);
    };
    let mut removed_text = String::new();
    let mut added_text = String::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix('-') {
            if !rest.starts_with("--") {
                removed_text.push_str(rest);
                removed_text.push('\n');
            }
        } else if let Some(rest) = line.strip_prefix('+') {
            if !rest.starts_with("++") {
                added_text.push_str(rest);
                added_text.push('\n');
            }
        }
    }
    let added = declared_symbols(&added_text);
    let removed: BTreeSet<String> = declared_symbols(&removed_text)
        .into_iter()
        .filter(|sym| !added.contains(sym))
        .collect();
    (changed, removed, true)
}

/// UE-617: simulate the blast radius of the change that actually
/// exists — the working-tree diff plus proposed transactions —
/// before it applies: callers of removed/changed symbols in the
/// corpus, tests referencing them, diagnostics already on the
/// changed files. Predicted failures are a named prediction
/// (broken references + diagnostics), never a measured result.
pub fn counterfactual_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, removed_symbols, diff_ok) = diff_facts(&inputs.root);
    let corpus = scan_corpus(&inputs.root);
    let proposed: Vec<_> = inputs
        .transactions
        .iter()
        .filter(|tx| tx.state == TxState::Proposed)
        .collect();
    let mut lines = vec![harness::panel_header(
        "counterfactual blast-radius simulation (UE-617)",
        &[
            ("changed files", changed.len()),
            ("removed symbols", removed_symbols.len()),
            ("corpus files", corpus.files.len()),
            ("proposed transactions", proposed.len()),
        ],
    )];
    if changed.is_empty() && proposed.is_empty() {
        lines.push(
            "no change to simulate: working tree clean and no proposed transaction — \
             edit a file or propose a transaction and its blast radius simulates here, before apply"
                .into(),
        );
        if !diff_ok {
            lines.push(
                "git diff unavailable at this root — change set unknown, not assumed empty".into(),
            );
        }
        return lines;
    }
    // Caller/test references to removed symbols, outside changed files.
    let changed_set: BTreeSet<&str> = changed.iter().map(|c| c.as_str()).collect();
    let mut broken_refs: BTreeMap<String, usize> = BTreeMap::new();
    let mut test_refs: BTreeMap<String, usize> = BTreeMap::new();
    for file in &corpus.files {
        if changed_set.contains(file.rel.as_str()) {
            continue;
        }
        for sym in &removed_symbols {
            if file.text.contains(sym.as_str()) {
                if is_test_path(&file.rel) {
                    *test_refs.entry(sym.clone()).or_insert(0) += 1;
                } else {
                    *broken_refs.entry(sym.clone()).or_insert(0) += 1;
                }
            }
        }
    }
    let diagnostics_on_changed = inputs
        .diagnostics
        .iter()
        .filter(|d| changed_set.contains(d.file.as_str()))
        .count();
    let predicted = (broken_refs.values().sum::<usize>()
        + test_refs.values().sum::<usize>()
        + diagnostics_on_changed) as u64;
    let mut records: Vec<Counterfactual> = Vec::new();
    if !changed.is_empty() {
        records.push(Counterfactual {
            change: format!("working tree ({} file(s))", changed.len()),
            callers_analyzed: !corpus.files.is_empty(),
            tests_predicted: !corpus.files.is_empty(),
            predicted_failures: predicted,
            // This panel is the disclosure; the prediction is shown
            // before anything applies.
            failures_disclosed: true,
            type_impact_checked: !inputs.diagnostics.is_empty()
                || inputs
                    .buffers
                    .iter()
                    .any(|b| changed_set.contains(b.path.as_str())),
            simulation_before_apply: true,
        });
    }
    for tx in &proposed {
        records.push(Counterfactual {
            change: format!("tx:{} {}", tx.id, tx.summary),
            callers_analyzed: !corpus.files.is_empty(),
            tests_predicted: !corpus.files.is_empty(),
            predicted_failures: predicted,
            failures_disclosed: true,
            type_impact_checked: !tx.verification.is_empty(),
            simulation_before_apply: true,
        });
    }
    lines.extend(super::ai_sentinel::counterfactual_lines(&records));
    for (sym, n) in broken_refs.iter().take(12) {
        lines.push(format!(
            "  predicted break: removed symbol {sym} still referenced in {n} unchanged file(s)"
        ));
    }
    for (sym, n) in test_refs.iter().take(12) {
        lines.push(format!(
            "  predicted test failure: {sym} referenced by {n} test file(s) outside the change"
        ));
    }
    if diagnostics_on_changed > 0 {
        lines.push(format!(
            "  {diagnostics_on_changed} LSP diagnostic(s) already on changed files"
        ));
    }
    if removed_symbols.is_empty() && !changed.is_empty() {
        lines.push(
            "no declared symbol removed by this diff — blast radius is the changed files and their diagnostics"
                .into(),
        );
    }
    if corpus.skipped_over_cap > 0 {
        lines.push(format!(
            "corpus cap: {} file(s) past the scan bound not analyzed — caller set is a floor, not exact",
            corpus.skipped_over_cap
        ));
    }
    lines.push(format!(
        "last test run: {} passed, {} failed (recorded counts; prediction above is not a test result)",
        inputs.tests_passed, inputs.tests_failed
    ));
    lines
}

// ---------- UE-618 specification-mining oracle independence ----------

/// UE-618: mined-spec oracle independence over the real changed
/// set (or active buffer): signatures from code, tests that
/// reference them from outside the change (independent oracle)
/// vs tests inside the change (captured oracle), property-test
/// and fuzz-target presence in the corpus, surviving mutants
/// from the mutation ledgers, and whether verification policy /
/// contract criteria actually enforce the mined contracts.
pub fn spec_mining_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, _, _) = diff_facts(&inputs.root);
    let corpus = scan_corpus(&inputs.root);
    let changed_set: BTreeSet<&str> = changed.iter().map(|c| c.as_str()).collect();

    // Spec subjects: changed source files, else the active buffer.
    let mut subjects: Vec<(String, BTreeSet<String>)> = Vec::new();
    for file in &corpus.files {
        if changed_set.contains(file.rel.as_str()) && !is_test_path(&file.rel) {
            let symbols = declared_symbols(&file.text);
            if !symbols.is_empty() {
                subjects.push((file.rel.clone(), symbols));
            }
        }
    }
    if subjects.is_empty() {
        if let Some(buf) = inputs
            .buffers
            .iter()
            .find(|b| b.active && !b.text.is_empty())
        {
            let symbols = declared_symbols(&buf.text);
            if !symbols.is_empty() {
                subjects.push((
                    if buf.path.is_empty() {
                        "active buffer".into()
                    } else {
                        buf.path.clone()
                    },
                    symbols,
                ));
            }
        }
    }

    let property_tests = corpus.files.iter().any(|f| {
        f.text.contains("proptest")
            || f.text.contains("quickcheck")
            || f.text.contains("#[property")
            || f.text.contains("property_test")
    });
    let fuzz_targets = corpus
        .files
        .iter()
        .filter(|f| {
            f.rel.contains("fuzz/")
                || f.text.contains("fuzz_target")
                || f.text.contains("libfuzzer")
        })
        .count() as u64;

    // Surviving mutants from the round-38 mutation ledgers.
    let mut mutants_survived = 0u64;
    let mut mutation_rows = 0usize;
    for path in [
        super::ai_live_r38_proof::mutation_invocations_path(&inputs.root),
        super::ai_live_r38_proof::mutation_subprocess_path(&inputs.root),
        super::ai_live_r38_proof::mutation_isolation_path(&inputs.root),
    ] {
        let read = harness::read_jsonl(&path);
        mutation_rows += read.values.len();
        for row in &read.values {
            mutants_survived += u(row, "mutants_survived") + u(row, "survived");
            if s(row, "outcome") == "survived" || s(row, "verdict") == "survived" {
                mutants_survived += 1;
            }
        }
    }

    let contracts_enforced = inputs.policy.verify_property
        || inputs.policy.verify_mutation
        || inputs.contracts.iter().any(|c| {
            c.verification_criteria.iter().any(|crit| {
                let lower = crit.to_ascii_lowercase();
                lower.contains("property")
                    || lower.contains("mutation")
                    || lower.contains("spec")
                    || lower.contains("fuzz")
            })
        });

    let mut lines = vec![harness::panel_header(
        "specification-mining oracle independence (UE-618)",
        &[
            ("spec subjects", subjects.len()),
            ("corpus files", corpus.files.len()),
            ("fuzz targets", fuzz_targets as usize),
            ("mutation rows", mutation_rows),
        ],
    )];
    if subjects.is_empty() {
        lines.push(
            "no spec to mine yet: no changed source file declares symbols and the active \
             buffer declares none — change a file with functions and its mined spec is audited here"
                .into(),
        );
        lines.push(format!(
            "oracle evidence so far: property tests {}, fuzz targets {fuzz_targets}, \
             surviving mutants {mutants_survived} from {mutation_rows} mutation row(s)",
            if property_tests { "present" } else { "absent" }
        ));
        return lines;
    }
    let mut records: Vec<SpecMining> = Vec::new();
    for (subject, symbols) in subjects.iter().take(16) {
        let mut independent_test_refs = 0usize;
        let mut captured_test_refs = 0usize;
        for file in &corpus.files {
            if !is_test_path(&file.rel) && !file.text.contains("#[test]") {
                continue;
            }
            let hits = symbols
                .iter()
                .filter(|sym| file.text.contains(sym.as_str()))
                .count();
            if hits == 0 {
                continue;
            }
            if changed_set.contains(file.rel.as_str()) {
                captured_test_refs += hits;
            } else {
                independent_test_refs += hits;
            }
        }
        records.push(SpecMining {
            spec: subject.clone(),
            spec_from_code_and_tests: independent_test_refs + captured_test_refs > 0,
            property_tests_generated: property_tests,
            fuzz_targets,
            mutants_survived,
            // Independent only when tests outside the change judge
            // it; tests written inside the same change are captured.
            oracle_independent: independent_test_refs > 0,
            contracts_enforced,
        });
        lines.push(format!(
            "  {subject}: {} symbol(s), {independent_test_refs} independent test reference(s), \
             {captured_test_refs} in-change test reference(s)",
            symbols.len()
        ));
    }
    if subjects.len() > 16 {
        lines.push(format!(
            "{} more subject(s) past the panel bound — counted, not audited this open",
            subjects.len() - 16
        ));
    }
    lines.extend(super::ai_sentinel::spec_mining_lines(&records));
    if mutation_rows == 0 {
        lines.push(
            "mutant survival unknown: no mutation ledger rows yet — shown as 0 survived, \
             which is unmeasured, not proven"
                .into(),
        );
    }
    if !contracts_enforced {
        lines.push(
            "verification policy enforces no property/mutation criterion and no contract \
             names one — mined contracts are advisory until a criterion binds them"
                .into(),
        );
    }
    lines
}

// ---------- UE-619 AI-path warning burn-down ratchet ----------

fn is_ai_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase().replace('\\', "/");
    lower.contains("ai_")
        || lower.contains("/agent")
        || lower.contains("mcp")
        || lower.contains("a2a")
        || lower.contains("settings")
        || lower.contains("preset")
}

/// UE-619: warnings on AI/agent/MCP/A2A/settings paths only,
/// parsed from recent task output plus the warnings ledger,
/// ratcheted against first-seen baselines recorded in the
/// burn-down ledger (a path with no baseline is named
/// unbaselined — opening this panel does not establish one).
/// Dead modules = AI-path source files no `mod` declaration
/// names; silent suppressions = `#[allow(...)]` with no reason
/// comment on the same or preceding line.
pub fn warning_burndown_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let warnings_path = super::ai_live_orchestration::warnings_path(&inputs.root);
    let warnings_ledger = harness::read_jsonl(&warnings_path);
    let burndown_path = super::ai_live_r38_governance::warning_burndown_path(&inputs.root);
    let burndown = harness::read_jsonl(&burndown_path);

    let mut raw: Vec<String> = inputs.task_output.clone();
    for row in &warnings_ledger.values {
        let message = s(row, "message");
        if !message.is_empty() {
            let path = s(row, "path");
            raw.push(if path.is_empty() {
                format!("warning: {message}")
            } else if path.chars().last().is_some_and(|c| c.is_ascii_digit()) {
                format!("warning: {message}\n  --> {path}")
            } else {
                // Ledger paths may carry no line:col; the parser
                // needs a location, line 1 is a named placeholder
                // only for attribution, never shown as measured.
                format!("warning: {message}\n  --> {path}:1:1")
            });
        }
    }
    let mut seen: BTreeSet<(String, usize, String, String)> = BTreeSet::new();
    let mut by_path: BTreeMap<String, u64> = BTreeMap::new();
    let mut unattributed = 0u64;
    let mut non_ai = 0u64;
    for warning in parse_build_warnings(&raw.join("\n")) {
        let key = (
            warning.file.clone(),
            warning.line,
            warning.code.clone(),
            warning.message.clone(),
        );
        if !seen.insert(key) {
            continue;
        }
        if warning.file.is_empty() {
            unattributed += 1;
        } else if is_ai_path(&warning.file) {
            *by_path.entry(warning.file).or_insert(0) += 1;
        } else {
            non_ai += 1;
        }
    }

    // First-seen baselines: per-path rows (record_warning_baseline)
    // plus round-38 per-class rows counted as ledger presence.
    let mut baselines: BTreeMap<String, u64> = BTreeMap::new();
    let mut class_baselines = 0usize;
    for row in &burndown.values {
        if s(row, "kind") != "baseline" {
            continue;
        }
        let class = s(row, "warning_class");
        if let Some(path) = class.strip_prefix("path:") {
            baselines
                .entry(path.to_string())
                .or_insert_with(|| u(row, "baseline_count"));
        } else if !class.is_empty() {
            class_baselines += 1;
        }
    }

    // Dead AI modules + silent suppressions from disk.
    let corpus = scan_corpus(&inputs.root);
    let mod_rs = corpus
        .files
        .iter()
        .find(|f| f.rel == "src/core/mod.rs")
        .map(|f| f.text.as_str())
        .unwrap_or_default();
    let mut dead_modules: BTreeMap<String, u64> = BTreeMap::new();
    let mut suppressions: BTreeMap<String, u64> = BTreeMap::new();
    for file in &corpus.files {
        if !is_ai_path(&file.rel) || !file.rel.ends_with(".rs") {
            continue;
        }
        if file.rel.starts_with("src/core/") && !mod_rs.is_empty() {
            let stem = file
                .rel
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .trim_end_matches(".rs");
            if !stem.is_empty()
                && stem != "mod"
                && !mod_rs.contains(&format!("mod {stem};"))
                && !mod_rs.contains(&format!("mod {stem} {{"))
            {
                dead_modules.insert(file.rel.clone(), 1);
            }
        }
        let lines: Vec<&str> = file.text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if line.contains("#[allow(") {
                let reason_nearby =
                    line.contains("//") || (i > 0 && lines[i - 1].trim_start().starts_with("//"));
                if !reason_nearby {
                    *suppressions.entry(file.rel.clone()).or_insert(0) += 1;
                }
            }
        }
    }
    // No-op settings: duplicate ids in the live rows (one of the
    // pair can never take effect) — counted once, on the aggregate.
    let mut setting_ids: BTreeSet<&str> = BTreeSet::new();
    let mut duplicate_settings = 0u64;
    for row in &inputs.settings_rows {
        if !setting_ids.insert(row.id.as_str()) {
            duplicate_settings += 1;
        }
    }

    let mut paths: BTreeSet<String> = by_path.keys().cloned().collect();
    paths.extend(baselines.keys().cloned());
    paths.extend(dead_modules.keys().cloned());
    paths.extend(suppressions.keys().cloned());

    let mut lines = vec![harness::panel_header(
        "AI-path warning burn-down ratchet (UE-619)",
        &[
            ("AI paths", paths.len()),
            ("AI warnings", by_path.values().sum::<u64>() as usize),
            ("baselines", baselines.len()),
            ("dead modules", dead_modules.len()),
        ],
    )];
    if paths.is_empty() {
        lines.push(
            "no AI-path warnings parsed from recent task output or the warnings ledger, \
             and no dead AI module or silent suppression found — a clean feed, not a \
             fabricated count; run a build and its warnings ratchet here"
                .into(),
        );
    } else {
        let mut unbaselined: Vec<String> = Vec::new();
        let records: Vec<WarningBurndown> = paths
            .iter()
            .map(|path| {
                let now = by_path.get(path).copied().unwrap_or(0);
                let baseline = match baselines.get(path) {
                    Some(count) => *count,
                    None => {
                        unbaselined.push(path.clone());
                        now
                    }
                };
                WarningBurndown {
                    path: path.clone(),
                    warnings_now: now,
                    warnings_baseline: baseline,
                    dead_modules: dead_modules.get(path).copied().unwrap_or(0),
                    noop_settings: if path.contains("settings") {
                        duplicate_settings
                    } else {
                        0
                    },
                    suppressed_without_reason: suppressions.get(path).copied().unwrap_or(0),
                }
            })
            .collect();
        lines.extend(super::ai_sentinel::warning_burndown_lines(&records));
        if !unbaselined.is_empty() {
            lines.push(format!(
                "{} path(s) have no recorded baseline ({}) — judged against current count \
                 this open; a build/execution path records one via record_warning_baseline, \
                 opening this panel does not",
                unbaselined.len(),
                unbaselined
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if unattributed > 0 {
        lines.push(format!(
            "{unattributed} warning(s) carried no file location — counted, not attributed to a path"
        ));
    }
    if non_ai > 0 {
        lines.push(format!(
            "{non_ai} warning(s) outside AI/agent/MCP/A2A/settings paths — excluded from this ratchet by design"
        ));
    }
    if class_baselines > 0 {
        lines.push(format!(
            "burn-down ledger also holds {class_baselines} per-class baseline(s) from the warning queue (UE-559)"
        ));
    }
    if duplicate_settings > 0 {
        lines.push(format!(
            "{duplicate_settings} duplicate settings row id(s) in live rows — one of each pair is a no-op"
        ));
    }
    lines.push(ledger_note(
        &warnings_path,
        &warnings_ledger,
        "build runs record warnings (path/message) here",
    ));
    lines.push(ledger_note(
        &burndown_path,
        &burndown,
        "first-seen baselines record via record_warning_baseline",
    ));
    lines
}

// ---------- UE-620 settings preset conflict resolution ----------

struct PresetExpansion {
    name: String,
    selector: String,
    assignments: Vec<(String, String)>,
    builtin: bool,
    source: String,
}

/// Built-in presets expanded from the real config code: apply
/// each variant to a default AiConfig, diff its settings rows.
/// Assignments are every row the variant moves from default.
fn builtin_expansions() -> Vec<PresetExpansion> {
    use crate::config::{AiConfig, AutonomyPreset, BudgetPreset, VerificationPreset};
    let defaults: BTreeMap<String, String> = AiConfig::default()
        .rows()
        .into_iter()
        .map(|row| (row.id.to_string(), row.value))
        .collect();
    let mut out: Vec<PresetExpansion> = Vec::new();
    let mut push = |group: &str, label: &str, selector: &str, config: AiConfig| {
        let assignments = config
            .rows()
            .into_iter()
            .filter(|row| row.id != selector)
            .filter(|row| defaults.get(row.id) != Some(&row.value))
            .map(|row| (row.id.to_string(), row.value))
            .collect();
        out.push(PresetExpansion {
            name: format!("{group}:{label}"),
            selector: selector.to_string(),
            assignments,
            builtin: true,
            source: "crate::config preset definition".into(),
        });
    };
    for preset in [
        AutonomyPreset::Cautious,
        AutonomyPreset::Balanced,
        AutonomyPreset::Autonomous,
    ] {
        let mut config = AiConfig::default();
        config.apply_autonomy_preset(preset);
        push("autonomy", preset.label(), "autonomy_preset", config);
    }
    for preset in [
        VerificationPreset::Light,
        VerificationPreset::Standard,
        VerificationPreset::Strict,
    ] {
        let mut config = AiConfig::default();
        config.verification.apply_preset(preset);
        push(
            "verification",
            preset.label(),
            "verification_preset",
            config,
        );
    }
    for preset in [
        BudgetPreset::Frugal,
        BudgetPreset::Balanced,
        BudgetPreset::Deep,
        BudgetPreset::Uncapped,
    ] {
        let mut config = AiConfig::default();
        config.budget.apply_preset(preset);
        push("budget", preset.label(), "budget_preset", config);
    }
    out
}

/// User presets from the settings files (`agent.ai.presets` or a
/// top-level `presets` object), every occurrence kept.
fn user_expansions(inputs: &LiveInputs) -> (Vec<PresetExpansion>, Vec<String>, bool) {
    let mut defs = Vec::new();
    let mut notes = Vec::new();
    let mut all_parse = true;
    for path in &inputs.settings_files {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            all_parse = false;
            notes.push(format!(
                "settings file {} is not valid JSON — left untouched, presets not read from it",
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
            let settings = definition
                .get("settings")
                .and_then(Value::as_object)
                .or_else(|| definition.as_object());
            let Some(settings) = settings else {
                notes.push(format!(
                    "user preset {name} in {} is not an object — named, not compiled",
                    path.display()
                ));
                continue;
            };
            let assignments = settings
                .iter()
                .filter(|(key, _)| {
                    !matches!(key.as_str(), "description" | "audience" | "registered")
                })
                .map(|(key, value)| {
                    let rendered = match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    (key.clone(), rendered)
                })
                .collect();
            defs.push(PresetExpansion {
                name: name.clone(),
                selector: String::new(),
                assignments,
                builtin: false,
                source: path.display().to_string(),
            });
        }
    }
    (defs, notes, all_parse)
}

/// UE-620: every real preset (built-ins expanded from config
/// code, user presets from settings files) checked against the
/// live settings rows: conflicting keys between the selected
/// presets, unknown/dead keys, whether applying would override
/// hand-edited live values, old-config parse health, and revert
/// availability (default rows to revert to).
pub fn preset_conflict_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let builtins = builtin_expansions();
    let (users, notes, settings_parse) = user_expansions(inputs);
    let live: BTreeMap<&str, &str> = inputs
        .settings_rows
        .iter()
        .map(|row| (row.id.as_str(), row.value.as_str()))
        .collect();
    let known: BTreeSet<&str> = inputs
        .settings_rows
        .iter()
        .chain(inputs.default_settings_rows.iter())
        .map(|row| row.id.as_str())
        .collect();
    let selected_label = |selector: &str| -> String {
        live.get(selector)
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let selected: Vec<&PresetExpansion> = builtins
        .iter()
        .filter(|def| {
            let label = selected_label(&def.selector);
            !label.is_empty() && label != "custom" && def.name.ends_with(&format!(":{label}"))
        })
        .collect();
    // Conflicts: same key assigned different values by two
    // selected presets (or a user preset vs a selected built-in).
    let mut assigned: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for def in selected.iter().copied().chain(users.iter()) {
        for (key, value) in &def.assignments {
            assigned
                .entry(key.as_str())
                .or_default()
                .insert(value.as_str());
        }
    }
    let conflict_keys: BTreeSet<&str> = assigned
        .iter()
        .filter(|(_, values)| values.len() > 1)
        .map(|(key, _)| *key)
        .collect();

    let mut lines = vec![harness::panel_header(
        "settings preset conflict resolution (UE-620)",
        &[
            ("built-in presets", builtins.len()),
            ("user presets", users.len()),
            ("selected", selected.len()),
            ("conflicting keys", conflict_keys.len()),
        ],
    )];
    if !conflict_keys.is_empty() {
        lines.push(format!(
            "conflicting key(s) across selected/user presets: {} — named, never last-write-wins",
            conflict_keys
                .iter()
                .take(12)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let revert_available = !inputs.default_settings_rows.is_empty();
    let mut records: Vec<PresetConflicts> = Vec::new();
    for def in builtins.iter().chain(users.iter()) {
        let is_selected = selected.iter().any(|sel| sel.name == def.name);
        let conflicts = def
            .assignments
            .iter()
            .filter(|(key, _)| conflict_keys.contains(key.as_str()))
            .count() as u64;
        let unknown_keys = def
            .assignments
            .iter()
            .filter(|(key, _)| !known.is_empty() && !known.contains(key.as_str()))
            .count();
        let overrides_user = def.assignments.iter().any(|(key, value)| {
            live.get(key.as_str())
                .is_some_and(|live_value| *live_value != value.as_str())
        });
        records.push(PresetConflicts {
            preset: def.name.clone(),
            conflicting_keys: conflicts,
            old_config_parses: settings_parse,
            every_setting_real: unknown_keys == 0,
            // Only a selected/applied preset can override the user;
            // an unselected definition overriding nothing is named
            // in the detail lines, not flagged as a violation.
            preset_overrides_user: is_selected && overrides_user,
            revert_available,
        });
        lines.push(format!(
            "  {} [{}]{}: {} assignment(s){}{}",
            def.name,
            def.source,
            if is_selected { " selected" } else { "" },
            def.assignments.len(),
            if unknown_keys > 0 {
                format!(", {unknown_keys} unknown key(s)")
            } else {
                String::new()
            },
            if overrides_user && !is_selected {
                ", differs from live values (applying would override hand edits)"
            } else {
                ""
            }
        ));
    }
    lines.extend(super::ai_sentinel::preset_conflict_lines(&records));
    if users.is_empty() {
        lines.push(
            "no user presets defined in the settings files (agent.ai.presets) — built-ins only"
                .into(),
        );
    }
    if inputs.settings_rows.is_empty() {
        lines.push(
            "no live settings rows supplied — selection and user-override state unknown, \
             presets judged against their definitions only"
                .into(),
        );
    }
    if !revert_available {
        lines.push(
            "no default settings rows supplied — revert path unknown, shown unavailable".into(),
        );
    }
    lines.extend(notes);
    lines
}

// ---------- UE-601 rank-k spectrum/deflation, spectrum-driven ----------

/// Probe rank from buffer size: enough ranks to see the knee on
/// a large buffer, few on a snippet. A named sizing rule, stated
/// in the panel.
fn probe_rank(lines: usize, chars: usize) -> usize {
    let by_lines = (lines as f64).sqrt().ceil() as usize;
    let by_chars = (chars as f64).sqrt().ceil() as usize / 4;
    by_lines.max(by_chars).clamp(4, 24)
}

/// UE-601: singular spectrum of the live buffer's sparse
/// structure tensor, with the rank chosen from the spectrum
/// itself: probe at a size-derived rank, extend the probe when
/// no knee appears and energy is still unexplained, then pick
/// the effective rank (knee, else first rank reaching 90%
/// energy, else the full probe) and report deflation residual
/// at that rank. Energy beyond the probe is unknown and named
/// as such — the probe is not the whole spectrum.
pub fn decipher_spectrum_lines_live(text: &str, source: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![
            format!("decipher rank-k spectrum: no buffer content in {source} yet"),
            "  open a file; the sparse tensor spectrum computes from live content".into(),
        ];
    }
    let line_count = text.lines().count();
    let char_count = text.chars().count();
    let mut probe = probe_rank(line_count, char_count);
    let mut spectrum = super::ai_decipher::singular_spectrum(text, probe);
    let energy = |spec: &[f32]| -> Vec<f64> {
        let total: f64 = spec.iter().map(|v| (*v as f64) * (*v as f64)).sum();
        spec.iter()
            .map(|v| {
                if total > 0.0 {
                    (*v as f64) * (*v as f64) / total
                } else {
                    0.0
                }
            })
            .collect()
    };
    let knee_of = |spec: &[f32]| -> Option<usize> {
        spec.windows(2)
            .position(|w| w[0] > 0.0 && (w[1] / w[0]) < 0.5)
            .map(|i| i + 1)
    };
    // Spectrum-driven extension: no knee and the tail still
    // carries energy -> probe deeper once, bounded.
    let mut extended = false;
    if knee_of(&spectrum).is_none() && spectrum.len() >= probe && probe < 32 {
        if let Some(last_share) = energy(&spectrum).last() {
            if *last_share > 0.01 {
                probe = 32;
                spectrum = super::ai_decipher::singular_spectrum(text, probe);
                extended = true;
            }
        }
    }
    let shares = energy(&spectrum);
    let total_energy: f64 = spectrum.iter().map(|v| (*v as f64) * (*v as f64)).sum();
    let mut cumulative = 0.0f64;
    let mut rank_90: Option<usize> = None;
    for (i, share) in shares.iter().enumerate() {
        cumulative += share;
        if rank_90.is_none() && cumulative >= 0.90 {
            rank_90 = Some(i + 1);
        }
    }
    let knee = knee_of(&spectrum);
    let effective = knee.or(rank_90).unwrap_or(spectrum.len());
    let captured: f64 = shares.iter().take(effective).sum();
    let mut lines = vec![format!(
        "decipher rank-k spectrum ({source}): {line_count} line(s), {char_count} char(s), \
         probe rank {probe}{}, {} singular value(s), total probe energy {total_energy:.4}",
        if extended {
            " (extended: no knee, tail still energetic)"
        } else {
            ""
        },
        spectrum.len()
    )];
    let mut running = 0.0f64;
    for (i, (sigma, share)) in spectrum.iter().zip(shares.iter()).enumerate() {
        running += share;
        let bar = "#".repeat((share * 40.0).round() as usize);
        lines.push(format!(
            "  rank {:>2}: sigma {sigma:.4}  energy {:>5.1}%  cumulative {:>5.1}%  {bar}{}",
            i + 1,
            share * 100.0,
            running * 100.0,
            if i + 1 == effective {
                "  <- effective rank"
            } else {
                ""
            }
        ));
    }
    match knee {
        Some(k) => lines.push(format!(
            "  knee at rank {k}: structure is effectively rank-{k}; deflation beyond it chases noise"
        )),
        None => lines.push(
            "  no sharp knee in the probe: structure is genuinely high-rank within the probed ranks"
                .into(),
        ),
    }
    if let Some(r) = rank_90 {
        lines.push(format!("  90% of probe energy captured by rank {r}"));
    }
    lines.push(format!(
        "  deflation residual at effective rank {effective}: {:.1}% of probe energy unexplained",
        (1.0 - captured) * 100.0
    ));
    lines.push(format!(
        "  energy beyond probe rank {probe} is unknown — not probed, not extrapolated"
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent_memory::MemoryEntry;
    use crate::core::agent_roster::{AgentContract, AgentNode, AgentRole};
    use crate::core::ai_live_orchestration::{
        LiveBuffer, LiveDiagnostic, LiveSetting, OrchestrationPolicy,
    };
    use crate::core::edit_transactions::Transaction;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-r39-{name}-{}-{}",
            std::process::id(),
            harness::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn policy() -> OrchestrationPolicy {
        OrchestrationPolicy {
            privacy_required: false,
            autonomy_label: "balanced".into(),
            verification_label: "standard".into(),
            independent_review: true,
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
        }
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
            policy: policy(),
        }
    }

    #[test]
    fn lifecycle_flags_illegal_and_resurrected() {
        let root = temp_root("lifecycle");
        for (seq, state) in [
            (1, "submitted"),
            (2, "working"),
            (3, "completed"),
            (4, "working"),
        ] {
            record_task_event(
                &root,
                &serde_json::json!({"task": "t1", "state": state, "seq": seq}),
            )
            .unwrap();
        }
        // Dedupe: the same event again writes nothing.
        assert!(
            !record_task_event(
                &root,
                &serde_json::json!({"task": "t1", "state": "submitted", "seq": 1}),
            )
            .unwrap()
        );
        let lines = a2a_lifecycle_lines_live(&inputs(root.clone()));
        assert!(
            lines.iter().any(|l| l.contains("TERMINAL RESURRECTED")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lifecycle_empty_state_names_ledger() {
        let root = temp_root("lifecycle-empty");
        let lines = a2a_lifecycle_lines_live(&inputs(root.clone()));
        assert!(
            lines.iter().any(|l| l.contains("a2a-task-events.jsonl")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn artifact_chain_from_transactions() {
        let root = temp_root("artifact");
        let mut live = inputs(root.clone());
        live.nodes = vec![AgentNode::new("coder", "Coder", AgentRole::Coder)];
        live.contracts = vec![
            AgentContract::new("c1", "coder", "t").with_scope_paths(vec!["src/lib.rs".into()]),
        ];
        live.transactions = vec![
            Transaction::new("tx1", "coder", "edit", vec!["src/lib.rs".into()], 1)
                .with_verification(vec!["build".into()]),
        ];
        let lines = a2a_artifact_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("HASH UNPINNED")),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l.contains("CONTRACT UNLINKED")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lease_overlap_with_human_selection() {
        let root = temp_root("leases");
        let mut live = inputs(root.clone());
        live.buffers.push(LiveBuffer {
            path: "src/lib.rs".into(),
            dirty: false,
            version: 3,
            lines: 100,
            sel_start: 10,
            sel_end: 20,
            active: true,
            text: String::new(),
        });
        record_lease_event(
            &root,
            &serde_json::json!({"owner": "coder", "file": "src/lib.rs", "start": 15, "end": 25, "write": true, "expires_at": harness::now_unix() + 3600}),
        )
        .unwrap();
        let lines = edit_lease_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("HUMAN REGION LEASED")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn memory_governance_counts_secrets_without_quoting() {
        let root = temp_root("memory");
        let mut live = inputs(root.clone());
        live.memory = vec![
            MemoryEntry::new(
                MemoryKind::Fact,
                "the api_key is hunter2secretvalue",
                "coder",
                harness::now_unix() * 1000,
            ),
            MemoryEntry::new(
                MemoryKind::Fact,
                "maybe the cache is the problem",
                "coder",
                harness::now_unix() * 1000,
            ),
        ];
        let lines = memory_governance_lines_live(&live);
        assert!(lines.iter().any(|l| l.contains("SECRETS")), "{lines:?}");
        assert!(
            !lines.iter().any(|l| l.contains("hunter2secretvalue")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("GUESSES AS FACTS")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn counterfactual_clean_tree_is_honest() {
        let root = temp_root("counterfactual");
        let lines = counterfactual_lines_live(&inputs(root.clone()));
        assert!(
            lines.iter().any(|l| l.contains("no change to simulate")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn spec_mining_from_active_buffer() {
        let root = temp_root("spec");
        let mut live = inputs(root.clone());
        live.buffers.push(LiveBuffer {
            path: "src/lib.rs".into(),
            dirty: true,
            version: 1,
            lines: 3,
            sel_start: 1,
            sel_end: 1,
            active: true,
            text: "pub fn compute_total(items: usize) -> usize { items }\n".into(),
        });
        let lines = spec_mining_lines_live(&live);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("compute_total") || l.contains("src/lib.rs")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("mutant survival unknown")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn warning_ratchet_parses_ai_paths_only() {
        let root = temp_root("warnings");
        let mut live = inputs(root.clone());
        live.task_output = vec![
            "warning: unused variable".into(),
            "  --> src/core/ai_sentinel.rs:10:5".into(),
            "warning: dead code".into(),
            "  --> src/main.rs:3:1".into(),
        ];
        let lines = warning_burndown_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("ai_sentinel.rs")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("no recorded baseline")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("excluded from this ratchet")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn preset_conflicts_expand_builtins() {
        let root = temp_root("presets");
        let mut live = inputs(root.clone());
        live.settings_rows = vec![LiveSetting {
            id: "autonomy_preset".into(),
            group: "ai".into(),
            label: "Autonomy".into(),
            value: "cautious".into(),
        }];
        live.default_settings_rows = live.settings_rows.clone();
        let lines = preset_conflict_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("autonomy:cautious")),
            "{lines:?}"
        );
        assert!(lines.iter().any(|l| l.contains("selected")), "{lines:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn spectrum_chooses_effective_rank_from_buffer() {
        let text = (0..200)
            .map(|i| format!("fn handler_{i}() {{ let value = {i}; }}"))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = decipher_spectrum_lines_live(&text, "test buffer");
        assert!(
            lines.iter().any(|l| l.contains("effective rank")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("beyond probe rank")),
            "{lines:?}"
        );
        let empty = decipher_spectrum_lines_live("", "empty");
        assert!(empty.iter().any(|l| l.contains("no buffer content")));
    }

    #[test]
    fn diagnostics_feed_counterfactual_prediction() {
        let root = temp_root("diag");
        let mut live = inputs(root.clone());
        live.diagnostics.push(LiveDiagnostic {
            file: "src/lib.rs".into(),
            line: 1,
            severity: 1,
            message: "type mismatch".into(),
        });
        // No change set: diagnostics alone do not invent a change.
        let lines = counterfactual_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("no change to simulate")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
