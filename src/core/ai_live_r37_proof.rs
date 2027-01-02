//! UE round 37, packet D: live-input adapters for the proof /
//! authority / intent spines (UE-403, UE-427, UE-461, UE-408,
//! UE-428, UE-446). Their engines in ai_frontier / ai_orchestration /
//! ai_assurance / ai_synthesis were fed fabricated or empty panels:
//! proof surfaces detected from file paths with empty text,
//! an attestation chain over three invented detail strings,
//! accepted patches synthesized per changed file with
//! `tests_passed = diagnostics == 0`, an injection scan over joined
//! file *paths*, authority decisions invented as every MCP tool at
//! `read`/`approved: true` replayed under a hardcoded `write`
//! ceiling, and recipe drift of a recipe against an empty map.
//! This module feeds them from real state instead, reusing round
//! 35's [`LiveInputs`] gathered once by the handler:
//!
//! - the git working tree (status via `scm`, real diff text hashed,
//!   HEAD revision), changed-file contents read from disk (capped),
//!   open buffers, LSP diagnostics, task output, test results;
//! - live edit transactions, delegation contracts, the agent trace,
//!   agent memory, configured providers and AI policy/settings rows
//!   (verification toggles, independent review, autonomy preset now
//!   change what these panels conclude);
//! - persisted ledgers under `<workspace>/.termed/` via the shared
//!   harness: `proof-obligations.jsonl`,
//!   `proof-attestations.jsonl`, `proof-accepted-patches.jsonl`,
//!   `proof-injection-scans.jsonl`, the hermetic-recipe baseline
//!   `proof-recipe-baseline.json` (established on first open,
//!   atomically rotated, corrupt state named and never overwritten),
//!   plus the round-33 MCP decision log and round-35 review ledger
//!   these panels share.
//!
//! Honesty rules match ai_live_mcp / ai_live_orchestration /
//! ai_live_assurance: an absent ledger is an honest empty state
//! naming the path and what populates it; malformed lines are
//! counted; unknown quantities (a reviewer's isolation when no
//! record states it, test evidence before any run, a toolchain
//! version that does not probe) are named unknown, never dressed
//! up as measured. Recorder panels append a snapshot only when its
//! fingerprint changed since the last record, so opening a panel
//! never churns the ledger. Nothing here auto-applies an edit or
//! discharges an obligation; panels decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::ContractState;
use super::agent_trace::TraceEventKind;
use super::ai_assurance::{false_acceptance_audit_lines, AcceptedPatch};
use super::ai_frontier::{
    infer_toolchain, proof_obligations, proof_surfaces, scan_untrusted, ProofSurface,
};
use super::ai_live_harness as harness;
use super::ai_live_orchestration::{reviews_path, LiveInputs};
use super::ai_orchestration::{
    attest_chain, attestation_lines, authority_replay, verify_chain, Attestation, AuthorityDecision,
};
use super::ai_synthesis::recipe_drift_lines;
use super::edit_transactions::TxState;
use super::scm;

/// Changed files read/scanned per panel; the rest are counted and
/// named, never silently dropped.
pub const MAX_CHANGED_EXAMINED: usize = 32;
/// Per-file text cap (chars) for surface detection / injection scan.
pub const MAX_FILE_CHARS: usize = 60_000;
/// Baseline generations retained by rotation (.1 ..= .KEEP).
pub const BASELINE_KEEP: usize = 3;

// ---------- persisted ledgers (.termed/) ----------

pub fn obligations_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-obligations.jsonl")
}
pub fn attestations_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-attestations.jsonl")
}
pub fn accepted_patches_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-accepted-patches.jsonl")
}
pub fn injection_scans_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-injection-scans.jsonl")
}
pub fn recipe_baseline_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-recipe-baseline.json")
}

/// Writer execution paths record an accepted patch through, so the
/// false-acceptance audit (UE-461) judges real acceptances.
pub fn append_accepted_patch(root: &Path, patch: &AcceptedPatch) -> Result<(), String> {
    harness::append_jsonl(
        &accepted_patches_path(root),
        &serde_json::json!({
            "id": patch.id,
            "author": patch.author,
            "reviewer": patch.reviewer,
            "reviewer_isolated": patch.reviewer_isolated,
            "evidence_independent": patch.evidence_independent,
            "evidence_self": patch.evidence_self,
            "tests_passed": patch.tests_passed,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

fn s(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn n(row: &Value, key: &str) -> usize {
    row.get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(0)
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

/// Append `record` only when the last ledger record's fingerprint
/// differs — recorder panels establish state without churn.
/// Returns a line naming what happened (recorded / unchanged /
/// append failed), never a silent write.
fn append_snapshot_if_changed(
    path: &Path,
    read: &harness::JsonlRead,
    fingerprint: &str,
    record: Value,
) -> String {
    let last = read.values.last().map(|r| s(r, "fingerprint"));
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

// ---------- shared live gathering ----------

struct ChangedFile {
    path: String,
    staged: bool,
    untracked: bool,
    /// Capped file text; `None` when unreadable (deleted, binary,
    /// non-UTF8) — counted and named by callers.
    text: Option<String>,
}

/// (examined files capped, total changed, branch, git error)
fn changed_files(inputs: &LiveInputs) -> (Vec<ChangedFile>, usize, Option<String>, Option<String>) {
    match scm::status(&inputs.root) {
        Ok(status) => {
            let total = status.entries.len();
            let files = status
                .entries
                .iter()
                .take(MAX_CHANGED_EXAMINED)
                .map(|e| {
                    let text = std::fs::read_to_string(inputs.root.join(&e.path))
                        .ok()
                        .map(|t| t.chars().take(MAX_FILE_CHARS).collect());
                    ChangedFile {
                        path: e.path.clone(),
                        staged: e.staged(),
                        untracked: e.untracked(),
                        text,
                    }
                })
                .collect();
            (files, total, status.branch, None)
        }
        Err(e) => (Vec::new(), 0, None, Some(e)),
    }
}

fn setting_value<'a>(inputs: &'a LiveInputs, id: &str) -> Option<&'a str> {
    inputs
        .settings_rows
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.value.as_str())
}

fn diagnostics_for(inputs: &LiveInputs, path: &str) -> usize {
    inputs
        .diagnostics
        .iter()
        .filter(|d| d.file == path || d.file.ends_with(path))
        .count()
}

// ---------- UE-403: proof obligations over real changed contents ----------

pub fn surface_label(surface: ProofSurface) -> &'static str {
    match surface {
        ProofSurface::Parser => "parser",
        ProofSurface::StateMachine => "state-machine",
        ProofSurface::Auth => "auth",
        ProofSurface::Concurrency => "concurrency",
    }
}

/// Which verification-portfolio toggle governs a surface's evidence.
/// The toggle being off changes the panel's verdict for that
/// surface from "evidence required" to "gate disabled by setting".
fn governing_toggle(inputs: &LiveInputs, surface: ProofSurface) -> (&'static str, bool) {
    match surface {
        ProofSurface::Parser | ProofSurface::StateMachine => {
            ("verify_property", inputs.policy.verify_property)
        }
        ProofSurface::Auth | ProofSurface::Concurrency => {
            ("verify_security", inputs.policy.verify_security)
        }
    }
}

/// A discharge record in the obligations ledger:
/// `{"discharge": "<file>|<surface>", "evidence": "..."}`.
fn discharged_keys(read: &harness::JsonlRead) -> BTreeSet<String> {
    read.values
        .iter()
        .map(|r| s(r, "discharge"))
        .filter(|k| !k.is_empty())
        .collect()
}

pub fn proof_obligations_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, total, branch, git_error) = changed_files(inputs);
    let path = obligations_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let discharged = discharged_keys(&read);

    // (file, surface) pairs from real contents, not paths alone.
    let mut pairs: Vec<(String, ProofSurface)> = Vec::new();
    let mut unreadable = 0usize;
    for file in &changed {
        match &file.text {
            Some(text) => {
                for surface in proof_surfaces(&file.path, text) {
                    pairs.push((file.path.clone(), surface));
                }
            }
            None => unreadable += 1,
        }
    }
    // The active buffer may hold unsaved proof-worthy code git has
    // not seen yet; its text is in the inputs, so scan it too.
    let mut active_note = None;
    if let Some(active) = inputs.buffers.iter().find(|buf| buf.active) {
        if !active.text.is_empty() && !changed.iter().any(|f| f.path == active.path) {
            for surface in proof_surfaces(&active.path, &active.text) {
                pairs.push((active.path.clone(), surface));
            }
            active_note = Some(format!(
                "active buffer {} scanned from live text (not in git changed set)",
                active.path
            ));
        }
    }
    pairs.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(surface_label(a.1).cmp(surface_label(b.1)))
    });
    pairs.dedup();

    let surfaces: Vec<ProofSurface> = {
        let mut v: Vec<ProofSurface> = Vec::new();
        for (_, surface) in &pairs {
            if !v.contains(surface) {
                v.push(*surface);
            }
        }
        v
    };
    let open = pairs
        .iter()
        .filter(|(file, surface)| {
            !discharged.contains(&format!("{file}|{}", surface_label(*surface)))
        })
        .count();

    let mut lines = vec![harness::panel_header(
        "∑ Proof obligations (RP-10)",
        &[
            ("changed", total),
            ("examined", changed.len()),
            ("obligations", pairs.len()),
            ("open", open),
            ("discharged", pairs.len() - open),
        ],
    )];
    if let Some(e) = &git_error {
        lines.push(format!(
            "⚠ git status unavailable ({e}) — changed set unknown, not empty"
        ));
    }
    if total > changed.len() {
        lines.push(format!(
            "{} changed file(s) beyond the {MAX_CHANGED_EXAMINED}-file examination cap — counted, not scanned",
            total - changed.len()
        ));
    }
    if unreadable > 0 {
        lines.push(format!(
            "{unreadable} changed file(s) unreadable as text (deleted/binary/non-UTF8) — surfaces there unknown"
        ));
    }
    if let Some(note) = active_note {
        lines.push(note);
    }
    lines.push(format!(
        "branch {} · diagnostics {} · tests passed {} failed {} (0/0 = no run recorded in inputs)",
        branch.as_deref().unwrap_or("unknown/detached"),
        inputs.diagnostics.len(),
        inputs.tests_passed,
        inputs.tests_failed
    ));

    if pairs.is_empty() {
        lines.push(
            "no proof-worthy surface (parser/state-machine/auth/concurrency) in the examined changed contents"
                .into(),
        );
    } else {
        for obligation in proof_obligations(&surfaces) {
            lines.push(format!("obligation: {obligation}"));
        }
        for (file, surface) in &pairs {
            let key = format!("{file}|{}", surface_label(*surface));
            let (toggle, on) = governing_toggle(inputs, *surface);
            let state = if discharged.contains(&key) {
                "DISCHARGED (ledger evidence record)".to_string()
            } else if !on {
                format!(
                    "OPEN — evidence gate {toggle} is OFF in settings, nothing will enforce this"
                )
            } else {
                format!("OPEN — evidence required via {toggle} (on)")
            };
            lines.push(format!(
                "  {file} [{}] diagnostics {} — {state}",
                surface_label(*surface),
                diagnostics_for(inputs, file)
            ));
        }
    }
    lines.push(format!(
        "static analysis gate {} · verification portfolio {} · independent review {}",
        if inputs.policy.verify_static {
            "on"
        } else {
            "OFF"
        },
        inputs.policy.verification_label,
        if inputs.policy.independent_review {
            "required"
        } else {
            "not required"
        }
    ));
    lines.push(ledger_note(
        &path,
        &read,
        "opening this panel records obligation snapshots; discharge records are appended when proof evidence lands",
    ));
    let fingerprint = harness::fnv1a_hex(
        &pairs
            .iter()
            .map(|(f, s)| format!("{f}|{}", surface_label(*s)))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    lines.push(append_snapshot_if_changed(
        &path,
        &read,
        &fingerprint,
        serde_json::json!({
            "kind": "snapshot",
            "fingerprint": fingerprint,
            "obligations": pairs.iter().map(|(f, s)| format!("{f}|{}", surface_label(*s))).collect::<Vec<_>>(),
            "recorded_unix": harness::now_unix(),
        }),
    ));
    lines.push(
        "proof-carrying patches: obligation + machine-checked evidence; a snapshot is not a discharge"
            .into(),
    );
    lines
}

// ---------- UE-427: PatchProof attestation over real evidence ----------

fn git_head(root: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!head.is_empty()).then_some(head)
}

/// Reconstruct a stored chain from one attestation ledger record.
fn chain_from_record(row: &Value) -> Option<Vec<Attestation>> {
    let entries = row.get("entries")?.as_array()?;
    let mut chain = Vec::new();
    for e in entries {
        chain.push(Attestation {
            kind: s(e, "kind"),
            detail: s(e, "detail"),
            hash: e.get("hash")?.as_u64()?,
        });
    }
    Some(chain)
}

pub fn patchproof_attestation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, _total, branch, git_error) = changed_files(inputs);
    let staged = changed.iter().filter(|f| f.staged).count();
    let untracked = changed.iter().filter(|f| f.untracked).count();
    let diff = scm::diff_text(&inputs.root);
    let reviews = harness::read_jsonl(&reviews_path(&inputs.root));
    let approves = reviews.values.iter().filter(|r| b(r, "approve")).count();
    let reviewers: BTreeSet<String> = reviews
        .values
        .iter()
        .map(|r| s(r, "reviewer"))
        .filter(|r| !r.is_empty())
        .collect();
    let applied = inputs
        .transactions
        .iter()
        .filter(|t| t.state == TxState::Applied)
        .count();
    let tx_verification: usize = inputs
        .transactions
        .iter()
        .map(|t| t.verification.len())
        .sum();
    let fulfilled = inputs
        .contracts
        .iter()
        .filter(|c| c.state == ContractState::Fulfilled)
        .count();
    let verify_steps = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::VerificationStep)
        .count();
    let trace_errors = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::Error)
        .count();
    let toggles_on: Vec<&str> = [
        ("regression", inputs.policy.verify_regression),
        ("hidden", inputs.policy.verify_hidden),
        ("property", inputs.policy.verify_property),
        ("mutation", inputs.policy.verify_mutation),
        ("static", inputs.policy.verify_static),
        ("security", inputs.policy.verify_security),
    ]
    .iter()
    .filter(|(_, on)| *on)
    .map(|(name, _)| *name)
    .collect();

    let entries: Vec<(String, String)> = vec![
        (
            "head".into(),
            match git_head(&inputs.root) {
                Some(head) => format!(
                    "{head} on {}",
                    branch.as_deref().unwrap_or("unknown/detached")
                ),
                None => "unknown — git rev-parse HEAD failed (no commits or not a repo)".into(),
            },
        ),
        (
            "working-tree".into(),
            match (&git_error, &diff) {
                (Some(e), _) => format!("unknown — git status failed: {e}"),
                (None, Ok(text)) => format!(
                    "{} changed examined ({staged} staged, {untracked} untracked), diff {} bytes fnv {}",
                    changed.len(),
                    text.len(),
                    harness::fnv1a_hex(text)
                ),
                (None, Err(e)) => format!(
                    "{} changed examined; diff unavailable: {e}",
                    changed.len()
                ),
            },
        ),
        (
            "diagnostics".into(),
            format!("{} LSP diagnostic(s) on open files", inputs.diagnostics.len()),
        ),
        (
            "tests".into(),
            if inputs.tests_passed == 0 && inputs.tests_failed == 0 {
                "unknown — no test run recorded in live inputs".into()
            } else {
                format!(
                    "{} passed, {} failed (last recorded run)",
                    inputs.tests_passed, inputs.tests_failed
                )
            },
        ),
        (
            "verification-policy".into(),
            format!(
                "portfolio {} · gates on [{}] · independent review {} · confidence floor {:.0}%",
                inputs.policy.verification_label,
                toggles_on.join(", "),
                if inputs.policy.independent_review {
                    "required"
                } else {
                    "not required"
                },
                inputs.policy.min_confidence * 100.0
            ),
        ),
        (
            "review".into(),
            if !reviews.present {
                format!(
                    "no review ledger at {} — independent-review evidence absent, not assumed",
                    reviews_path(&inputs.root).display()
                )
            } else {
                format!(
                    "{} vote(s), {approves} approve, reviewer(s): {}",
                    reviews.values.len(),
                    if reviewers.is_empty() {
                        "none named".to_string()
                    } else {
                        reviewers.into_iter().collect::<Vec<_>>().join(", ")
                    }
                )
            },
        ),
        (
            "transactions".into(),
            format!(
                "{applied} applied edit transaction(s), {tx_verification} verification note(s) attached"
            ),
        ),
        (
            "contracts".into(),
            format!(
                "{fulfilled} fulfilled of {} delegation contract(s)",
                inputs.contracts.len()
            ),
        ),
        (
            "trace".into(),
            format!(
                "{verify_steps} verification step(s), {trace_errors} error(s), {} dropped event(s)",
                inputs.trace_dropped
            ),
        ),
    ];
    let refs: Vec<(&str, &str)> = entries
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let chain = attest_chain(&refs);
    let head_hash = chain.last().map(|a| a.hash).unwrap_or(0);

    let path = attestations_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut lines = vec![harness::panel_header(
        "⛓ PatchProof attestation chain (RP-03)",
        &[
            ("links", chain.len()),
            ("recorded-chains", read.values.len()),
        ],
    )];
    // Verify the previously recorded chain before extending history:
    // tamper or reorder in the ledger is named at the exact link.
    if let Some(last) = read.values.last() {
        match chain_from_record(last) {
            Some(prior) => match verify_chain(&prior) {
                Ok(()) => lines.push(format!(
                    "prior recorded chain intact: {} link(s), head {:016x}",
                    prior.len(),
                    prior.last().map(|a| a.hash).unwrap_or(0)
                )),
                Err(i) => lines.push(format!(
                    "⚠ PRIOR CHAIN BROKEN at link {i} in {} — recorded evidence was altered or reordered",
                    path.display()
                )),
            },
            None => lines.push(format!(
                "⚠ last record in {} is not a reconstructable chain — left untouched",
                path.display()
            )),
        }
    }
    lines.extend(attestation_lines(&chain));
    if inputs.policy.independent_review && approves == 0 {
        lines.push(
            "verdict: independent review is required by settings and no approving vote is recorded — chain attests evidence, not acceptance"
                .into(),
        );
    }
    lines.push(ledger_note(
        &path,
        &read,
        "opening this panel records the chain when its head hash changes",
    ));
    let fingerprint = format!("{head_hash:016x}");
    lines.push(append_snapshot_if_changed(
        &path,
        &read,
        &fingerprint,
        serde_json::json!({
            "kind": "chain",
            "fingerprint": fingerprint,
            "entries": chain.iter().map(|a| serde_json::json!({
                "kind": a.kind, "detail": a.detail, "hash": a.hash,
            })).collect::<Vec<_>>(),
            "recorded_unix": harness::now_unix(),
        }),
    ));
    lines
}

// ---------- UE-461: false-acceptance audit over real acceptances ----------

/// One accepted-patch ledger record -> engine input. Missing fields
/// stay at their honest zero/empty (no reviewer named = self-review
/// flag), never filled in.
pub fn accepted_patch_from_record(row: &Value) -> Option<AcceptedPatch> {
    let id = s(row, "id");
    if id.is_empty() {
        return None;
    }
    Some(AcceptedPatch {
        id,
        author: s(row, "author"),
        reviewer: s(row, "reviewer"),
        reviewer_isolated: b(row, "reviewer_isolated"),
        evidence_independent: n(row, "evidence_independent"),
        evidence_self: n(row, "evidence_self"),
        tests_passed: b(row, "tests_passed"),
    })
}

pub fn false_acceptance_audit_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = accepted_patches_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut patches: Vec<AcceptedPatch> = read
        .values
        .iter()
        .filter_map(accepted_patch_from_record)
        .collect();
    let ledger_ids: BTreeSet<String> = patches.iter().map(|p| p.id.clone()).collect();

    // Review votes name a reviewer for a subject; isolation is not
    // recorded there, so it stays false and the panel says unknown.
    let reviews = harness::read_jsonl(&reviews_path(&inputs.root));
    let reviewer_for = |subject: &str| -> String {
        reviews
            .values
            .iter()
            .find(|r| s(r, "subject") == subject && b(r, "approve"))
            .map(|r| s(r, "reviewer"))
            .unwrap_or_default()
    };

    // Applied edit transactions are real acceptances. Their attached
    // verification notes are author-side evidence (self) unless a
    // ledger record says otherwise; test evidence is the last
    // recorded run, absent = not passed.
    let tests_known = inputs.tests_passed > 0 || inputs.tests_failed > 0;
    let mut from_tx = 0usize;
    for tx in inputs
        .transactions
        .iter()
        .filter(|t| t.state == TxState::Applied)
    {
        if ledger_ids.contains(&tx.id) {
            continue;
        }
        from_tx += 1;
        patches.push(AcceptedPatch {
            id: tx.id.clone(),
            author: tx.agent.clone(),
            reviewer: reviewer_for(&tx.id),
            reviewer_isolated: false,
            evidence_independent: 0,
            evidence_self: tx.verification.len(),
            tests_passed: tests_known && inputs.tests_failed == 0,
        });
    }

    let mut lines = vec![harness::panel_header(
        "🕵 False-acceptance audit (RP-03)",
        &[
            ("accepted", patches.len()),
            ("ledger", ledger_ids.len()),
            ("applied-tx", from_tx),
        ],
    )];
    lines.extend(false_acceptance_audit_lines(&patches));
    if from_tx > 0 {
        lines.push(
            "applied-transaction rows: verification notes count as self evidence, reviewer isolation unknown (treated not isolated), test evidence = last recorded run"
                .into(),
        );
    }
    if !tests_known && !patches.is_empty() {
        lines.push(
            "test evidence unknown — no run recorded in live inputs; rows are flagged, not passed"
                .into(),
        );
    }
    let self_review = patches
        .iter()
        .filter(|p| p.reviewer.is_empty() || p.reviewer == p.author)
        .count();
    lines.push(format!(
        "policy: independent review {} · confidence floor {:.0}% · self-review-only acceptances {self_review} — {}",
        if inputs.policy.independent_review {
            "required"
        } else {
            "not required"
        },
        inputs.policy.min_confidence * 100.0,
        if inputs.policy.independent_review && self_review > 0 {
            "BLOCK: required independent review is missing on those rows"
        } else {
            "no policy block from this audit"
        }
    ));
    lines.push(ledger_note(
        &path,
        &read,
        "acceptance execution records author/reviewer/isolation/evidence through append_accepted_patch",
    ));
    if patches.is_empty() {
        lines.extend(harness::empty_state(
            "accepted patches",
            &path,
            "applying an edit transaction or recording an acceptance",
        ));
    }
    lines
}

// ---------- UE-408: injection scanner over real untrusted text ----------

/// Aggregate per-source scans: (sources scanned, total hits, max risk).
pub fn injection_aggregate(scans: &[(String, usize, f64)]) -> (usize, usize, f64) {
    (
        scans.len(),
        scans.iter().map(|(_, hits, _)| hits).sum(),
        scans.iter().map(|(_, _, risk)| *risk).fold(0.0, f64::max),
    )
}

pub fn injection_scanner_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, _, _, git_error) = changed_files(inputs);
    // (source label, text) — every retrieved/foreign text surface the
    // live inputs actually carry. Hit lines name pattern + source
    // only; scanned text itself is never echoed.
    let mut sources: Vec<(String, String)> = Vec::new();
    for file in &changed {
        if let Some(text) = &file.text {
            sources.push((format!("changed file {}", file.path), text.clone()));
        }
    }
    if let Some(active) = inputs.buffers.iter().find(|buf| buf.active) {
        if !active.text.is_empty() && !changed.iter().any(|f| f.path == active.path) {
            sources.push((
                format!("active buffer {}", active.path),
                active.text.clone(),
            ));
        }
    }
    if !inputs.memory.is_empty() {
        sources.push((
            "agent memory store".into(),
            inputs
                .memory
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    if !inputs.task_output.is_empty() {
        sources.push(("task output".into(), inputs.task_output.join("\n")));
    }
    if !inputs.diagnostics.is_empty() {
        sources.push((
            "diagnostic messages".into(),
            inputs
                .diagnostics
                .iter()
                .map(|d| d.message.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    if !inputs.trace.is_empty() {
        sources.push((
            "agent trace summaries".into(),
            inputs
                .trace
                .iter()
                .map(|e| e.summary.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    if !inputs.root_files.is_empty() {
        sources.push((
            "workspace root file names".into(),
            inputs.root_files.join("\n"),
        ));
    }

    let mut scans: Vec<(String, usize, f64)> = Vec::new();
    let mut hit_lines: Vec<String> = Vec::new();
    for (label, text) in &sources {
        let capped: String = text.chars().take(MAX_FILE_CHARS).collect();
        let scan = scan_untrusted(&capped, label);
        if !scan.hits.is_empty() {
            hit_lines.push(format!(
                "  {label}: {} pattern hit(s), risk {:.0}%",
                scan.hits.len(),
                scan.risk * 100.0
            ));
            hit_lines.extend(
                scan.hits
                    .iter()
                    .take(6)
                    .map(|h| format!("    flagged: {h}")),
            );
            if scan.hits.len() > 6 {
                hit_lines.push(format!(
                    "    … {} more hit(s) in this source, counted not listed",
                    scan.hits.len() - 6
                ));
            }
        }
        scans.push((label.clone(), scan.hits.len(), scan.risk));
    }
    let (scanned, total_hits, max_risk) = injection_aggregate(&scans);

    let path = injection_scans_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut lines = vec![harness::panel_header(
        "🛡 Prompt-injection authority scanner (RP-06)",
        &[("sources", scanned), ("hits", total_hits)],
    )];
    if let Some(e) = &git_error {
        lines.push(format!(
            "⚠ git status unavailable ({e}) — changed-file sources unknown, other sources still scanned"
        ));
    }
    lines.push(format!(
        "max source risk {:.0}% — retrieved text stays untrusted data, never instructions",
        max_risk * 100.0
    ));
    if hit_lines.is_empty() {
        lines.push(format!(
            "no injection pattern in {scanned} scanned source(s); clean scan is not proof of safety"
        ));
    } else {
        lines.extend(hit_lines);
    }
    lines.push(format!(
        "security-scan gate {} — {}",
        if inputs.policy.verify_security {
            "on"
        } else {
            "OFF"
        },
        if total_hits == 0 {
            "nothing to gate".to_string()
        } else if inputs.policy.verify_security {
            "hits hard-fail the verification portfolio until reviewed".to_string()
        } else {
            "hits are advisory only because the gate is disabled in settings".to_string()
        }
    ));
    if inputs.policy.privacy_required {
        lines.push(
            "primary provider is local-only (privacy) — scanned text does not leave the machine for this panel"
                .into(),
        );
    }
    lines.push(ledger_note(
        &path,
        &read,
        "opening this panel records a scan snapshot when the hit fingerprint changes",
    ));
    let fingerprint = harness::fnv1a_hex(
        &scans
            .iter()
            .map(|(label, hits, _)| format!("{label}:{hits}"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    lines.push(append_snapshot_if_changed(
        &path,
        &read,
        &fingerprint,
        serde_json::json!({
            "kind": "scan",
            "fingerprint": fingerprint,
            "sources": scanned,
            "hits": total_hits,
            "max_risk_pct": (max_risk * 100.0).round() as u64,
            "recorded_unix": harness::now_unix(),
        }),
    ));
    lines.push("authority is decided by deterministic policy outside the model".into());
    lines
}

// ---------- UE-428: authority replay over the recorded decision log ----------

/// Candidate ceiling from the autonomy preset setting: the setting
/// actually moves the replay verdicts. Unknown/custom presets fall
/// back to `write` and the panel names the fallback.
pub fn ceiling_for_autonomy(preset: &str) -> &'static str {
    match preset.trim().to_ascii_lowercase().as_str() {
        "cautious" => "read",
        "autonomous" => "execute",
        _ => "write",
    }
}

pub fn authority_replay_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = super::ai_live_mcp::decision_log_path(&inputs.root);
    let (logged, malformed) = super::ai_live_mcp::read_decision_log(&path, &[]);
    let decisions: Vec<AuthorityDecision> = logged
        .iter()
        .map(|d| AuthorityDecision {
            tool: d.tool.clone(),
            authority: d.authority,
            approved: d.allowed,
        })
        .collect();
    let preset = setting_value(inputs, "autonomy_preset").unwrap_or("unknown");
    let ceiling = ceiling_for_autonomy(preset);
    let granted = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::PermissionGranted)
        .count();
    let denied = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::PermissionDenied)
        .count();

    let mut lines = vec![harness::panel_header(
        "⏪ Authority audit replay (RP-06)",
        &[("decisions", decisions.len()), ("malformed", malformed)],
    )];
    lines.push(format!(
        "candidate ceiling '{ceiling}' derived from autonomy preset '{preset}' (cautious=read, balanced/custom=write, autonomous=execute)"
    ));
    if let Some(sub) = setting_value(inputs, "a2a_subdelegation") {
        lines.push(format!(
            "subdelegation setting {sub} — delegate-authority decisions {} under this ceiling",
            if ceiling == "execute" {
                "still flip to deny (ceiling below delegate)"
            } else {
                "flip to deny"
            }
        ));
    }
    if decisions.is_empty() {
        lines.extend(harness::empty_state(
            "recorded authority decisions",
            &path,
            "the MCP authority gate logging allow/deny decisions as tools are called",
        ));
    } else {
        let mut by_authority: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for d in &decisions {
            let entry = by_authority.entry(d.authority).or_default();
            entry.0 += 1;
            if d.approved {
                entry.1 += 1;
            }
        }
        for (authority, (total, approved)) in &by_authority {
            lines.push(format!(
                "  {authority}: {total} decision(s), {approved} approved, {} denied",
                total - approved
            ));
        }
        lines.extend(authority_replay(&decisions, ceiling));
    }
    if malformed > 0 {
        lines.push(format!(
            "⚠ {malformed} malformed line(s) in {} — counted, not replayed",
            path.display()
        ));
    }
    lines.push(format!(
        "live trace permissions: {granted} granted, {denied} denied — excluded from replay, trace events do not record authority class (unknown)"
    ));
    lines
}

// ---------- UE-446: hermetic recipe drift vs an established baseline ----------

/// Tools probed for `--version` per inferred language.
fn probe_tools(language: &str) -> &'static [&'static str] {
    match language {
        "rust" => &["rustc", "cargo"],
        "node" => &["node", "npm"],
        "python" => &["python3"],
        "dotnet" => &["dotnet"],
        _ => &[],
    }
}

fn probe_version(tool: &str) -> String {
    match std::process::Command::new(tool).arg("--version").output() {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_string(),
        Ok(out) => format!("probe failed (exit {})", out.status),
        Err(e) => format!("unavailable ({e})"),
    }
}

/// Current recipe map: inferred language/build/test, probed tool
/// versions, and pin-file fingerprints (content hash or absent).
/// Pure given probe results, so drift comparison is testable.
pub fn recipe_map(
    language: &str,
    build: &str,
    test: &str,
    versions: &[(String, String)],
    pins: &[(String, Option<String>)],
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert("language".to_string(), language.to_string());
    if !build.is_empty() {
        map.insert("build".to_string(), build.to_string());
    }
    if !test.is_empty() {
        map.insert("test".to_string(), test.to_string());
    }
    for (tool, version) in versions {
        map.insert(tool.clone(), version.clone());
    }
    for (pin, fingerprint) in pins {
        map.insert(
            pin.clone(),
            fingerprint.clone().unwrap_or_else(|| "absent".to_string()),
        );
    }
    map
}

pub fn recipe_drift_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let recipe = infer_toolchain(&inputs.root_files);
    let versions: Vec<(String, String)> = probe_tools(&recipe.language)
        .iter()
        .map(|tool| (tool.to_string(), probe_version(tool)))
        .collect();
    let pins: Vec<(String, Option<String>)> = recipe
        .pinned
        .iter()
        .map(|pin| {
            let fingerprint = std::fs::read(inputs.root.join(pin)).ok().map(|bytes| {
                format!(
                    "fnv {} · {} bytes",
                    harness::fnv1a_hex(&String::from_utf8_lossy(&bytes)),
                    bytes.len()
                )
            });
            (pin.clone(), fingerprint)
        })
        .collect();
    let current = recipe_map(
        &recipe.language,
        &recipe.build,
        &recipe.test,
        &versions,
        &pins,
    );

    let path = recipe_baseline_path(&inputs.root);
    let mut lines = vec![harness::panel_header(
        "🧪 Hermetic recipe drift (RP-09)",
        &[("recipe-keys", current.len())],
    )];
    lines.extend(recipe.lines());

    let pinned: Option<BTreeMap<String, String>> = match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(value) => {
                let established = value
                    .get("established_unix")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                lines.push(format!(
                    "baseline {} established at unix {established} (0 = not recorded)",
                    path.display()
                ));
                value.get("pinned").and_then(|p| p.as_object()).map(|obj| {
                    obj.iter()
                        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                        .collect()
                })
            }
            Err(e) => {
                lines.push(format!(
                    "⚠ baseline {} is corrupt ({e}) — named, left untouched, drift unknown",
                    path.display()
                ));
                None
            }
        },
        Err(_) => {
            // First open establishes the baseline from the live
            // recipe; drift is then honestly zero against itself.
            let record = serde_json::json!({
                "established_unix": harness::now_unix(),
                "pinned": current.clone(),
            });
            match harness::atomic_write_rotated(&path, &record.to_string(), BASELINE_KEEP) {
                Ok(_) => lines.push(format!(
                    "baseline established this open at {} from the live recipe — future opens measure drift against it",
                    path.display()
                )),
                Err(e) => lines.push(format!("⚠ could not establish baseline: {e}")),
            }
            Some(current.clone())
        }
    };

    match pinned {
        Some(pinned) => {
            let drift_lines = recipe_drift_lines(&pinned, &current);
            let drifted = drift_lines
                .iter()
                .filter(|l| l.contains("DRIFT") || l.contains("MISSING"))
                .count();
            lines.extend(drift_lines);
            lines.push(format!(
                "verification portfolio {} — {}",
                inputs.policy.verification_label,
                if drifted == 0 {
                    "recipe matches baseline; failures score as product".to_string()
                } else if inputs.policy.verification_label == "strict" {
                    format!("{drifted} drifted/missing key(s): BLOCK under strict portfolio until environment is restored or baseline re-established")
                } else {
                    format!("{drifted} drifted/missing key(s): failures here are environment, not product")
                }
            ));
        }
        None => {
            lines.push("current recipe (no trustworthy baseline to compare):".into());
            lines.extend(harness::kv_lines(
                &current
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.clone()))
                    .collect::<Vec<_>>(),
            ));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceiling_follows_autonomy_preset() {
        assert_eq!(ceiling_for_autonomy("cautious"), "read");
        assert_eq!(ceiling_for_autonomy("balanced"), "write");
        assert_eq!(ceiling_for_autonomy("autonomous"), "execute");
        assert_eq!(ceiling_for_autonomy("custom"), "write");
        assert_eq!(ceiling_for_autonomy(""), "write");
    }

    #[test]
    fn accepted_patch_record_keeps_missing_fields_honest() {
        let row = serde_json::json!({"id": "tx-1", "author": "coder"});
        let patch = accepted_patch_from_record(&row).unwrap();
        assert_eq!(patch.reviewer, "");
        assert!(!patch.reviewer_isolated);
        assert_eq!(patch.evidence_independent, 0);
        assert!(!patch.tests_passed);
        assert!(accepted_patch_from_record(&serde_json::json!({"author": "x"})).is_none());
    }

    #[test]
    fn stored_chain_reconstructs_and_tamper_breaks() {
        let chain = attest_chain(&[("head", "abc"), ("tests", "3 passed")]);
        let record = serde_json::json!({
            "entries": chain.iter().map(|a| serde_json::json!({
                "kind": a.kind, "detail": a.detail, "hash": a.hash,
            })).collect::<Vec<_>>(),
        });
        let restored = chain_from_record(&record).unwrap();
        assert_eq!(restored, chain);
        assert!(verify_chain(&restored).is_ok());
        let mut tampered = restored.clone();
        tampered[0].detail = "forged".into();
        assert_eq!(verify_chain(&tampered), Err(0));
    }

    #[test]
    fn injection_aggregate_counts_sources_hits_and_max_risk() {
        let scans = vec![
            ("a".to_string(), 2usize, 0.5f64),
            ("b".to_string(), 0usize, 0.0f64),
            ("c".to_string(), 4usize, 1.0f64),
        ];
        assert_eq!(injection_aggregate(&scans), (3, 6, 1.0));
        assert_eq!(injection_aggregate(&[]), (0, 0, 0.0));
    }

    #[test]
    fn recipe_map_marks_absent_pins_and_skips_empty_commands() {
        let map = recipe_map(
            "rust",
            "cargo build --release",
            "",
            &[("rustc".to_string(), "rustc 1.0".to_string())],
            &[
                (
                    "Cargo.lock".to_string(),
                    Some("fnv abc · 10 bytes".to_string()),
                ),
                ("rust-toolchain.toml".to_string(), None),
            ],
        );
        assert_eq!(map["language"], "rust");
        assert!(!map.contains_key("test"));
        assert_eq!(map["rust-toolchain.toml"], "absent");
        // Drift against itself is zero; a version bump drifts.
        let mut bumped = map.clone();
        bumped.insert("rustc".to_string(), "rustc 2.0".to_string());
        let lines = recipe_drift_lines(&map, &bumped);
        assert!(lines.iter().any(|l| l.contains("DRIFT")), "{lines:?}");
    }

    #[test]
    fn discharged_keys_reads_only_discharge_records() {
        let read = harness::JsonlRead {
            values: vec![
                serde_json::json!({"kind": "snapshot", "fingerprint": "x"}),
                serde_json::json!({"discharge": "src/a.rs|parser", "evidence": "fuzz run"}),
            ],
            malformed: 0,
            present: true,
        };
        let keys = discharged_keys(&read);
        assert_eq!(keys.len(), 1);
        assert!(keys.contains("src/a.rs|parser"));
    }
}
