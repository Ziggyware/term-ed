//! UE round 39, packet P2: live-input adapters for the assurance
//! spines (UE-478, UE-518, UE-519, UE-520, UE-381, UE-528, UE-534,
//! UE-535). Their engines in ai_assurance / ai_stewardship /
//! research::patchproof / ai_custody were fed `&[]`, a hardcoded
//! cap/budget, or a static diagnostics seed — honest zero state, but
//! zero state forever. This module feeds them from real state
//! instead, reusing round 35's [`LiveInputs`] and the shared harness:
//!
//! - the git working tree (`scm` status + `git diff HEAD` added
//!   lines, untracked files read capped, recent `git log`);
//! - live LSP diagnostics, last test-run counts, the agent-memory
//!   store, delegation contracts, edit transactions, and AI policy
//!   settings (verification portfolio toggles now skip gate steps
//!   with a stated reason instead of pretending they ran);
//! - the real settings files (legacy/unknown keys extracted from
//!   disk, corrupt files named and left untouched);
//! - persisted ledgers under `<workspace>/.termed/` via the harness:
//!   round 35's `orchestration-heal.jsonl`,
//!   `orchestration-warnings.jsonl` + warning-budget ratchet,
//!   `orchestration-memory-decisions.jsonl`, round 38's
//!   `proof-authority-receipts.jsonl` / `proof-security-findings.jsonl`,
//!   the MCP decision log, plus new stores with writer helpers
//!   execution paths record through:
//!   `assurance-gate-steps.jsonl`, `assurance-authority-receipts.jsonl`
//!   (full custody receipts; the writer computes the canonical hash
//!   so the chain the engine verifies is the chain that was minted),
//!   `assurance-dead-code.jsonl` (wire/keep rulings),
//!   `assurance-checkpoints.jsonl` (human/agent intent checkpoints).
//!
//! Honesty rules match ai_live_r38_*: absent stores are honest empty
//! states naming the path and what populates it; malformed lines are
//! counted, never dropped silently; unknown quantities (a heal
//! attempt whose sandbox state was never recorded, a receipt actor
//! the mint ledger does not carry, a checkpoint base revision no
//! record names) are named unknown and fed to engines as unproven,
//! never dressed up as measured. Opening a panel never manufactures
//! consent, approval, or records — writers below are for execution
//! paths, panels only read. Nothing here auto-applies an edit,
//! resolves a memory conflict, or deletes a setting; panels decide,
//! Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::ContractState;
use super::ai_custody::{
    AuthorityReceipt, IntentCheckpoint, MemoryConflict, authority_receipt_lines,
    checkpoint_replay_lines, memory_conflict_resolution_lines,
};
use super::ai_governance::parse_build_warnings;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::{
    HEAL_MAX_ITERS, LiveInputs, heal_path, memory_decisions_path, warning_budget_path,
    warnings_path,
};
use super::ai_stewardship::{
    DeadCodeItem, SelfHealingAttempt, SettingsMigrationEntry, dead_code_wiring_lines,
    self_healing_governor_lines, settings_migration_lines,
};
use super::edit_transactions::TxState;
use super::research::{GateRun, GateStepState, PatchProof, VerificationKind};
use super::scm;

/// Records fed to an engine per panel; older records are counted and
/// named, never silently dropped.
pub const MAX_RECORDS: usize = 40;
/// Changed lines scanned by the security adversary planner; the rest
/// are counted and named.
pub const MAX_SCAN_LINES: usize = 400;

// ---------- persisted ledgers (.termed/) ----------

pub fn gate_steps_path(root: &Path) -> PathBuf {
    harness::store_path(root, "assurance-gate-steps.jsonl")
}
pub fn authority_receipts_full_path(root: &Path) -> PathBuf {
    harness::store_path(root, "assurance-authority-receipts.jsonl")
}
pub fn dead_code_rulings_path(root: &Path) -> PathBuf {
    harness::store_path(root, "assurance-dead-code.jsonl")
}
pub fn checkpoints_path(root: &Path) -> PathBuf {
    harness::store_path(root, "assurance-checkpoints.jsonl")
}

/// Writer a verification executor records one finished gate step
/// through (UE-381). `kind` is the `VerificationKind` debug name.
pub fn record_gate_step(
    root: &Path,
    kind: VerificationKind,
    passed: bool,
    duration_ms: u64,
    detail: &str,
) -> Result<(), String> {
    harness::append_jsonl(
        &gate_steps_path(root),
        &serde_json::json!({
            "kind": format!("{kind:?}"), "passed": passed,
            "duration_ms": duration_ms, "detail": detail,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Canonical UE-528 receipt hash, identical to the custody engine's
/// recomputation: fnv1a of `prev|seq|decision|tool|actor|approval|day`.
pub fn authority_receipt_hash(r: &AuthorityReceipt) -> String {
    harness::fnv1a_hex(&format!(
        "{}|{}|{}|{}|{}|{}|{}",
        r.prev_hash.trim(),
        r.seq,
        r.decision.trim().to_ascii_lowercase(),
        r.tool,
        r.actor,
        r.approval_id,
        r.day
    ))
}

/// Writer the authority gate mints a full custody receipt through
/// (UE-528) at decision time. The hash is computed here, from the
/// receipt's own contents, so a later edit breaks the chain
/// detectably. Returns the minted hash (the next receipt's prev).
pub fn record_authority_receipt_full(root: &Path, r: &AuthorityReceipt) -> Result<String, String> {
    let hash = authority_receipt_hash(r);
    harness::append_jsonl(
        &authority_receipts_full_path(root),
        &serde_json::json!({
            "seq": r.seq, "receipt_id": r.receipt_id,
            "prev_hash": r.prev_hash, "hash": hash,
            "decision": r.decision, "tool": r.tool,
            "authority": r.authority, "actor": r.actor,
            "delegated_from": r.delegated_from,
            "approval_id": r.approval_id,
            "approval_scope": r.approval_scope,
            "approval_expires_day": r.approval_expires_day,
            "day": r.day, "recorded_unix": harness::now_unix(),
        }),
    )?;
    Ok(hash)
}

/// Writer a dead-code ruling is recorded through (UE-519): a planned
/// use wires the item, a keep reason keeps it, neither deletes it.
pub fn record_dead_code_ruling(
    root: &Path,
    item: &str,
    path: &str,
    planned_use: &str,
    keep_reason: &str,
    public_api: bool,
) -> Result<(), String> {
    harness::append_jsonl(
        &dead_code_rulings_path(root),
        &serde_json::json!({
            "item": item, "path": path, "planned_use": planned_use,
            "keep_reason": keep_reason, "public_api": public_api,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer a human edit or agent plan checkpoints through (UE-535),
/// with the revision it was based on. Approval is the caller's real
/// approval state; this writer never invents it.
pub fn record_checkpoint(root: &Path, c: &IntentCheckpoint) -> Result<(), String> {
    harness::append_jsonl(
        &checkpoints_path(root),
        &serde_json::json!({
            "seq": c.seq, "actor": c.actor, "intent": c.intent,
            "files": c.files, "base_rev": c.base_rev,
            "resulting_rev": c.resulting_rev, "approved": c.approved,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer a self-healing iteration is recorded through (UE-518);
/// `sandbox` is the real execution location, never assumed.
pub fn record_heal_attempt(root: &Path, a: &SelfHealingAttempt) -> Result<(), String> {
    harness::append_jsonl(
        &heal_path(root),
        &serde_json::json!({
            "iteration": a.iteration,
            "diagnosis": a.failure_signature,
            "failure_signature": a.failure_signature,
            "sandbox": a.sandbox, "green": a.green,
            "diff_presented": a.diff_presented,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

// ---------- shared helpers ----------

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn u(row: &Value, key: &str) -> u64 {
    row.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn has(row: &Value, key: &str) -> bool {
    row.get(key).is_some_and(|v| !v.is_null())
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

/// Changed paths + added diff lines from the real working tree.
/// Untracked files count as fully added (read capped, named).
struct ChangedTree {
    paths: Vec<String>,
    added: Vec<(String, usize, String)>,
    untracked: usize,
    error: Option<String>,
}

fn changed_tree(root: &Path) -> ChangedTree {
    let mut out = ChangedTree {
        paths: Vec::new(),
        added: Vec::new(),
        untracked: 0,
        error: None,
    };
    match scm::status(root) {
        Ok(status) => {
            for entry in &status.entries {
                out.paths.push(entry.path.clone());
                if entry.untracked() {
                    out.untracked += 1;
                    if let Ok(text) = std::fs::read_to_string(root.join(&entry.path)) {
                        for (i, line) in text.lines().enumerate() {
                            out.added
                                .push((entry.path.clone(), i + 1, line.to_string()));
                        }
                    }
                }
            }
        }
        Err(e) => out.error = Some(e),
    }
    if let Ok(diff) = scm::diff_text(root) {
        out.added.extend(parse_added_lines(&diff));
    }
    // Dedupe identical (file, line, text) from overlapping feeds.
    let mut seen: BTreeSet<(String, usize, String)> = BTreeSet::new();
    out.added.retain(|row| seen.insert(row.clone()));
    out.paths.sort();
    out.paths.dedup();
    out
}

/// Added lines of a unified diff with new-file line numbers. Pure.
pub fn parse_added_lines(diff: &str) -> Vec<(String, usize, String)> {
    let mut out = Vec::new();
    let mut file = String::new();
    let mut new_line = 0usize;
    for raw in diff.lines() {
        if let Some(rest) = raw.strip_prefix("+++ b/") {
            file = rest.trim().to_string();
        } else if raw.starts_with("@@") {
            if let Some(plus) = raw.split('+').nth(1) {
                let digits: String = plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                new_line = digits.parse().unwrap_or(0);
            }
        } else if file.is_empty() || new_line == 0 {
            continue;
        } else if let Some(rest) = raw.strip_prefix('+') {
            if !raw.starts_with("+++") {
                out.push((file.clone(), new_line, rest.to_string()));
                new_line += 1;
            }
        } else if raw.starts_with('-') {
            // Removed line: no new-file position.
        } else if raw.starts_with(' ') {
            new_line += 1;
        }
    }
    out
}

// ---------- UE-478: security adversary planner ----------

/// UE-478: attack surface from the real changed lines (`git diff
/// HEAD` added lines + untracked files), exploit-test plan and
/// fix-verification gates from the assurance engine, cross-checked
/// against recorded security findings and the verify-security
/// policy toggle. A clean tree is an honest empty scan, named as
/// such — never a fabricated finding.
pub fn security_adversary_plan_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = changed_tree(&inputs.root);
    let total_added = tree.added.len();
    let scanned: Vec<(String, usize, String)> =
        tree.added.iter().take(MAX_SCAN_LINES).cloned().collect();
    let findings_path = super::ai_live_r38_proof::security_findings_path(&inputs.root);
    let findings = harness::read_jsonl(&findings_path);

    let mut lines = vec![harness::panel_header(
        "🥷 Security adversary planner (UE-478)",
        &[
            ("changed files", tree.paths.len()),
            ("added lines scanned", scanned.len()),
            ("diagnostics", inputs.diagnostics.len()),
            ("recorded findings", findings.values.len()),
        ],
    )];
    if let Some(err) = &tree.error {
        lines.push(format!(
            "git status unavailable ({err}) — attack surface unknown, not empty"
        ));
    }
    if tree.paths.is_empty() && tree.error.is_none() {
        lines.push(
            "working tree clean — no changed lines to red-team; the planner \
             scans the next change's added lines, not the whole repo"
                .into(),
        );
    }
    lines.extend(super::ai_assurance::security_adversary_lines(
        &tree.paths,
        &scanned,
    ));
    if total_added > scanned.len() {
        lines.push(format!(
            "{} added line(s) beyond the {MAX_SCAN_LINES}-line scan cap were \
             counted, not scanned — narrow the change or raise the cap",
            total_added - scanned.len()
        ));
    }
    if tree.untracked > 0 {
        lines.push(format!(
            "{} untracked file(s) counted as fully added (no diff exists for them)",
            tree.untracked
        ));
    }
    lines.push(format!(
        "verify-security policy {} — {}",
        if inputs.policy.verify_security {
            "on"
        } else {
            "off"
        },
        if inputs.policy.verify_security {
            "findings above gate acceptance until their exploit test fails after the fix"
        } else {
            "findings are advisory only until the verification portfolio enables security"
        }
    ));
    lines.push(ledger_note(
        &findings_path,
        &findings,
        "the security-adversary loop records findings via record_security_finding",
    ));
    lines
}

// ---------- UE-518: self-healing build loop governor ----------

/// UE-518: recorded heal iterations from the round-35 heal ledger,
/// governed live. Attempts whose sandbox state was never recorded
/// are fed as not-sandboxed (unproven) and named — the governor
/// flags them rather than assuming isolation. Live diagnostics are
/// context, never a manufactured attempt.
pub fn self_healing_governor_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = heal_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut attempts: Vec<SelfHealingAttempt> = Vec::new();
    let mut sandbox_unknown = 0usize;
    for (i, row) in read.values.iter().enumerate() {
        let signature = {
            let sig = s(row, "failure_signature");
            if sig.is_empty() {
                s(row, "diagnosis")
            } else {
                sig
            }
        };
        if signature.is_empty() && !has(row, "green") {
            continue;
        }
        if !has(row, "sandbox") {
            sandbox_unknown += 1;
        }
        attempts.push(SelfHealingAttempt {
            iteration: {
                let recorded = u(row, "iteration");
                if recorded > 0 { recorded } else { i as u64 + 1 }
            },
            failure_signature: signature,
            sandbox: b(row, "sandbox"),
            green: b(row, "green"),
            diff_presented: b(row, "diff_presented"),
        });
    }
    // Dedupe exact re-records of the same iteration.
    let mut seen: BTreeSet<(u64, String, bool)> = BTreeSet::new();
    attempts.retain(|a| seen.insert((a.iteration, a.failure_signature.clone(), a.green)));
    let cap_from_ledger = read
        .values
        .iter()
        .map(|r| u(r, "max_iters"))
        .filter(|n| *n > 0)
        .last();
    let cap = cap_from_ledger.unwrap_or(HEAL_MAX_ITERS as u64);

    let mut lines = vec![harness::panel_header(
        "🩹 Self-healing build loop governor (UE-518)",
        &[
            ("recorded attempts", attempts.len()),
            ("diagnostics now", inputs.diagnostics.len()),
        ],
    )];
    if attempts.is_empty() {
        lines.extend(harness::empty_state(
            "recorded healing attempts",
            &path,
            "heal execution records iterations via record_heal_attempt \
             (diagnosis/sandbox/green/diff_presented)",
        ));
    } else {
        let shown = &attempts[attempts.len().saturating_sub(MAX_RECORDS)..];
        lines.extend(self_healing_governor_lines(shown, cap));
        if attempts.len() > shown.len() {
            lines.push(format!(
                "{} older attempt(s) counted in the header, not shown (cap {MAX_RECORDS})",
                attempts.len() - shown.len()
            ));
        }
    }
    if sandbox_unknown > 0 {
        lines.push(format!(
            "{sandbox_unknown} attempt(s) never recorded sandbox state — fed as \
             NOT SANDBOXED (unknown, treated as unproven), not assumed isolated"
        ));
    }
    lines.push(format!(
        "iteration cap {cap} ({}); live diagnostics {} — context for the next \
         attempt, not an attempt themselves",
        if cap_from_ledger.is_some() {
            "from heal ledger"
        } else {
            "named policy constant HEAL_MAX_ITERS"
        },
        inputs.diagnostics.len()
    ));
    lines.push(ledger_note(
        &path,
        &read,
        "heal execution records iterations via record_heal_attempt",
    ));
    lines
}

// ---------- UE-519: dead-code wiring audit (AI paths) ----------

/// Item name from a compiler dead-code message (backticked name),
/// else the message itself. Pure.
pub fn dead_code_item_name(message: &str) -> String {
    if let Some(start) = message.find('`') {
        if let Some(end) = message[start + 1..].find('`') {
            return message[start + 1..start + 1 + end].to_string();
        }
    }
    message.trim().to_string()
}

/// UE-519: dead-code items measured from real build warnings
/// (recent task output + the warnings ledger), classified by
/// recorded wire/keep rulings, priced against the persisted
/// warning-budget ratchet. No warnings seen = honest empty state
/// naming both feeds; the budget is read, never established or
/// moved by opening this panel.
pub fn dead_code_wiring_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let warn_path = warnings_path(&inputs.root);
    let warn_read = harness::read_jsonl(&warn_path);
    let rulings_path = dead_code_rulings_path(&inputs.root);
    let rulings_read = harness::read_jsonl(&rulings_path);

    // (item, path) -> warning count, from both warning feeds.
    let mut counts: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut total_warnings = 0usize;
    for warning in parse_build_warnings(&inputs.task_output.join("\n")) {
        total_warnings += 1;
        let dead = warning.code == "dead_code"
            || warning.message.contains("never used")
            || warning.message.contains("never read");
        if dead {
            let path = if warning.file.is_empty() {
                "build output".to_string()
            } else if warning.line > 0 {
                format!("{}:{}", warning.file, warning.line)
            } else {
                warning.file.clone()
            };
            *counts
                .entry((dead_code_item_name(&warning.message), path))
                .or_default() += 1;
        }
    }
    for row in &warn_read.values {
        let message = s(row, "message");
        if message.is_empty() {
            continue;
        }
        total_warnings += 1;
        if message.contains("never used")
            || message.contains("never read")
            || s(row, "code") == "dead_code"
        {
            let path = {
                let p = s(row, "path");
                if p.is_empty() {
                    "warnings ledger".to_string()
                } else {
                    p
                }
            };
            *counts
                .entry((dead_code_item_name(&message), path))
                .or_default() += 1;
        }
    }
    // Latest ruling per (item, path) wins; rulings for items no
    // warning names are counted, not fed as phantom dead code.
    let mut rulings: BTreeMap<(String, String), (String, String, bool)> = BTreeMap::new();
    for row in &rulings_read.values {
        let item = s(row, "item");
        if item.is_empty() {
            continue;
        }
        rulings.insert(
            (item, s(row, "path")),
            (
                s(row, "planned_use"),
                s(row, "keep_reason"),
                b(row, "public_api"),
            ),
        );
    }
    let mut items: Vec<DeadCodeItem> = counts
        .iter()
        .map(|((item, path), warnings)| {
            let ruling = rulings
                .get(&(item.clone(), path.clone()))
                .or_else(|| rulings.get(&(item.clone(), String::new())));
            DeadCodeItem {
                item: item.clone(),
                path: path.clone(),
                warnings: *warnings,
                // The compiler said never used; a reference the
                // compiler missed is unknown here, not asserted.
                referenced: false,
                public_api: ruling.is_some_and(|r| r.2),
                planned_use: ruling.map(|r| r.0.clone()).unwrap_or_default(),
                keep_reason: ruling.map(|r| r.1.clone()).unwrap_or_default(),
            }
        })
        .collect();
    items.sort_by(|a, b| b.warnings.cmp(&a.warnings).then(a.item.cmp(&b.item)));
    let dead_total: u64 = items.iter().map(|i| i.warnings).sum();

    let budget_path = warning_budget_path(&inputs.root);
    let budget = std::fs::read_to_string(&budget_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| v.get("budget").and_then(Value::as_u64));

    let mut lines = vec![harness::panel_header(
        "🪦 Dead-code wiring audit (UE-519)",
        &[
            ("dead items", items.len()),
            ("dead warnings", dead_total as usize),
            ("warnings seen", total_warnings),
            ("rulings recorded", rulings.len()),
        ],
    )];
    if items.is_empty() {
        lines.push(
            "no dead-code warnings in recent task output or the warnings \
             ledger — run a build; its dead_code warnings feed this audit"
                .into(),
        );
    } else {
        let shown = &items[..items.len().min(MAX_RECORDS)];
        lines.extend(dead_code_wiring_lines(shown, budget.unwrap_or(dead_total)));
        if items.len() > shown.len() {
            lines.push(format!(
                "{} more dead item(s) counted in the header, not shown (cap {MAX_RECORDS})",
                items.len() - shown.len()
            ));
        }
    }
    lines.push(match budget {
        Some(budget) => format!(
            "warning budget {budget} read from {} (ratchet owned by the \
             warning-budget governor; this panel never moves it)",
            budget_path.display()
        ),
        None => format!(
            "warning budget unknown — {} absent or unreadable; dead warnings \
             judged against their own count, budget not invented",
            budget_path.display()
        ),
    });
    lines.push(ledger_note(
        &warn_path,
        &warn_read,
        "build runs record warnings (path/message) through append_ledger",
    ));
    lines.push(ledger_note(
        &rulings_path,
        &rulings_read,
        "wire/keep rulings are recorded via record_dead_code_ruling",
    ));
    lines
}

// ---------- UE-520: settings migration validator ----------

/// Legacy key -> current target, the same rename map the UE-440
/// migration compiler applies. A legacy key absent here is unknown
/// and preserved, never dropped.
const LEGACY_RENAMES: &[(&str, &str)] = &[
    ("autonomy_level", "agent.ai.autonomy preset"),
    ("verify_mode", "agent.ai.verification preset"),
    ("token_budget", "agent.ai.budget ceiling"),
    ("mcp_enabled", "agent.ai.mcp enablement"),
    ("a2a_peers", "agent.ai.a2a peer list"),
    ("trajectory_guard", "agent.ai.trajectory preset"),
];
/// Top-level keys the current Preferences schema owns (same set
/// UE-440 audits against); anything else at top level is
/// legacy/unknown and must be named.
const KNOWN_TOP: &[&str] = &[
    "version",
    "search",
    "editor",
    "agent",
    "sub_agents",
    "disabled_skills",
    "autofix",
    "avant",
    "ludicrous",
    "intellisense",
    "agui_port",
];

fn flatten_keys(value: &Value, prefix: &str, out: &mut Vec<(String, bool)>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_keys(child, &path, out);
            }
        }
        other => out.push((prefix.to_string(), !other.is_null())),
    }
}

/// UE-520: migration validated against the real settings files —
/// legacy renames named with their targets, unknown keys preserved,
/// the same legacy key in two files colliding loudly. Corrupt or
/// absent files are named and left untouched; nothing is rewritten.
pub fn settings_migration_validator_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let mut entries: Vec<SettingsMigrationEntry> = Vec::new();
    let mut lines = Vec::new();
    let mut known_count = 0usize;
    let mut files_read = 0usize;
    for path in &inputs.settings_files {
        let Ok(text) = std::fs::read_to_string(path) else {
            lines.push(format!("settings file {} absent", path.display()));
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            lines.push(format!(
                "settings file {} is not valid JSON — left untouched, \
                 migration not judged against it",
                path.display()
            ));
            continue;
        };
        files_read += 1;
        let mut flat = Vec::new();
        flatten_keys(&value, "", &mut flat);
        let mut file_entries = 0usize;
        for (key, value_present) in &flat {
            let top = key.split('.').next().unwrap_or(key);
            let leaf = key.rsplit('.').next().unwrap_or(key);
            if let Some((_, target)) = LEGACY_RENAMES.iter().find(|(old, _)| *old == leaf) {
                entries.push(SettingsMigrationEntry {
                    old_key: leaf.to_string(),
                    new_key: target.to_string(),
                    known: true,
                    value_present: *value_present,
                });
                file_entries += 1;
            } else if !KNOWN_TOP.contains(&top) {
                entries.push(SettingsMigrationEntry {
                    old_key: key.clone(),
                    new_key: String::new(),
                    known: false,
                    value_present: *value_present,
                });
                file_entries += 1;
            } else {
                known_count += 1;
            }
        }
        lines.push(format!(
            "settings file {}: {} key(s), {} legacy/unknown",
            path.display(),
            flat.len(),
            file_entries
        ));
    }
    let mut out = vec![harness::panel_header(
        "🧳 Settings migration validator (UE-520)",
        &[
            ("files read", files_read),
            ("legacy/unknown keys", entries.len()),
            ("current-schema keys", known_count),
        ],
    )];
    out.extend(lines);
    if entries.is_empty() {
        out.push(
            "no legacy or unknown keys in the settings files read — \
             migration is already lossless; unknown keys would be \
             preserved and named here, never dropped"
                .into(),
        );
    } else {
        out.extend(settings_migration_lines(&entries));
    }
    out.push(
        "validation only — no settings file is rewritten by opening this \
         panel; renames apply through the settings migration path"
            .into(),
    );
    out
}

// ---------- UE-381: verification-gate execution state machine ----------

fn kind_from_name(name: &str) -> Option<VerificationKind> {
    VerificationKind::all_by_weight()
        .into_iter()
        .find(|k| format!("{k:?}") == name)
}

/// Evidence available right now for one gate step, from live state
/// or recorded executions. `None` = no evidence; the step stays
/// pending, never faked.
enum StepEvidence {
    Recorded {
        passed: bool,
        duration_ms: u64,
        detail: String,
    },
    SkippedByPolicy(String),
}

fn step_evidence(
    kind: VerificationKind,
    inputs: &LiveInputs,
    recorded: &BTreeMap<String, (bool, u64, String)>,
) -> Option<StepEvidence> {
    if let Some((passed, duration_ms, detail)) = recorded.get(&format!("{kind:?}")) {
        return Some(StepEvidence::Recorded {
            passed: *passed,
            duration_ms: *duration_ms,
            detail: detail.clone(),
        });
    }
    let policy = &inputs.policy;
    let enabled = match kind {
        VerificationKind::StaticAnalysis => policy.verify_static,
        VerificationKind::SecurityScan => policy.verify_security,
        VerificationKind::RegressionTests => policy.verify_regression,
        VerificationKind::PropertyTests => policy.verify_property,
        VerificationKind::MutationTesting => policy.verify_mutation,
        VerificationKind::HiddenTests => policy.verify_hidden,
        VerificationKind::IndependentReview => policy.independent_review,
        VerificationKind::SelfReview => true,
    };
    if !enabled {
        return Some(StepEvidence::SkippedByPolicy(format!(
            "disabled by verification portfolio '{}' — skipped, not passed",
            policy.verification_label
        )));
    }
    match kind {
        VerificationKind::StaticAnalysis => Some(StepEvidence::Recorded {
            passed: inputs.diagnostics.is_empty(),
            // Duration of a live diagnostic read is not measured;
            // 0 with the detail saying so, never a fake timing.
            duration_ms: 0,
            detail: format!(
                "{} live diagnostic(s) on open files (duration unknown, recorded 0)",
                inputs.diagnostics.len()
            ),
        }),
        VerificationKind::RegressionTests if inputs.tests_passed + inputs.tests_failed > 0 => {
            Some(StepEvidence::Recorded {
                passed: inputs.tests_failed == 0,
                duration_ms: 0,
                detail: format!(
                    "last test run: {} passed, {} failed (duration unknown, recorded 0)",
                    inputs.tests_passed, inputs.tests_failed
                ),
            })
        }
        _ => None,
    }
}

/// UE-381: the standard gate executed against real evidence —
/// recorded gate steps, live diagnostics, last test-run counts,
/// verification-portfolio policy skips — with hard-fail abort and
/// PatchProof ingestion. Steps without evidence stay pending and
/// block later steps (named, with the evidence that would unblock
/// them); a hard failure aborts the rest. Opening the panel records
/// nothing; executors record through `record_gate_step`.
pub fn verification_gate_lines_live(inputs: &LiveInputs, plan_steps: Option<usize>) -> Vec<String> {
    let path = gate_steps_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    // Latest recorded outcome per kind wins.
    let mut recorded: BTreeMap<String, (bool, u64, String)> = BTreeMap::new();
    for row in &read.values {
        let kind = s(row, "kind");
        if kind_from_name(&kind).is_some() && has(row, "passed") {
            recorded.insert(
                kind,
                (b(row, "passed"), u(row, "duration_ms"), s(row, "detail")),
            );
        }
    }

    let mut gate = GateRun::standard();
    let mut blocked: Option<VerificationKind> = None;
    loop {
        // Peek the next pending step first: a step with no evidence
        // is never started, so it stays honestly pending instead of
        // showing a fake "running".
        let Some(kind) = gate
            .steps()
            .iter()
            .find(|step| step.state == GateStepState::Pending)
            .map(|step| step.kind)
        else {
            break;
        };
        match step_evidence(kind, inputs, &recorded) {
            Some(StepEvidence::Recorded {
                passed,
                duration_ms,
                detail,
            }) => {
                gate.start();
                if gate.record(passed, duration_ms, detail).is_err() {
                    break;
                }
            }
            Some(StepEvidence::SkippedByPolicy(reason)) => {
                gate.start();
                if gate.skip_current(reason).is_err() {
                    break;
                }
            }
            None => {
                blocked = Some(kind);
                break;
            }
        }
        if gate.is_complete() {
            break;
        }
    }

    let tree = changed_tree(&inputs.root);
    let mut proof = PatchProof {
        requirement: "working-tree change".into(),
        files_changed: tree.paths.clone(),
        ..Default::default()
    };
    let ingested = gate.ingest_into(&mut proof);

    let mut lines = vec![harness::panel_header(
        "🚦 Verification gate (UE-381)",
        &[
            ("passed", gate.count(GateStepState::Passed)),
            ("failed", gate.count(GateStepState::Failed)),
            ("skipped", gate.count(GateStepState::Skipped)),
            ("recorded steps", recorded.len()),
        ],
    )];
    lines.extend(gate.lines());
    if let Some(kind) = blocked {
        lines.push(format!(
            "blocked at {kind:?}: no recorded execution and no live evidence — \
             step is pending, not running; later steps' evidence (if any) \
             cannot average past it"
        ));
    }
    lines.push(format!(
        "PatchProof ingestion: {ingested} result(s) folded in, confidence {:.0}%, \
         {} missing-evidence item(s)",
        proof.confidence() * 100.0,
        proof.missing_evidence().len()
    ));
    for gap in proof.missing_evidence() {
        lines.push(format!("  missing: {gap}"));
    }
    if let Some(steps) = plan_steps {
        lines.push(format!(
            "armed verification plan: {steps} step(s); execution evidence \
             joins the gate when its steps record"
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "verification executors record finished steps via record_gate_step",
    ));
    lines
}

// ---------- UE-528: authority decision receipts ----------

/// UE-528: full custody receipts from the assurance receipts
/// ledger, hash-chain verified by the custody engine, cross-checked
/// against the MCP decision log and round 38's mint ledger. The
/// mint ledger's records carry no actor/approval/day, so they are
/// counted and named — never dressed up as custody receipts whose
/// hash would falsely read as tampered. Absent full receipts =
/// honest empty state; opening the panel mints nothing.
pub fn authority_receipts_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = authority_receipts_full_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut receipts: Vec<AuthorityReceipt> = Vec::new();
    let mut duplicate_ids = 0usize;
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    for row in &read.values {
        let receipt = AuthorityReceipt {
            seq: u(row, "seq"),
            receipt_id: s(row, "receipt_id"),
            prev_hash: s(row, "prev_hash"),
            hash: s(row, "hash"),
            decision: s(row, "decision"),
            tool: s(row, "tool"),
            authority: s(row, "authority"),
            actor: s(row, "actor"),
            delegated_from: s(row, "delegated_from"),
            approval_id: s(row, "approval_id"),
            approval_scope: s(row, "approval_scope"),
            approval_expires_day: u(row, "approval_expires_day"),
            day: u(row, "day"),
        };
        if !receipt.receipt_id.is_empty() && !seen_ids.insert(receipt.receipt_id.clone()) {
            duplicate_ids += 1;
            continue;
        }
        receipts.push(receipt);
    }

    let decision_path = super::ai_live_mcp::decision_log_path(&inputs.root);
    let (decisions, malformed) = super::ai_live_mcp::read_decision_log(&decision_path, &[]);
    let mint_path = super::ai_live_r38_proof::authority_receipts_path(&inputs.root);
    let mints = harness::read_jsonl(&mint_path);

    let mut lines = vec![harness::panel_header(
        "🧾 Authority decision receipts (UE-528)",
        &[
            ("custody receipts", receipts.len()),
            ("decisions logged", decisions.len()),
            ("mint records", mints.values.len()),
        ],
    )];
    if receipts.is_empty() {
        lines.extend(harness::empty_state(
            "full custody receipts",
            &path,
            "the authority gate mints one per allow/deny via \
             record_authority_receipt_full at decision time",
        ));
    } else {
        let shown = &receipts[receipts.len().saturating_sub(MAX_RECORDS)..];
        lines.extend(authority_receipt_lines(shown));
        if receipts.len() > shown.len() {
            lines.push(format!(
                "{} older receipt(s) counted in the header, not shown (cap {MAX_RECORDS}); \
                 chain verification covers the shown window only",
                receipts.len() - shown.len()
            ));
        }
    }
    if duplicate_ids > 0 {
        lines.push(format!(
            "{duplicate_ids} duplicate receipt id(s) in the ledger — first kept, \
             duplicates counted, not chained twice"
        ));
    }
    lines.push(format!(
        "cross-check: {} decision(s) in {} vs {} custody receipt(s) — {}",
        decisions.len(),
        decision_path.display(),
        receipts.len(),
        if decisions.len() == receipts.len() {
            "counts agree (per-decision matching is the minting audit's job)"
        } else {
            "counts differ; unreceipted decisions are unproven, not approved"
        }
    ));
    if malformed > 0 {
        lines.push(format!(
            "⚠ {malformed} malformed line(s) in {} — counted, not audited",
            decision_path.display()
        ));
    }
    lines.push(ledger_note(
        &mint_path,
        &mints,
        "the authority gate mints via record_authority_receipt (actor/approval \
         unknown there, so those records never pose as custody receipts)",
    ));
    lines.push(ledger_note(
        &path,
        &read,
        "the authority gate mints full receipts via record_authority_receipt_full",
    ));
    lines
}

// ---------- UE-534: memory conflict resolution ----------

/// Authority score policy for a memory author: a named policy, not
/// a measurement. Human-recorded memory outranks agent memory;
/// unattributed memory is weakest. Stated in the panel.
pub fn memory_authority(author: &str) -> u64 {
    let author = author.trim().to_ascii_lowercase();
    if author.is_empty() || author == "unknown author" {
        20
    } else if author == "human" || author == "michael" || author == "user" {
        90
    } else {
        50
    }
}

struct Claim {
    topic: String,
    text: String,
    source: String,
    day: u64,
}

/// UE-534: contradictory claims measured from the live agent-memory
/// store plus the recorded-decisions ledger. Same topic, different
/// claim text = a conflict pair; evidence is real corroboration
/// (other entries asserting the same claim on the topic), authority
/// is the named author policy above, recency is the recorded day
/// (unknown = 0, scored as such by the engine). Resolution is
/// advisory — nothing is overwritten or superseded by this panel.
pub fn memory_conflict_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger_path = memory_decisions_path(&inputs.root);
    let ledger = harness::read_jsonl(&ledger_path);
    let mut claims: Vec<Claim> = inputs
        .memory
        .iter()
        .filter(|entry| !entry.text.trim().is_empty())
        .map(|entry| Claim {
            topic: entry
                .tags
                .first()
                .cloned()
                .unwrap_or_else(|| entry.kind.slug().to_string()),
            text: entry.text.trim().to_string(),
            source: if entry.author.trim().is_empty() {
                "unknown author".to_string()
            } else {
                entry.author.clone()
            },
            day: entry.timestamp_ms / 86_400_000,
        })
        .collect();
    for row in &ledger.values {
        let (topic, ruling) = (s(row, "topic"), s(row, "ruling"));
        if topic.is_empty() || ruling.trim().is_empty() {
            continue;
        }
        claims.push(Claim {
            topic,
            text: ruling.trim().to_string(),
            source: {
                let session = s(row, "session");
                if session.trim().is_empty() {
                    "unknown author".to_string()
                } else {
                    session
                }
            },
            // Ledger rows carry no day; unknown, scored as unknown.
            day: u(row, "day"),
        });
    }
    // Corroboration: entries asserting the same claim on a topic.
    let mut corroboration: BTreeMap<(String, String), u64> = BTreeMap::new();
    for claim in &claims {
        *corroboration
            .entry((
                claim.topic.to_ascii_lowercase(),
                claim.text.to_ascii_lowercase(),
            ))
            .or_default() += 1;
    }
    // One representative per (topic, claim): the latest recording.
    let mut representatives: BTreeMap<(String, String), &Claim> = BTreeMap::new();
    for claim in &claims {
        let key = (
            claim.topic.to_ascii_lowercase(),
            claim.text.to_ascii_lowercase(),
        );
        let replace = representatives
            .get(&key)
            .is_none_or(|existing| claim.day >= existing.day);
        if replace {
            representatives.insert(key, claim);
        }
    }
    let mut by_topic: BTreeMap<String, Vec<&Claim>> = BTreeMap::new();
    for claim in representatives.values() {
        by_topic
            .entry(claim.topic.to_ascii_lowercase())
            .or_default()
            .push(claim);
    }
    let evidence = |claim: &Claim| -> u64 {
        corroboration
            .get(&(
                claim.topic.to_ascii_lowercase(),
                claim.text.to_ascii_lowercase(),
            ))
            .copied()
            .unwrap_or(1)
            .saturating_sub(1)
    };
    let mut conflicts: Vec<MemoryConflict> = Vec::new();
    for topic_claims in by_topic.values() {
        for i in 0..topic_claims.len() {
            for j in i + 1..topic_claims.len() {
                let (a, b) = (topic_claims[i], topic_claims[j]);
                conflicts.push(MemoryConflict {
                    topic: a.topic.clone(),
                    claim_a: a.text.clone(),
                    claim_b: b.text.clone(),
                    source_a: a.source.clone(),
                    source_b: b.source.clone(),
                    authority_a: memory_authority(&a.source),
                    authority_b: memory_authority(&b.source),
                    day_a: a.day,
                    day_b: b.day,
                    evidence_a: evidence(a),
                    evidence_b: evidence(b),
                });
            }
        }
    }
    conflicts.sort_by(|a, b| a.topic.cmp(&b.topic).then(a.claim_a.cmp(&b.claim_a)));

    let mut lines = vec![harness::panel_header(
        "⚖ Agent-memory conflict resolution (UE-534)",
        &[
            ("memory entries", inputs.memory.len()),
            ("claims", claims.len()),
            ("topics", by_topic.len()),
            ("conflicts", conflicts.len()),
        ],
    )];
    if conflicts.is_empty() {
        lines.push(format!(
            "no contradictory claims across {} topic(s) — every topic asserts \
             one claim (corroborated or single); nothing blocks reliance",
            by_topic.len()
        ));
    } else {
        let shown = &conflicts[..conflicts.len().min(MAX_RECORDS)];
        lines.extend(memory_conflict_resolution_lines(shown));
        if conflicts.len() > shown.len() {
            lines.push(format!(
                "{} more conflict(s) counted in the header, not shown (cap {MAX_RECORDS})",
                conflicts.len() - shown.len()
            ));
        }
    }
    lines.push(
        "scoring inputs: authority = named author policy (human 90, agent 50, \
         unattributed 20 — policy, not measurement); evidence = corroborating \
         entries asserting the same claim; day = recorded day, 0 = unknown. \
         Resolution here is advisory; no memory is overwritten"
            .into(),
    );
    lines.push(ledger_note(
        &ledger_path,
        &ledger,
        "sessions record decisions (topic/ruling/session) through append_ledger",
    ));
    lines
}

// ---------- UE-535: intent checkpoint replay ----------

/// UE-535: checkpoints replayed from recorded intent checkpoints,
/// live edit transactions (agent intent, real approval state), and
/// delegation contracts (agent plans, scope files). Revisions no
/// record names stay blank and the engine flags them — a base
/// revision is never invented, and a contract's approval state is
/// read, never granted, by this panel. Recent git history is named
/// as context; commits are not relabeled human checkpoints, because
/// the log does not say who directed them.
pub fn checkpoint_replay_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = checkpoints_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut checkpoints: Vec<IntentCheckpoint> = Vec::new();
    for row in &read.values {
        let files = row
            .get("files")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        checkpoints.push(IntentCheckpoint {
            seq: u(row, "seq"),
            actor: s(row, "actor"),
            intent: s(row, "intent"),
            files,
            base_rev: s(row, "base_rev"),
            resulting_rev: s(row, "resulting_rev"),
            approved: b(row, "approved"),
        });
    }
    let recorded = checkpoints.len();
    // Live transactions/contracts join after recorded checkpoints,
    // ordered by creation time where one exists. Their seq continues
    // the recorded sequence; the panel says their order relative to
    // unrecorded human edits is unknown.
    let mut next_seq = checkpoints.iter().map(|c| c.seq).max().unwrap_or(0) + 1;
    let mut live: Vec<(u64, IntentCheckpoint)> = inputs
        .transactions
        .iter()
        .map(|tx| {
            (
                tx.created_ms,
                IntentCheckpoint {
                    seq: 0,
                    actor: "agent".into(),
                    intent: format!(
                        "transaction {} by {}: {} [{:?}]",
                        tx.id, tx.agent, tx.summary, tx.state
                    ),
                    files: tx.files.clone(),
                    base_rev: String::new(),
                    resulting_rev: String::new(),
                    approved: matches!(tx.state, TxState::Approved | TxState::Applied),
                },
            )
        })
        .collect();
    live.sort_by_key(|(created, _)| *created);
    for (_, mut checkpoint) in live {
        checkpoint.seq = next_seq;
        next_seq += 1;
        checkpoints.push(checkpoint);
    }
    for contract in &inputs.contracts {
        checkpoints.push(IntentCheckpoint {
            seq: next_seq,
            actor: "agent".into(),
            intent: format!(
                "contract {} for {}: {} [{}]",
                contract.id,
                contract.agent_id,
                contract.title,
                contract.state.title()
            ),
            files: contract.scope_paths.clone(),
            base_rev: String::new(),
            resulting_rev: String::new(),
            approved: matches!(
                contract.state,
                ContractState::Approved
                    | ContractState::Executing
                    | ContractState::Verifying
                    | ContractState::Fulfilled
            ),
        });
        next_seq += 1;
    }

    let history = scm::log(&inputs.root, 5).unwrap_or_default();
    let mut lines = vec![harness::panel_header(
        "⏮ Intent checkpoint replay (UE-535)",
        &[
            ("recorded checkpoints", recorded),
            ("transactions", inputs.transactions.len()),
            ("contracts", inputs.contracts.len()),
        ],
    )];
    if checkpoints.is_empty() {
        lines.extend(harness::empty_state(
            "human/agent checkpoints",
            &path,
            "human edits and agent plans checkpoint via record_checkpoint \
             with the revision each was based on",
        ));
    } else {
        let shown = &checkpoints[checkpoints.len().saturating_sub(MAX_RECORDS)..];
        lines.extend(checkpoint_replay_lines(shown));
        if checkpoints.len() > shown.len() {
            lines.push(format!(
                "{} older checkpoint(s) counted in the header, not shown (cap {MAX_RECORDS})",
                checkpoints.len() - shown.len()
            ));
        }
    }
    if recorded == 0 && !checkpoints.is_empty() {
        lines.push(
            "no recorded checkpoints — live transactions/contracts replay with \
             unknown base/resulting revisions (flagged above, never invented); \
             divergence against human edits is unknown until human edits \
             checkpoint with their revision"
                .into(),
        );
    }
    if !history.is_empty() {
        lines.push(format!(
            "git history context (not checkpoints — the log does not say who \
             directed a commit): {}",
            history.join(" · ")
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "human edits and agent plans checkpoint via record_checkpoint",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent_memory::{MemoryEntry, MemoryKind};
    use crate::core::ai_live_orchestration::{LiveDiagnostic, OrchestrationPolicy};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-live-r39-assurance-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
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
            },
        }
    }

    fn joined(lines: &[String]) -> String {
        lines.join("\n")
    }

    #[test]
    fn added_lines_parse_with_new_file_numbers() {
        let diff = "diff --git a/src/x.rs b/src/x.rs\n--- a/src/x.rs\n+++ b/src/x.rs\n@@ -1,2 +1,3 @@\n ctx\n+let password = 1;\n-old\n+let token = 2;\n";
        let added = parse_added_lines(diff);
        assert_eq!(
            added,
            vec![
                ("src/x.rs".to_string(), 2, "let password = 1;".to_string()),
                ("src/x.rs".to_string(), 3, "let token = 2;".to_string()),
            ]
        );
    }

    #[test]
    fn heal_governor_reads_ledger_and_names_unknown_sandbox() {
        let root = temp_root("heal");
        let live = inputs(root.clone());
        assert!(joined(&self_healing_governor_lines_live(&live)).contains("No recorded"));
        harness::append_jsonl(
            &heal_path(&root),
            &serde_json::json!({"diagnosis": "E0308 mismatch", "green": false}),
        )
        .unwrap();
        record_heal_attempt(
            &root,
            &SelfHealingAttempt {
                iteration: 2,
                failure_signature: "E0308 mismatch".into(),
                sandbox: true,
                green: true,
                diff_presented: false,
            },
        )
        .unwrap();
        let out = joined(&self_healing_governor_lines_live(&live));
        assert!(out.contains("NOT SANDBOXED"), "{out}");
        assert!(out.contains("unknown, treated as unproven"), "{out}");
        assert!(out.contains("GREEN"), "{out}");
    }

    #[test]
    fn dead_code_items_come_from_warnings_and_rulings() {
        let root = temp_root("dead");
        let mut live = inputs(root.clone());
        live.task_output = vec![
            "warning: function `old_helper` is never used".into(),
            "  --> src/core/ai_old.rs:10:1".into(),
            "warning: unused variable: `x`".into(),
        ];
        record_dead_code_ruling(&root, "old_helper", "", "wired by UE-999", "", false).unwrap();
        let out = joined(&dead_code_wiring_lines_live(&live));
        assert!(out.contains("WIRE old_helper"), "{out}");
        assert!(out.contains("budget unknown"), "{out}");
        assert_eq!(dead_code_item_name("function `f` is never used"), "f");
    }

    #[test]
    fn settings_validator_names_legacy_unknown_and_collisions() {
        let root = temp_root("settings");
        let a = root.join("a.json");
        let b = root.join("b.json");
        std::fs::write(
            &a,
            r#"{"editor":{"tab_size":4},"autonomy_level":"high","mystery_key":1}"#,
        )
        .unwrap();
        std::fs::write(&b, r#"{"autonomy_level":"low"}"#).unwrap();
        let mut live = inputs(root);
        live.settings_files = vec![a, b];
        let out = joined(&settings_migration_validator_lines_live(&live));
        assert!(out.contains("renamed 'autonomy_level'"), "{out}");
        assert!(out.contains("PRESERVE unknown 'mystery_key'"), "{out}");
        assert!(out.contains("DUPLICATE SOURCE 'autonomy_level'"), "{out}");
    }

    #[test]
    fn gate_records_live_evidence_and_blocks_without_faking() {
        let root = temp_root("gate");
        let mut live = inputs(root.clone());
        live.diagnostics.push(LiveDiagnostic {
            file: "src/x.rs".into(),
            line: 3,
            severity: 1,
            message: "boom".into(),
        });
        live.tests_passed = 10;
        // Static fails (diagnostics), security skipped by policy,
        // regression passes from the last test run, property skipped,
        // mutation skipped, hidden skipped, independent review blocks.
        let out = joined(&verification_gate_lines_live(&live, Some(2)));
        assert!(out.contains("[failed] StaticAnalysis"), "{out}");
        assert!(out.contains("[passed] RegressionTests"), "{out}");
        assert!(out.contains("blocked at IndependentReview"), "{out}");
        assert!(out.contains("PatchProof ingestion: 2 result(s)"), "{out}");
        assert!(out.contains("armed verification plan: 2 step(s)"), "{out}");
    }

    #[test]
    fn gate_hard_fail_aborts_remaining_steps() {
        let root = temp_root("gate-hard");
        let live = inputs(root.clone());
        record_gate_step(
            &root,
            VerificationKind::SecurityScan,
            false,
            12,
            "exploit reproduced",
        )
        .unwrap();
        let mut live = live;
        live.policy.verify_security = true;
        live.tests_passed = 5;
        let out = joined(&verification_gate_lines_live(&live, None));
        assert!(out.contains("[failed] SecurityScan"), "{out}");
        assert!(out.contains("aborted: hard failure"), "{out}");
    }

    #[test]
    fn custody_receipts_chain_and_tamper_detected() {
        let root = temp_root("receipts");
        let live = inputs(root.clone());
        assert!(joined(&authority_receipts_lines_live(&live)).contains("No full custody"));
        let first = AuthorityReceipt {
            seq: 1,
            receipt_id: "r1".into(),
            prev_hash: "genesis".into(),
            hash: String::new(),
            decision: "allow".into(),
            tool: "fs.read".into(),
            authority: "read".into(),
            actor: "coder".into(),
            delegated_from: String::new(),
            approval_id: String::new(),
            approval_scope: String::new(),
            approval_expires_day: 0,
            day: 20_000,
        };
        let hash = record_authority_receipt_full(&root, &first).unwrap();
        let second = AuthorityReceipt {
            seq: 2,
            receipt_id: "r2".into(),
            prev_hash: hash,
            hash: String::new(),
            decision: "deny".into(),
            tool: "net.fetch".into(),
            authority: "execute".into(),
            actor: "coder".into(),
            delegated_from: String::new(),
            approval_id: String::new(),
            approval_scope: String::new(),
            approval_expires_day: 0,
            day: 20_000,
        };
        record_authority_receipt_full(&root, &second).unwrap();
        let out = joined(&authority_receipts_lines_live(&live));
        assert!(out.contains("chain intact"), "{out}");
        // Tamper with the stored tool name: hash must not recompute.
        let path = authority_receipts_full_path(&root);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text.replace("net.fetch", "net.send")).unwrap();
        let out = joined(&authority_receipts_lines_live(&live));
        assert!(out.contains("TAMPER"), "{out}");
    }

    #[test]
    fn memory_conflicts_measured_from_store() {
        let root = temp_root("memory");
        let mut live = inputs(root);
        let entry = |text: &str, author: &str, day: u64| MemoryEntry {
            kind: MemoryKind::Decision,
            text: text.into(),
            author: author.into(),
            timestamp_ms: day * 86_400_000,
            tags: vec!["build".into()],
        };
        live.memory = vec![
            entry("use cargo build --release", "human", 100),
            entry("use cargo build --profile fast", "coder", 101),
            entry("use cargo build --release", "reviewer", 102),
        ];
        let out = joined(&memory_conflict_lines_live(&live));
        assert!(out.contains("RESOLVED build"), "{out}");
        assert!(out.contains("named author policy"), "{out}");
        assert_eq!(memory_authority("human"), 90);
        assert_eq!(memory_authority(""), 20);
    }

    #[test]
    fn checkpoint_replay_uses_recorded_and_live_state() {
        let root = temp_root("checkpoints");
        let live = inputs(root.clone());
        assert!(joined(&checkpoint_replay_lines_live(&live)).contains("No human/agent"));
        record_checkpoint(
            &root,
            &IntentCheckpoint {
                seq: 1,
                actor: "human".into(),
                intent: "rename gate".into(),
                files: vec!["src/x.rs".into()],
                base_rev: "aaa".into(),
                resulting_rev: "bbb".into(),
                approved: true,
            },
        )
        .unwrap();
        record_checkpoint(
            &root,
            &IntentCheckpoint {
                seq: 2,
                actor: "agent".into(),
                intent: "extend gate".into(),
                files: vec!["src/x.rs".into()],
                base_rev: "aaa".into(),
                resulting_rev: "ccc".into(),
                approved: false,
            },
        )
        .unwrap();
        let out = joined(&checkpoint_replay_lines_live(&live));
        assert!(out.contains("HUMAN seq 1"), "{out}");
        assert!(
            out.contains("REBASE") || out.contains("REPLAN") || out.contains("REVIEW"),
            "{out}"
        );
    }

    #[test]
    fn security_planner_clean_tree_is_honest_empty() {
        let root = temp_root("security");
        let live = inputs(root);
        let out = joined(&security_adversary_plan_lines_live(&live));
        assert!(out.contains("Security adversary planner (UE-478)"), "{out}");
        assert!(out.contains("verify-security policy off"), "{out}");
    }
}
