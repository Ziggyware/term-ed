//! UE round 37 packet B: live-input adapters for the context spines
//! (UE-404, 426, 441, 442, 462, 482, 483, 502, 521, 522, 523, 525,
//! 527). Their engines (ai_frontier / ai_orchestration /
//! ai_synthesis / ai_assurance / ai_governance / ai_stewardship /
//! ai_custody) were fed fabricated token counts (`400 + i * 50`,
//! flat `120`), invented values, empty `&[]` feeds, or a single
//! invented working-tree evidence row. This module feeds them from
//! real state instead:
//!
//! - open buffers (dirty/version/selection), LSP diagnostics, the
//!   git working tree (`scm::status`, HEAD rev), agent memory,
//!   contracts, transactions, the agent trace, test results, and
//!   AI policy settings (context budget chars -> token budget,
//!   verification portfolio gates evidence kinds, autonomy label
//!   names turn-outcome strategies);
//! - a bounded source scan (src/ + docs/) for architecture edges,
//!   doc claims and blast-radius callers — occurrences counted in
//!   the real files, never estimated;
//! - persisted ledgers under `<workspace>/.termed/`:
//!   `context-claims.jsonl` (revision-pinned claim snapshots),
//!   `context-packs.jsonl` (compiled packs the value/citation
//!   audits score), `context-turn-outcomes.jsonl` (recorded turns),
//!   `context-provenance.jsonl` (HEAD snapshots for invalidation),
//!   `context-doc-verifications.jsonl` (doc-claim verifications).
//!
//! Token counts are estimates from real byte sizes (bytes/4) and
//! are labeled estimates; claim "value" is a named heuristic
//! ranking (active/dirty/diagnostic-bearing first), not a
//! measurement. Absent ledgers are honest empty states; opening a
//! recorder panel establishes its baseline snapshot (rounds 33-36
//! precedent), deduplicated by content hash so re-opening never
//! churns. Malformed ledger lines are counted and named.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::agent_roster::ContractState;
use super::agent_trace::TraceEventKind;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::edit_transactions::TxState;
use super::scm;

// ---------- ledger paths ----------

pub fn claims_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-claims.jsonl")
}
pub fn packs_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-packs.jsonl")
}
pub fn turn_outcomes_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-turn-outcomes.jsonl")
}
pub fn provenance_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-provenance.jsonl")
}
pub fn doc_verifications_path(root: &Path) -> PathBuf {
    harness::store_path(root, "context-doc-verifications.jsonl")
}

// ---------- small live helpers ----------

/// Token estimate from a real byte count (bytes/4, min 1). Labeled
/// an estimate wherever a panel shows it.
pub fn est_tokens(bytes: u64) -> usize {
    ((bytes / 4) as usize).max(1)
}

/// Context token budget from the live AI setting (budget chars);
/// changing the setting changes every compile/compress/refresh.
fn token_budget(inputs: &LiveInputs) -> usize {
    (inputs.policy.context_budget_chars / 4).max(256)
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
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn head_rev(root: &Path) -> String {
    git_out(root, &["rev-parse", "--short", "HEAD"])
        .unwrap_or_else(|| "unknown (no git HEAD)".into())
}

/// Content revision of a workspace file: FNV of up to 512 KiB plus
/// length. Missing/unreadable files are named, never hashed as "".
fn file_rev(root: &Path, rel: &str) -> String {
    let path = root.join(rel);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let cap = bytes.len().min(512 * 1024);
            let text = String::from_utf8_lossy(&bytes[..cap]);
            format!("{}:{}", harness::fnv1a_hex(&text), bytes.len())
        }
        Err(_) => "missing".into(),
    }
}

fn file_bytes(root: &Path, rel: &str) -> u64 {
    std::fs::metadata(root.join(rel))
        .map(|m| m.len())
        .unwrap_or(0)
}

/// Changed paths from the real git working tree; Err names why not.
fn changed_files(inputs: &LiveInputs) -> Result<Vec<String>, String> {
    scm::status(&inputs.root).map(|s| s.entries.iter().map(|e| e.path.clone()).collect())
}

fn diag_counts(inputs: &LiveInputs) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for d in &inputs.diagnostics {
        *out.entry(d.file.clone()).or_default() += 1;
    }
    out
}

fn s(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}
fn u(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}
fn b(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn ledger_notes(read: &harness::JsonlRead, path: &Path, lines: &mut Vec<String>) {
    if let Some(m) = harness::malformed_line(read, path) {
        lines.push(m);
    }
}

/// Append `record` unless the ledger's last row carries the same
/// `hash`. Returns a note line describing what happened.
fn append_deduped(path: &Path, record: &Value, what: &str) -> String {
    let read = harness::read_jsonl(path);
    if let Some(last) = read.values.last() {
        if s(last, "hash") == s(record, "hash") && !s(record, "hash").is_empty() {
            return format!(
                "{what}: unchanged since last snapshot ({} row(s) in {})",
                read.values.len(),
                path.display()
            );
        }
    }
    match harness::append_jsonl(path, record) {
        Ok(()) => format!("{what}: snapshot recorded in {}", path.display()),
        Err(e) => format!("{what}: could not record snapshot: {e}"),
    }
}

// ---------- shared claim set (compiler/compression/value/citations) ----------

struct Claim {
    id: String,
    text: String,
    source: String,
    tokens: usize,
    value: f64,
    stale: bool,
}

/// Latest pinned revision per claim id from the claims ledger.
fn pinned_revs(inputs: &LiveInputs) -> BTreeMap<String, String> {
    let read = harness::read_jsonl(&claims_path(&inputs.root));
    let mut out = BTreeMap::new();
    for row in &read.values {
        if let Some(claims) = row.get("claims").and_then(Value::as_array) {
            for c in claims {
                out.insert(s(c, "id"), s(c, "pinned_rev"));
            }
        }
    }
    out
}

/// Live claims: open buffers, changed files not open, diagnostics
/// per file, agent-memory entries, contracts. Value is a heuristic
/// ranking (active > dirty > diagnostic-bearing > changed > memory),
/// stale = pinned snapshot rev differs from the file's current rev.
fn live_claims(inputs: &LiveInputs) -> (Vec<Claim>, Option<String>) {
    let diags = diag_counts(inputs);
    let pinned = pinned_revs(inputs);
    let mut claims: Vec<Claim> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push = |claims: &mut Vec<Claim>, c: Claim| {
        if seen.insert(c.id.clone()) {
            claims.push(c);
        }
    };
    for buf in &inputs.buffers {
        if buf.path.is_empty() {
            continue;
        }
        let bytes = if buf.active && !buf.text.is_empty() {
            buf.text.len() as u64
        } else {
            file_bytes(&inputs.root, &buf.path)
        };
        let d = diags.get(&buf.path).copied().unwrap_or(0);
        let mut value = 0.55;
        if buf.active {
            value += 0.25;
        }
        if buf.dirty {
            value += 0.1;
        }
        value += (d as f64 * 0.02).min(0.1);
        let id = format!("buffer:{}", buf.path);
        let stale = pinned
            .get(&id)
            .is_some_and(|p| *p != file_rev(&inputs.root, &buf.path) && !buf.dirty);
        push(
            &mut claims,
            Claim {
                text: format!(
                    "open buffer {} ({} lines{}{})",
                    buf.path,
                    buf.lines,
                    if buf.dirty { ", dirty" } else { "" },
                    if d > 0 {
                        format!(", {d} diagnostic(s)")
                    } else {
                        String::new()
                    }
                ),
                source: format!("{}@v{}", buf.path, buf.version),
                tokens: est_tokens(bytes),
                value: value.min(1.0),
                stale,
                id,
            },
        );
    }
    let changed = changed_files(inputs);
    let git_note = changed.as_ref().err().cloned();
    if let Ok(changed) = &changed {
        for path in changed {
            let d = diags.get(path).copied().unwrap_or(0);
            let id = format!("changed:{path}");
            let stale = pinned
                .get(&id)
                .is_some_and(|p| *p != file_rev(&inputs.root, path));
            push(
                &mut claims,
                Claim {
                    text: format!("changed file {path}"),
                    source: format!("{path}@working-tree"),
                    tokens: est_tokens(file_bytes(&inputs.root, path)),
                    value: (0.7 + (d as f64 * 0.02).min(0.1)).min(1.0),
                    stale,
                    id,
                },
            );
        }
    }
    for (file, count) in &diags {
        let msgs: Vec<&str> = inputs
            .diagnostics
            .iter()
            .filter(|d| &d.file == file)
            .take(3)
            .map(|d| d.message.as_str())
            .collect();
        push(
            &mut claims,
            Claim {
                id: format!("diagnostics:{file}"),
                text: format!("{count} diagnostic(s) in {file}: {}", msgs.join("; ")),
                source: format!("lsp:{file}"),
                tokens: est_tokens(msgs.join(" ").len() as u64 + 64),
                value: 0.85,
                stale: false,
            },
        );
    }
    for (i, m) in inputs.memory.iter().enumerate() {
        push(
            &mut claims,
            Claim {
                id: format!("memory:{i}:{}", harness::fnv1a_hex(&m.text)),
                text: format!(
                    "{} memory by {}: {}",
                    m.kind.title(),
                    m.author,
                    truncate(&m.text, 120)
                ),
                source: format!("agent-memory:{}", m.kind.title()),
                tokens: est_tokens(m.text.len() as u64),
                value: 0.6,
                stale: false,
            },
        );
    }
    for c in &inputs.contracts {
        push(
            &mut claims,
            Claim {
                id: format!("contract:{}", c.id),
                text: format!("contract {} ({})", c.title, c.state.title()),
                source: format!("contract:{}", c.agent_id),
                tokens: est_tokens((c.title.len() + c.plan_steps.join(" ").len()) as u64),
                value: 0.65,
                stale: matches!(
                    c.state,
                    ContractState::Breached(_) | ContractState::Rejected(_)
                ),
            },
        );
    }
    (claims, git_note)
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

/// Record the current claim set as the pinned-revision snapshot and
/// as a compiled pack (deduped by content hash). Returns notes.
fn record_claim_snapshot(inputs: &LiveInputs, claims: &[Claim]) -> Vec<String> {
    let rows: Vec<Value> = claims
        .iter()
        .map(|c| {
            let file =
                c.id.split_once(':')
                    .map(|(_, rest)| rest.to_string())
                    .unwrap_or_default();
            json!({
                "id": c.id, "file": file, "text": c.text, "source": c.source,
                "tokens": c.tokens, "value": c.value,
                "pinned_rev": if file.contains('.') || file.contains('/') {
                    file_rev(&inputs.root, &file)
                } else { String::new() },
            })
        })
        .collect();
    let hash = harness::fnv1a_hex(&serde_json::to_string(&rows).unwrap_or_default());
    let mut notes = vec![append_deduped(
        &claims_path(&inputs.root),
        &json!({"ts": harness::now_unix(), "head": head_rev(&inputs.root), "hash": hash, "claims": rows}),
        "claim snapshot",
    )];
    let pack_rows: Vec<Value> = claims
        .iter()
        .map(|c| json!({"id": c.id, "text": c.text, "source": c.source, "tokens": c.tokens, "stale": c.stale}))
        .collect();
    let pack_hash = harness::fnv1a_hex(&serde_json::to_string(&pack_rows).unwrap_or_default());
    notes.push(append_deduped(
        &packs_path(&inputs.root),
        &json!({"ts": harness::now_unix(), "hash": pack_hash, "budget_tokens": token_budget(inputs), "claims": pack_rows}),
        "context pack",
    ));
    notes
}

fn header(inputs: &LiveInputs, title: &str, counts: &[(&str, usize)]) -> Vec<String> {
    vec![
        harness::panel_header(title, counts),
        format!(
            "root {} · HEAD {} · context budget {} token(s) (est., from budget-chars setting) · autonomy {}",
            inputs.root.display(),
            head_rev(&inputs.root),
            token_budget(inputs),
            inputs.policy.autonomy_label
        ),
    ]
}

// ---------- UE-404 context compiler / UE-442 compression ----------

pub fn context_compiler_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, git_note) = live_claims(inputs);
    let budget = token_budget(inputs);
    let items: Vec<super::ai_frontier::ContextItem> = claims
        .iter()
        .map(|c| super::ai_frontier::ContextItem {
            id: c.id.clone(),
            tokens: c.tokens,
            value: c.value,
            provenance: c.source.clone(),
            stale: c.stale,
        })
        .collect();
    let compiled = super::ai_frontier::compile_context(&items, budget);
    let mut lines = header(
        inputs,
        "context compiler (live)",
        &[
            ("claims", claims.len()),
            ("kept", compiled.kept.len()),
            ("dropped", compiled.dropped.len()),
        ],
    );
    lines.push("tokens are byte-size estimates (bytes/4); value is a heuristic ranking (active/dirty/diagnostic-bearing first)".into());
    if let Some(e) = git_note {
        lines.push(format!(
            "git working tree unavailable: {e} — changed-file claims omitted, not invented"
        ));
    }
    if claims.is_empty() {
        lines.extend(harness::empty_state(
            "context claims (no open buffers, changes, diagnostics, memory or contracts)",
            &claims_path(&inputs.root),
            "opening buffers, editing files, or recording agent memory",
        ));
        return lines;
    }
    lines.extend(compiled.lines(budget));
    lines.extend(compiled.kept.iter().take(20).cloned());
    if compiled.kept.len() > 20 {
        lines.push(format!("… {} more kept claim(s)", compiled.kept.len() - 20));
    }
    lines.extend(record_claim_snapshot(inputs, &claims));
    lines
}

pub fn context_compression_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, git_note) = live_claims(inputs);
    let budget = token_budget(inputs);
    let engine_claims: Vec<super::ai_synthesis::ContextClaim> = claims
        .iter()
        .map(|c| super::ai_synthesis::ContextClaim {
            text: c.text.clone(),
            source: c.source.clone(),
            tokens: c.tokens,
            value: c.value,
            stale: c.stale,
        })
        .collect();
    let mut lines = header(
        inputs,
        "context compression (live)",
        &[("claims", claims.len())],
    );
    lines.push("tokens are byte-size estimates (bytes/4); value is a heuristic ranking".into());
    if let Some(e) = git_note {
        lines.push(format!("git working tree unavailable: {e}"));
    }
    if claims.is_empty() {
        lines.extend(harness::empty_state(
            "context claims to compress",
            &packs_path(&inputs.root),
            "opening buffers, editing files, or recording agent memory",
        ));
        return lines;
    }
    lines.extend(super::ai_synthesis::compress_context(
        &engine_claims,
        budget,
    ));
    lines.extend(record_claim_snapshot(inputs, &claims));
    lines
}

// ---------- UE-426 provenance graph ----------

pub fn context_provenance_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let head = head_rev(&inputs.root);
    let path = provenance_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let prev_head = read.values.last().map(|r| s(r, "head")).unwrap_or_default();
    let (claims, git_note) = live_claims(inputs);
    let mut engine: Vec<super::ai_orchestration::ProvenanceClaim> =
        vec![super::ai_orchestration::ProvenanceClaim {
            id: "head".into(),
            text: format!("HEAD {head}"),
            evidence_rev: head.clone(),
            depends_on: vec![],
        }];
    for c in &claims {
        let depends = if c.id.starts_with("diagnostics:") || c.id.starts_with("changed:") {
            vec!["head".to_string()]
        } else {
            vec![]
        };
        engine.push(super::ai_orchestration::ProvenanceClaim {
            id: c.id.clone(),
            text: truncate(&c.text, 100),
            evidence_rev: if c.stale {
                prev_head.clone()
            } else {
                head.clone()
            },
            depends_on: depends,
        });
    }
    // Invalidate the previous HEAD only when it actually moved.
    let invalidated = if !prev_head.is_empty() && prev_head != head {
        prev_head.clone()
    } else {
        "no-rev-moved".to_string()
    };
    let mut lines = header(
        inputs,
        "context provenance (live)",
        &[("claims", engine.len())],
    );
    ledger_notes(&read, &path, &mut lines);
    if let Some(e) = git_note {
        lines.push(format!("git working tree unavailable: {e}"));
    }
    if prev_head.is_empty() {
        lines.push(format!(
            "no prior provenance snapshot in {} — baseline recorded now; invalidation cascades appear once HEAD moves",
            path.display()
        ));
    } else if invalidated == "no-rev-moved" {
        lines.push(format!(
            "HEAD unchanged since last snapshot ({head}) — nothing invalidated"
        ));
    } else {
        lines.push(format!("HEAD moved {prev_head} -> {head} — claims pinned to {prev_head} invalidate with dependents"));
    }
    lines.extend(super::ai_orchestration::provenance_lines(
        &engine,
        &invalidated,
    ));
    lines.push(append_deduped(
        &path,
        &json!({"ts": harness::now_unix(), "head": head, "hash": harness::fnv1a_hex(&head), "claims": engine.len()}),
        "provenance snapshot",
    ));
    lines
}

// ---------- UE-441 evidence bundle ----------

pub fn evidence_bundle_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let changed = changed_files(inputs).unwrap_or_default();
    let mut requirements: Vec<String> = Vec::new();
    for c in &inputs.contracts {
        for crit in &c.verification_criteria {
            if !requirements.contains(crit) {
                requirements.push(crit.clone());
            }
        }
    }
    let mut evidence: Vec<super::ai_synthesis::EvidenceItem> = Vec::new();
    let mut assumptions: Vec<String> = Vec::new();
    let first_changed = changed.first().cloned().unwrap_or_default();
    // Regression evidence: the real last test run, gated by policy.
    if inputs.policy.verify_regression {
        if inputs.tests_passed + inputs.tests_failed > 0 {
            for req in &requirements {
                evidence.push(super::ai_synthesis::EvidenceItem {
                    requirement: req.clone(),
                    file: first_changed.clone(),
                    kind: "regression",
                    passed: inputs.tests_failed == 0,
                    independent: true,
                });
            }
        } else {
            assumptions.push("no test run recorded this session — regression evidence unknown, not assumed green".into());
        }
    } else {
        assumptions.push(
            "regression verification disabled in AI policy — test evidence excluded by setting"
                .into(),
        );
    }
    // Static evidence: LSP diagnostics on open files only (named scope).
    if inputs.policy.verify_static {
        for req in &requirements {
            evidence.push(super::ai_synthesis::EvidenceItem {
                requirement: req.clone(),
                file: inputs
                    .diagnostics
                    .first()
                    .map(|d| d.file.clone())
                    .unwrap_or_else(|| first_changed.clone()),
                kind: "static",
                passed: inputs.diagnostics.is_empty(),
                independent: true,
            });
        }
        assumptions.push(format!(
            "static check covers {} open buffer(s) via LSP, not the whole workspace",
            inputs.buffers.len()
        ));
    }
    // Review evidence: fulfilled contracts / applied transactions.
    let fulfilled = inputs
        .contracts
        .iter()
        .filter(|c| matches!(c.state, ContractState::Fulfilled))
        .count();
    let applied = inputs
        .transactions
        .iter()
        .filter(|t| matches!(t.state, TxState::Applied))
        .count();
    if inputs.policy.independent_review && (fulfilled > 0 || applied > 0) {
        for req in &requirements {
            evidence.push(super::ai_synthesis::EvidenceItem {
                requirement: req.clone(),
                file: first_changed.clone(),
                kind: "review",
                passed: true,
                independent: true,
            });
        }
    }
    for (enabled, kind) in [
        (inputs.policy.verify_property, "property"),
        (inputs.policy.verify_mutation, "mutation"),
        (inputs.policy.verify_security, "security"),
        (inputs.policy.verify_hidden, "hidden"),
    ] {
        if enabled {
            assumptions.push(format!("{kind} verification enabled in policy but no {kind} run recorded — evidence missing, named not faked"));
        }
    }
    let mut lines = header(
        inputs,
        "evidence bundle (live)",
        &[
            ("requirements", requirements.len()),
            ("changed", changed.len()),
            ("evidence", evidence.len()),
        ],
    );
    lines.push(format!(
        "tests last run: {} passed / {} failed · diagnostics on open buffers: {} · fulfilled contracts {fulfilled} · applied transactions {applied} · verification portfolio {} (min confidence {:.2})",
        inputs.tests_passed, inputs.tests_failed, inputs.diagnostics.len(),
        inputs.policy.verification_label, inputs.policy.min_confidence
    ));
    if requirements.is_empty() {
        lines.push("no verification criteria on any live contract — requirements unknown, bundle cannot claim coverage".into());
    }
    lines.extend(super::ai_synthesis::evidence_bundle_lines(
        &requirements,
        &changed,
        &evidence,
        &assumptions,
    ));
    lines
}

// ---------- UE-462 value audit / UE-482 citations ----------

/// Latest recorded pack, establishing a baseline from live claims
/// when none exists. Returns (claims, notes).
fn latest_pack(inputs: &LiveInputs) -> (Vec<Claim>, Vec<String>) {
    let path = packs_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut notes = Vec::new();
    ledger_notes(&read, &path, &mut notes);
    if let Some(last) = read.values.last() {
        let claims: Vec<Claim> = last
            .get("claims")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(|r| Claim {
                        id: s(r, "id"),
                        text: s(r, "text"),
                        source: s(r, "source"),
                        tokens: u(r, "tokens") as usize,
                        value: 0.0,
                        stale: b(r, "stale"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        notes.push(format!(
            "scoring latest recorded pack ({} claim(s), ts {}) from {}",
            claims.len(),
            u(last, "ts"),
            path.display()
        ));
        return (claims, notes);
    }
    let (claims, _) = live_claims(inputs);
    notes.push(format!(
        "no recorded pack in {} — baseline pack recorded from live claims now; citations accrue from later trace/memory mentions",
        path.display()
    ));
    notes.extend(record_claim_snapshot(inputs, &claims));
    (claims, notes)
}

/// Real citation count: trace summaries + memory texts mentioning
/// the claim's path/id. Named as mention-based, not model-reported.
fn citation_count(inputs: &LiveInputs, claim: &Claim) -> usize {
    let needle = claim
        .id
        .split_once(':')
        .map(|(_, rest)| rest)
        .unwrap_or(&claim.id);
    if needle.len() < 4 {
        return 0;
    }
    let in_trace = inputs
        .trace
        .iter()
        .filter(|e| e.summary.contains(needle))
        .count();
    let in_memory = inputs
        .memory
        .iter()
        .filter(|m| m.text.contains(needle))
        .count();
    in_trace + in_memory
}

pub fn context_value_audit_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, notes) = latest_pack(inputs);
    let uses: Vec<super::ai_assurance::ContextUse> = claims
        .iter()
        .map(|c| {
            let cites = citation_count(inputs, c);
            super::ai_assurance::ContextUse {
                claim: c.text.clone(),
                source: c.source.clone(),
                tokens: c.tokens,
                used: cites > 0,
                citations: cites,
            }
        })
        .collect();
    let mut lines = header(
        inputs,
        "context value audit (live)",
        &[("claims", uses.len())],
    );
    lines.extend(notes);
    lines.push("citations counted from real trace/memory mentions of the claim path (mention-based, not model-reported)".into());
    lines.extend(super::ai_assurance::context_value_audit_lines(&uses));
    lines
}

pub fn context_citations_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, notes) = latest_pack(inputs);
    let pinned = pinned_revs(inputs);
    let cites: Vec<super::ai_governance::ContextCitation> = claims
        .iter()
        .map(|c| {
            let file =
                c.id.split_once(':')
                    .map(|(_, r)| r.to_string())
                    .unwrap_or_default();
            let stale = c.stale
                || pinned
                    .get(&c.id)
                    .is_some_and(|p| !p.is_empty() && *p != file_rev(&inputs.root, &file));
            super::ai_governance::ContextCitation {
                claim: c.text.clone(),
                source: c.source.clone(),
                tokens: c.tokens,
                cited: citation_count(inputs, c) > 0,
                stale,
            }
        })
        .collect();
    let mut lines = header(
        inputs,
        "context citations (live)",
        &[("claims", cites.len())],
    );
    lines.extend(notes);
    lines.push(
        "cited = mentioned in live trace/memory; stale = pinned rev moved since snapshot".into(),
    );
    lines.extend(super::ai_governance::context_citation_lines(&cites));
    lines
}

// ---------- UE-483 turn outcome recorder / UE-521 feed ----------

/// Turns segmented from the real trace (TurnStarted..TurnEnded per
/// agent) plus contract outcomes. Acceptance is only asserted from
/// contract state (Fulfilled/Breached/Rejected) or a recorded
/// ledger row; trace-only turns are verified iff a VerificationStep
/// occurred, and their acceptance stays named unknown in the notes
/// (engine bool carries verified-milestone acceptance only there).
fn trace_turns(inputs: &LiveInputs) -> Vec<Value> {
    let mut turns: Vec<Value> = Vec::new();
    let mut open: BTreeMap<String, (u64, u64, u64, bool)> = BTreeMap::new(); // agent -> (start seq, tokens, cost, verified)
    for e in &inputs.trace {
        match e.kind {
            TraceEventKind::TurnStarted => {
                open.insert(e.agent_id.clone(), (e.seq, 0, 0, false));
            }
            TraceEventKind::TurnEnded => {
                let (start, tokens, cost, verified) =
                    open.remove(&e.agent_id).unwrap_or((e.seq, 0, 0, false));
                turns.push(json!({
                    "id": format!("trace:{}:{}-{}", e.agent_id, start, e.seq),
                    "strategy": format!("{} / {}", inputs.policy.autonomy_label, e.agent_id),
                    "accepted": verified, "verified": verified,
                    "tokens": tokens + e.tokens, "cost_cents": cost + e.cost_cents,
                    "acceptance_source": if verified { "verification step in trace" } else { "unknown (no verification step; counted unaccepted)" },
                }));
            }
            _ => {
                if let Some(t) = open.get_mut(&e.agent_id) {
                    t.1 += e.tokens;
                    t.2 += e.cost_cents;
                    if e.kind == TraceEventKind::VerificationStep {
                        t.3 = true;
                    }
                }
            }
        }
    }
    for c in &inputs.contracts {
        let (accepted, decided) = match &c.state {
            ContractState::Fulfilled => (true, true),
            ContractState::Breached(_) | ContractState::Rejected(_) => (false, true),
            _ => (false, false),
        };
        if decided {
            turns.push(json!({
                "id": format!("contract:{}", c.id),
                "strategy": format!("{} / {}", inputs.policy.autonomy_label, c.agent_id),
                "accepted": accepted, "verified": accepted,
                "tokens": 0, "cost_cents": 0,
                "acceptance_source": format!("contract state {}", c.state.title()),
            }));
        }
    }
    turns
}

pub fn turn_outcome_recorder_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = turn_outcomes_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let known: BTreeSet<String> = read.values.iter().map(|r| s(r, "id")).collect();
    let fresh: Vec<Value> = trace_turns(inputs)
        .into_iter()
        .filter(|t| !known.contains(&s(t, "id")))
        .collect();
    let mut recorded = 0usize;
    let mut record_err: Option<String> = None;
    for t in &fresh {
        match harness::append_jsonl(&path, t) {
            Ok(()) => recorded += 1,
            Err(e) => {
                record_err = Some(e);
                break;
            }
        }
    }
    let mut all: Vec<Value> = read.values.clone();
    all.extend(fresh.iter().take(recorded).cloned());
    let outcomes: Vec<super::ai_governance::TurnOutcome> = all
        .iter()
        .map(|r| super::ai_governance::TurnOutcome {
            strategy: s(r, "strategy"),
            accepted: b(r, "accepted"),
            tokens: u(r, "tokens"),
            cost_cents: u(r, "cost_cents"),
            verified: b(r, "verified"),
        })
        .collect();
    let mut lines = header(
        inputs,
        "turn outcome recorder (live)",
        &[
            ("recorded", outcomes.len()),
            ("new", recorded),
            ("trace events", inputs.trace.len()),
        ],
    );
    ledger_notes(&read, &path, &mut lines);
    lines.push(format!("ledger: {}", path.display()));
    if let Some(e) = record_err {
        lines.push(format!("could not record new turn(s): {e}"));
    }
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "⚠ {} trace event(s) dropped before recording — outcomes undercount",
            inputs.trace_dropped
        ));
    }
    if outcomes.is_empty() {
        lines.extend(harness::empty_state(
            "turn outcomes (no completed trace turns or decided contracts yet)",
            &path,
            "agent turns ending in the trace, or contracts reaching Fulfilled/Breached/Rejected",
        ));
        return lines;
    }
    lines.push("acceptance source per row is recorded in the ledger (contract state or trace verification step; unknown counted unaccepted)".into());
    lines.extend(super::ai_governance::turn_outcome_lines(&outcomes));
    lines
}

pub fn turn_outcome_feed_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let mut events: Vec<super::ai_custody::TurnOutcomeEvent> = inputs
        .trace
        .iter()
        .map(|e| {
            let kind = match e.kind {
                TraceEventKind::ToolCall | TraceEventKind::ToolResult => "tool_call",
                TraceEventKind::VerificationStep => "milestone",
                TraceEventKind::TurnEnded => "done",
                TraceEventKind::Error => "failure",
                TraceEventKind::PermissionRequested => "permission_wait",
                TraceEventKind::Delegation => "replan",
                _ => "progress",
            };
            super::ai_custody::TurnOutcomeEvent {
                seq: e.seq,
                agent: e.agent_id.clone(),
                kind: kind.into(),
                verified_milestone: e.kind == TraceEventKind::VerificationStep,
                patch: harness::fnv1a_hex(&e.summary),
                cost_cents: e.cost_cents,
                latency_ms: e.latency_ms,
            }
        })
        .collect();
    let mut lines = header(
        inputs,
        "turn-outcome feed (live trace)",
        &[("events", events.len())],
    );
    if events.is_empty() {
        // Fall back to the persisted orchestration trace ledger.
        let path = super::ai_live_orchestration::traces_path(&inputs.root);
        let read = harness::read_jsonl(&path);
        ledger_notes(&read, &path, &mut lines);
        for (i, r) in read.values.iter().enumerate() {
            events.push(super::ai_custody::TurnOutcomeEvent {
                seq: if u(r, "seq") > 0 {
                    u(r, "seq")
                } else {
                    i as u64 + 1
                },
                agent: s(r, "agent"),
                kind: {
                    let k = s(r, "kind");
                    if k.is_empty() {
                        "progress".into()
                    } else {
                        k
                    }
                },
                verified_milestone: b(r, "verified"),
                patch: s(r, "patch"),
                cost_cents: u(r, "cost_cents"),
                latency_ms: u(r, "latency_ms"),
            });
        }
        if !events.is_empty() {
            lines.push(format!(
                "live trace empty — auditing {} persisted event(s) from {}",
                events.len(),
                path.display()
            ));
        }
    }
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "⚠ {} trace event(s) dropped upstream — sequence gaps below include that loss",
            inputs.trace_dropped
        ));
    }
    if events.is_empty() {
        lines.extend(harness::empty_state(
            "turn-outcome events",
            &super::ai_live_orchestration::traces_path(&inputs.root),
            "agent turns recorded in the live trace",
        ));
        return lines;
    }
    lines.extend(super::ai_custody::turn_outcome_feed_lines(&events));
    lines
}

// ---------- UE-502 staleness / UE-527 refresh planner ----------

struct StaleClaim {
    id: String,
    file: String,
    pinned_rev: String,
    current_rev: String,
    tokens: u64,
    value: u64,
    depends_on: Vec<String>,
}

fn stale_claims(inputs: &LiveInputs) -> (Vec<StaleClaim>, Vec<String>) {
    let (claims, git_note) = live_claims(inputs);
    let pinned = pinned_revs(inputs);
    let mut notes = Vec::new();
    if let Some(e) = git_note {
        notes.push(format!("git working tree unavailable: {e}"));
    }
    if pinned.is_empty() {
        notes.push(format!(
            "no pinned snapshot in {} — baseline recorded now, so nothing can be stale until a file moves",
            claims_path(&inputs.root).display()
        ));
        notes.extend(record_claim_snapshot(inputs, &claims));
    }
    let pinned = pinned_revs(inputs);
    let out = claims
        .iter()
        .map(|c| {
            let file =
                c.id.split_once(':')
                    .map(|(_, r)| r.to_string())
                    .unwrap_or_default();
            let is_file = file.contains('.') || file.contains('/');
            let depends_on = if c.id.starts_with("diagnostics:") {
                vec![format!("buffer:{file}"), format!("changed:{file}")]
                    .into_iter()
                    .filter(|d| claims.iter().any(|x| &x.id == d))
                    .collect()
            } else {
                vec![]
            };
            StaleClaim {
                id: c.id.clone(),
                current_rev: if is_file {
                    file_rev(&inputs.root, &file)
                } else {
                    head_rev(&inputs.root)
                },
                pinned_rev: pinned.get(&c.id).cloned().unwrap_or_default(),
                file,
                tokens: c.tokens as u64,
                value: (c.value * 100.0) as u64,
                depends_on,
            }
        })
        .collect();
    (out, notes)
}

pub fn context_staleness_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, notes) = stale_claims(inputs);
    let engine: Vec<super::ai_stewardship::ContextClaim> = claims
        .iter()
        .map(|c| super::ai_stewardship::ContextClaim {
            id: c.id.clone(),
            file: c.file.clone(),
            pinned_rev: c.pinned_rev.clone(),
            current_rev: c.current_rev.clone(),
            tokens: c.tokens,
            depends_on: c.depends_on.clone(),
        })
        .collect();
    let mut lines = header(
        inputs,
        "context staleness (live)",
        &[("claims", engine.len())],
    );
    lines.extend(notes);
    lines.push(
        "revisions are content hashes of the real files; pinned = last recorded snapshot".into(),
    );
    lines.extend(super::ai_stewardship::context_staleness_lines(&engine));
    lines
}

pub fn context_refresh_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (claims, notes) = stale_claims(inputs);
    let budget = token_budget(inputs) as u64;
    let engine: Vec<super::ai_custody::ContextRefresh> = claims
        .iter()
        .map(|c| super::ai_custody::ContextRefresh {
            id: c.id.clone(),
            depends_on: c.depends_on.clone(),
            value: c.value,
            refresh_tokens: c.tokens,
            stale: c.pinned_rev.is_empty() || c.pinned_rev != c.current_rev,
            token_budget: budget,
        })
        .collect();
    let mut lines = header(
        inputs,
        "stale-context refresh planner (live)",
        &[("items", engine.len())],
    );
    lines.extend(notes);
    lines.push(format!("refresh budget {budget} token(s) from the budget-chars setting; value = heuristic ranking x100"));
    lines.extend(super::ai_custody::context_refresh_lines(&engine));
    lines
}

// ---------- bounded source scan (UE-522 / 523 / 525) ----------

const MAX_SCAN_FILES: usize = 600;
const MAX_FILE_BYTES: u64 = 512 * 1024;

/// Walk `root/sub` for files with `ext`, bounded and sorted.
/// Returns (relative paths, truncated?).
fn scan_files(root: &Path, sub: &str, ext: &str) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    let mut stack = vec![root.join(sub)];
    let mut truncated = false;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if p.is_dir() {
                if !matches!(name, "target" | ".git" | ".termed" | "node_modules") {
                    stack.push(p);
                }
            } else if p.extension().and_then(|e| e.to_str()) == Some(ext)
                && std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0) <= MAX_FILE_BYTES
            {
                if out.len() >= MAX_SCAN_FILES {
                    truncated = true;
                    continue;
                }
                if let Ok(rel) = p.strip_prefix(root) {
                    out.push(rel.display().to_string());
                }
            }
        }
    }
    out.sort();
    (out, truncated)
}

fn read_rel(root: &Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_default()
}

/// Module label for a source path: `src/core/ai_live_mcp.rs` ->
/// `core::ai_live_mcp`, `src/app.rs` -> `app`.
fn module_of(rel: &str) -> String {
    let stem = rel.strip_suffix(".rs").unwrap_or(rel);
    let parts: Vec<&str> = stem.split('/').collect();
    let start = if parts.first() == Some(&"src") { 1 } else { 0 };
    parts[start..].join("::")
}

/// Extract `crate::a::b` reference targets (first two segments)
/// from source text, counted.
pub fn crate_refs(text: &str) -> BTreeMap<String, u64> {
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    for (idx, _) in text.match_indices("crate::") {
        let rest = &text[idx + 7..];
        let segs: Vec<&str> = rest
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|s| !s.is_empty())
            .take(2)
            .collect();
        // split() on a leading identifier yields it first only when
        // the char before is a separator; guard by checking the
        // rest actually starts with an identifier char.
        if !rest
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
        {
            continue;
        }
        if !segs.is_empty() {
            *out.entry(segs.join("::")).or_default() += 1;
        }
    }
    out
}

pub fn architecture_edges_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (files, truncated) = scan_files(&inputs.root, "src", "rs");
    let mut edges: Vec<super::ai_custody::ArchitectureEdge> = Vec::new();
    for rel in &files {
        let from = module_of(rel);
        let text = read_rel(&inputs.root, rel);
        for (to, refs) in crate_refs(&text) {
            if to == from {
                continue;
            }
            // Boundary rule of this codebase: core must not depend
            // on app/desktop surfaces (shared core, thin adapters).
            let forbidden = (from.starts_with("core")
                && (to.starts_with("app") || to.starts_with("desktop")))
                || (from.starts_with("core::") && to == "app");
            edges.push(super::ai_custody::ArchitectureEdge {
                from_module: from.clone(),
                to_module: to,
                edge_kind: "crate-ref".into(),
                references: refs,
                forbidden_direction: forbidden,
            });
        }
    }
    let mut lines = header(
        inputs,
        "architecture edges (live scan)",
        &[("files scanned", files.len()), ("edges", edges.len())],
    );
    lines.push("edges counted from real `crate::` references in src/**/*.rs; forbidden = core -> app/desktop".into());
    if truncated {
        lines.push(format!("⚠ scan capped at {MAX_SCAN_FILES} files — edges beyond the cap are uncounted, named not hidden"));
    }
    if edges.is_empty() {
        lines.push(format!(
            "no crate:: references found under {}/src — nothing extracted, not a clean bill",
            inputs.root.display()
        ));
        return lines;
    }
    lines.extend(super::ai_custody::architecture_edge_lines(&edges));
    lines
}

/// Backticked spans in a markdown line.
pub fn backticked(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut parts = line.split('`');
    let _ = parts.next();
    let mut take = true;
    for p in parts {
        if take && !p.trim().is_empty() {
            out.push(p.trim().to_string());
        }
        take = !take;
    }
    out
}

pub fn doc_claims_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let head = head_rev(&inputs.root);
    let ver_path = doc_verifications_path(&inputs.root);
    let ver_read = harness::read_jsonl(&ver_path);
    let verified_ids: BTreeSet<String> = ver_read.values.iter().map(|r| s(r, "id")).collect();
    let (mut docs, truncated) = scan_files(&inputs.root, "docs", "md");
    if inputs.root.join("README.md").exists() {
        docs.push("README.md".into());
    }
    let mut claims: Vec<super::ai_custody::DocClaim> = Vec::new();
    for doc in &docs {
        let text = read_rel(&inputs.root, doc);
        for line in text.lines() {
            if claims.len() >= 80 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.len() < 25 || trimmed.starts_with('#') || trimmed.starts_with('|') {
                continue;
            }
            let spans = backticked(trimmed);
            // A claim = prose asserting something about a named
            // file/symbol/command (backticked) — linked below to
            // the first span that names an existing workspace file.
            let Some(first) = spans.first() else { continue };
            let evidence = spans
                .iter()
                .find(|sp| {
                    let cand = sp.split([':', ' ']).next().unwrap_or("");
                    !cand.is_empty() && inputs.root.join(cand).exists()
                })
                .map(|sp| sp.split([':', ' ']).next().unwrap_or("").to_string())
                .unwrap_or_default();
            let id = harness::fnv1a_hex(&format!("{doc}|{}", trimmed.to_ascii_lowercase()));
            let _ = first;
            claims.push(super::ai_custody::DocClaim {
                verified: verified_ids.contains(&id),
                evidence_rev: if evidence.is_empty() {
                    String::new()
                } else {
                    git_out(&inputs.root, &["log", "-1", "--format=%h", "--", &evidence])
                        .unwrap_or_default()
                },
                current_rev: head.clone(),
                evidence_file: evidence,
                claim: truncate(trimmed, 140),
                doc: doc.clone(),
                id,
            });
        }
    }
    let mut lines = header(
        inputs,
        "doc claims (live scan)",
        &[
            ("docs", docs.len()),
            ("claims", claims.len()),
            ("verified in ledger", verified_ids.len()),
        ],
    );
    ledger_notes(&ver_read, &ver_path, &mut lines);
    lines.push(format!(
        "claims extracted from docs/*.md prose naming code in backticks (cap 80); verified only via {} — unverified is the honest default",
        ver_path.display()
    ));
    if truncated {
        lines.push(format!("⚠ doc scan capped at {MAX_SCAN_FILES} files"));
    }
    if claims.is_empty() {
        lines.extend(harness::empty_state(
            "doc claims (no docs/*.md prose naming code found)",
            &ver_path,
            "documentation under docs/ naming files/symbols in backticks",
        ));
        return lines;
    }
    lines.extend(super::ai_custody::doc_claim_lines(&claims));
    lines
}

/// Top-level item names defined in Rust source text.
pub fn defined_symbols(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        for kw in [
            "pub fn ",
            "fn ",
            "pub struct ",
            "struct ",
            "pub enum ",
            "enum ",
            "pub trait ",
            "trait ",
        ] {
            if let Some(rest) = t.strip_prefix(kw) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if name.len() >= 3 && !out.contains(&name) {
                    out.push(name);
                }
                break;
            }
        }
    }
    out
}

pub fn caller_extraction_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let changed = changed_files(inputs).unwrap_or_default();
    let diags = diag_counts(inputs);
    let mut symbols: Vec<(String, String)> = Vec::new(); // (symbol, defining file)
    for rel in changed.iter().filter(|f| f.ends_with(".rs")).take(12) {
        for sym in defined_symbols(&read_rel(&inputs.root, rel)) {
            if symbols.len() < 40 {
                symbols.push((sym, rel.clone()));
            }
        }
    }
    let (files, truncated) = scan_files(&inputs.root, "src", "rs");
    let mut edges: Vec<super::ai_custody::CallerEdge> = Vec::new();
    for (sym, def_file) in &symbols {
        let call_pat = format!("{sym}(");
        let path_pat = format!("{sym}::");
        for rel in &files {
            if rel == def_file {
                continue;
            }
            let text = read_rel(&inputs.root, rel);
            let hits = text.matches(&call_pat).count() + text.matches(&path_pat).count();
            if hits == 0 {
                continue;
            }
            let is_test = rel.contains("test");
            let d = diags.get(rel).copied().unwrap_or(0) as u64;
            edges.push(super::ai_custody::CallerEdge {
                symbol: sym.clone(),
                caller: format!("{rel} (x{hits})"),
                file: rel.clone(),
                distance: 1,
                kind: if is_test {
                    "test".into()
                } else {
                    "caller".into()
                },
                // Risk: diagnostic-bearing caller files and
                // many call sites rank first; capped by engine.
                risk: (20 + hits as u64 * 5 + d * 10).min(100),
                has_test: false, // patched below once test edges known
            });
            if edges.len() >= 200 {
                break;
            }
        }
    }
    let tested: BTreeSet<String> = edges
        .iter()
        .filter(|e| e.kind == "test")
        .map(|e| e.symbol.clone())
        .collect();
    for e in &mut edges {
        e.has_test = tested.contains(&e.symbol);
    }
    let mut lines = header(
        inputs,
        "caller extraction (live scan)",
        &[
            (
                "changed rs",
                changed.iter().filter(|f| f.ends_with(".rs")).count(),
            ),
            ("symbols", symbols.len()),
            ("edges", edges.len()),
        ],
    );
    lines.push("callers counted by real `symbol(` / `symbol::` occurrences across src/**/*.rs (distance 1 = direct reference)".into());
    if truncated {
        lines.push(format!("⚠ scan capped at {MAX_SCAN_FILES} files"));
    }
    if symbols.is_empty() {
        lines.push("no changed .rs files with defined symbols — blast radius unknown until a Rust file changes".into());
        return lines;
    }
    if edges.is_empty() {
        lines.push(format!(
            "{} symbol(s) defined in changed files have no references elsewhere in src/ — named, not assumed safe",
            symbols.len()
        ));
        return lines;
    }
    lines.extend(super::ai_custody::caller_extraction_lines(&edges));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn est_tokens_from_bytes() {
        assert_eq!(est_tokens(0), 1);
        assert_eq!(est_tokens(400), 100);
        assert_eq!(est_tokens(401), 100);
    }

    #[test]
    fn crate_refs_counts_two_segments() {
        let refs = crate_refs(
            "use crate::core::ai_live_mcp::x; crate::app::y(); crate::core::scm::status(r);",
        );
        assert_eq!(refs.get("core::ai_live_mcp"), Some(&1));
        assert_eq!(refs.get("app::y"), Some(&1));
        assert_eq!(refs.get("core::scm"), Some(&1));
    }

    #[test]
    fn module_of_paths() {
        assert_eq!(module_of("src/core/ai_live_mcp.rs"), "core::ai_live_mcp");
        assert_eq!(module_of("src/app.rs"), "app");
    }

    #[test]
    fn backticked_spans() {
        assert_eq!(
            backticked("see `src/core/mod.rs` and `UE-404` now"),
            vec!["src/core/mod.rs", "UE-404"]
        );
        assert!(backticked("no spans here").is_empty());
    }

    #[test]
    fn defined_symbols_extracts_items() {
        let syms = defined_symbols(
            "pub fn alpha() {}\nstruct Beta;\n    fn gamma() {}\npub enum Delta { A }\n",
        );
        assert_eq!(syms, vec!["alpha", "Beta", "gamma", "Delta"]);
    }

    #[test]
    fn truncate_flattens_and_caps() {
        assert_eq!(truncate("a\nb", 10), "a b");
        assert!(truncate(&"x".repeat(50), 10).ends_with('…'));
    }
}
