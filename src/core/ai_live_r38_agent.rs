//! UE round 38 packet P2: live-input adapters for the approval /
//! review / spend / plan / archaeology spines (UE-543, UE-554,
//! UE-555, UE-563, UE-574, UE-575, UE-583, UE-556, UE-558, UE-576;
//! top-up UE-594, UE-595).
//! Their engines in ai_verdict / ai_closure / ai_continuity were fed
//! `&[]` or zero-state rows seeded from changed-file names with every
//! evidence field empty/false/0, so no verdict could ever move. This
//! module feeds them from real state instead, reusing round 35's
//! [`LiveInputs`] gathered once by the handler and round 37's
//! approval/checkpoint ledgers:
//!
//! - the git working tree (`scm::status`, real diff text, blame
//!   porcelain, per-file history) plus dirty open buffers, each
//!   changed file carrying a real SHA-256 (round 37's implementation);
//! - persisted ledgers under `<workspace>/.termed/` via the shared
//!   harness: round 37's `agent-approvals.jsonl` /
//!   `agent-intent-checkpoints.jsonl` / `agent-approvals.json` store,
//!   round 35's `orchestration-reviews.jsonl` /
//!   `orchestration-provider-outcomes.jsonl`, round 37 proof's
//!   `proof-accepted-patches.jsonl`, and this packet's
//!   `agent-capture-executions.jsonl`, `agent-reviewer-dispatch.jsonl`,
//!   `agent-cost-ledger.jsonl`, `agent-spend-feed.jsonl`,
//!   `agent-perf-prophecies.jsonl` (recorder snapshots append only
//!   when their fingerprint changes; a plan baseline is established
//!   on first open and named as such, never auto-advanced);
//! - the live roster/contracts, edit transactions, agent trace,
//!   diagnostics, test results and configured providers;
//! - AI policy/settings that change outcomes: `a2a_approval`
//!   (capture execution runs vs audit-only; stale plan mandatory
//!   replan vs warning), independent review + confidence floor
//!   (review verdict/dispatch), cost budget (accepted-ledger and
//!   spend-feed over-budget naming, dispatch budget bound), contract
//!   deadline (plan age), verification preset (blame evidence-age
//!   bound).
//!
//! Honesty rules match ai_live_r37_agent / ai_live_r37_proof: an
//! absent ledger is an honest empty state naming the path and what
//! populates it; malformed lines are counted, never dropped
//! silently; unknown quantities (reviewer identity/model, spend
//! currency, rework cost, build result, symbol movement, measured
//! hotness before any bench record) are named unknown, never
//! invented. UE-543 is the one panel that executes: it performs the
//! atomic capture-store write through the harness (temp + fsync +
//! rename with rotation backup) for the latest recorded capture and
//! verifies the written hash against the approved hash. Nothing here
//! auto-applies an edit, approves a diff, or merges; panels decide,
//! Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::{AgentNode, AgentRole, ContractState};
use super::agent_trace::TraceEventKind;
use super::ai_continuity::{
    review_gate_dispatch_lines, spend_completeness_lines, ReviewGateDispatch, SpendCompleteness,
};
use super::ai_live_harness as harness;
use super::ai_live_orchestration::{provider_outcomes_path, reviews_path, LiveInputs};
use super::ai_live_r37_agent as r37;
use super::edit_transactions::TxState;
use super::scm;

/// Changed files hashed/examined per panel; the rest are counted
/// and named, never silently dropped.
const MAX_CHANGED_EXAMINED: usize = 64;
/// Transaction/review subjects shown per panel.
const MAX_SUBJECTS: usize = 20;
/// Files blame-extracted per panel (one git blame each).
const MAX_BLAME_FILES: usize = 12;
/// Symbols archaeology packs per panel (one git blame each).
const MAX_SYMBOLS: usize = 16;
/// Corpus files scanned for caller/test references.
const MAX_CORPUS_FILES: usize = 400;
/// Per-file corpus text cap (bytes read).
const MAX_CORPUS_FILE_BYTES: u64 = 262_144;

// ---------- persisted ledgers (.termed/) ----------

pub fn capture_executions_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-capture-executions.jsonl")
}
pub fn reviewer_dispatch_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-reviewer-dispatch.jsonl")
}
pub fn cost_ledger_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-cost-ledger.jsonl")
}
pub fn spend_feed_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-spend-feed.jsonl")
}
pub fn perf_prophecies_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-perf-prophecies.jsonl")
}

/// Record one reviewer dispatch (the writer dispatch execution calls
/// when a review is actually dispatched; UE-574 audits these).
#[allow(clippy::too_many_arguments)]
pub fn record_reviewer_dispatch(
    root: &Path,
    diff: &str,
    author_model: &str,
    reviewer_model: &str,
    reviewer_saw_author_reasoning: bool,
    dispatch_budget_cents: u64,
    dispatch_spent_cents: u64,
) -> Result<(), String> {
    harness::append_jsonl(
        &reviewer_dispatch_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "diff": diff,
            "author_model": author_model,
            "reviewer_model": reviewer_model,
            "reviewer_saw_author_reasoning": reviewer_saw_author_reasoning,
            "dispatch_budget_cents": dispatch_budget_cents,
            "dispatch_spent_cents": dispatch_spent_cents,
            "dispatched": true,
        }),
    )
}

/// Record one accepted-artifact cost fact (the writer acceptance
/// execution calls; UE-555 aggregates these with trace/tx state).
pub fn record_accepted_artifact(
    root: &Path,
    agent: &str,
    model: &str,
    spend_cents: u64,
    accepted: bool,
    false_acceptance: bool,
    rework_cents: u64,
) -> Result<(), String> {
    harness::append_jsonl(
        &cost_ledger_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "kind": "artifact",
            "agent": agent,
            "model": model,
            "spend_cents": spend_cents,
            "accepted": accepted,
            "false_acceptance": false_acceptance,
            "rework_cents": rework_cents,
        }),
    )
}

/// Record one measured bench result against a perf prophecy target
/// (the writer bench execution calls; UE-558 scores predictions
/// only where a bench record like this exists).
pub fn record_perf_bench(
    root: &Path,
    target: &str,
    bench_before_ms: u64,
    bench_after_ms: u64,
    measured_hot: bool,
    regression_shipped: bool,
) -> Result<(), String> {
    harness::append_jsonl(
        &perf_prophecies_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "kind": "bench",
            "target": target,
            "bench_before_ms": bench_before_ms,
            "bench_after_ms": bench_after_ms,
            "measured_hot": measured_hot,
            "regression_shipped": regression_shipped,
        }),
    )
}

// ---------- row helpers ----------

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
fn strs(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn setting<'a>(inputs: &'a LiveInputs, id: &str) -> Option<&'a str> {
    inputs
        .settings_rows
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.value.as_str())
}
fn setting_on(inputs: &LiveInputs, id: &str, default: bool) -> bool {
    match setting(inputs, id) {
        Some("on") => true,
        Some("off") => false,
        _ => default,
    }
}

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

/// Append `record` only when the last snapshot fingerprint differs.
fn append_snapshot_if_changed(
    path: &Path,
    read: &harness::JsonlRead,
    fingerprint: &str,
    record: Value,
) -> String {
    let last = read
        .values
        .iter()
        .rev()
        .find(|r| s(r, "kind") == "snapshot")
        .map(|r| s(r, "fingerprint"));
    if last.as_deref() == Some(fingerprint) {
        return format!(
            "snapshot unchanged since last record in {} — not re-appended",
            path.display()
        );
    }
    match harness::append_jsonl(path, &record) {
        Ok(()) => format!("snapshot recorded in {}", path.display()),
        Err(e) => format!("⚠ could not record snapshot: {e}"),
    }
}

// ---------- live ground: git changed files + dirty buffers ----------

struct Ground {
    branch: Option<String>,
    changed: Vec<String>,
    omitted: usize,
    git_error: Option<String>,
    hashes: BTreeMap<String, String>,
}

fn hash_rel(inputs: &LiveInputs, rel: &str) -> String {
    if let Some(buf) = inputs
        .buffers
        .iter()
        .find(|b| b.active && b.dirty && b.path == rel && !b.text.is_empty())
    {
        return r37::sha256_hex(buf.text.as_bytes());
    }
    use std::io::Read;
    let full = inputs.root.join(rel);
    let len = std::fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
    let mut buf = Vec::new();
    match std::fs::File::open(&full).and_then(|f| f.take(8 * 1024 * 1024).read_to_end(&mut buf)) {
        Ok(_) => {
            if len > 8 * 1024 * 1024 {
                buf.extend_from_slice(format!("<len:{len}>").as_bytes());
            }
            r37::sha256_hex(&buf)
        }
        Err(_) => r37::sha256_hex(format!("<absent:{rel}>").as_bytes()),
    }
}

fn ground(inputs: &LiveInputs) -> Ground {
    let (branch, mut changed, git_error) = match scm::status(&inputs.root) {
        Ok(status) => (
            status.branch,
            status.entries.iter().map(|e| e.path.clone()).collect(),
            None,
        ),
        Err(e) => (None, Vec::new(), Some(e)),
    };
    let mut seen: BTreeSet<String> = changed.iter().cloned().collect();
    for buf in &inputs.buffers {
        if buf.dirty && !buf.path.is_empty() && seen.insert(buf.path.clone()) {
            changed.push(buf.path.clone());
        }
    }
    changed.sort();
    let omitted = changed.len().saturating_sub(MAX_CHANGED_EXAMINED);
    changed.truncate(MAX_CHANGED_EXAMINED);
    let hashes = changed
        .iter()
        .map(|rel| (rel.clone(), hash_rel(inputs, rel)))
        .collect();
    Ground {
        branch,
        changed,
        omitted,
        git_error,
        hashes,
    }
}

fn ground_lines(title: &str, g: &Ground) -> Vec<String> {
    let mut lines = vec![harness::panel_header(
        title,
        &[("changed files", g.changed.len())],
    )];
    match &g.git_error {
        Some(e) => lines.push(format!(
            "⚠ git status unavailable ({e}) — ground is dirty buffers only"
        )),
        None => lines.push(format!(
            "branch {} · ground = git working tree + dirty buffers, SHA-256 per file",
            g.branch.as_deref().unwrap_or("(detached HEAD)")
        )),
    }
    if g.omitted > 0 {
        lines.push(format!(
            "…and {} changed file(s) beyond the {MAX_CHANGED_EXAMINED}-file examination cap, counted not examined",
            g.omitted
        ));
    }
    lines
}

/// Canonical hash of a file->hash map (order-independent).
fn canonical_map_hash(map: &BTreeMap<String, String>) -> String {
    let mut text = String::new();
    for (file, hash) in map {
        text.push_str(file);
        text.push('=');
        text.push_str(hash);
        text.push('\n');
    }
    r37::sha256_hex(text.as_bytes())
}

fn revision_of(hash_hex: &str) -> u64 {
    u64::from_str_radix(hash_hex.get(..15).unwrap_or("0"), 16).unwrap_or(0)
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("git spawn: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

// ---------- approvals / checkpoints (round 37 ledgers) ----------

struct Capture {
    patch: String,
    file: String,
    hash: String,
    approver: String,
    scope_files: Vec<String>,
    captured_day: u64,
    expires_day: u64,
    uncaptured: bool,
}

fn captures(inputs: &LiveInputs) -> (Vec<Capture>, harness::JsonlRead) {
    let path = r37::approvals_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut out: Vec<Capture> = read
        .values
        .iter()
        .map(|r| Capture {
            patch: s(r, "patch"),
            file: s(r, "file"),
            hash: s(r, "hash"),
            approver: s(r, "approver"),
            scope_files: strs(r, "scope_files"),
            captured_day: u(r, "captured_day"),
            expires_day: u(r, "expires_day"),
            uncaptured: false,
        })
        .collect();
    let captured: BTreeSet<String> = out.iter().map(|c| c.patch.clone()).collect();
    for tx in inputs.transactions.iter().rev() {
        if !matches!(tx.state, TxState::Approved | TxState::Applied)
            || captured.contains(&tx.id)
        {
            continue;
        }
        out.push(Capture {
            patch: tx.id.clone(),
            file: tx.files.first().cloned().unwrap_or_default(),
            hash: String::new(),
            approver: String::new(),
            scope_files: tx.files.clone(),
            captured_day: tx.decided_ms.unwrap_or(tx.created_ms) / 86_400_000,
            expires_day: 0,
            uncaptured: true,
        });
    }
    (out, read)
}

/// Latest `kind == "plan"` checkpoint row, establishing a baseline
/// from the current ground when none exists (named in the note).
/// Returns (row, notes, just_established).
fn plan_baseline(inputs: &LiveInputs, g: &Ground) -> (Value, Vec<String>, bool) {
    let path = r37::intent_checkpoints_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut notes = Vec::new();
    if let Some(line) = harness::malformed_line(&read, &path) {
        notes.push(line);
    }
    if let Some(row) = read.values.iter().rev().find(|r| s(r, "kind") == "plan") {
        notes.push(format!(
            "plan baseline '{}' recorded at unix {} in {}",
            s(row, "label"),
            u(row, "ts"),
            path.display()
        ));
        return (row.clone(), notes, false);
    }
    let label = "baseline established on first open (plan)";
    let revisions: BTreeMap<String, u64> = g
        .hashes
        .iter()
        .map(|(f, h)| (f.clone(), revision_of(h)))
        .collect();
    match r37::record_intent_checkpoint(&inputs.root, "plan", label, &revisions, &g.hashes) {
        Ok(()) => notes.push(format!(
            "no plan baseline existed — established NOW from current ground in {}; \
             fresh-by-construction is not proof against earlier intent; the agent \
             loop records the real plan-time vector via record_intent_checkpoint",
            path.display()
        )),
        Err(e) => notes.push(format!(
            "⚠ no plan baseline and establishing one failed ({e}); comparing \
             against current ground only this open"
        )),
    }
    (
        serde_json::json!({
            "ts": harness::now_unix(),
            "kind": "plan",
            "label": label,
            "hashes": g.hashes,
        }),
        notes,
        true,
    )
}

fn plan_rows(inputs: &LiveInputs) -> (Vec<Value>, harness::JsonlRead) {
    let read = harness::read_jsonl(&r37::intent_checkpoints_path(&inputs.root));
    let rows = read
        .values
        .iter()
        .filter(|r| s(r, "kind") == "plan")
        .cloned()
        .collect();
    (rows, read)
}

fn hash_map(row: &Value) -> BTreeMap<String, String> {
    row.get("hashes")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|h| (k.clone(), h.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

// ---------- review aggregation (round 35 reviews ledger) ----------

#[derive(Default)]
struct ReviewAgg {
    reviewers: Vec<String>,
    approves: u64,
    blockers: u64,
    findings_high: u64,
    findings_medium: u64,
    dispositioned: u64,
    saw_author_context: Option<bool>,
    build_passed: Option<bool>,
    tests_passed: Option<bool>,
    rows: usize,
}

/// Findings dispositioned from ordered (blocker, approve, explicit)
/// votes: an explicit count wins per row; otherwise a blocker is
/// dispositioned when a later vote for the same subject approves.
fn dispositioned_findings(votes: &[(bool, bool, u64)], total_findings: u64) -> u64 {
    let explicit: u64 = votes.iter().map(|v| v.2).sum();
    if explicit > 0 {
        return explicit.min(total_findings);
    }
    let mut open_blockers = 0u64;
    let mut dispositioned = 0u64;
    for (blocker, approve, _) in votes {
        if *blocker {
            open_blockers += 1;
        } else if *approve && open_blockers > 0 {
            dispositioned += open_blockers;
            open_blockers = 0;
        }
    }
    dispositioned.min(total_findings)
}

fn review_aggs(inputs: &LiveInputs) -> (BTreeMap<String, ReviewAgg>, harness::JsonlRead) {
    let read = harness::read_jsonl(&reviews_path(&inputs.root));
    let mut votes: BTreeMap<String, Vec<(bool, bool, u64)>> = BTreeMap::new();
    let mut aggs: BTreeMap<String, ReviewAgg> = BTreeMap::new();
    for row in &read.values {
        let subject = s(row, "subject");
        if subject.is_empty() {
            continue;
        }
        let reviewer = s(row, "reviewer");
        let blocker = !s(row, "blocker").is_empty();
        let approve = b(row, "approve");
        votes.entry(subject.clone()).or_default().push((
            blocker,
            approve,
            u(row, "findings_dispositioned"),
        ));
        let agg = aggs.entry(subject).or_default();
        agg.rows += 1;
        if !reviewer.is_empty() && !agg.reviewers.contains(&reviewer) {
            agg.reviewers.push(reviewer);
        }
        if approve {
            agg.approves += 1;
        }
        if blocker {
            agg.blockers += 1;
        }
        agg.findings_high += u(row, "findings_high");
        agg.findings_medium += u(row, "findings_medium");
        if let Some(v) = opt_b(row, "reviewer_saw_author_context") {
            agg.saw_author_context = Some(agg.saw_author_context.unwrap_or(false) || v);
        }
        if let Some(v) = opt_b(row, "build_passed") {
            agg.build_passed = Some(agg.build_passed.unwrap_or(true) && v);
        }
        if let Some(v) = opt_b(row, "tests_passed") {
            agg.tests_passed = Some(agg.tests_passed.unwrap_or(true) && v);
        }
    }
    for (subject, agg) in aggs.iter_mut() {
        // A blocker vote with no explicit severity counts as one
        // high finding: that is what a blocker means.
        if agg.findings_high == 0 && agg.blockers > 0 {
            agg.findings_high = agg.blockers;
        }
        let total = agg.findings_high + agg.findings_medium;
        agg.dispositioned = votes
            .get(subject)
            .map(|v| dispositioned_findings(v, total))
            .unwrap_or(0);
    }
    (aggs, read)
}

/// Model an agent runs on: node model hint, else a configured
/// profile of the same name/id, else honestly unknown.
fn model_for_agent(inputs: &LiveInputs, agent_id: &str) -> Option<String> {
    if let Some(node) = inputs.nodes.iter().find(|n| n.id == agent_id) {
        if !node.model_hint.trim().is_empty() {
            return Some(node.model_hint.clone());
        }
        for provider in &inputs.providers {
            if provider.name.eq_ignore_ascii_case(&node.id)
                || provider.name.eq_ignore_ascii_case(&node.name)
            {
                return Some(if provider.model.is_empty() {
                    format!("{}/default", provider.provider)
                } else {
                    format!("{}/{}", provider.provider, provider.model)
                });
            }
        }
        return None;
    }
    inputs
        .providers
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(agent_id))
        .map(|p| {
            if p.model.is_empty() {
                format!("{}/default", p.provider)
            } else {
                format!("{}/{}", p.provider, p.model)
            }
        })
}

/// Roster node eligible to adversarially review (reviewer/adversary
/// role, never the author), preferring a model different from the
/// author's when both are known.
fn reviewer_candidate<'a>(
    inputs: &'a LiveInputs,
    author_id: &str,
    author_model: Option<&str>,
) -> Option<&'a AgentNode> {
    let eligible: Vec<&AgentNode> = inputs
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.role, AgentRole::Reviewer | AgentRole::Adversary) && n.id != author_id
        })
        .collect();
    eligible
        .iter()
        .find(|n| match (model_for_agent(inputs, &n.id), author_model) {
            (Some(m), Some(a)) => m != a,
            _ => false,
        })
        .copied()
        .or_else(|| eligible.first().copied())
}

fn trace_cost_for(inputs: &LiveInputs, agent_id: &str) -> u64 {
    inputs
        .trace
        .iter()
        .filter(|e| e.agent_id == agent_id)
        .map(|e| e.cost_cents)
        .sum()
}

// ---------- UE-543 approval capture execution gate ----------

/// Execute the atomic capture-store write for one recorded capture
/// through the harness and verify the written hash. Returns
/// (steps_done, written_hash, rename_done, rollback_available, note).
fn execute_capture(
    inputs: &LiveInputs,
    capture: &Capture,
) -> (Vec<String>, String, bool, bool, String) {
    let target = r37::approval_store_path(&inputs.root);
    let existed_before = target.exists();
    let content = serde_json::json!({
        "patch": capture.patch,
        "file": capture.file,
        "hash": capture.hash,
        "approver": capture.approver,
        "scope_files": capture.scope_files,
        "captured_day": capture.captured_day,
        "expires_day": capture.expires_day,
    })
    .to_string();
    match harness::atomic_write_rotated(&target, &content, 3) {
        Ok(false) => {
            // Store already holds exactly this capture; the write
            // steps are unrecorded evidence, only verify is ours.
            let written = std::fs::read_to_string(&target)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| s(&v, "hash"))
                .unwrap_or_default();
            (
                vec!["verify".into()],
                written,
                false,
                existed_before,
                format!(
                    "store {} already held this capture byte-identical — write steps \
                     unrecorded, verified read-back only",
                    target.display()
                ),
            )
        }
        Ok(true) => {
            let written = std::fs::read_to_string(&target)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| s(&v, "hash"))
                .unwrap_or_default();
            let backup = {
                let mut p = target.as_os_str().to_owned();
                p.push(".1");
                PathBuf::from(p)
            };
            // Rollback = rotated backup of the previous store, or
            // removing the store restores its previous absence.
            let rollback = backup.exists() || !existed_before;
            (
                vec![
                    "write_temp".into(),
                    "fsync".into(),
                    "rename".into(),
                    "verify".into(),
                ],
                written,
                true,
                rollback,
                format!(
                    "executed atomic capture write to {} (temp+fsync+rename, {}); \
                     written hash read back and compared to the approved hash",
                    target.display(),
                    if backup.exists() {
                        "previous store rotated to .1 as rollback"
                    } else {
                        "no previous store; rollback is removal"
                    }
                ),
            )
        }
        Err(e) => (
            Vec::new(),
            String::new(),
            false,
            existed_before,
            format!("⚠ capture execution failed ({e}); previous store left intact"),
        ),
    }
}

pub fn capture_execution_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (records, approvals_read) = captures(inputs);
    let exec_path = capture_executions_path(&inputs.root);
    let exec_read = harness::read_jsonl(&exec_path);
    let mut lines = ground_lines("✍ Approval capture execution (RP-08)", &g);
    if let Some(line) = harness::malformed_line(&approvals_read, &r37::approvals_path(&inputs.root))
    {
        lines.push(line);
    }
    if let Some(line) = harness::malformed_line(&exec_read, &exec_path) {
        lines.push(line);
    }
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "approval captures to execute",
            &r37::approvals_path(&inputs.root),
            "the approval flow recording a capture (record_approval_capture); \
             approved/applied transactions also surface here as uncaptured",
        ));
        if !g.changed.is_empty() {
            lines.push(format!(
                "{} changed file(s) have no approval capture to execute: {}",
                g.changed.len(),
                g.changed.join(", ")
            ));
        }
        return lines;
    }
    let approval_required = setting_on(inputs, "a2a_approval", true);
    // Latest recorded (non-uncaptured) capture is the one the store
    // executes; older captures audit from their execution records.
    let latest_patch = records
        .iter()
        .filter(|c| !c.uncaptured)
        .last()
        .map(|c| c.patch.clone());
    let mut runs: Vec<super::ai_verdict::CaptureExecution> = Vec::new();
    for capture in records.iter().take(MAX_SUBJECTS) {
        let prior = exec_read
            .values
            .iter()
            .rev()
            .find(|r| s(r, "patch") == capture.patch && s(r, "approved_hash") == capture.hash);
        let (steps, written, rename_done, rollback) = if capture.uncaptured {
            lines.push(format!(
                "  {}: approved/applied with NO capture record — approved hash and \
                 approver unknown, nothing to execute",
                capture.patch
            ));
            (Vec::new(), String::new(), false, false)
        } else if let Some(row) = prior {
            (
                strs(row, "steps_done"),
                s(row, "written_hash"),
                b(row, "rename_done"),
                b(row, "rollback_available"),
            )
        } else if Some(&capture.patch) == latest_patch.as_ref() && approval_required {
            let (mut steps, written, rename_done, rollback, note) =
                execute_capture(inputs, capture);
            lines.push(format!("  {}: {note}", capture.patch));
            // The record step is appending the execution record;
            // it only counts when the append actually lands.
            match harness::append_jsonl(
                &exec_path,
                &serde_json::json!({
                    "ts": harness::now_unix(),
                    "patch": capture.patch,
                    "approved_hash": capture.hash,
                    "written_hash": written,
                    "steps_done": steps,
                    "rename_done": rename_done,
                    "rollback_available": rollback,
                    "approver": capture.approver,
                }),
            ) {
                Ok(()) => steps.push("record".into()),
                Err(e) => lines.push(format!(
                    "  ⚠ execution record append failed ({e}); record step not claimed"
                )),
            }
            (steps, written, rename_done, rollback)
        } else if Some(&capture.patch) == latest_patch.as_ref() {
            lines.push(format!(
                "  {}: contract approval is OFF (settings a2a_approval) — capture \
                 audited, execution not performed",
                capture.patch
            ));
            (Vec::new(), String::new(), false, false)
        } else {
            lines.push(format!(
                "  {}: superseded capture with no execution record — the store \
                 executes only the latest capture",
                capture.patch
            ));
            (Vec::new(), String::new(), false, false)
        };
        runs.push(super::ai_verdict::CaptureExecution {
            patch: capture.patch.clone(),
            approved_hash: capture.hash.clone(),
            written_hash: written,
            steps_done: steps,
            rename_done,
            rollback_available: rollback,
            approver: capture.approver.clone(),
        });
    }
    if records.len() > MAX_SUBJECTS {
        lines.push(format!(
            "…and {} older capture(s) omitted from this panel",
            records.len() - MAX_SUBJECTS
        ));
    }
    lines.extend(super::ai_verdict::capture_execution_lines(&runs));
    lines.push(format!(
        "policy: contract approval {} (settings a2a_approval); execution ledger {}",
        if approval_required { "on" } else { "off" },
        exec_path.display()
    ));
    lines
}

// ---------- UE-554 adversarial review verdict gate ----------

struct Subject {
    id: String,
    author: String,
    applied: bool,
}

fn review_subjects(inputs: &LiveInputs, aggs: &BTreeMap<String, ReviewAgg>) -> Vec<Subject> {
    let mut subjects: Vec<Subject> = Vec::new();
    for tx in inputs.transactions.iter().rev() {
        if subjects.len() >= MAX_SUBJECTS {
            break;
        }
        subjects.push(Subject {
            id: tx.id.clone(),
            author: tx.agent.clone(),
            applied: tx.state == TxState::Applied,
        });
    }
    for subject in aggs.keys() {
        if subjects.len() >= MAX_SUBJECTS {
            break;
        }
        if !subjects.iter().any(|s| &s.id == subject) {
            subjects.push(Subject {
                id: subject.clone(),
                // Review votes do not record the diff's author.
                author: "author unknown (not recorded)".into(),
                applied: false,
            });
        }
    }
    subjects
}

pub fn review_verdict_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (aggs, reviews_read) = review_aggs(inputs);
    let mut lines = ground_lines("⚔ Adversarial review verdict gate", &g);
    let mut subjects = review_subjects(inputs, &aggs);
    if subjects.is_empty() && !g.changed.is_empty() {
        subjects.push(Subject {
            id: format!(
                "working-tree diff on {}",
                g.branch.as_deref().unwrap_or("detached HEAD")
            ),
            author: "author unknown (not recorded)".into(),
            applied: false,
        });
    }
    if subjects.is_empty() {
        lines.extend(harness::empty_state(
            "diffs under review",
            &reviews_path(&inputs.root),
            "edit transactions being proposed or review votes being recorded \
             (reviewer/role/approve/blocker, subject = transaction id)",
        ));
        return lines;
    }
    let tests_known = inputs.tests_passed > 0 || inputs.tests_failed > 0;
    let mut unknown_build = 0usize;
    let mut unknown_reviewer = 0usize;
    let mut reviews: Vec<super::ai_verdict::ReviewVerdict> = Vec::new();
    for subject in &subjects {
        let agg = aggs.get(&subject.id);
        let reviewer = agg
            .and_then(|a| a.reviewers.first().cloned())
            .unwrap_or_default();
        if reviewer.is_empty() {
            unknown_reviewer += 1;
        }
        let build_passed = match agg.and_then(|a| a.build_passed) {
            Some(v) => v,
            None => {
                unknown_build += 1;
                false
            }
        };
        let tests_passed = agg
            .and_then(|a| a.tests_passed)
            .unwrap_or(tests_known && inputs.tests_failed == 0);
        reviews.push(super::ai_verdict::ReviewVerdict {
            patch: subject.id.clone(),
            author: subject.author.clone(),
            reviewer,
            reviewer_saw_author_context: agg
                .and_then(|a| a.saw_author_context)
                .unwrap_or(false),
            findings_high: agg.map(|a| a.findings_high).unwrap_or(0),
            findings_medium: agg.map(|a| a.findings_medium).unwrap_or(0),
            findings_dispositioned: agg.map(|a| a.dispositioned).unwrap_or(0),
            build_passed,
            tests_passed,
        });
        if let Some(agg) = agg {
            if agg.rows > 0 {
                let fraction = agg.approves as f64 / agg.rows as f64;
                lines.push(format!(
                    "  {}: {} vote(s), {:.0}% approve vs confidence floor {:.0}% — {}",
                    subject.id,
                    agg.rows,
                    fraction * 100.0,
                    inputs.policy.min_confidence * 100.0,
                    if fraction >= inputs.policy.min_confidence {
                        "floor met"
                    } else {
                        "BELOW FLOOR"
                    }
                ));
            }
        }
        if subject.applied {
            lines.push(format!(
                "  {}: already applied — a BLOCKED verdict here is a false-acceptance \
                 signal, not a gate that can still hold it",
                subject.id
            ));
        }
    }
    lines.extend(super::ai_verdict::review_verdict_lines(&reviews));
    if unknown_reviewer > 0 {
        lines.push(format!(
            "{unknown_reviewer} subject(s) have no recorded reviewer — reviewer identity \
             unknown, never assumed independent"
        ));
    }
    if unknown_build > 0 {
        lines.push(format!(
            "build result unknown for {unknown_build} subject(s) (no build_passed in the \
             review ledger) — judged not-green, not passed"
        ));
    }
    if !tests_known {
        lines.push(
            "test evidence unknown — no run recorded in live inputs; rows are flagged, not passed"
                .into(),
        );
    }
    lines.push(format!(
        "policy: independent review {} · confidence floor {:.0}% · {} LSP diagnostic(s) on \
         open files (diagnostics are not review findings and are not counted as such)",
        if inputs.policy.independent_review {
            "required — BLOCKED diffs are held from approval"
        } else {
            "not required by settings — BLOCKED verdicts are advisory"
        },
        inputs.policy.min_confidence * 100.0,
        inputs.diagnostics.len()
    ));
    lines.push(ledger_note(
        &reviews_path(&inputs.root),
        &reviews_read,
        "review execution records votes through append_ledger",
    ));
    lines
}

// ---------- UE-555 cost per human-accepted artifact ----------

#[derive(Default, Clone, Debug)]
struct CostAgg {
    spend_cents: u64,
    proposed: u64,
    accepted: u64,
    false_acceptances: u64,
    rework_cents: u64,
}

pub fn accepted_ledger_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let cost_path = cost_ledger_path(&inputs.root);
    let cost_read = harness::read_jsonl(&cost_path);
    let outcomes_path = provider_outcomes_path(&inputs.root);
    let outcomes = harness::read_jsonl(&outcomes_path);
    let accepted_path = super::ai_live_r37_proof::accepted_patches_path(&inputs.root);
    let accepted_read = harness::read_jsonl(&accepted_path);

    let mut aggs: BTreeMap<(String, String), CostAgg> = BTreeMap::new();
    let model_label = |inputs: &LiveInputs, agent: &str| {
        model_for_agent(inputs, agent).unwrap_or_else(|| "model unknown (not recorded)".into())
    };
    // Spend: real trace cost per agent (rejected/abandoned work
    // included, because the trace records it whether accepted or not).
    let mut trace_agents: BTreeSet<String> = BTreeSet::new();
    for event in &inputs.trace {
        if event.cost_cents == 0 || event.agent_id.is_empty() {
            continue;
        }
        trace_agents.insert(event.agent_id.clone());
        aggs.entry((event.agent_id.clone(), model_label(inputs, &event.agent_id)))
            .or_default()
            .spend_cents += event.cost_cents;
    }
    // Artifacts: edit transactions per authoring agent.
    for tx in &inputs.transactions {
        let agg = aggs
            .entry((tx.agent.clone(), model_label(inputs, &tx.agent)))
            .or_default();
        agg.proposed += 1;
        match tx.state {
            TxState::Approved | TxState::Applied => agg.accepted += 1,
            TxState::RolledBack => agg.false_acceptances += 1,
            TxState::Proposed | TxState::Rejected => {}
        }
    }
    // Recorded cost facts (record_accepted_artifact).
    let mut artifact_rows = 0usize;
    for row in cost_read
        .values
        .iter()
        .filter(|r| s(r, "kind") == "artifact")
    {
        artifact_rows += 1;
        let agent = s(row, "agent");
        if agent.is_empty() {
            continue;
        }
        let model = {
            let m = s(row, "model");
            if m.is_empty() {
                model_label(inputs, &agent)
            } else {
                m
            }
        };
        let agg = aggs.entry((agent, model)).or_default();
        agg.spend_cents += u(row, "spend_cents");
        agg.proposed += 1;
        if b(row, "accepted") {
            agg.accepted += 1;
        }
        if b(row, "false_acceptance") {
            agg.false_acceptances += 1;
        }
        agg.rework_cents += u(row, "rework_cents");
    }
    // Provider outcomes for providers with no trace/transaction
    // presence: measured attempts, not double-counted work.
    let mut outcome_only = 0usize;
    for row in &outcomes.values {
        let provider = s(row, "provider");
        if provider.is_empty() || trace_agents.contains(&provider) {
            continue;
        }
        if aggs.keys().any(|(agent, _)| agent == &provider) {
            continue;
        }
        outcome_only += 1;
        let agg = aggs
            .entry((provider.clone(), provider))
            .or_default();
        agg.spend_cents += row
            .get("cost_cents")
            .and_then(Value::as_f64)
            .map(|c| c.max(0.0) as u64)
            .unwrap_or(0);
        agg.proposed += 1;
        if b(row, "accepted") {
            agg.accepted += 1;
        }
    }

    let mut lines = vec![harness::panel_header(
        "🧮 Cost per accepted artifact",
        &[
            ("agent/model pairs", aggs.len()),
            ("trace events", inputs.trace.len()),
            ("transactions", inputs.transactions.len()),
        ],
    )];
    if aggs.is_empty() {
        lines.extend(harness::empty_state(
            "agent spend or artifacts",
            &cost_path,
            "agent turns recording trace cost, edit transactions being proposed, \
             or record_accepted_artifact at acceptance time",
        ));
        lines.push(format!(
            "roster holds {} agent(s); no spend is invented for them",
            inputs.nodes.len()
        ));
        return lines;
    }
    let entries: Vec<super::ai_verdict::AcceptedLedger> = aggs
        .iter()
        .map(|((agent, model), agg)| super::ai_verdict::AcceptedLedger {
            agent: agent.clone(),
            model: model.clone(),
            spend_cents: agg.spend_cents,
            artifacts_proposed: agg.proposed,
            artifacts_accepted: agg.accepted,
            false_acceptances: agg.false_acceptances,
            rework_cents: agg.rework_cents,
        })
        .collect();
    lines.extend(super::ai_verdict::accepted_ledger_lines(&entries));
    let tokens: u64 = inputs.trace.iter().map(|e| e.tokens).sum();
    let trace_cost: u64 = inputs.trace.iter().map(|e| e.cost_cents).sum();
    if tokens > 0 && trace_cost == 0 {
        lines.push(format!(
            "spend unknown in money terms: trace records {tokens} token(s) at zero \
             recorded cost — cost per accepted artifact understates true spend"
        ));
    }
    if artifact_rows == 0 {
        lines.push(
            "rework cost unknown (no record_accepted_artifact rows) — shown as $0, \
             not measured zero"
                .into(),
        );
    }
    if outcome_only > 0 {
        lines.push(format!(
            "{outcome_only} provider-outcome row(s) counted for providers absent from \
             trace/transactions"
        ));
    }
    lines.push(format!(
        "accepted-patch ledger {}: {} record(s) cross-check the accepted counts above",
        accepted_path.display(),
        accepted_read.values.len()
    ));
    if inputs.policy.budget_cost_cents > 0 {
        for ((agent, _), agg) in &aggs {
            let true_cost = agg.spend_cents + agg.rework_cents;
            if true_cost > inputs.policy.budget_cost_cents {
                lines.push(format!(
                    "⚠ {agent} true spend {}c exceeds the settings cost budget {}c",
                    true_cost, inputs.policy.budget_cost_cents
                ));
            }
        }
        lines.push(format!(
            "policy: cost budget {}c per task tree (settings) — over-budget agents named above",
            inputs.policy.budget_cost_cents
        ));
    } else {
        lines.push("policy: cost budget uncapped in settings".into());
    }
    let fingerprint = harness::fnv1a_hex(&format!("{aggs:?}"));
    lines.push(append_snapshot_if_changed(
        &cost_path,
        &cost_read,
        &fingerprint,
        serde_json::json!({
            "ts": harness::now_unix(),
            "kind": "snapshot",
            "fingerprint": fingerprint,
            "pairs": aggs.iter().map(|((agent, model), agg)| serde_json::json!({
                "agent": agent, "model": model, "spend_cents": agg.spend_cents,
                "proposed": agg.proposed, "accepted": agg.accepted,
                "false_acceptances": agg.false_acceptances,
                "rework_cents": agg.rework_cents,
            })).collect::<Vec<_>>(),
        }),
    ));
    lines.push(ledger_note(
        &outcomes_path,
        &outcomes,
        "finished turns record provider outcomes through append_ledger",
    ));
    lines
}

// ---------- UE-563 stale-plan detection ----------

pub fn stale_plan_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (baseline, notes, just_established) = plan_baseline(inputs, &g);
    let planned = hash_map(&baseline);
    let (records_caps, _) = captures(inputs);
    let approval_for = |file: &str| -> String {
        records_caps
            .iter()
            .rev()
            .find(|c| !c.uncaptured && (c.file == file || c.scope_files.iter().any(|f| f == file)))
            .map(|c| c.hash.clone())
            .unwrap_or_default()
    };
    // Symbol movement is only knowable when the plan row recorded
    // the symbols it targeted; otherwise it is unknown, not false
    // by assertion (the engine field is bool, so unknown reads
    // false and is named here).
    let planned_symbols: BTreeMap<String, Vec<String>> = baseline
        .get("symbols")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut symbol_unknown = 0usize;
    let mut records: Vec<super::ai_closure::StalePlan> = Vec::new();
    for (file, planned_hash) in &planned {
        let current_hash = g
            .hashes
            .get(file)
            .cloned()
            .unwrap_or_else(|| hash_rel(inputs, file));
        let changed = &current_hash != planned_hash;
        let symbol_moved = match planned_symbols.get(file) {
            Some(symbols) if !symbols.is_empty() => {
                let text = std::fs::read_to_string(inputs.root.join(file)).unwrap_or_default();
                symbols.iter().any(|sym| count_identifier(&text, sym) == 0)
            }
            _ => {
                symbol_unknown += 1;
                false
            }
        };
        records.push(super::ai_closure::StalePlan {
            plan: s(&baseline, "label"),
            file: file.clone(),
            planned_diff_hash: planned_hash.clone(),
            current_diff_hash: current_hash,
            // Per-record 1/0 so the engine total is the stale-file
            // count, not files-changed multiplied by records.
            files_changed_since_plan: u64::from(changed),
            symbol_moved,
            approval_diff_hash: approval_for(file),
            replan_done: b(&baseline, "replan_done"),
        });
    }
    // Files changed outside the plan scope: unpinned by definition.
    let mut outside = 0usize;
    for file in &g.changed {
        if !planned.contains_key(file) {
            outside += 1;
            records.push(super::ai_closure::StalePlan {
                plan: s(&baseline, "label"),
                file: file.clone(),
                planned_diff_hash: String::new(),
                current_diff_hash: g.hashes.get(file).cloned().unwrap_or_default(),
                files_changed_since_plan: 1,
                symbol_moved: false,
                approval_diff_hash: approval_for(file),
                replan_done: false,
            });
        }
    }
    let mut lines = ground_lines("🗓 Stale-plan detection (RP-08)", &g);
    lines.extend(notes);
    if records.is_empty() {
        lines.push(
            "plan baseline covers no files and the tree is clean — nothing can be stale yet"
                .into(),
        );
        return lines;
    }
    lines.extend(super::ai_closure::stale_plan_lines(&records));
    if outside > 0 {
        lines.push(format!(
            "{outside} changed file(s) sit OUTSIDE the plan scope — the plan never \
             pinned them"
        ));
    }
    if symbol_unknown > 0 {
        lines.push(format!(
            "symbol movement unknown for {symbol_unknown} planned file(s) (plan row \
             recorded no target symbols) — read as not-moved, not proven"
        ));
    }
    let baseline_ts = u(&baseline, "ts");
    let age_secs = harness::now_unix().saturating_sub(baseline_ts);
    if inputs.policy.contract_deadline_secs > 0
        && !just_established
        && age_secs > inputs.policy.contract_deadline_secs
    {
        lines.push(format!(
            "⚠ plan baseline is {age_secs}s old, past the contract deadline {}s — \
             re-capture even where hashes still match",
            inputs.policy.contract_deadline_secs
        ));
    }
    let approval_required = setting_on(inputs, "a2a_approval", true);
    lines.push(format!(
        "policy: contract approval {} (settings a2a_approval) — {}",
        if approval_required { "on" } else { "off" },
        if approval_required {
            "a REPLAN REQUIRED verdict is mandatory: pause, replan, record a fresh \
             plan vector; approvals on the old diff do not transfer"
        } else {
            "drift is named above but settings do not require approval; replan \
             still recommended"
        }
    ));
    lines
}

// ---------- UE-574 adversarial reviewer dispatch ----------

pub fn reviewer_dispatch_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (aggs, reviews_read) = review_aggs(inputs);
    let dispatch_path = reviewer_dispatch_path(&inputs.root);
    let dispatch_read = harness::read_jsonl(&dispatch_path);
    let mut subjects = review_subjects(inputs, &aggs);
    if subjects.is_empty() && !g.changed.is_empty() {
        subjects.push(Subject {
            id: format!(
                "working-tree diff on {}",
                g.branch.as_deref().unwrap_or("detached HEAD")
            ),
            author: "author unknown (not recorded)".into(),
            applied: false,
        });
    }
    let mut lines = ground_lines("⚔ Adversarial reviewer dispatch", &g);
    if subjects.is_empty() {
        lines.extend(harness::empty_state(
            "diffs awaiting reviewer dispatch",
            &dispatch_path,
            "edit transactions being proposed; dispatch execution records each \
             dispatch through record_reviewer_dispatch",
        ));
        return lines;
    }
    let mut records: Vec<super::ai_closure::ReviewerDispatch> = Vec::new();
    for subject in &subjects {
        let agg = aggs.get(&subject.id);
        let dispatch_row = dispatch_read
            .values
            .iter()
            .rev()
            .find(|r| s(r, "diff") == subject.id);
        let author_model = dispatch_row
            .map(|r| s(r, "author_model"))
            .filter(|m| !m.is_empty())
            .or_else(|| model_for_agent(inputs, &subject.author));
        let candidate = reviewer_candidate(inputs, &subject.author, author_model.as_deref());
        let recorded_reviewer = agg.and_then(|a| a.reviewers.first().cloned());
        let dispatched = dispatch_row.is_some() || recorded_reviewer.is_some();
        let reviewer_model = dispatch_row
            .map(|r| s(r, "reviewer_model"))
            .filter(|m| !m.is_empty())
            .or_else(|| {
                recorded_reviewer
                    .as_deref()
                    .and_then(|r| model_for_agent(inputs, r))
            })
            .or_else(|| candidate.and_then(|n| model_for_agent(inputs, &n.id)));
        if author_model.is_none() {
            lines.push(format!(
                "  {}: author model unknown (not recorded) — same-model refusal \
                 cannot be proven for this diff",
                subject.id
            ));
        }
        if !dispatched {
            match candidate {
                Some(node) => lines.push(format!(
                    "  {}: not dispatched yet — proposed reviewer {} [{}] on {}, \
                     limited context (diff + criteria, no author reasoning)",
                    subject.id,
                    node.id,
                    node.role.title(),
                    reviewer_model.as_deref().unwrap_or("model unknown")
                )),
                None => lines.push(format!(
                    "  {}: not dispatched and NO reviewer/adversary node on the \
                     roster to dispatch to",
                    subject.id
                )),
            }
        }
        let budget = dispatch_row
            .map(|r| u(r, "dispatch_budget_cents"))
            .filter(|v| *v > 0)
            .or_else(|| {
                inputs
                    .contracts
                    .iter()
                    .find(|c| c.agent_id == subject.author && c.budget.max_cost_cents > 0)
                    .map(|c| c.budget.max_cost_cents)
            })
            .unwrap_or(inputs.policy.budget_cost_cents);
        let spent = dispatch_row
            .map(|r| u(r, "dispatch_spent_cents"))
            .unwrap_or_else(|| {
                recorded_reviewer
                    .as_deref()
                    .map(|r| trace_cost_for(inputs, r))
                    .unwrap_or(0)
            });
        let findings = agg.map(|a| a.findings_high + a.findings_medium).unwrap_or(0);
        let dispositioned = agg.map(|a| a.dispositioned).unwrap_or(0);
        records.push(super::ai_closure::ReviewerDispatch {
            diff: subject.id.clone(),
            author_model: author_model.unwrap_or_default(),
            reviewer_model: reviewer_model.unwrap_or_default(),
            reviewer_saw_author_reasoning: dispatch_row
                .and_then(|r| opt_b(r, "reviewer_saw_author_reasoning"))
                .or_else(|| agg.and_then(|a| a.saw_author_context))
                .unwrap_or(false),
            dispatch_budget_cents: budget,
            dispatch_spent_cents: spent,
            findings,
            undispositioned_findings: findings.saturating_sub(dispositioned),
            dispatched,
            merge_attempted: subject.applied,
        });
    }
    lines.extend(super::ai_closure::reviewer_dispatch_lines(&records));
    lines.push(format!(
        "policy: independent review {} · dispatch budget bound from contract/policy \
         ({}c) — {}",
        if inputs.policy.independent_review {
            "required"
        } else {
            "not required by settings"
        },
        inputs.policy.budget_cost_cents,
        if inputs.policy.independent_review {
            "undispositioned findings block merge"
        } else {
            "dispatch is advisory until settings require it"
        }
    ));
    lines.push(ledger_note(
        &dispatch_path,
        &dispatch_read,
        "dispatch execution records reviewer/model/budget through record_reviewer_dispatch",
    ));
    lines.push(ledger_note(
        &reviews_path(&inputs.root),
        &reviews_read,
        "review execution records votes through append_ledger",
    ));
    lines
}

// ---------- UE-575 provider spend feed attribution ----------

/// Spend recorded after a turn ended, per agent: cost events seen
/// while no turn is open for that agent (after TurnEnded, before
/// the next TurnStarted). Pure over (agent, kind, cost_cents).
fn spend_after_completion(
    events: &[(String, TraceEventKind, u64)],
) -> BTreeMap<String, u64> {
    let mut open: BTreeSet<String> = BTreeSet::new();
    let mut ended: BTreeSet<String> = BTreeSet::new();
    let mut after: BTreeMap<String, u64> = BTreeMap::new();
    for (agent, kind, cost) in events {
        match kind {
            TraceEventKind::TurnStarted => {
                open.insert(agent.clone());
                ended.remove(agent);
            }
            TraceEventKind::TurnEnded => {
                open.remove(agent);
                ended.insert(agent.clone());
            }
            _ => {
                if *cost > 0 && ended.contains(agent) && !open.contains(agent) {
                    *after.entry(agent.clone()).or_default() += cost;
                }
            }
        }
    }
    after
}

pub fn spend_feed_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let spend_path = spend_feed_path(&inputs.root);
    let spend_read = harness::read_jsonl(&spend_path);
    let outcomes_path = provider_outcomes_path(&inputs.root);
    let outcomes = harness::read_jsonl(&outcomes_path);
    let expected_currency = outcomes
        .values
        .iter()
        .map(|r| s(r, "currency"))
        .find(|c| !c.is_empty())
        .unwrap_or_default();

    let roster: BTreeSet<&str> = inputs.nodes.iter().map(|n| n.id.as_str()).collect();
    let events: Vec<(String, TraceEventKind, u64)> = inputs
        .trace
        .iter()
        .map(|e| (e.agent_id.clone(), e.kind, e.cost_cents))
        .collect();
    let after = spend_after_completion(&events);

    // Per-agent trace spend; cost from an agent not on the roster
    // (or unnamed) is unattributed by construction.
    #[derive(Default)]
    struct SpendAgg {
        spend: u64,
        attributed: u64,
        usage_records: u64,
    }
    let mut aggs: BTreeMap<String, SpendAgg> = BTreeMap::new();
    for event in &inputs.trace {
        if event.cost_cents == 0 {
            continue;
        }
        let agg = aggs.entry(event.agent_id.clone()).or_default();
        agg.spend += event.cost_cents;
        agg.usage_records += 1;
        if roster.contains(event.agent_id.as_str()) {
            agg.attributed += event.cost_cents;
        }
    }

    let mut lines = vec![harness::panel_header(
        "🧮 Provider spend feed attribution",
        &[
            ("trace events", inputs.trace.len()),
            ("agents with spend", aggs.len()),
            ("dropped trace events", inputs.trace_dropped as usize),
        ],
    )];
    let mut records: Vec<super::ai_closure::SpendFeed> = Vec::new();
    if aggs.is_empty() && !outcomes.values.is_empty() {
        // No trace cost: the provider-outcomes ledger is the feed.
        let mut by_provider: BTreeMap<String, SpendAgg> = BTreeMap::new();
        let mut currency_of: BTreeMap<String, String> = BTreeMap::new();
        for row in &outcomes.values {
            let provider = s(row, "provider");
            let cost = row
                .get("cost_cents")
                .and_then(Value::as_f64)
                .map(|c| c.max(0.0) as u64)
                .unwrap_or(0);
            if cost == 0 {
                continue;
            }
            let agg = by_provider.entry(provider.clone()).or_default();
            agg.spend += cost;
            agg.usage_records += 1;
            if !provider.is_empty() {
                agg.attributed += cost;
            }
            let currency = s(row, "currency");
            if !currency.is_empty() {
                currency_of.insert(provider, currency);
            }
        }
        for (provider, agg) in by_provider {
            records.push(super::ai_closure::SpendFeed {
                currency: currency_of.get(&provider).cloned().unwrap_or_default(),
                expected_currency: expected_currency.clone(),
                agent: provider,
                task: "task unknown (not recorded)".into(),
                spend_cents: agg.spend,
                attributed_cents: agg.attributed,
                spend_after_completion_cents: 0,
                usage_records: agg.usage_records,
                task_complete: false,
            });
        }
        lines.push(
            "trace records no cost — feed is the provider-outcomes ledger; task \
             attribution unknown there"
                .into(),
        );
    } else {
        for (agent, agg) in &aggs {
            let contract = inputs.contracts.iter().find(|c| &c.agent_id == agent);
            records.push(super::ai_closure::SpendFeed {
                agent: agent.clone(),
                task: contract
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| "task unknown (not recorded)".into()),
                spend_cents: agg.spend,
                attributed_cents: agg.attributed,
                spend_after_completion_cents: after.get(agent).copied().unwrap_or(0),
                // Trace cost is recorded in cents with no currency
                // unit; that absence is flagged, never filled in.
                currency: String::new(),
                expected_currency: expected_currency.clone(),
                usage_records: agg.usage_records,
                task_complete: contract
                    .map(|c| c.state == ContractState::Fulfilled)
                    .unwrap_or(false),
            });
        }
    }
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "provider spend",
            &spend_path,
            "agent turns recording trace cost or finished turns recording provider \
             outcomes; snapshots of this feed record here",
        ));
        lines.push(format!(
            "configured providers: {}",
            inputs
                .providers
                .iter()
                .map(|p| format!("{} ({}/{})", p.name, p.provider, p.model))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        return lines;
    }
    lines.extend(super::ai_closure::spend_feed_lines(&records));
    let outcome_cost: u64 = outcomes
        .values
        .iter()
        .map(|r| {
            r.get("cost_cents")
                .and_then(Value::as_f64)
                .map(|c| c.max(0.0) as u64)
                .unwrap_or(0)
        })
        .sum();
    let trace_cost: u64 = records.iter().map(|r| r.spend_cents).sum();
    lines.push(format!(
        "cross-check: feed spend {trace_cost}c vs provider-outcomes ledger {outcome_cost}c{}",
        if outcome_cost > trace_cost {
            " — outcomes record spend the trace never saw; that gap is unattributed"
        } else {
            ""
        }
    ));
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "⚠ {} trace event(s) dropped from the ring buffer — spend before the \
             retained window is unknown",
            inputs.trace_dropped
        ));
    }
    if inputs.policy.budget_cost_cents > 0 {
        for record in &records {
            if record.spend_cents > inputs.policy.budget_cost_cents {
                lines.push(format!(
                    "⚠ {} spend {}c exceeds the settings cost budget {}c",
                    record.agent, record.spend_cents, inputs.policy.budget_cost_cents
                ));
            }
        }
    }
    let fingerprint = harness::fnv1a_hex(&format!("{records:?}"));
    lines.push(append_snapshot_if_changed(
        &spend_path,
        &spend_read,
        &fingerprint,
        serde_json::json!({
            "ts": harness::now_unix(),
            "kind": "snapshot",
            "fingerprint": fingerprint,
            "records": records.iter().map(|r| serde_json::json!({
                "agent": r.agent, "task": r.task, "spend_cents": r.spend_cents,
                "attributed_cents": r.attributed_cents,
                "spend_after_completion_cents": r.spend_after_completion_cents,
                "usage_records": r.usage_records,
            })).collect::<Vec<_>>(),
        }),
    ));
    lines.push(ledger_note(
        &outcomes_path,
        &outcomes,
        "finished turns record provider outcomes through append_ledger",
    ));
    lines
}

// ---------- UE-583 plan store diff-hash pinning ----------

pub fn plan_pinning_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    // Ensure a baseline exists (established on first open, named),
    // then audit every recorded plan row against the live tree.
    let (_baseline, notes, _just) = plan_baseline(inputs, &g);
    let (mut rows, read) = plan_rows(inputs);
    if rows.is_empty() {
        // Baseline establishment failed (named in notes); audit the
        // current ground as an unpinned plan rather than nothing.
        rows.push(serde_json::json!({
            "ts": harness::now_unix(), "kind": "plan",
            "label": "current ground (baseline unrecorded)", "hashes": {},
        }));
    }
    let omitted = rows.len().saturating_sub(12);
    let rows: Vec<Value> = rows.into_iter().rev().take(12).rev().collect();
    let (caps, _) = captures(inputs);
    let latest_ts = rows.iter().map(|r| u(r, "ts")).max().unwrap_or(0);
    let mut records: Vec<super::ai_continuity::PlanPinning> = Vec::new();
    let mut pinned_unknown = 0usize;
    for row in &rows {
        let planned = hash_map(row);
        let current: BTreeMap<String, String> = planned
            .keys()
            .map(|file| {
                (
                    file.clone(),
                    g.hashes
                        .get(file)
                        .cloned()
                        .unwrap_or_else(|| hash_rel(inputs, file)),
                )
            })
            .collect();
        let pinned_hash = {
            let recorded = s(row, "diff_hash");
            if recorded.is_empty() {
                canonical_map_hash(&planned)
            } else {
                recorded
            }
        };
        let current_hash = canonical_map_hash(&current);
        let superseded = u(row, "ts") < latest_ts;
        // Approvals carried over drift: captures covering this
        // plan's files whose bound hash no longer matches the tree.
        let carried = caps
            .iter()
            .filter(|c| {
                !c.uncaptured
                    && planned.contains_key(&c.file)
                    && current.get(&c.file).map(|h| h != &c.hash).unwrap_or(false)
            })
            .count() as u64;
        let pinned_at_approval = match opt_b(row, "pinned_at_approval") {
            Some(v) => v,
            None => {
                pinned_unknown += 1;
                false
            }
        };
        records.push(super::ai_continuity::PlanPinning {
            // Label + timestamp: duplicate labels stay distinct rows.
            plan: format!("{} @{}", s(row, "label"), u(row, "ts")),
            pinned_hash,
            current_hash,
            pinned_at_approval,
            // We recomputed the current hash from the live tree
            // just now; that recomputation is the evidence.
            hash_recomputed: true,
            superseded,
            approvals_carried_over: carried,
        });
    }
    let mut lines = ground_lines("📌 Plan store diff-hash pinning (RP-08)", &g);
    lines.extend(notes);
    if omitted > 0 {
        lines.push(format!(
            "…and {omitted} older plan row(s) beyond the 12-row audit cap"
        ));
    }
    lines.extend(super::ai_continuity::plan_pinning_lines(&records));
    if pinned_unknown > 0 {
        lines.push(format!(
            "pin-at-approval unknown for {pinned_unknown} plan row(s) (row recorded \
             no pinned_at_approval) — read as pinned after approval, not proven"
        ));
    }
    let approval_required = setting_on(inputs, "a2a_approval", true);
    lines.push(format!(
        "policy: contract approval {} (settings a2a_approval) — {}; plan store {}",
        if approval_required { "on" } else { "off" },
        if approval_required {
            "drift voids carried approvals until re-approved on the exact diff"
        } else {
            "drift is named but settings do not require approval"
        },
        r37::intent_checkpoints_path(&inputs.root).display()
    ));
    if read.malformed > 0 {
        lines.push(format!(
            "⚠ {} malformed line(s) in the plan store — counted, not dropped silently",
            read.malformed
        ));
    }
    lines
}

// ---------- shared lexical evidence (UE-556) ----------

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Whole-identifier occurrences of `symbol` in `text` (lexical,
/// named as such in panels — not a type checker).
fn count_identifier(text: &str, symbol: &str) -> usize {
    if symbol.is_empty() {
        return 0;
    }
    let bytes = text.as_bytes();
    let needle = symbol.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle
            && (i == 0 || !is_ident(bytes[i - 1]))
            && (i + needle.len() == bytes.len() || !is_ident(bytes[i + needle.len()]))
        {
            count += 1;
            i += needle.len();
        } else {
            i += 1;
        }
    }
    count
}

/// Defined symbols with 1-based definition lines, lexical across
/// the languages this editor sees (fn/struct/enum/trait/class/def/
/// function/interface/type). Returns (name, line).
fn defined_symbols(text: &str) -> Vec<(String, usize)> {
    const KEYWORDS: [&str; 10] = [
        "fn ",
        "struct ",
        "enum ",
        "trait ",
        "class ",
        "def ",
        "function ",
        "interface ",
        "type ",
        "impl ",
    ];
    let mut out: Vec<(String, usize)> = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let stripped = trimmed
            .strip_prefix("pub ")
            .or_else(|| trimmed.strip_prefix("pub(crate) "))
            .or_else(|| trimmed.strip_prefix("export "))
            .or_else(|| trimmed.strip_prefix("async "))
            .unwrap_or(trimmed);
        for keyword in KEYWORDS {
            if let Some(rest) = stripped.strip_prefix(keyword) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if name.len() > 1 && !out.iter().any(|(n, _)| n == &name) {
                    out.push((name, idx + 1));
                }
                break;
            }
        }
    }
    out
}

struct CorpusFile {
    path: String,
    text: String,
    is_test: bool,
}

fn scan_corpus(root: &Path) -> (Vec<CorpusFile>, bool) {
    fn walk(dir: &Path, root: &Path, depth: usize, out: &mut Vec<CorpusFile>) {
        if depth > 6 || out.len() >= MAX_CORPUS_FILES {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            if out.len() >= MAX_CORPUS_FILES {
                return;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.is_dir() {
                if !matches!(
                    name.as_str(),
                    ".git" | "target" | "node_modules" | ".termed" | ".hg" | ".svn"
                ) {
                    walk(&path, root, depth + 1, out);
                }
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() > MAX_CORPUS_FILE_BYTES {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let rel = path
                .strip_prefix(root)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| path.display().to_string());
            let lower = rel.to_ascii_lowercase();
            let is_test = lower.contains("test") || lower.contains("spec");
            out.push(CorpusFile {
                path: rel,
                text,
                is_test,
            });
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    let capped = out.len() >= MAX_CORPUS_FILES;
    (out, capped)
}

/// (callers, pinning_tests) for a symbol: lexical whole-identifier
/// references outside its definition, split by test context
/// (test-path files plus `#[cfg(test)]` tails).
fn symbol_refs(corpus: &[CorpusFile], symbol: &str, own_file: &str) -> (u64, u64) {
    let mut callers = 0u64;
    let mut tests = 0u64;
    for file in corpus {
        if file.is_test {
            tests += count_identifier(&file.text, symbol) as u64;
            continue;
        }
        let (head, tail) = match file.text.find("#[cfg(test)]") {
            Some(at) => (&file.text[..at], &file.text[at..]),
            None => (file.text.as_str(), ""),
        };
        tests += count_identifier(tail, symbol) as u64;
        let mut refs = count_identifier(head, symbol) as u64;
        if file.path == own_file && refs > 0 {
            refs -= 1; // the definition itself
        }
        callers += refs;
    }
    (callers, tests)
}

fn is_source(path: &str) -> bool {
    [
        ".rs", ".py", ".js", ".ts", ".tsx", ".jsx", ".go", ".c", ".h", ".cpp", ".hpp", ".cs",
        ".java", ".rb", ".php",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

// ---------- UE-556 intent archaeology evidence pack ----------

pub fn intent_archaeology_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let mut subjects: Vec<String> = g
        .changed
        .iter()
        .filter(|p| is_source(p))
        .cloned()
        .collect();
    if let Some(active) = inputs.buffers.iter().find(|b| b.active) {
        if !active.path.is_empty() && is_source(&active.path) && !subjects.contains(&active.path)
        {
            subjects.insert(0, active.path.clone());
        }
    }
    let mut lines = ground_lines("🏺 Intent archaeology evidence pack", &g);
    if subjects.is_empty() {
        lines.extend(harness::empty_state(
            "symbols under investigation",
            &inputs.root.join(".git"),
            "opening or editing a source file; evidence packs assemble from blame, \
             pinning tests, callers and linked issues in its history",
        ));
        return lines;
    }
    let (corpus, capped) = scan_corpus(&inputs.root);
    let now = harness::now_unix();
    let mut items: Vec<super::ai_verdict::IntentEvidence> = Vec::new();
    let mut blame_unknown = 0usize;
    'outer: for file in &subjects {
        let text = inputs
            .buffers
            .iter()
            .find(|b| b.active && &b.path == file && !b.text.is_empty())
            .map(|b| b.text.clone())
            .or_else(|| std::fs::read_to_string(inputs.root.join(file)).ok())
            .unwrap_or_default();
        let history = scm::file_history(&inputs.root, file, 200).unwrap_or_default();
        // Linked issues: distinct #NNN references in commit subjects
        // touching this file. Absence is absence of evidence.
        let mut issues: BTreeSet<String> = BTreeSet::new();
        for (_, subject) in &history {
            for token in subject.split(|c: char| !(c.is_ascii_digit() || c == '#')) {
                if token.len() > 1
                    && token.starts_with('#')
                    && token[1..].chars().all(|c| c.is_ascii_digit())
                {
                    issues.insert(token.to_string());
                }
            }
        }
        let symbols = defined_symbols(&text);
        let targets: Vec<(String, usize)> = if symbols.is_empty() {
            vec![(file.clone(), 1)]
        } else {
            symbols
        };
        for (symbol, line) in targets {
            if items.len() >= MAX_SYMBOLS {
                break 'outer;
            }
            // Introducing commit + owner from blame of the
            // definition line; uncommitted/untracked lines have no
            // commit evidence and say so.
            let (commit, age_days, owner) =
                match blame_line_evidence(&inputs.root, file, line, now) {
                    Some((hash, age, author)) => (hash, age, author),
                    None => {
                        blame_unknown += 1;
                        (String::new(), 0, String::new())
                    }
                };
            let (callers, pinning_tests) = symbol_refs(&corpus, &symbol, file);
            items.push(super::ai_verdict::IntentEvidence {
                symbol: format!("{symbol} ({file}:{line})"),
                introducing_commit: commit,
                age_days,
                pinning_tests,
                callers,
                linked_issues: issues.len() as u64,
                owner,
            });
        }
    }
    lines.extend(super::ai_verdict::intent_archaeology_lines(&items));
    if blame_unknown > 0 {
        lines.push(format!(
            "{blame_unknown} symbol(s) have no blame evidence (untracked, uncommitted, \
             or git unavailable) — commit/age/owner unknown, not assumed dead"
        ));
    }
    // Confidence floor changes the deletion bar: evidence strength
    // (pinning tests + callers + issues, saturating) vs the floor.
    let held: Vec<&str> = items
        .iter()
        .filter(|i| {
            let strength = ((i.pinning_tests + i.callers + i.linked_issues) as f64 / 10.0)
                .min(1.0);
            strength < inputs.policy.min_confidence
        })
        .map(|i| i.symbol.as_str())
        .collect();
    lines.push(format!(
        "policy: confidence floor {:.0}% — {} symbol(s) below it are held from any \
         deletion verdict until evidence strengthens{}",
        inputs.policy.min_confidence * 100.0,
        held.len(),
        if held.is_empty() {
            String::new()
        } else {
            format!(": {}", held.join(", "))
        }
    ));
    lines.push(format!(
        "caller/test counts are lexical whole-identifier refs over {} corpus file(s){}; \
         commit history caps at 200 per file",
        corpus.len(),
        if capped {
            format!(" (capped at {MAX_CORPUS_FILES})")
        } else {
            String::new()
        }
    ));
    lines
}

/// Blame one line: (short hash, age days, author) or None when the
/// line is uncommitted/untracked/git fails.
fn blame_line_evidence(
    root: &Path,
    file: &str,
    line: usize,
    now: u64,
) -> Option<(String, u64, String)> {
    if scm::validate_rel_path(file).is_err() || line == 0 {
        return None;
    }
    let range = format!("{line},{line}");
    let text = git(root, &["blame", "-L", &range, "--porcelain", "--", file]).ok()?;
    let stats = parse_blame_porcelain(&text, now);
    let first = stats.first?;
    if first.hash.chars().all(|c| c == '0') {
        return None;
    }
    Some((
        first.hash.get(..12).unwrap_or(&first.hash).to_string(),
        first.age_days,
        if first.author == "Not Committed Yet" {
            String::new()
        } else {
            first.author
        },
    ))
}

// ---------- UE-558 performance prophecy verification ----------

/// Predicted hot targets from added diff lines: nested loops,
/// allocation/clone inside a loop, blocking calls. Pure over the
/// unified diff text; returns "file:line kind" targets.
fn predicted_hot_targets(diff: &str) -> Vec<String> {
    let mut targets: Vec<String> = Vec::new();
    let mut file = String::new();
    let mut new_line = 0usize;
    let mut loop_depth = 0usize;
    for raw in diff.lines() {
        if let Some(rest) = raw.strip_prefix("+++ b/") {
            file = rest.trim().to_string();
            loop_depth = 0;
            continue;
        }
        if raw.starts_with("@@") {
            // @@ -a,b +c,d @@
            if let Some(plus) = raw.split('+').nth(1) {
                new_line = plus
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0);
            }
            continue;
        }
        if raw.starts_with('+') && !raw.starts_with("+++") {
            let text = raw[1..].trim();
            let opens_loop = text.starts_with("for ")
                || text.starts_with("while ")
                || text.starts_with("loop ")
                || (text.contains(".iter()") && text.contains("for "));
            if opens_loop {
                loop_depth += 1;
                if loop_depth >= 2 {
                    targets.push(format!("{file}:{new_line} nested-loop"));
                }
            }
            if loop_depth >= 1
                && (text.contains("Vec::new")
                    || text.contains("String::new")
                    || text.contains("format!")
                    || text.contains(".clone()")
                    || text.contains(".to_string()"))
            {
                targets.push(format!("{file}:{new_line} alloc-in-loop"));
            }
            if text.contains("std::thread::sleep")
                || text.contains(".read_to_string")
                || text.contains("blocking")
            {
                targets.push(format!("{file}:{new_line} blocking-call"));
            }
            new_line += 1;
        } else if !raw.starts_with('-') {
            new_line += 1;
            if raw.trim() == "}" && loop_depth > 0 {
                loop_depth -= 1;
            }
        }
    }
    targets.sort();
    targets.dedup();
    targets
}

pub fn perf_prophecy_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = perf_prophecies_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let diff = scm::diff_text(&inputs.root).unwrap_or_default();
    let predicted_now = predicted_hot_targets(&diff);

    // Recorded predictions: individual rows plus the latest
    // snapshot's target set. Today's diff predictions are recorded
    // as a snapshot when they change, so a later bench can score
    // the prediction that was actually made.
    let mut predicted: BTreeSet<String> = BTreeSet::new();
    let mut predicted_regression: BTreeSet<String> = BTreeSet::new();
    for row in &read.values {
        match s(row, "kind").as_str() {
            "prediction" => {
                let target = s(row, "target");
                if !target.is_empty() {
                    if b(row, "predicted_regression") {
                        predicted_regression.insert(target.clone());
                    }
                    predicted.insert(target);
                }
            }
            "snapshot" => {
                for target in strs(row, "targets") {
                    predicted.insert(target);
                }
            }
            _ => {}
        }
    }
    let mut lines = vec![harness::panel_header(
        "🔮 Performance prophecy verification",
        &[
            ("predicted in current diff", predicted_now.len()),
            ("recorded predictions", predicted.len()),
        ],
    )];
    if !predicted_now.is_empty() {
        let fingerprint = harness::fnv1a_hex(&predicted_now.join("\n"));
        lines.push(append_snapshot_if_changed(
            &path,
            &read,
            &fingerprint,
            serde_json::json!({
                "ts": harness::now_unix(),
                "kind": "snapshot",
                "fingerprint": fingerprint,
                "targets": predicted_now.clone(),
            }),
        ));
        for target in &predicted_now {
            predicted.insert(target.clone());
        }
    }
    // Measured side: bench records only. Predictions with no bench
    // record are unmeasured — excluded from scoring and named,
    // never scored as false alarms.
    let mut benches: BTreeMap<String, Value> = BTreeMap::new();
    for row in read.values.iter().filter(|r| s(r, "kind") == "bench") {
        let target = s(row, "target");
        if !target.is_empty() {
            benches.insert(target, row.clone());
        }
    }
    let mut prophecies: Vec<super::ai_verdict::PerfProphecy> = Vec::new();
    let mut unmeasured = 0usize;
    for target in &predicted {
        match benches.get(target) {
            Some(row) => prophecies.push(super::ai_verdict::PerfProphecy {
                target: target.clone(),
                predicted_hot: true,
                measured_hot: b(row, "measured_hot"),
                predicted_regression: predicted_regression.contains(target),
                regression_shipped: b(row, "regression_shipped"),
                bench_before_ms: u(row, "bench_before_ms"),
                bench_after_ms: u(row, "bench_after_ms"),
            }),
            None => unmeasured += 1,
        }
    }
    for (target, row) in &benches {
        if !predicted.contains(target) {
            prophecies.push(super::ai_verdict::PerfProphecy {
                target: target.clone(),
                predicted_hot: false,
                measured_hot: b(row, "measured_hot"),
                predicted_regression: false,
                regression_shipped: b(row, "regression_shipped"),
                bench_before_ms: u(row, "bench_before_ms"),
                bench_after_ms: u(row, "bench_after_ms"),
            });
        }
    }
    if prophecies.is_empty() {
        if predicted.is_empty() {
            lines.extend(harness::empty_state(
                "performance predictions",
                &path,
                "a diff introducing nested loops, allocation-in-loop or blocking \
                 calls (predicted and recorded here), then bench records through \
                 record_perf_bench",
            ));
        } else {
            lines.push(format!(
                "{} prediction(s) recorded, none measured yet — precision/recall are \
                 unknown until bench records land; no optimization claim allowed",
                predicted.len()
            ));
            for target in predicted.iter().take(MAX_SUBJECTS) {
                lines.push(format!("  UNBENCHED: {target}"));
            }
        }
        return lines;
    }
    lines.extend(super::ai_verdict::perf_prophecy_lines(&prophecies));
    if unmeasured > 0 {
        lines.push(format!(
            "{unmeasured} prediction(s) still unmeasured — excluded from the score \
             above, not counted as false alarms"
        ));
    }
    lines.push(format!(
        "policy: confidence floor {:.0}% — prophecy precision below the floor means \
         predictions stop gating merges until the predictor improves",
        inputs.policy.min_confidence * 100.0
    ));
    lines.push(ledger_note(
        &path,
        &read,
        "bench execution records before/after numbers through record_perf_bench",
    ));
    lines
}

// ---------- UE-576 blame archaeology extraction ----------

#[derive(Default)]
struct BlameLine {
    hash: String,
    author: String,
    age_days: u64,
}

#[derive(Default)]
struct BlameStats {
    total: u64,
    evidence: u64,
    confusions: u64,
    boundary: u64,
    oldest_age_days: u64,
    first: Option<BlameLine>,
}

/// Parse `git blame --porcelain` output. Commit metadata repeats
/// only on a commit's first block, so it is cached by hash.
/// Pure: `now` is unix seconds.
fn parse_blame_porcelain(text: &str, now: u64) -> BlameStats {
    #[derive(Clone, Default)]
    struct CommitMeta {
        author: String,
        author_mail: String,
        author_time: i64,
        committer: String,
        committer_mail: String,
        boundary: bool,
    }
    let mut cache: BTreeMap<String, CommitMeta> = BTreeMap::new();
    let mut stats = BlameStats::default();
    let mut current_hash = String::new();
    let mut meta = CommitMeta::default();
    for line in text.lines() {
        if let Some(content) = line.strip_prefix('\t') {
            let _ = content;
            stats.total += 1;
            let committed = !current_hash.is_empty()
                && !current_hash.chars().all(|c| c == '0');
            if committed {
                stats.evidence += 1;
                if meta.boundary {
                    stats.boundary += 1;
                }
                if (!meta.author.is_empty() && meta.author != meta.committer)
                    || (!meta.author_mail.is_empty()
                        && meta.author_mail != meta.committer_mail)
                {
                    stats.confusions += 1;
                }
                if meta.author_time > 0 {
                    let age = (now as i64 - meta.author_time).max(0) as u64 / 86_400;
                    stats.oldest_age_days = stats.oldest_age_days.max(age);
                }
            }
            if stats.first.is_none() {
                stats.first = Some(BlameLine {
                    hash: current_hash.clone(),
                    author: meta.author.clone(),
                    age_days: if meta.author_time > 0 {
                        (now as i64 - meta.author_time).max(0) as u64 / 86_400
                    } else {
                        0
                    },
                });
            }
            cache.insert(current_hash.clone(), meta.clone());
            continue;
        }
        let mut parts = line.split_whitespace();
        if let (Some(hash), Some(orig), Some(final_line)) =
            (parts.next(), parts.next(), parts.next())
        {
            let is_header = hash.len() >= 40
                && hash.chars().all(|c| c.is_ascii_hexdigit())
                && orig.chars().all(|c| c.is_ascii_digit())
                && final_line.chars().all(|c| c.is_ascii_digit());
            if is_header {
                current_hash = hash.to_string();
                meta = cache.get(hash).cloned().unwrap_or_default();
                continue;
            }
        }
        if let Some(v) = line.strip_prefix("author-mail ") {
            meta.author_mail = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("author-time ") {
            meta.author_time = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("author ") {
            meta.author = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("committer-mail ") {
            meta.committer_mail = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("committer ") {
            meta.committer = v.trim().to_string();
        } else if line == "boundary" {
            meta.boundary = true;
        }
    }
    stats
}

/// Evidence-age bound from the verification preset: strict holds
/// blame evidence to a tighter freshness bound. A named policy
/// derivation, shown in the panel.
fn evidence_age_bound_days(verification_label: &str) -> u64 {
    match verification_label {
        "strict" => 730,
        "light" => 7_300,
        _ => 3_650,
    }
}

pub fn blame_archaeology_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let mut subjects: Vec<String> = g.changed.clone();
    if let Some(active) = inputs.buffers.iter().find(|b| b.active) {
        if !active.path.is_empty() && !subjects.contains(&active.path) {
            subjects.insert(0, active.path.clone());
        }
    }
    let omitted = subjects.len().saturating_sub(MAX_BLAME_FILES);
    subjects.truncate(MAX_BLAME_FILES);
    let mut lines = ground_lines("🏺 Blame archaeology extraction", &g);
    if subjects.is_empty() {
        lines.extend(harness::empty_state(
            "files to blame-extract",
            &inputs.root.join(".git"),
            "opening or changing a tracked file; extraction reads git blame \
             porcelain per file",
        ));
        return lines;
    }
    let shallow = git(&inputs.root, &["rev-parse", "--is-shallow-repository"])
        .map(|t| t.trim() == "true")
        .unwrap_or(false);
    let now = harness::now_unix();
    let bound = evidence_age_bound_days(&inputs.policy.verification_label);
    let mut records: Vec<super::ai_closure::BlameArchaeology> = Vec::new();
    for file in &subjects {
        if scm::validate_rel_path(file).is_err() {
            lines.push(format!(
                "  {file}: path not blameable (outside repo or invalid) — extraction \
                 incomplete, named not hidden"
            ));
            records.push(super::ai_closure::BlameArchaeology {
                file: file.clone(),
                lines_total: 0,
                lines_with_commit_evidence: 0,
                shallow_clone: shallow,
                shallow_gap_lines: 0,
                author_committer_confusions: 0,
                oldest_evidence_age_days: 0,
                max_evidence_age_days: bound,
                extraction_complete: false,
            });
            continue;
        }
        match git(&inputs.root, &["blame", "--porcelain", "--", file]) {
            Ok(text) => {
                let stats = parse_blame_porcelain(&text, now);
                records.push(super::ai_closure::BlameArchaeology {
                    file: file.clone(),
                    lines_total: stats.total,
                    lines_with_commit_evidence: stats.evidence,
                    shallow_clone: shallow,
                    shallow_gap_lines: if shallow { stats.boundary } else { 0 },
                    author_committer_confusions: stats.confusions,
                    oldest_evidence_age_days: stats.oldest_age_days,
                    max_evidence_age_days: bound,
                    extraction_complete: stats.total > 0,
                });
            }
            Err(e) => {
                lines.push(format!(
                    "  {file}: blame extraction failed ({e}) — untracked or binary; \
                     evidence unknown"
                ));
                records.push(super::ai_closure::BlameArchaeology {
                    file: file.clone(),
                    lines_total: 0,
                    lines_with_commit_evidence: 0,
                    shallow_clone: shallow,
                    shallow_gap_lines: 0,
                    author_committer_confusions: 0,
                    oldest_evidence_age_days: 0,
                    max_evidence_age_days: bound,
                    extraction_complete: false,
                });
            }
        }
    }
    lines.extend(super::ai_closure::blame_archaeology_lines(&records));
    if omitted > 0 {
        lines.push(format!(
            "…and {omitted} changed file(s) beyond the {MAX_BLAME_FILES}-file blame cap"
        ));
    }
    lines.push(format!(
        "clone is {}; evidence-age bound {bound} day(s) from verification preset '{}' \
         (strict tightens it); author/committer divergence counts lines where the two \
         identities differ",
        if shallow { "SHALLOW" } else { "full" },
        inputs.policy.verification_label
    ));
    lines
}

// ---------- UE-594 reviewer dispatch from the review gate ----------

/// Gate record from measured facts: independence only when both
/// models known+differ; blocked only while settings require review
/// and not already applied over undispositioned findings.
#[allow(clippy::too_many_arguments)]
fn gate_record(
    gate: &str, dispatched: u64, author_model: Option<&str>, reviewer_model: Option<&str>,
    findings: u64, undispositioned: u64, applied: bool, independent_required: bool,
    budget_cents: u64, spent_cents: u64,
) -> ReviewGateDispatch {
    ReviewGateDispatch {
        gate: gate.to_string(),
        reviews_dispatched: dispatched,
        independent_model: matches!((author_model, reviewer_model),
            (Some(author), Some(reviewer)) if author != reviewer),
        findings,
        undispositioned,
        merge_blocked_until_disposition: independent_required
            && !(applied && undispositioned > 0),
        budget_cents,
        spent_cents,
    }
}

/// UE-594: gate dispatch per subject (dispatch ledger + votes,
/// roster candidates, trace spend, review/budget policy).
pub fn review_gate_dispatch_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (aggs, reviews_read) = review_aggs(inputs);
    let dispatch_path = reviewer_dispatch_path(&inputs.root);
    let dispatch_read = harness::read_jsonl(&dispatch_path);
    let mut subjects = review_subjects(inputs, &aggs);
    if subjects.is_empty() && !g.changed.is_empty() {
        subjects.push(Subject {
            id: format!("working-tree diff on {}", g.branch.as_deref().unwrap_or("detached HEAD")),
            author: "author unknown (not recorded)".into(),
            applied: false,
        });
    }
    let mut lines = ground_lines("⚖ Reviewer dispatch from the review gate", &g);
    if subjects.is_empty() {
        lines.extend(harness::empty_state("review gates dispatching", &dispatch_path,
            "edit transactions being proposed; the gate records each dispatch through \
             record_reviewer_dispatch and votes land in the reviews ledger"));
        return lines;
    }
    let (mut records, mut unknown_models) = (Vec::new(), 0usize);
    for subject in &subjects {
        let agg = aggs.get(&subject.id);
        let dispatch_rows: Vec<&Value> = dispatch_read.values.iter()
            .filter(|r| s(r, "diff") == subject.id).collect();
        let latest = dispatch_rows.last().copied();
        let reviewers: &[String] = agg.map(|a| a.reviewers.as_slice()).unwrap_or(&[]);
        // Votes prove a review ran even with no dispatch row recorded.
        let dispatched = (dispatch_rows.len() as u64).max(reviewers.len() as u64);
        let author_model = latest.map(|r| s(r, "author_model")).filter(|m| !m.is_empty())
            .or_else(|| model_for_agent(inputs, &subject.author));
        let candidate = reviewer_candidate(inputs, &subject.author, author_model.as_deref());
        let reviewer_model = latest.map(|r| s(r, "reviewer_model")).filter(|m| !m.is_empty())
            .or_else(|| reviewers.first().and_then(|r| model_for_agent(inputs, r)))
            .or_else(|| candidate.and_then(|n| model_for_agent(inputs, &n.id)));
        unknown_models += usize::from(dispatched > 0
            && (author_model.is_none() || reviewer_model.is_none()));
        if dispatched == 0 {
            lines.push(format!("  {}: gate has NOT dispatched a review{}", subject.id,
                match candidate {
                    Some(node) => format!(" — roster candidate {} [{}] on {}", node.id,
                        node.role.title(), reviewer_model.as_deref().unwrap_or("model unknown")),
                    None => " — and no reviewer/adversary node is on the roster".into(),
                }));
        }
        let budget = latest.map(|r| u(r, "dispatch_budget_cents")).filter(|v| *v > 0)
            .or_else(|| inputs.contracts.iter()
                .find(|c| c.agent_id == subject.author && c.budget.max_cost_cents > 0)
                .map(|c| c.budget.max_cost_cents))
            .unwrap_or(inputs.policy.budget_cost_cents);
        let spent = latest.map(|r| u(r, "dispatch_spent_cents")).unwrap_or_else(||
            reviewers.iter().map(|r| trace_cost_for(inputs, r)).sum());
        let findings = agg.map(|a| a.findings_high + a.findings_medium).unwrap_or(0);
        let undispositioned = findings.saturating_sub(agg.map(|a| a.dispositioned).unwrap_or(0));
        if subject.applied && undispositioned > 0 {
            lines.push(format!("  {}: already applied with {undispositioned} undispositioned \
                finding(s) — the gate did not block this merge in fact", subject.id));
        }
        records.push(gate_record(&subject.id, dispatched, author_model.as_deref(),
            reviewer_model.as_deref(), findings, undispositioned, subject.applied,
            inputs.policy.independent_review, budget, spent));
    }
    lines.extend(review_gate_dispatch_lines(&records));
    if unknown_models > 0 {
        lines.push(format!("{unknown_models} dispatched gate(s) have unknown author/reviewer \
            model — independence unknown, fed fail-closed as not independent"));
    }
    lines.push(format!("policy: independent review {} in settings — {}; review budget bound \
        {}c from contract/policy where no dispatch row states one",
        if inputs.policy.independent_review { "required" } else { "not required" },
        if inputs.policy.independent_review {
            "undispositioned findings block merge until dispositioned"
        } else { "the gate is advisory and findings do not block merge" },
        inputs.policy.budget_cost_cents));
    lines.push(ledger_note(&dispatch_path, &dispatch_read,
        "dispatch execution records reviewer/model/budget through record_reviewer_dispatch"));
    lines.push(ledger_note(&reviews_path(&inputs.root), &reviews_read,
        "review execution records votes through append_ledger"));
    lines
}

// ---------- UE-595 provider spend record completeness ----------

/// Measured gaps over spend rows: (records, usage, task, currencies).
fn spend_gaps(rows: &[&Value]) -> (u64, u64, u64, BTreeSet<String>) {
    let (mut with_usage, mut with_task, mut currencies) = (0u64, 0u64, BTreeSet::new());
    for row in rows {
        with_usage += u64::from(["tokens", "usage_tokens", "input_tokens", "output_tokens"]
            .iter().any(|key| u(row, key) > 0)
            || row.get("usage").is_some_and(|v| v.as_object().is_some_and(|o| !o.is_empty())));
        with_task += u64::from(["task", "task_id", "contract", "contract_id"].iter()
            .any(|key| !s(row, key).trim().is_empty()));
        let currency = s(row, "currency");
        if !currency.trim().is_empty() {
            currencies.insert(currency);
        }
    }
    (rows.len() as u64, with_usage, with_task, currencies)
}

fn currency_label(currencies: &BTreeSet<String>, expected: &str) -> String {
    match currencies.len() {
        0 if expected.is_empty() => String::new(),
        0 => "unknown (not recorded)".to_string(),
        1 => currencies.iter().next().cloned().unwrap_or_default(),
        _ => currencies.iter().cloned().collect::<Vec<_>>().join("+"),
    }
}

fn group_record(label: String, rows: &[&Value], expected: &str) -> (SpendCompleteness, u64) {
    let (total, with_usage, with_task, currencies) = spend_gaps(rows);
    let late = rows.iter().copied().filter(|r| b(r, "late") || b(r, "recorded_after_close"))
        .count() as u64;
    (SpendCompleteness { provider: label, records: total, records_with_usage: with_usage,
        records_with_task: with_task, currency: currency_label(&currencies, expected),
        expected_currency: expected.to_string(), late_records: late }, total - late)
}

/// Late spend records per agent: cost after turn end (UE-575: cents).
fn late_spend_event_counts(inputs: &LiveInputs) -> BTreeMap<String, u64> {
    let (mut open, mut ended, mut late) =
        (BTreeSet::new(), BTreeSet::new(), BTreeMap::new());
    for event in &inputs.trace {
        match event.kind {
            TraceEventKind::TurnStarted => {
                open.insert(event.agent_id.as_str());
                ended.remove(event.agent_id.as_str());
            }
            TraceEventKind::TurnEnded => {
                open.remove(event.agent_id.as_str());
                ended.insert(event.agent_id.as_str());
            }
            _ if event.cost_cents > 0 && ended.contains(event.agent_id.as_str())
                && !open.contains(event.agent_id.as_str()) =>
            {
                *late.entry(event.agent_id.clone()).or_default() += 1;
            }
            _ => {}
        }
    }
    late
}

/// UE-595: completeness per source (outcomes, cost artifacts,
/// trace cost); lateness only where timing is recorded.
pub fn spend_completeness_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let outcomes_path = provider_outcomes_path(&inputs.root);
    let outcomes = harness::read_jsonl(&outcomes_path);
    let cost_path = cost_ledger_path(&inputs.root);
    let cost_read = harness::read_jsonl(&cost_path);
    let feed_path = spend_feed_path(&inputs.root);
    let feed_read = harness::read_jsonl(&feed_path);
    let mut currency_counts: BTreeMap<String, u64> = BTreeMap::new();
    for row in &outcomes.values {
        let currency = s(row, "currency");
        if !currency.trim().is_empty() {
            *currency_counts.entry(currency).or_default() += 1;
        }
    }
    let expected = currency_counts.iter().max_by_key(|(_, count)| **count)
        .map(|(currency, _)| currency.clone()).unwrap_or_default();
    let (mut records, mut spend_by_group, mut late_unknown) = (Vec::new(), Vec::new(), 0u64);
    let mut groups: Vec<(String, Vec<&Value>, u64)> = Vec::new();
    let mut by_provider: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for row in &outcomes.values {
        let provider = s(row, "provider");
        by_provider.entry(if provider.trim().is_empty() {
            "(provider not recorded)".into()
        } else { provider }).or_default().push(row);
    }
    for (provider, rows) in by_provider {
        let spend = rows.iter().map(|r| r.get("cost_cents").and_then(Value::as_f64)
            .map(|c| c.max(0.0) as u64).unwrap_or(0)).sum();
        groups.push((format!("provider-outcomes:{provider}"), rows, spend));
    }
    let mut by_agent: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for row in cost_read.values.iter().filter(|r| s(r, "kind") == "artifact") {
        let agent = s(row, "agent");
        by_agent.entry(if agent.trim().is_empty() {
            "(agent not recorded)".into()
        } else { agent }).or_default().push(row);
    }
    for (agent, rows) in by_agent {
        let spend = rows.iter().map(|r| u(r, "spend_cents")).sum();
        groups.push((format!("cost-ledger:{agent}"), rows, spend));
    }
    for (label, rows, spend) in &groups {
        let (record, unknown) = group_record(label.clone(), rows, &expected);
        late_unknown += unknown;
        spend_by_group.push((label.clone(), *spend));
        records.push(record);
    }
    // Trace cost per agent: usage = tokens on event, task = contract.
    let late_counts = late_spend_event_counts(inputs);
    #[derive(Default)]
    struct TraceAgg { records: u64, with_usage: u64, spend: u64 }
    let mut trace_aggs: BTreeMap<String, TraceAgg> = BTreeMap::new();
    for event in inputs.trace.iter().filter(|e| e.cost_cents > 0) {
        let agg = trace_aggs.entry(event.agent_id.clone()).or_default();
        agg.records += 1;
        agg.spend += event.cost_cents;
        agg.with_usage += u64::from(event.tokens > 0);
    }
    for (agent, agg) in &trace_aggs {
        let attributed = inputs.contracts.iter().any(|c| &c.agent_id == agent);
        spend_by_group.push((format!("trace:{agent}"), agg.spend));
        records.push(SpendCompleteness { provider: format!("trace:{agent}"),
            records: agg.records, records_with_usage: agg.with_usage,
            records_with_task: if attributed { agg.records } else { 0 },
            currency: currency_label(&BTreeSet::new(), &expected),
            expected_currency: expected.clone(),
            late_records: late_counts.get(agent).copied().unwrap_or(0) });
    }
    let trace_events: u64 = trace_aggs.values().map(|a| a.records).sum();
    let mut lines = vec![harness::panel_header("🧮 Provider spend record completeness",
        &[("record groups", records.len()), ("outcome records", outcomes.values.len()),
          ("trace cost events", trace_events as usize)])];
    if records.is_empty() {
        lines.extend(harness::empty_state("provider spend records", &outcomes_path,
            "finished turns recording provider outcomes, record_accepted_artifact at \
             acceptance, or agent turns recording trace cost"));
        lines.push(format!("configured providers: {}; no spend record is invented for them",
            inputs.providers.iter()
                .map(|p| format!("{} ({}/{})", p.name, p.provider, p.model))
                .collect::<Vec<_>>().join(", ")));
        return lines;
    }
    lines.extend(spend_completeness_lines(&records));
    if expected.is_empty() {
        lines.push("currency unknown on every audited record — no currency field recorded \
            anywhere; totals are unitless cents, not a proven single currency".into());
    } else {
        lines.push(format!("expected currency {expected} (modal recorded currency); groups \
            showing 'unknown (not recorded)' are missing currency, not mismatched — the gap \
            is real either way"));
    }
    if late_unknown > 0 {
        lines.push(format!("lateness unknown for {late_unknown} ledger record(s) — no close \
            timestamp or late flag recorded; counted late only where timing is recorded \
            (trace turn boundaries, explicit flags)"));
    }
    if inputs.trace_dropped > 0 {
        lines.push(format!("⚠ {} trace event(s) dropped from the ring buffer — spend records \
            before the retained window are missing, count unknown", inputs.trace_dropped));
    }
    if inputs.policy.budget_cost_cents > 0 {
        for (group, spend) in &spend_by_group {
            if *spend > inputs.policy.budget_cost_cents {
                lines.push(format!("⚠ {group} recorded spend {spend}c exceeds the settings \
                    cost budget {}c", inputs.policy.budget_cost_cents));
            }
        }
    }
    lines.push(format!("spend-feed snapshots in {} are derived from these sources and are \
        not audited as records ({} snapshot record(s) present)",
        feed_path.display(), feed_read.values.len()));
    lines.push(ledger_note(&outcomes_path, &outcomes,
        "finished turns record provider outcomes through append_ledger"));
    lines.push(ledger_note(&cost_path, &cost_read,
        "record_accepted_artifact records artifact cost facts here"));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_record_independence_and_blocking() {
        let ok = gate_record("g", 1, Some("a"), Some("b"), 2, 1, false, true, 100, 50);
        assert!(ok.independent_model && ok.merge_blocked_until_disposition);
        // Same model, unknown model: never independent.
        assert!(!gate_record("g", 1, Some("a"), Some("a"), 0, 0, false, true, 1, 0)
            .independent_model);
        assert!(!gate_record("g", 1, None, Some("b"), 0, 0, false, true, 1, 0)
            .independent_model);
        // Applied over undispositioned findings: gate did not block.
        assert!(!gate_record("g", 1, Some("a"), Some("b"), 2, 1, true, true, 1, 0)
            .merge_blocked_until_disposition);
        // Settings not requiring review: advisory, not blocking.
        assert!(!gate_record("g", 1, Some("a"), Some("b"), 2, 1, false, false, 1, 0)
            .merge_blocked_until_disposition);
    }

    #[test]
    fn spend_gaps_measured_from_fields() {
        let rows = [
            serde_json::json!({"provider":"p","cost_cents":5,"tokens":10,"task":"t","currency":"USD"}),
            serde_json::json!({"provider":"p","cost_cents":5}),
            serde_json::json!({"provider":"p","cost_cents":5,"usage":{"in":1},"contract":"c","currency":"EUR"}),
        ];
        let refs: Vec<&Value> = rows.iter().collect();
        let (total, usage, task, currencies) = spend_gaps(&refs);
        assert_eq!((total, usage, task), (3, 2, 2));
        assert_eq!(currencies.len(), 2);
        assert_eq!(currency_label(&BTreeSet::new(), "USD"), "unknown (not recorded)");
        assert_eq!(currency_label(&BTreeSet::new(), ""), "");
    }

    #[test]
    fn dispositioned_blocker_cleared_by_later_approve() {
        // blocker, then approve: dispositioned.
        assert_eq!(dispositioned_findings(&[(true, false, 0), (false, true, 0)], 1), 1);
        // blocker never approved: still open.
        assert_eq!(dispositioned_findings(&[(true, false, 0)], 1), 0);
        // explicit counts win and cap at total.
        assert_eq!(dispositioned_findings(&[(false, true, 5)], 2), 2);
    }

    #[test]
    fn spend_after_turn_end_counts() {
        let events = vec![
            ("coder".into(), TraceEventKind::TurnStarted, 0),
            ("coder".into(), TraceEventKind::ToolCall, 10),
            ("coder".into(), TraceEventKind::TurnEnded, 0),
            ("coder".into(), TraceEventKind::ToolCall, 7),
            ("coder".into(), TraceEventKind::TurnStarted, 0),
            ("coder".into(), TraceEventKind::ToolCall, 3),
        ];
        let after = spend_after_completion(&events);
        assert_eq!(after.get("coder"), Some(&7));
    }

    #[test]
    fn blame_porcelain_parses_evidence_and_confusion() {
        let hash = "a".repeat(40);
        let zero = "0".repeat(40);
        let text = format!(
            "{hash} 1 1 1\nauthor Ann\nauthor-mail <ann@x>\nauthor-time 1000000000\n\
             committer Bob\ncommitter-mail <bob@x>\ncommitter-time 1000000000\n\
             summary first\nfilename f.rs\n\tline one\n\
             {hash} 2 2 1\nfilename f.rs\n\tline two\n\
             {zero} 3 3 1\nauthor Not Committed Yet\nauthor-mail <not@x>\n\
             author-time 1700000000\ncommitter Not Committed Yet\n\
             committer-mail <not@x>\nsummary uncommitted\nfilename f.rs\n\tline three\n"
        );
        let stats = parse_blame_porcelain(&text, 1_700_000_000);
        assert_eq!(stats.total, 3);
        assert_eq!(stats.evidence, 2);
        // Cached metadata: both committed lines see Ann vs Bob.
        assert_eq!(stats.confusions, 2);
        assert!(stats.oldest_age_days > 8_000);
        assert_eq!(stats.first.map(|f| f.author), Some("Ann".into()));
    }

    #[test]
    fn defined_symbols_and_identifier_counts() {
        let text = "pub fn alpha() {}\nfn beta() { alpha(); alpha2(); }\nstruct Gamma;\n";
        let symbols = defined_symbols(text);
        assert_eq!(
            symbols,
            vec![
                ("alpha".to_string(), 1),
                ("beta".to_string(), 2),
                ("Gamma".to_string(), 3)
            ]
        );
        // alpha2 is not alpha.
        assert_eq!(count_identifier(text, "alpha"), 2);
    }

    #[test]
    fn canonical_map_hash_is_order_independent() {
        let mut a = BTreeMap::new();
        a.insert("x.rs".to_string(), "aa".to_string());
        a.insert("y.rs".to_string(), "bb".to_string());
        let mut b = BTreeMap::new();
        b.insert("y.rs".to_string(), "bb".to_string());
        b.insert("x.rs".to_string(), "aa".to_string());
        assert_eq!(canonical_map_hash(&a), canonical_map_hash(&b));
        b.insert("y.rs".to_string(), "cc".to_string());
        assert_ne!(canonical_map_hash(&a), canonical_map_hash(&b));
    }

    #[test]
    fn perf_targets_from_diff() {
        let diff = "+++ b/src/x.rs\n@@ -1,3 +1,6 @@\n+for a in xs {\n+    for b in ys {\n\
                    +        let s = format!(\"{a}{b}\");\n+    }\n+}\n";
        let targets = predicted_hot_targets(diff);
        assert!(targets.iter().any(|t| t.contains("nested-loop")), "{targets:?}");
        assert!(targets.iter().any(|t| t.contains("alloc-in-loop")), "{targets:?}");
    }

    #[test]
    fn evidence_age_bound_follows_preset() {
        assert!(evidence_age_bound_days("strict") < evidence_age_bound_days("standard"));
        assert!(evidence_age_bound_days("standard") < evidence_age_bound_days("light"));
    }
}
