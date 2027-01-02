//! UE round 37 packet F: live-input adapters for the dual-control /
//! approval / delegation spines (UE-447, UE-467, UE-487, UE-501,
//! UE-524, UE-445, UE-505). Their engines in ai_synthesis /
//! ai_assurance / ai_governance / ai_stewardship / ai_custody were
//! fed fabricated panels: revision vectors with every file pinned at
//! rev 1 compared against themselves (staleness impossible by
//! construction), approval scopes with empty approved hashes and the
//! literal string "working-tree" as the current hash, hash captures
//! with empty hash/approver and day 0, writer plans targeting a
//! `.term-ed/` path nothing writes, a failure-injection contract
//! invented inline ("delegated edit", 500c, depth 1), and a rollback
//! plan that named contracts but derived no inverse steps. This
//! module feeds them from real state instead, reusing round 35's
//! [`LiveInputs`] gathered once by the handler:
//!
//! - the git working tree (`scm::status`) plus dirty open buffers:
//!   the ground a plan/approval is scoped to, each file carrying a
//!   real SHA-256 of its current contents (implemented here; no
//!   sha2 dependency in the tree) and a revision derived from that
//!   hash, so any content change moves the revision;
//! - persisted ledgers under `<workspace>/.termed/`, one JSON object
//!   per line: `agent-intent-checkpoints.jsonl` (plan-time revision
//!   vectors, kind `checkpoint` for UE-447 / `plan` for UE-467),
//!   `agent-approvals.jsonl` (approval captures: patch, diff hash,
//!   approver, scope, capture/expiry days), and
//!   `agent-failure-injection.jsonl` (UE-445 verdicts, appended only
//!   when the verdict signature changes). The UE-524 writer target is
//!   `.termed/agent-approvals.json` (plan only, per its ledger entry);
//! - the live roster/contracts and edit transactions: contract
//!   budgets/depth/rollback evidence for UE-445, inverse steps from
//!   approved/applied transactions for UE-505, and — honestly —
//!   transactions approved before any capture ledger existed surface
//!   as INCOMPLETE/VOID approvals (no bound hash, approver unknown),
//!   never dressed up as valid;
//! - AI policy/settings that change outcomes: `a2a_approval` (stale
//!   plan = mandatory pause vs warning; rollback gates),
//!   `a2a_max_depth` / `a2a_subdelegation` (UE-445 depth verdict
//!   beyond the engine's hardcoded limit), contract deadline
//!   (derived approval expiry when a capture carries none).
//!
//! Honesty rules match ai_live_mcp / ai_live_a2a /
//! ai_live_orchestration: an absent ledger is an honest empty state
//! naming the path and what populates it; malformed lines are
//! counted, never dropped silently; a checkpoint/plan baseline is
//! established on first open (recorder precedent) and named as
//! just-captured, but a stale baseline is NEVER auto-advanced —
//! re-baselining is the replan path recording a fresh checkpoint
//! through [`record_intent_checkpoint`]. Nothing here auto-applies
//! an edit, approves a diff, or executes a rollback; panels decide,
//! Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::edit_transactions::TxState;
use super::scm;

/// Files larger than this are hashed over their first bytes plus
/// their length, and the panel names the truncation.
const HASH_CAP_BYTES: u64 = 8 * 1024 * 1024;
/// Transaction-derived approval rows shown per panel; the rest are
/// counted and named, never silently dropped.
const MAX_TX_ROWS: usize = 20;

// ---------- persisted ledgers (.termed/) ----------

pub fn intent_checkpoints_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-intent-checkpoints.jsonl")
}
pub fn approvals_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-approvals.jsonl")
}
pub fn failure_injection_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-failure-injection.jsonl")
}
/// UE-524 writer target (the atomic JSON capture store; plan only).
pub fn approval_store_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-approvals.json")
}

/// Record a plan-time revision vector (the writer the agent loop
/// calls when a plan is approved; `kind` is "checkpoint" or "plan").
pub fn record_intent_checkpoint(
    root: &Path,
    kind: &str,
    label: &str,
    revisions: &BTreeMap<String, u64>,
    hashes: &BTreeMap<String, String>,
) -> Result<(), String> {
    harness::append_jsonl(
        &intent_checkpoints_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "kind": kind,
            "label": label,
            "revisions": revisions,
            "hashes": hashes,
        }),
    )
}

/// Record one approval capture (the writer the approval flow calls
/// at approval time; UE-487/501/524 audit these records). `hash`
/// is the SHA-256 of `file`'s contents at approval time — the exact
/// ground the approval is bound to.
pub fn record_approval_capture(
    root: &Path,
    patch: &str,
    file: &str,
    hash: &str,
    approver: &str,
    scope_files: &[String],
    expires_day: u64,
) -> Result<(), String> {
    harness::append_jsonl(
        &approvals_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "patch": patch,
            "file": file,
            "hash": hash,
            "approver": approver,
            "scope_files": scope_files,
            "captured_day": harness::now_unix() / 86_400,
            "expires_day": expires_day,
        }),
    )
}

// ---------- SHA-256 (no sha2 dep in tree; approval hashes must be
// >= 32 hex chars to pass the stewardship/custody strength gates) --

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

/// Revision for a file = first 60 bits of its content hash. Any
/// content change moves it; identical content keeps it, across
/// sessions and buffer activation alike.
fn revision_of(hash_hex: &str) -> u64 {
    u64::from_str_radix(hash_hex.get(..15).unwrap_or("0"), 16).unwrap_or(0)
}

// ---------- live ground: git changed files + dirty buffers ----------

struct Ground {
    branch: Option<String>,
    changed: Vec<String>,
    git_error: Option<String>,
    revisions: BTreeMap<String, u64>,
    hashes: BTreeMap<String, String>,
    /// Per-file note on how the hash was taken (deleted, directory,
    /// truncated, dirty buffer text) — only for non-plain cases.
    notes: BTreeMap<String, String>,
}

fn hash_path(root: &Path, rel: &str) -> (String, Option<String>) {
    let full = root.join(rel);
    match std::fs::metadata(&full) {
        Err(_) => (
            sha256_hex(format!("<absent:{rel}>").as_bytes()),
            Some("absent/deleted in worktree; hash is of the absence marker".into()),
        ),
        Ok(md) if md.is_dir() => {
            let mut names: Vec<String> = std::fs::read_dir(&full)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            (
                sha256_hex(names.join("\n").as_bytes()),
                Some(format!(
                    "untracked directory; hash over {} entry name(s), contents not hashed",
                    names.len()
                )),
            )
        }
        Ok(md) if md.len() > HASH_CAP_BYTES => {
            use std::io::Read;
            let mut buf = Vec::new();
            let read = std::fs::File::open(&full)
                .and_then(|f| f.take(HASH_CAP_BYTES).read_to_end(&mut buf))
                .unwrap_or(0);
            buf.extend_from_slice(format!("<len:{}>", md.len()).as_bytes());
            (
                sha256_hex(&buf),
                Some(format!(
                    "hash truncated: first {read} of {} bytes + length",
                    md.len()
                )),
            )
        }
        Ok(_) => match std::fs::read(&full) {
            Ok(bytes) => (sha256_hex(&bytes), None),
            Err(e) => (
                sha256_hex(format!("<unreadable:{rel}>").as_bytes()),
                Some(format!("unreadable ({e}); hash is of the marker")),
            ),
        },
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
    let mut revisions = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    let mut notes = BTreeMap::new();
    for rel in &changed {
        // A dirty active buffer's text is the current ground, ahead
        // of what is on disk; other files hash from disk.
        let dirty_active = inputs
            .buffers
            .iter()
            .find(|b| b.active && b.dirty && &b.path == rel && !b.text.is_empty());
        let (hash, note) = match dirty_active {
            Some(buf) => (
                sha256_hex(buf.text.as_bytes()),
                Some("hash of unsaved active-buffer text".into()),
            ),
            None => hash_path(&inputs.root, rel),
        };
        revisions.insert(rel.clone(), revision_of(&hash));
        hashes.insert(rel.clone(), hash);
        if let Some(note) = note {
            notes.insert(rel.clone(), note);
        }
    }
    Ground {
        branch,
        changed,
        git_error,
        revisions,
        hashes,
        notes,
    }
}

fn ground_header(title: &str, g: &Ground) -> Vec<String> {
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
    for (file, note) in &g.notes {
        lines.push(format!("  note {file}: {note}"));
    }
    lines
}

// ---------- ledger row helpers ----------

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u(row: &Value, key: &str) -> u64 {
    row.get(key).and_then(Value::as_u64).unwrap_or(0)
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
fn revision_map(row: &Value) -> BTreeMap<String, u64> {
    row.get("revisions")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_u64().map(|n| (k.clone(), n)))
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

/// Latest ledger record of `kind`, establishing a baseline from the
/// current ground when none exists (named in the returned note).
fn baseline_vector(
    inputs: &LiveInputs,
    g: &Ground,
    kind: &str,
) -> (BTreeMap<String, u64>, Vec<String>) {
    let path = intent_checkpoints_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut notes = Vec::new();
    if let Some(line) = harness::malformed_line(&read, &path) {
        notes.push(line);
    }
    let latest = read.values.iter().rev().find(|r| s(r, "kind") == kind);
    match latest {
        Some(row) => {
            notes.push(format!(
                "baseline: {} '{}' recorded at unix {} in {}",
                kind,
                s(row, "label"),
                u(row, "ts"),
                path.display()
            ));
            (revision_map(row), notes)
        }
        None => {
            let label = format!("baseline established on first open ({kind})");
            match record_intent_checkpoint(&inputs.root, kind, &label, &g.revisions, &g.hashes) {
                Ok(()) => notes.push(format!(
                    "no {kind} baseline existed — established NOW from current ground in {}; \
                     fresh-by-construction is not proof against earlier intent; the agent \
                     loop records the real plan-time vector via record_intent_checkpoint",
                    path.display()
                )),
                Err(e) => notes.push(format!(
                    "⚠ no {kind} baseline and establishing one failed ({e}); comparing \
                     against current ground only this open"
                )),
            }
            (g.revisions.clone(), notes)
        }
    }
}

fn stale_files(plan: &BTreeMap<String, u64>, current: &BTreeMap<String, u64>) -> Vec<String> {
    plan.iter()
        .filter(|(f, rev)| current.get(*f) != Some(rev))
        .map(|(f, _)| f.clone())
        .collect()
}

// ---------- UE-447 dual-control intent checkpoints ----------

pub fn intent_checkpoint_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (plan, notes) = baseline_vector(inputs, &g, "checkpoint");
    let mut lines = ground_header("🤝 Dual-control intent checkpoints (RP-08)", &g);
    lines.extend(notes);
    lines.extend(super::ai_synthesis::intent_checkpoint_lines(
        &plan,
        &g.revisions,
    ));
    let outside: Vec<&String> = g
        .changed
        .iter()
        .filter(|f| !plan.contains_key(*f))
        .collect();
    if !outside.is_empty() {
        lines.push(format!(
            "{} file(s) changed OUTSIDE the checkpoint scope: {}",
            outside.len(),
            outside
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let stale = stale_files(&plan, &g.revisions);
    let approval_required = setting_on(inputs, "a2a_approval", true);
    lines.push(format!(
        "policy: autonomy {}, contract approval {} (settings a2a_approval) — {}",
        inputs.policy.autonomy_label,
        if approval_required { "on" } else { "off" },
        if stale.is_empty() {
            "ground matches the checkpoint; agent may proceed under its approval"
        } else if approval_required {
            "STALE ground + approval required: PAUSE is mandatory, rebase/replan and \
             record a fresh checkpoint before any apply; the old approval does not transfer"
        } else {
            "STALE ground, approval not required by settings: proceeding is allowed but \
             the drift above is on record; rebase/replan still recommended"
        }
    ));
    lines
}

// ---------- UE-467 plan revision capture ----------

pub fn plan_revision_capture_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (plan, notes) = baseline_vector(inputs, &g, "plan");
    let mut lines = ground_header("📌 Plan revision capture (RP-08)", &g);
    lines.extend(notes);
    lines.extend(super::ai_assurance::plan_revision_capture_lines(
        &plan,
        &g.revisions,
    ));
    let stale = stale_files(&plan, &g.revisions);
    if !stale.is_empty() {
        lines.push("rebase plan (in order):".into());
        for (i, file) in stale.iter().enumerate() {
            lines.push(format!(
                "  {}. re-read {file} at current rev {:x}, re-derive the planned edit \
                 against it, re-verify, then record a fresh plan vector",
                i + 1,
                g.revisions.get(file).copied().unwrap_or(0)
            ));
        }
        // Approval bound to the old vector does not transfer: name
        // any recorded captures covering stale files as voided.
        let approvals = harness::read_jsonl(&approvals_path(&inputs.root));
        let voided: Vec<String> = approvals
            .values
            .iter()
            .filter(|r| {
                stale.contains(&s(r, "file"))
                    || strs(r, "scope_files").iter().any(|f| stale.contains(f))
            })
            .map(|r| format!("{} (by {})", s(r, "patch"), s(r, "approver")))
            .collect();
        lines.push(format!(
            "approval does not transfer across this drift: {} recorded capture(s) cover \
             stale files{}",
            voided.len(),
            if voided.is_empty() {
                String::new()
            } else {
                format!(" — void until re-approved: {}", voided.join(", "))
            }
        ));
    }
    lines.push(format!(
        "policy: contract deadline {}s; a plan older than its deadline must be \
         re-captured even when revisions still match",
        inputs.policy.contract_deadline_secs
    ));
    lines
}

// ---------- approvals: ledger captures + uncaptured transactions --

struct Approval {
    patch: String,
    file: String,
    hash: String,
    approver: String,
    scope_files: Vec<String>,
    captured_day: u64,
    expires_day: u64,
    /// True when derived from an edit transaction with no capture
    /// record: hash/approver are unknown, never invented.
    uncaptured: bool,
}

fn approvals(inputs: &LiveInputs) -> (Vec<Approval>, Vec<String>) {
    let path = approvals_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut notes = Vec::new();
    if let Some(line) = harness::malformed_line(&read, &path) {
        notes.push(line);
    }
    let mut out: Vec<Approval> = read
        .values
        .iter()
        .map(|r| Approval {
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
    let captured_patches: BTreeSet<String> = out.iter().map(|a| a.patch.clone()).collect();
    let mut tx_rows = 0usize;
    let mut tx_omitted = 0usize;
    for tx in inputs.transactions.iter().rev() {
        if !matches!(tx.state, TxState::Approved | TxState::Applied)
            || captured_patches.contains(&tx.id)
        {
            continue;
        }
        if tx_rows >= MAX_TX_ROWS {
            tx_omitted += 1;
            continue;
        }
        tx_rows += 1;
        out.push(Approval {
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
    if tx_rows > 0 {
        notes.push(format!(
            "{tx_rows} approved/applied transaction(s) have NO capture record in {} — \
             their bound hash and approver are unknown and shown as such",
            path.display()
        ));
    }
    if tx_omitted > 0 {
        notes.push(format!(
            "…and {tx_omitted} older uncaptured transaction(s) omitted from this panel"
        ));
    }
    (out, notes)
}

// ---------- UE-487 approval scope binding ----------

pub fn approval_scope_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (records, notes) = approvals(inputs);
    let mut lines = ground_header("✍ Approval scope binding (RP-08)", &g);
    lines.extend(notes);
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "approval captures",
            &approvals_path(&inputs.root),
            "the approval flow recording each approval's exact diff hash \
             (record_approval_capture); approved/applied transactions also surface here",
        ));
        if !g.changed.is_empty() {
            lines.push(format!(
                "{} changed file(s) currently have NO approval bound to them: {}",
                g.changed.len(),
                g.changed.join(", ")
            ));
        }
        return lines;
    }
    let scopes: Vec<super::ai_governance::ApprovalScope> = records
        .iter()
        .flat_map(|a| {
            let files: Vec<String> = if a.scope_files.is_empty() {
                vec![a.file.clone()]
            } else {
                a.scope_files.clone()
            };
            files
                .into_iter()
                .filter(|f| !f.is_empty())
                .map(|file| {
                    // Current hash: live ground when changed, else
                    // hash the file as it stands now.
                    let current_hash = g
                        .hashes
                        .get(&file)
                        .cloned()
                        .unwrap_or_else(|| hash_path(&inputs.root, &file).0);
                    super::ai_governance::ApprovalScope {
                        // The capture binds one hash to its primary
                        // file; other scope files have no per-file
                        // hash recorded and must read INCOMPLETE,
                        // not false-VOID against the patch hash.
                        approved_hash: if a.uncaptured || file != a.file {
                            String::new()
                        } else {
                            a.hash.clone()
                        },
                        file,
                        current_hash,
                        approved_by: a.approver.clone(),
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect();
    lines.extend(super::ai_governance::approval_scope_lines(&scopes));
    let approval_required = setting_on(inputs, "a2a_approval", true);
    lines.push(format!(
        "policy: contract approval {} (settings a2a_approval) — {}",
        if approval_required { "on" } else { "off" },
        if approval_required {
            "VOID/INCOMPLETE scopes above block apply until re-approved on the exact diff"
        } else {
            "drift is named above but settings do not require approval before execution"
        }
    ));
    lines
}

// ---------- UE-501 approval-hash capture audit ----------

pub fn approval_hash_capture_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (records, notes) = approvals(inputs);
    let mut lines = ground_header("🧾 Approval-hash capture audit (RP-08)", &g);
    lines.extend(notes);
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "approval captures",
            &approvals_path(&inputs.root),
            "the approval flow recording hash + approver + scope + expiry at approval \
             time (record_approval_capture)",
        ));
        return lines;
    }
    // Expiry derivation is a named policy constant, not a record:
    // captures without an expiry inherit the contract deadline.
    let derived_validity_days = (inputs.policy.contract_deadline_secs.div_ceil(86_400)).max(1);
    let mut derived = 0usize;
    let captures: Vec<super::ai_stewardship::ApprovalHashCapture> = records
        .iter()
        .map(|a| {
            let expires_day = if a.expires_day > a.captured_day {
                a.expires_day
            } else if a.uncaptured {
                0 // no capture: expiry unknown, engine voids it
            } else {
                derived += 1;
                a.captured_day + derived_validity_days
            };
            super::ai_stewardship::ApprovalHashCapture {
                patch: a.patch.clone(),
                hash: a.hash.clone(),
                captured_by: a.approver.clone(),
                captured_at_day: a.captured_day,
                expires_day,
                scope_files: a.scope_files.clone(),
                changed_files: g.changed.clone(),
            }
        })
        .collect();
    if derived > 0 {
        lines.push(format!(
            "{derived} capture(s) carried no expiry — derived as capture day + \
             {derived_validity_days} day(s) from the contract deadline setting ({}s)",
            inputs.policy.contract_deadline_secs
        ));
    }
    let now_day = harness::now_unix() / 86_400;
    lines.extend(super::ai_stewardship::approval_hash_capture_lines(
        &captures, now_day,
    ));
    lines
}

// ---------- UE-524 approval capture writer plan ----------

pub fn approval_capture_write_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let g = ground(inputs);
    let (records, notes) = approvals(inputs);
    let mut lines = ground_header("✍ Approval capture writer (RP-08)", &g);
    lines.extend(notes);
    let target = approval_store_path(&inputs.root);
    let temp = harness::store_path(&inputs.root, "agent-approvals.json.tmp");
    let existing_content = std::fs::read_to_string(&target).ok();
    let existing_hash = existing_content
        .as_deref()
        .map(|c| sha256_hex(c.as_bytes()))
        .unwrap_or_default();
    let existing_patch = existing_content
        .as_deref()
        .and_then(|c| serde_json::from_str::<Value>(c).ok())
        .map(|v| s(&v, "patch"))
        .unwrap_or_default();
    lines.push(format!(
        "target {} {}",
        target.display(),
        if existing_hash.is_empty() {
            "absent — first capture creates it".to_string()
        } else {
            format!(
                "present, sha256 {}…, holds patch '{}'",
                &existing_hash[..12],
                if existing_patch.is_empty() {
                    "<unparseable/unnamed>"
                } else {
                    &existing_patch
                }
            )
        }
    ));
    let captured: Vec<&Approval> = records.iter().filter(|a| !a.uncaptured).collect();
    if captured.is_empty() {
        lines.extend(harness::empty_state(
            "captured approvals to write",
            &approvals_path(&inputs.root),
            "the approval flow recording a capture (record_approval_capture); \
             this panel plans the atomic write, it never invents an approver",
        ));
        if !g.changed.is_empty() {
            lines.push("changed files ready to capture once approved (current SHA-256):".into());
            for file in &g.changed {
                lines.push(format!(
                    "  {file}  {}…",
                    &g.hashes[file][..12.min(g.hashes[file].len())]
                ));
            }
        }
        return lines;
    }
    let writes: Vec<super::ai_custody::ApprovalCaptureWrite> = captured
        .iter()
        .map(|a| super::ai_custody::ApprovalCaptureWrite {
            patch: a.patch.clone(),
            hash: a.hash.clone(),
            approver: a.approver.clone(),
            scope_files: a.scope_files.clone(),
            target_path: target.display().to_string(),
            temp_path: temp.display().to_string(),
            existing_hash: existing_hash.clone(),
            // Overwrite is approved only when the store already
            // holds this same patch's capture (superseding itself);
            // replacing another patch's capture is refused.
            overwrite_approved: !existing_patch.is_empty() && existing_patch == a.patch,
        })
        .collect();
    lines.extend(super::ai_custody::approval_capture_write_lines(&writes));
    lines.push(
        "plan only (per UE-524): executing a ready plan is the approval flow's atomic \
         temp-write/fsync/rename through the harness, never this panel"
            .into(),
    );
    lines
}

// ---------- UE-445 delegation failure-injection harness ----------

fn agent_depth(inputs: &LiveInputs, agent_id: &str) -> usize {
    let mut depth = 0usize;
    let mut current = agent_id.to_string();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    while seen.insert(current.clone()) {
        match inputs
            .nodes
            .iter()
            .find(|n| n.id == current)
            .and_then(|n| n.parent.clone())
        {
            Some(parent) => {
                depth += 1;
                current = parent;
            }
            None => break,
        }
    }
    depth
}

pub fn contract_failure_injection_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let rollback_read = harness::read_jsonl(&super::ai_live_a2a::rollback_path(&inputs.root));
    let tx_with_files = inputs
        .transactions
        .iter()
        .filter(|tx| !tx.files.is_empty())
        .count();
    let max_depth_setting: usize = setting(inputs, "a2a_max_depth")
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);
    let subdelegation_allowed = setting_on(inputs, "a2a_subdelegation", false);
    let mut lines = vec![harness::panel_header(
        "💥 Delegation failure injection (RP-07)",
        &[("live contracts", inputs.contracts.len())],
    )];
    lines.push(format!(
        "settings: subdelegation {}, max depth {} (a2a_subdelegation/a2a_max_depth); \
         rollback evidence: {} recorded inverse step(s), {} transaction(s) with files",
        if subdelegation_allowed { "on" } else { "off" },
        max_depth_setting,
        rollback_read.values.len(),
        tx_with_files
    ));
    if inputs.contracts.is_empty() {
        lines.extend(harness::empty_state(
            "delegation contracts to inject against",
            &failure_injection_path(&inputs.root),
            "a contract proposed in Agents: Contracts; verdicts record here when the \
             signature changes",
        ));
        return lines;
    }
    let mut verdicts: Vec<String> = Vec::new();
    for contract in &inputs.contracts {
        let depth = agent_depth(inputs, &contract.agent_id);
        let budget_cents = if contract.budget.max_cost_cents > 0 {
            contract.budget.max_cost_cents
        } else {
            inputs.policy.budget_cost_cents
        };
        let rollback = if !rollback_read.values.is_empty() {
            format!(
                "inverse steps recorded in a2a-rollback.jsonl ({} step(s))",
                rollback_read.values.len()
            )
        } else if tx_with_files > 0 {
            format!(
                "inverse via edit-transaction rollback ({tx_with_files} transaction(s) with files)"
            )
        } else {
            String::new() // no rollback path exists: engine says UNSAFE
        };
        let probe = super::ai_synthesis::DelegationContract {
            task: format!(
                "{} — {} (agent {})",
                contract.id, contract.title, contract.agent_id
            ),
            budget_cents,
            // The contract id is the real idempotency key deliveries
            // dedupe on; named as such, not invented.
            idempotency_key: contract.id.clone(),
            rollback,
            subdelegation_depth: depth,
        };
        lines.extend(super::ai_synthesis::failure_injection_lines(&probe));
        if depth > max_depth_setting {
            lines.push(format!(
                "  ⚠ settings verdict: depth {depth} exceeds a2a_max_depth {max_depth_setting} \
                 — refused under current settings even where the engine limit passes"
            ));
            verdicts.push(format!("{}:depth-refused", contract.id));
        } else if depth > 0 && !subdelegation_allowed {
            lines.push(format!(
                "  ⚠ settings verdict: agent sits at depth {depth} but a2a_subdelegation is \
                 off — this delegation chain is not authorized by current settings"
            ));
            verdicts.push(format!("{}:subdelegation-off", contract.id));
        } else {
            verdicts.push(format!("{}:within-settings", contract.id));
        }
        if contract.budget.max_cost_cents == 0 {
            lines.push(format!(
                "  note: contract carries no cost budget; injected against the policy \
                 budget {}c instead",
                inputs.policy.budget_cost_cents
            ));
        }
    }
    // Record the verdict set only when it changed (no per-open spam).
    let signature = harness::fnv1a_hex(&verdicts.join("|"));
    let path = failure_injection_path(&inputs.root);
    let prior = harness::read_jsonl(&path);
    if let Some(line) = harness::malformed_line(&prior, &path) {
        lines.push(line);
    }
    let last_signature = prior.values.last().map(|r| s(r, "signature"));
    if last_signature.as_deref() != Some(signature.as_str()) {
        match harness::append_jsonl(
            &path,
            &serde_json::json!({
                "ts": harness::now_unix(),
                "signature": signature,
                "verdicts": verdicts,
            }),
        ) {
            Ok(()) => lines.push(format!(
                "verdict set recorded in {} (signature {signature})",
                path.display()
            )),
            Err(e) => lines.push(format!("⚠ recording verdict set failed: {e}")),
        }
    } else {
        lines.push(format!(
            "verdict set unchanged since last record in {} (signature {signature})",
            path.display()
        ));
    }
    lines
}

// ---------- UE-505 delegation rollback execution plan ----------

pub fn delegation_rollback_plan_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = super::ai_live_a2a::rollback_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut lines = vec![harness::panel_header(
        "⏪ Delegation rollback plan (RP-07)",
        &[
            ("recorded steps", read.values.len()),
            ("contracts", inputs.contracts.len()),
            ("transactions", inputs.transactions.len()),
        ],
    )];
    if let Some(line) = harness::malformed_line(&read, &path) {
        lines.push(line);
    }
    let mut steps: Vec<super::ai_stewardship::RollbackStep> = read
        .values
        .iter()
        .map(|r| super::ai_stewardship::RollbackStep {
            seq: u(r, "seq"),
            action: s(r, "action"),
            inverse: s(r, "inverse"),
            idempotency_key: s(r, "idempotency_key"),
            verified: r.get("verified").and_then(Value::as_bool).unwrap_or(false),
        })
        .collect();
    let recorded = steps.len();
    let mut seq = steps.iter().map(|st| st.seq).max().unwrap_or(0);
    let mut keys: BTreeSet<String> = steps.iter().map(|st| st.idempotency_key.clone()).collect();
    // Inverse steps derived from real approved/applied transactions:
    // the edit ledger can roll these back by file; verification is
    // the transaction's recorded verification, not an assertion.
    let mut derived = 0usize;
    for tx in &inputs.transactions {
        if !matches!(tx.state, TxState::Approved | TxState::Applied) || tx.files.is_empty() {
            continue;
        }
        if !keys.insert(tx.id.clone()) {
            continue;
        }
        seq += 1;
        derived += 1;
        steps.push(super::ai_stewardship::RollbackStep {
            seq,
            action: format!("{}: {} ({})", tx.id, tx.summary, tx.files.join(", ")),
            inverse: format!(
                "roll back transaction {} in the edit ledger, restoring {}",
                tx.id,
                tx.files.join(", ")
            ),
            idempotency_key: tx.id.clone(),
            verified: !tx.verification.is_empty(),
        });
    }
    // Contract plan steps with no recorded inverse: blockers, named.
    let mut unplanned = 0usize;
    for contract in &inputs.contracts {
        for (i, step) in contract.plan_steps.iter().enumerate() {
            let key = format!("{}:step-{}", contract.id, i + 1);
            if !keys.insert(key.clone()) {
                continue;
            }
            seq += 1;
            unplanned += 1;
            steps.push(super::ai_stewardship::RollbackStep {
                seq,
                action: format!("{} plan step {}: {step}", contract.id, i + 1),
                inverse: String::new(),
                idempotency_key: key,
                verified: false,
            });
        }
    }
    lines.push(format!(
        "steps by source: {recorded} recorded in {}, {derived} derived from \
         approved/applied transactions, {unplanned} contract plan step(s) with no \
         recorded inverse",
        path.display()
    ));
    if steps.is_empty() {
        lines.extend(harness::empty_state(
            "delegated steps to roll back",
            &path,
            "delegated steps appending inverse actions as they execute; approved/applied \
             transactions and contract plan steps also surface here",
        ));
        return lines;
    }
    lines.extend(super::ai_stewardship::delegation_rollback_lines(&steps));
    let approval_required = setting_on(inputs, "a2a_approval", true);
    lines.push(format!(
        "gates: contract approval {} (settings a2a_approval) — {}; last test run: \
         {} passed / {} failed (verification evidence, not a rollback guarantee)",
        if approval_required { "on" } else { "off" },
        if approval_required {
            "each inverse step requires human approval before it executes"
        } else {
            "inverse steps may execute without per-step approval under current settings"
        },
        inputs.tests_passed,
        inputs.tests_failed
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // 56-byte message: padding spills into a second block.
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn revision_moves_with_content() {
        let a = revision_of(&sha256_hex(b"one"));
        let b = revision_of(&sha256_hex(b"two"));
        assert_ne!(a, b);
        assert_eq!(a, revision_of(&sha256_hex(b"one")));
    }

    #[test]
    fn stale_detection_covers_drift_and_disappearance() {
        let plan: BTreeMap<String, u64> =
            [("a.rs".into(), 1), ("b.rs".into(), 2), ("c.rs".into(), 3)].into();
        let current: BTreeMap<String, u64> = [("a.rs".into(), 1), ("b.rs".into(), 9)].into();
        assert_eq!(stale_files(&plan, &current), vec!["b.rs", "c.rs"]);
    }

    #[test]
    fn ledger_row_helpers_are_total() {
        let row = serde_json::json!({
            "patch": "p1", "scope_files": ["a.rs", 7, "b.rs"],
            "revisions": {"a.rs": 5, "b.rs": "x"}
        });
        assert_eq!(s(&row, "patch"), "p1");
        assert_eq!(s(&row, "missing"), "");
        assert_eq!(u(&row, "missing"), 0);
        assert_eq!(strs(&row, "scope_files"), vec!["a.rs", "b.rs"]);
        assert_eq!(revision_map(&row).len(), 1);
    }
}
