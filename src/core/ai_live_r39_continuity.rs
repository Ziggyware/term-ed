//! UE round 39 packet P4: live-input adapters for the continuity /
//! sentinel spines UE-596..UE-600, UE-605, UE-606, UE-607. Their
//! engines in `ai_continuity` / `ai_sentinel` were fed `&[]` —
//! honest zero state, but zero state forever. This module feeds
//! them from real state instead, reusing round 35's [`LiveInputs`]
//! gathered once by the handler:
//!
//! - UE-596: real `git blame --porcelain` per active/changed file
//!   against the real HEAD revision, plus the blame-cache ledger
//!   (`blame-coverage-cache.jsonl`) when an extraction path has
//!   recorded cache serves. No cache ledger = extraction ran live
//!   and nothing was served from cache, named as such.
//! - UE-597: round 38's `proof-exploit-runs.jsonl` aggregated per
//!   runner, merged with containment attestations recorded in
//!   `proof-exploit-attestations.jsonl`. A field no record proves
//!   (attested / egress blocked / resource limits) is fed
//!   fail-closed and named unknown, never assumed contained.
//! - UE-598: criterion artifacts actually on disk
//!   (`target/criterion/*/new/estimates.json` + `sample.json`),
//!   harness pinning read from the workspace `Cargo.toml` /
//!   `Cargo.lock`, machine identity from the environment, and
//!   baseline/warmup facts only from `bench-provenance.jsonl`.
//! - UE-599: warning audit counts parsed from recent task output
//!   plus `orchestration-warnings.jsonl` (deduped), reconciled
//!   against round 38's `warning-burndown.jsonl` queue/baselines.
//! - UE-600: the ten built-in presets expanded by actually
//!   applying each to a default `AiConfig` and diffing settings
//!   rows against the live rows (the preview this panel computes),
//!   plus user presets from the settings files. The settings
//!   selector applies on cycle with no preview — that is fed
//!   honestly, not papered over.
//! - UE-605: PatchProof completeness over the real working tree
//!   and recorded accepted patches, from the obligations /
//!   reviews / mutation-runs / accepted-patches ledgers.
//!   Self-review and generated tests never count as an oracle:
//!   independence requires a reviewer distinct from the author
//!   who did not see author context, and session test counts are
//!   named as unprovenanced, not regression evidence.
//! - UE-606: escalation regret per route from the autonomy regret
//!   feed, trajectory outcomes, and the escalations ledger.
//! - UE-607: delegation authority attenuation over the live
//!   roster (parent/child permissions, scoped tools, budgets),
//!   contracts, the MCP authority decision log, and authority
//!   receipts. Retrieved text is untrusted data: nothing in the
//!   live inputs may mark it trusted, and any record claiming
//!   otherwise is fed as a violation.
//!
//! Honesty rules match ai_live_r38_*: an absent ledger is an
//! honest empty state naming the path and what populates it;
//! malformed lines are counted, never dropped silently; unknown
//! quantities are named unknown. Opening a panel writes nothing:
//! no consent, approval, attestation, or record is manufactured
//! by looking. Writer helpers below are for execution paths to
//! record through when the real event happens. Nothing here
//! auto-applies an edit, approves a diff, or merges; panels
//! decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::ContractState;
use super::ai_continuity::{
    BenchProvenance, BlameCoverage, ExploitAttestation, PresetExposure, WarningReconciliation,
    bench_provenance_lines, blame_coverage_lines, exploit_attestation_lines, preset_exposure_lines,
    warning_reconciliation_lines,
};
use super::ai_governance::parse_build_warnings;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_sentinel::{
    AuthorityAttenuation, EscalationRegret, ProofBundle, authority_attenuation_lines,
    escalation_regret_lines, proof_bundle_lines,
};
use super::scm;

/// Files blame-extracted per panel (one git blame each).
const MAX_BLAME_FILES: usize = 12;
/// Records fed to an engine per panel; older records are counted
/// and named, never silently dropped.
const MAX_RECORDS: usize = 40;
/// Variance budget for bench profiles when no provenance record
/// names one. A named policy constant, not a measurement.
pub const DEFAULT_MAX_VARIANCE_PCT: u64 = 10;

// ---------- persisted ledgers (.termed/) ----------

pub fn blame_cache_path(root: &Path) -> PathBuf {
    harness::store_path(root, "blame-coverage-cache.jsonl")
}
pub fn exploit_attestations_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-exploit-attestations.jsonl")
}
pub fn bench_provenance_path(root: &Path) -> PathBuf {
    harness::store_path(root, "bench-provenance.jsonl")
}
pub fn preset_applies_path(root: &Path) -> PathBuf {
    harness::store_path(root, "settings-preset-applies.jsonl")
}

/// Writer a blame-extraction cache records a cache serve through
/// (UE-596 audits these). Never called by opening the panel.
pub fn record_blame_cache_serve(
    root: &Path,
    file: &str,
    cache_rev: &str,
    head_rev: &str,
) -> Result<(), String> {
    harness::append_jsonl(
        &blame_cache_path(root),
        &serde_json::json!({
            "file": file,
            "cache_rev": cache_rev,
            "head_rev": head_rev,
            "cache_hits": 1,
            "stale_cache_served": u64::from(cache_rev != head_rev),
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer an exploit runner records its containment attestation
/// through before any proof executes (UE-597 audits these).
pub fn record_exploit_attestation(
    root: &Path,
    runner: &str,
    attested: bool,
    egress_blocked: bool,
    resource_limits_set: bool,
) -> Result<(), String> {
    harness::append_jsonl(
        &exploit_attestations_path(root),
        &serde_json::json!({
            "runner": runner,
            "attested": attested,
            "egress_blocked": egress_blocked,
            "resource_limits_set": resource_limits_set,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer a bench harness records profile provenance through
/// (UE-598 audits these): which machine ran it, which machine the
/// baseline came from, whether warmup ran, and the variance
/// budget the profile claims.
pub fn record_bench_provenance(
    root: &Path,
    bench: &str,
    machine_id: &str,
    baseline_machine_id: &str,
    warmup_done: bool,
    max_variance_pct: u64,
) -> Result<(), String> {
    harness::append_jsonl(
        &bench_provenance_path(root),
        &serde_json::json!({
            "bench": bench,
            "machine_id": machine_id,
            "baseline_machine_id": baseline_machine_id,
            "warmup_done": warmup_done,
            "max_variance_pct": max_variance_pct,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer a preset-apply path records an apply through (UE-600
/// audits these): whether a preview was shown first, and whether
/// a revert path exists for that apply.
pub fn record_preset_apply(
    root: &Path,
    preset: &str,
    previewed_before_apply: bool,
    revert_available: bool,
) -> Result<(), String> {
    harness::append_jsonl(
        &preset_applies_path(root),
        &serde_json::json!({
            "preset": preset,
            "previewed_before_apply": previewed_before_apply,
            "revert_available": revert_available,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

// ---------- small helpers ----------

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
fn f(row: &Value, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or(0.0)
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

/// Changed files from the real working tree, active buffer first.
/// Returns (subjects, total changed, git error).
fn changed_subjects(inputs: &LiveInputs) -> (Vec<String>, usize, Option<String>) {
    let (mut changed, total, git_error) = match scm::status(&inputs.root) {
        Ok(status) => {
            let total = status.entries.len();
            (
                status
                    .entries
                    .iter()
                    .map(|e| e.path.clone())
                    .collect::<Vec<_>>(),
                total,
                None,
            )
        }
        Err(e) => (Vec::new(), 0, Some(e)),
    };
    if let Some(active) = inputs.buffers.iter().find(|buf| buf.active) {
        if !active.path.is_empty() && !changed.contains(&active.path) {
            changed.insert(0, active.path.clone());
        }
    }
    (changed, total, git_error)
}

// ---------- UE-596 blame extraction coverage / cache honesty ----------

/// Count (total, blamed) content lines in `git blame --porcelain`
/// output. A line is blamed only when its commit hash is a real
/// (non-zero) commit; uncommitted worktree lines carry the zero
/// hash and are partial coverage, named by the engine. Pure.
fn blame_counts(text: &str) -> (u64, u64) {
    let mut total = 0u64;
    let mut blamed = 0u64;
    let mut current_hash = String::new();
    for line in text.lines() {
        if line.starts_with('\t') {
            total += 1;
            if !current_hash.is_empty() && !current_hash.chars().all(|c| c == '0') {
                blamed += 1;
            }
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
            }
        }
    }
    (total, blamed)
}

pub fn blame_coverage_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (mut subjects, total_changed, git_error) = changed_subjects(inputs);
    let omitted = subjects.len().saturating_sub(MAX_BLAME_FILES);
    subjects.truncate(MAX_BLAME_FILES);
    let mut lines = vec![harness::panel_header(
        "🗺 Blame extraction coverage and cache honesty (UE-596)",
        &[
            ("files examined", subjects.len()),
            ("changed files", total_changed),
        ],
    )];
    if let Some(e) = &git_error {
        lines.push(format!(
            "⚠ git status unavailable ({e}) — subjects are open buffers only, changed set unknown"
        ));
    }
    if subjects.is_empty() {
        lines.extend(harness::empty_state(
            "files to blame-extract",
            &inputs.root.join(".git"),
            "opening or changing a tracked file; extraction reads git blame porcelain per file",
        ));
        return lines;
    }
    let head_rev = git(&inputs.root, &["rev-parse", "HEAD"])
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    if head_rev.is_empty() {
        lines.push(
            "HEAD revision unknown (git rev-parse failed) — cache freshness cannot be judged"
                .into(),
        );
    } else {
        lines.push(format!(
            "HEAD {head_rev}; extraction ran live against the worktree"
        ));
    }
    // Cache serves recorded by an extraction path, latest per file.
    let cache_path = blame_cache_path(&inputs.root);
    let cache_read = harness::read_jsonl(&cache_path);
    let mut cache: BTreeMap<String, (String, u64, u64)> = BTreeMap::new();
    for row in &cache_read.values {
        let file = s(row, "file");
        if file.is_empty() {
            continue;
        }
        let entry = cache.entry(file).or_default();
        let rev = s(row, "cache_rev");
        if !rev.is_empty() {
            entry.0 = rev;
        }
        entry.1 += u(row, "cache_hits").max(1);
        entry.2 += u(row, "stale_cache_served");
    }
    let mut records: Vec<BlameCoverage> = Vec::new();
    for file in &subjects {
        let (cache_rev, cache_hits, stale) = match cache.get(file) {
            Some((rev, hits, stale)) => (rev.clone(), *hits, *stale),
            // No recorded cache serve: nothing was served from
            // cache for this file, so there is no cache revision
            // to impersonate HEAD. Named in the footer.
            None => ("(no cache serve recorded)".to_string(), 0, 0),
        };
        if scm::validate_rel_path(file).is_err() {
            lines.push(format!(
                "  {file}: path not blameable (outside repo or invalid) — coverage unknown, named not hidden"
            ));
            records.push(BlameCoverage {
                file: file.clone(),
                lines: buffer_lines(inputs, file),
                lines_blamed: 0,
                cache_rev,
                head_rev: head_rev.clone(),
                cache_hits,
                stale_cache_served: stale,
            });
            continue;
        }
        match git(&inputs.root, &["blame", "--porcelain", "--", file]) {
            Ok(text) => {
                let (total, blamed) = blame_counts(&text);
                records.push(BlameCoverage {
                    file: file.clone(),
                    lines: total,
                    lines_blamed: blamed,
                    cache_rev,
                    head_rev: head_rev.clone(),
                    cache_hits,
                    stale_cache_served: stale,
                });
            }
            Err(e) => {
                lines.push(format!(
                    "  {file}: blame extraction failed ({e}) — untracked or binary; every line is without blame evidence"
                ));
                records.push(BlameCoverage {
                    file: file.clone(),
                    lines: buffer_lines(inputs, file),
                    lines_blamed: 0,
                    cache_rev,
                    head_rev: head_rev.clone(),
                    cache_hits,
                    stale_cache_served: stale,
                });
            }
        }
    }
    lines.extend(blame_coverage_lines(&records));
    if omitted > 0 {
        lines.push(format!(
            "…and {omitted} changed file(s) beyond the {MAX_BLAME_FILES}-file blame cap, counted not examined"
        ));
    }
    lines.push(ledger_note(
        &cache_path,
        &cache_read,
        "a blame-extraction cache records each serve via record_blame_cache_serve; absent means extraction ran live and no cache result was served",
    ));
    lines
}

fn buffer_lines(inputs: &LiveInputs, file: &str) -> u64 {
    inputs
        .buffers
        .iter()
        .find(|buf| buf.path == file)
        .map(|buf| buf.lines as u64)
        .unwrap_or(0)
}

// ---------- UE-597 exploit runner containment attestation ----------

#[derive(Default)]
struct RunnerAgg {
    attested: Option<bool>,
    egress_blocked: Option<bool>,
    resource_limits_set: Option<bool>,
    escape_attempts: u64,
    egress_attempts: u64,
    proofs: u64,
    proofs_reproduced: u64,
    rows: usize,
}

/// Fold one optional proof field: a single `false` (or an
/// unrecorded field on any row) means the property is not proven
/// for the runner. Pure.
fn fold_proof(current: Option<bool>, row_value: Option<bool>) -> Option<bool> {
    match (current, row_value) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

pub fn exploit_attestation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let runs_path = super::ai_live_r38_proof::exploit_runs_path(&inputs.root);
    let runs_read = harness::read_jsonl(&runs_path);
    let attest_path = exploit_attestations_path(&inputs.root);
    let attest_read = harness::read_jsonl(&attest_path);
    let findings_path = super::ai_live_r38_proof::security_findings_path(&inputs.root);
    let findings_read = harness::read_jsonl(&findings_path);

    let mut runners: BTreeMap<String, RunnerAgg> = BTreeMap::new();
    for row in &attest_read.values {
        let runner = s(row, "runner");
        if runner.is_empty() {
            continue;
        }
        let agg = runners.entry(runner).or_default();
        agg.attested = fold_proof(agg.attested, opt_b(row, "attested"));
        agg.egress_blocked = fold_proof(agg.egress_blocked, opt_b(row, "egress_blocked"));
        agg.resource_limits_set =
            fold_proof(agg.resource_limits_set, opt_b(row, "resource_limits_set"));
    }
    let mut unnamed_rows = 0usize;
    for row in &runs_read.values {
        let mut runner = s(row, "runner");
        if runner.is_empty() {
            unnamed_rows += 1;
            runner = "(runner unnamed in ledger)".to_string();
        }
        let agg = runners.entry(runner).or_default();
        agg.rows += 1;
        agg.proofs += 1;
        if b(row, "reproduced") {
            agg.proofs_reproduced += 1;
        }
        agg.escape_attempts += u(row, "escape_attempts") + u(row, "sandbox_escape_attempts");
        agg.egress_attempts += u(row, "network_egress_attempts");
        // A run row may itself carry the containment proof fields;
        // absence proves nothing and folds to unknown.
        agg.attested = fold_proof(agg.attested, opt_b(row, "attested"));
        agg.egress_blocked = fold_proof(agg.egress_blocked, opt_b(row, "egress_blocked"));
        agg.resource_limits_set =
            fold_proof(agg.resource_limits_set, opt_b(row, "resource_limits_set"));
    }

    let mut lines = vec![harness::panel_header(
        "🛡 Exploit runner containment attestation (UE-597)",
        &[
            ("runners", runners.len()),
            ("recorded runs", runs_read.values.len()),
            ("attestations", attest_read.values.len()),
        ],
    )];
    if runners.is_empty() {
        lines.extend(harness::empty_state(
            "exploit runners",
            &attest_path,
            "an exploit runner attesting containment via record_exploit_attestation before executing proofs, and recording each run via record_exploit_run",
        ));
        lines.push(ledger_note(
            &runs_path,
            &runs_read,
            "an exploit sandbox records each execution via record_exploit_run",
        ));
        return lines;
    }
    let mut unknown_fields = 0usize;
    let records: Vec<ExploitAttestation> = runners
        .iter()
        .take(MAX_RECORDS)
        .map(|(runner, agg)| {
            for field in [agg.attested, agg.egress_blocked, agg.resource_limits_set] {
                if field.is_none() {
                    unknown_fields += 1;
                }
            }
            ExploitAttestation {
                runner: runner.clone(),
                // Unknown is fed fail-closed: unproven containment
                // must not read as attested.
                attested: agg.attested.unwrap_or(false),
                escape_attempts: agg.escape_attempts,
                egress_blocked: agg.egress_blocked.unwrap_or(false),
                resource_limits_set: agg.resource_limits_set.unwrap_or(false),
                proofs: agg.proofs,
                proofs_reproduced: agg.proofs_reproduced,
            }
        })
        .collect();
    lines.extend(exploit_attestation_lines(&records));
    if runners.len() > MAX_RECORDS {
        lines.push(format!(
            "…and {} runner(s) beyond the {MAX_RECORDS}-record cap, counted not shown",
            runners.len() - MAX_RECORDS
        ));
    }
    if unknown_fields > 0 {
        lines.push(format!(
            "{unknown_fields} containment field(s) are unknown (no attestation record proves them) and were fed fail-closed as unproven, not as contained"
        ));
    }
    let egress_attempts: u64 = runners.values().map(|agg| agg.egress_attempts).sum();
    if egress_attempts > 0 {
        lines.push(format!(
            "{egress_attempts} network egress attempt(s) recorded across runners — egress was attempted whether or not it was blocked"
        ));
    }
    if unnamed_rows > 0 {
        lines.push(format!(
            "{unnamed_rows} run row(s) name no runner (ledger predates the runner field) — aggregated under one unnamed runner, not attributed by guess"
        ));
    }
    if !findings_read.values.is_empty() && runs_read.values.is_empty() {
        lines.push(format!(
            "{} security finding(s) recorded but no exploit run executed — no proof exists to attest",
            findings_read.values.len()
        ));
    }
    lines.push(ledger_note(
        &attest_path,
        &attest_read,
        "a runner attests containment via record_exploit_attestation before proofs execute",
    ));
    lines.push(ledger_note(
        &runs_path,
        &runs_read,
        "an exploit sandbox records each execution via record_exploit_run",
    ));
    lines
}

// ---------- UE-598 bench harness profile provenance ----------

/// Variance proxy from a criterion estimates object: the mean's
/// confidence-interval width as a percentage of the point
/// estimate. Named a proxy wherever shown — criterion does not
/// record a variance percentage. Pure.
fn criterion_variance_pct(estimates: &Value) -> Option<u64> {
    let mean = estimates.get("mean")?;
    let point = mean.get("point_estimate")?.as_f64()?;
    if point <= 0.0 {
        return None;
    }
    let ci = mean.get("confidence_interval")?;
    let lower = ci.get("lower_bound")?.as_f64()?;
    let upper = ci.get("upper_bound")?.as_f64()?;
    if upper < lower {
        return None;
    }
    Some((((upper - lower) / point) * 100.0).round() as u64)
}

/// Sample count from a criterion `sample.json` (`iters` array).
fn criterion_runs(sample: &Value) -> u64 {
    sample
        .get("iters")
        .and_then(Value::as_array)
        .map(|a| a.len() as u64)
        .unwrap_or(0)
}

/// Whether the bench harness is pinned: the workspace manifest
/// names criterion and the lockfile resolves it to one exact
/// version. Returns (pinned, note). Reads bounded files only.
fn harness_pinned(root: &Path) -> (bool, String) {
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap_or_default();
    let named = manifest.contains("criterion");
    let mut locked_version = String::new();
    let mut in_criterion = false;
    for line in lock.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            in_criterion = false;
        } else if line == "name = \"criterion\"" {
            in_criterion = true;
        } else if in_criterion && line.starts_with("version = ") {
            locked_version = line
                .trim_start_matches("version = ")
                .trim_matches('"')
                .to_string();
            break;
        }
    }
    match (named, locked_version.is_empty()) {
        (true, false) => (
            true,
            format!("criterion named in Cargo.toml, locked at {locked_version} in Cargo.lock"),
        ),
        (true, true) => (
            false,
            "criterion named in Cargo.toml but no locked version in Cargo.lock — harness unpinned"
                .into(),
        ),
        (false, false) => (
            false,
            format!(
                "criterion {locked_version} in Cargo.lock but not named in the workspace Cargo.toml — pinning unknown"
            ),
        ),
        (false, true) => (
            false,
            "no criterion harness in Cargo.toml/Cargo.lock — harness version unknown".into(),
        ),
    }
}

fn machine_id() -> String {
    for key in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() {
                return value.trim().to_string();
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string("/etc/hostname") {
        let name = text.trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    "unknown machine".to_string()
}

pub fn bench_provenance_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let root = &inputs.root;
    let provenance_path = bench_provenance_path(root);
    let provenance_read = harness::read_jsonl(&provenance_path);
    let mut provenance: BTreeMap<String, Value> = BTreeMap::new();
    for row in &provenance_read.values {
        let bench = s(row, "bench");
        if !bench.is_empty() {
            provenance.insert(bench, row.clone());
        }
    }
    let (pinned, pin_note) = harness_pinned(root);
    let current_machine = machine_id();

    // Criterion artifacts actually on disk.
    let mut benches: BTreeMap<String, (u64, Option<u64>)> = BTreeMap::new(); // bench -> (runs, variance proxy)
    let criterion_dir = root.join("target").join("criterion");
    if let Ok(entries) = std::fs::read_dir(&criterion_dir) {
        for entry in entries.flatten().take(64) {
            let name = entry.file_name().to_string_lossy().to_string();
            let new_dir = entry.path().join("new");
            let estimates = std::fs::read_to_string(new_dir.join("estimates.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            let Some(estimates) = estimates else {
                continue;
            };
            let runs = std::fs::read_to_string(new_dir.join("sample.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .map(|sample| criterion_runs(&sample))
                .unwrap_or(0);
            benches.insert(name, (runs, criterion_variance_pct(&estimates)));
        }
    }
    // Provenance-only benches (recorded, artifact since removed)
    // still testify about their own provenance.
    for bench in provenance.keys() {
        benches.entry(bench.clone()).or_insert((0, None));
    }
    // Profile artifacts on disk, counted for context.
    let profile_artifacts = std::fs::read_dir(harness::store_path(root, "profiles"))
        .map(|entries| entries.flatten().filter(|e| e.path().is_file()).count())
        .unwrap_or(0);

    let mut lines = vec![harness::panel_header(
        "📐 Bench harness profile provenance (UE-598)",
        &[
            ("benches", benches.len()),
            ("profile artifacts", profile_artifacts),
        ],
    )];
    lines.push(format!("harness: {pin_note}"));
    lines.push(format!(
        "this machine: {current_machine}; variance shown is the criterion mean CI width as % of the estimate (a proxy, named as such); budget {DEFAULT_MAX_VARIANCE_PCT}% unless a provenance record names one"
    ));
    if benches.is_empty() {
        lines.extend(harness::empty_state(
            "bench profiles",
            &criterion_dir,
            "running criterion benches (target/criterion/*/new/estimates.json) or recording provenance via record_bench_provenance",
        ));
        lines.push(ledger_note(
            &provenance_path,
            &provenance_read,
            "a bench harness records machine/baseline/warmup via record_bench_provenance",
        ));
        return lines;
    }
    let mut unknown_baseline = 0usize;
    let mut unknown_variance = 0usize;
    let records: Vec<BenchProvenance> = benches
        .iter()
        .take(MAX_RECORDS)
        .map(|(bench, (runs, variance))| {
            let record = provenance.get(bench);
            let machine = record
                .map(|row| s(row, "machine_id"))
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| current_machine.clone());
            let baseline = record
                .map(|row| s(row, "baseline_machine_id"))
                .filter(|m| !m.is_empty());
            if baseline.is_none() {
                unknown_baseline += 1;
            }
            if variance.is_none() {
                unknown_variance += 1;
            }
            BenchProvenance {
                bench: bench.clone(),
                harness_version_pinned: pinned,
                machine_id: machine,
                // Unknown baseline is fed as an explicit unknown,
                // so the engine refuses cross-machine testimony
                // instead of assuming the same machine.
                baseline_machine_id: baseline
                    .unwrap_or_else(|| "unknown (no baseline record)".to_string()),
                runs: *runs,
                variance_pct: variance.unwrap_or(0),
                max_variance_pct: record
                    .map(|row| u(row, "max_variance_pct"))
                    .filter(|v| *v > 0)
                    .unwrap_or(DEFAULT_MAX_VARIANCE_PCT),
                warmup_done: record.is_some_and(|row| b(row, "warmup_done")),
            }
        })
        .collect();
    lines.extend(bench_provenance_lines(&records));
    if benches.len() > MAX_RECORDS {
        lines.push(format!(
            "…and {} bench(es) beyond the {MAX_RECORDS}-record cap, counted not shown",
            benches.len() - MAX_RECORDS
        ));
    }
    if unknown_baseline > 0 {
        lines.push(format!(
            "{unknown_baseline} bench(es) have no baseline-machine record — fed as unknown baseline, so they cannot testify about cross-machine drift; that is missing provenance, not proof of a different machine"
        ));
    }
    if unknown_variance > 0 {
        lines.push(format!(
            "{unknown_variance} bench(es) have no readable criterion estimates — variance unknown, fed as 0 = none measured, not none present"
        ));
    }
    lines.push(ledger_note(
        &provenance_path,
        &provenance_read,
        "a bench harness records machine/baseline/warmup via record_bench_provenance",
    ));
    lines
}

// ---------- UE-599 warning audit-to-queue reconciliation ----------

/// Warning class for one parsed build warning: rustc lint code
/// when present, else a keyword class, else `uncoded`. Mirrors
/// round 38's classifier so audit and queue classes align. Pure.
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

/// Audit counts per class from real feeds: recent task/build
/// output plus the persisted warnings ledger, deduped by
/// (file, line, code, message) so overlapping feeds count once.
fn audit_warning_counts(inputs: &LiveInputs) -> (BTreeMap<String, u64>, harness::JsonlRead) {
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

pub fn warning_reconciliation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (audit, warnings_ledger) = audit_warning_counts(inputs);
    let queue_path = super::ai_live_r38_governance::warning_burndown_path(&inputs.root);
    let queue_read = harness::read_jsonl(&queue_path);
    let mut baselines: BTreeMap<String, u64> = BTreeMap::new();
    let mut queue: BTreeMap<String, Value> = BTreeMap::new();
    for row in &queue_read.values {
        let class = s(row, "warning_class");
        if class.trim().is_empty() {
            continue;
        }
        if s(row, "kind") == "baseline" {
            baselines
                .entry(class)
                .or_insert_with(|| u(row, "baseline_count"));
        } else {
            queue.insert(class, row.clone());
        }
    }
    let mut classes: BTreeSet<String> = audit.keys().cloned().collect();
    classes.extend(baselines.keys().cloned());
    classes.extend(queue.keys().cloned());

    let audit_total: u64 = audit.values().sum();
    let mut lines = vec![harness::panel_header(
        "⚖ Warning audit-to-queue reconciliation (UE-599)",
        &[
            ("classes", classes.len()),
            ("audited warnings", audit_total as usize),
            ("queue entries", queue.len()),
        ],
    )];
    if classes.is_empty() {
        lines.extend(harness::empty_state(
            "warning classes",
            &queue_path,
            "running a build (warnings audit from task output / orchestration-warnings.jsonl) and queueing classes in warning-burndown.jsonl via record_warning_queue_entry",
        ));
        lines.push(ledger_note(
            &super::ai_live_orchestration::warnings_path(&inputs.root),
            &warnings_ledger,
            "build runs record warnings (path/message) here",
        ));
        return lines;
    }
    let records: Vec<WarningReconciliation> = classes
        .iter()
        .take(MAX_RECORDS)
        .map(|class| {
            let audit_count = audit.get(class).copied().unwrap_or(0);
            let baseline = baselines.get(class).copied();
            let entry = queue.get(class);
            let in_queue = baseline.is_some() || entry.is_some();
            // Queue count is what the queue ledger holds for the
            // class: its first-seen baseline count. Drift between
            // audit and baseline is exactly what reconciliation
            // must surface, not reconcile away.
            let queue_count = baseline.unwrap_or(0);
            let disposition = entry.map(|row| s(row, "disposition")).unwrap_or_default();
            let resolved = matches!(
                disposition.to_ascii_lowercase().as_str(),
                "resolved" | "fixed" | "done" | "wontfix" | "won't fix"
            );
            WarningReconciliation {
                warning_class: class.clone(),
                audit_count,
                queue_count,
                unqueued: if in_queue { 0 } else { audit_count },
                // Queue entries for warnings the audit no longer
                // sees are phantom unless dispositioned resolved.
                phantom_entries: if audit_count == 0 && !resolved {
                    queue_count
                } else {
                    0
                },
                owner_assigned: entry.is_some_and(|row| !s(row, "owner").trim().is_empty()),
                deadline_set: entry.is_some_and(|row| {
                    u(row, "deadline_days") > 0 || !s(row, "deadline").trim().is_empty()
                }),
            }
        })
        .collect();
    lines.extend(warning_reconciliation_lines(&records));
    if classes.len() > MAX_RECORDS {
        lines.push(format!(
            "…and {} class(es) beyond the {MAX_RECORDS}-record cap, counted not shown",
            classes.len() - MAX_RECORDS
        ));
    }
    lines.push(
        "queue count = first-seen baseline queued in warning-burndown.jsonl; audit count = warnings parsed now from task output + orchestration-warnings.jsonl (deduped). A mismatch is drift between the ledgers, surfaced not reconciled away; opening this panel queues nothing."
            .into(),
    );
    lines.push(ledger_note(
        &queue_path,
        &queue_read,
        "queue entries append via record_warning_queue_entry (warning_class/owner/disposition/deadline_days); baselines establish from the burn-down panels",
    ));
    lines.push(ledger_note(
        &super::ai_live_orchestration::warnings_path(&inputs.root),
        &warnings_ledger,
        "build runs record warnings (path/message) here",
    ));
    lines
}

// ---------- UE-600 preset UI exposure / apply preview ----------

/// One real preset definition expanded to its assignments:
/// built-ins by applying the preset to a default `AiConfig` and
/// diffing rows; user presets from the settings files.
struct PresetDef {
    name: String,
    selector: Option<&'static str>,
    assignments: Vec<(String, String)>,
    source: String,
}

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

/// The ten built-in presets, expanded from the real config code.
/// A preset's governed keys are the union of rows any variant in
/// its group moves away from default, so the default variant
/// still expands to its full governed set.
fn builtin_presets() -> Vec<PresetDef> {
    use crate::config::{AutonomyPreset, BudgetPreset, VerificationPreset};
    let defaults: BTreeMap<String, String> = crate::config::AiConfig::default()
        .rows()
        .into_iter()
        .map(|row| (row.id.to_string(), row.value))
        .collect();
    let mut variants: Vec<(&str, &str, &'static str, BTreeMap<String, String>)> = Vec::new();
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
        .map(|(group, label, selector, rows)| PresetDef {
            name: format!("{group}:{label}"),
            selector: Some(selector),
            assignments: governed
                .get(selector)
                .map(|keys| {
                    keys.iter()
                        .filter_map(|key| rows.get(key).map(|value| (key.clone(), value.clone())))
                        .collect()
                })
                .unwrap_or_default(),
            source: "crate::config preset definition".to_string(),
        })
        .collect()
}

/// User presets from the settings files (`agent.ai.presets` or a
/// top-level `presets` object), flat or `{settings: {...}}`.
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
            let settings =
                if let Some(inner) = definition.get("settings").and_then(Value::as_object) {
                    inner.clone()
                } else if let Some(flat) = definition.as_object() {
                    flat.clone()
                } else {
                    notes.push(format!(
                        "user preset {name} in {} is not an object — named, not previewed",
                        path.display()
                    ));
                    continue;
                };
            defs.push(PresetDef {
                name: name.clone(),
                selector: None,
                assignments: settings
                    .iter()
                    .map(|(key, value)| {
                        let rendered = match value {
                            Value::String(text) => text.clone(),
                            other => other.to_string(),
                        };
                        (key.clone(), rendered)
                    })
                    .collect(),
                source: path.display().to_string(),
            });
        }
    }
    (defs, notes)
}

pub fn preset_exposure_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let live: BTreeMap<&str, &str> = inputs
        .settings_rows
        .iter()
        .map(|row| (row.id.as_str(), row.value.as_str()))
        .collect();
    let (users, mut notes) = user_presets(inputs);
    let mut defs = builtin_presets();
    let builtin_count = defs.len();
    defs.extend(users);

    let applies_path = preset_applies_path(&inputs.root);
    let applies_read = harness::read_jsonl(&applies_path);
    let mut applied_without_preview: BTreeMap<String, u64> = BTreeMap::new();
    let mut recorded_revert: BTreeMap<String, bool> = BTreeMap::new();
    for row in &applies_read.values {
        let preset = s(row, "preset");
        if preset.is_empty() {
            continue;
        }
        if !b(row, "previewed_before_apply") {
            *applied_without_preview.entry(preset.clone()).or_insert(0) += 1;
        }
        if let Some(revert) = opt_b(row, "revert_available") {
            recorded_revert.insert(preset, revert);
        }
    }

    let mut lines = vec![harness::panel_header(
        "🎛 Preset UI exposure and apply preview (UE-600)",
        &[
            ("presets", defs.len()),
            ("built-in", builtin_count),
            ("user", defs.len() - builtin_count),
        ],
    )];
    lines.push(
        "preview below is computed against the live settings rows before anything applies; the settings selector itself still applies on cycle with no preview, and opening this panel applies nothing"
            .into(),
    );
    let mut preview_lines: Vec<String> = Vec::new();
    let records: Vec<PresetExposure> = defs
        .iter()
        .take(MAX_RECORDS)
        .map(|def| {
            // Settings this preset would change from live values:
            // the real apply preview, per preset.
            let changes: Vec<String> = def
                .assignments
                .iter()
                .filter(|(key, value)| live.get(key.as_str()).copied() != Some(value.as_str()))
                .map(|(key, value)| {
                    format!(
                        "{key}: {} -> {value}",
                        live.get(key.as_str()).copied().unwrap_or("(unset)")
                    )
                })
                .collect();
            if !changes.is_empty() {
                preview_lines.push(format!(
                    "  preview {} ({}): {}",
                    def.name,
                    def.source,
                    changes.join(", ")
                ));
            }
            let shown_in_ui = match def.selector {
                // Built-in is exposed iff its selector row is in
                // the live settings model both surfaces render.
                Some(selector) => live.contains_key(selector),
                // A user preset is exposed only if some live row
                // names it; no settings surface lists them today.
                None => inputs
                    .settings_rows
                    .iter()
                    .any(|row| row.value == def.name || row.label == def.name),
            };
            PresetExposure {
                preset: def.name.clone(),
                shown_in_ui,
                // The selector applies on cycle (AiConfig::cycle)
                // with no preview step; this panel is the preview,
                // not the apply path. Fed honestly.
                preview_before_apply: false,
                settings_changed: changes.len() as u64,
                // Every change above is previewed here.
                settings_previewed: changes.len() as u64,
                // Built-ins revert by cycling the selector back;
                // user presets only when an apply record proves a
                // revert path.
                revert_available: recorded_revert
                    .get(&def.name)
                    .copied()
                    .unwrap_or(def.selector.is_some()),
                applied_without_preview: applied_without_preview
                    .get(&def.name)
                    .copied()
                    .unwrap_or(0),
            }
        })
        .collect();
    lines.extend(preset_exposure_lines(&records));
    lines.extend(preview_lines);
    if defs.len() > MAX_RECORDS {
        lines.push(format!(
            "…and {} preset(s) beyond the {MAX_RECORDS}-record cap, counted not shown",
            defs.len() - MAX_RECORDS
        ));
    }
    if defs.len() == builtin_count {
        lines.push(
            "no user presets defined in the settings files (agent.ai.presets) — exposure covers the built-ins only"
                .into(),
        );
    }
    lines.append(&mut notes);
    lines.push(ledger_note(
        &applies_path,
        &applies_read,
        "a preset-apply path records each apply via record_preset_apply (previewed or not, revert path or not)",
    ));
    lines
}

// ---------- UE-605 PatchProof bundle completeness gate ----------

pub fn proof_bundle_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (changed, total_changed, git_error) = changed_subjects(inputs);
    let obligations_path = super::ai_live_r37_proof::obligations_path(&inputs.root);
    let obligations_read = harness::read_jsonl(&obligations_path);
    let discharged: BTreeSet<String> = obligations_read
        .values
        .iter()
        .map(|row| s(row, "discharge"))
        .filter(|key| !key.is_empty())
        .collect();
    let reviews_path = super::ai_live_orchestration::reviews_path(&inputs.root);
    let reviews_read = harness::read_jsonl(&reviews_path);
    let mutation_path = super::ai_live_r37_verification::mutation_runs_path(&inputs.root);
    let mutation_read = harness::read_jsonl(&mutation_path);
    let accepted_path = super::ai_live_r37_proof::accepted_patches_path(&inputs.root);
    let accepted_read = harness::read_jsonl(&accepted_path);

    // Independent review evidence: an approving reviewer who is
    // not the author and did not see author context. Self-review
    // never counts, however it is labeled.
    let independent_review = |subject: &str, author: &str| -> bool {
        reviews_read.values.iter().any(|row| {
            let reviewer = s(row, "reviewer");
            (subject.is_empty() || s(row, "subject") == subject)
                && b(row, "approve")
                && !reviewer.is_empty()
                && reviewer != author
                && opt_b(row, "reviewer_saw_author_context") != Some(true)
        })
    };
    let self_review_only = |subject: &str, author: &str| -> bool {
        let any_review = reviews_read.values.iter().any(|row| {
            (subject.is_empty() || s(row, "subject") == subject) && !s(row, "reviewer").is_empty()
        });
        any_review && !independent_review(subject, author)
    };
    // Mutation results exist only when a mutation run recorded
    // outcomes; a plan or a toggle is not a result.
    let mutation_results = mutation_read.values.iter().any(|row| {
        u(row, "killed") + u(row, "survived") + u(row, "mutants_run") > 0
            || opt_b(row, "verdict_recorded") == Some(true)
    });
    // Regression results: a recorded test outcome in the reviews
    // ledger. Session test counts carry no provenance (they may
    // be generated tests) and never count as the oracle here.
    let regression_results = reviews_read.values.iter().any(|row| {
        opt_b(row, "tests_passed") == Some(true) && opt_b(row, "build_passed") != Some(false)
    });
    let property_tests = reviews_read
        .values
        .iter()
        .any(|row| opt_b(row, "property_tests_passed") == Some(true));
    // Requirement trace: discharged proof obligations naming a
    // changed file, or a contract's verification criteria.
    let traced_files: BTreeSet<&str> = discharged
        .iter()
        .filter_map(|key| key.split('|').next())
        .collect();
    let requirement_trace = changed
        .iter()
        .any(|file| traced_files.contains(file.as_str()))
        || inputs
            .contracts
            .iter()
            .any(|contract| !contract.verification_criteria.is_empty());
    let unresolved_assumptions = inputs
        .contracts
        .iter()
        .filter(|contract| matches!(contract.state, ContractState::Proposed))
        .count() as u64
        + inputs.diagnostics.len() as u64;

    let mut lines = vec![harness::panel_header(
        "🧾 PatchProof bundle completeness gate (UE-605)",
        &[
            ("changed files", total_changed),
            ("accepted patches", accepted_read.values.len()),
            ("reviews", reviews_read.values.len()),
        ],
    )];
    if let Some(e) = &git_error {
        lines.push(format!(
            "⚠ git status unavailable ({e}) — working-tree bundle scope unknown"
        ));
    }
    lines.push(format!(
        "session tests passed {} failed {} — unprovenanced counts, never counted as regression oracle; generated tests and self-review do not complete a bundle",
        inputs.tests_passed, inputs.tests_failed
    ));

    let mut records: Vec<ProofBundle> = Vec::new();
    if total_changed > 0 || !changed.is_empty() {
        records.push(ProofBundle {
            patch: format!("working tree ({total_changed} changed file(s))"),
            requirement_trace,
            regression_results,
            property_tests,
            mutation_results,
            independent_reviewer: independent_review("", ""),
            self_review_only: self_review_only("", ""),
            unresolved_assumptions,
            assumptions_disclosed: unresolved_assumptions == 0
                || inputs
                    .contracts
                    .iter()
                    .any(|contract| !contract.verification_criteria.is_empty()),
        });
    }
    for row in accepted_read.values.iter().take(MAX_RECORDS) {
        let id = s(row, "id");
        let author = s(row, "author");
        let reviewer = s(row, "reviewer");
        // Independence is measured, not claimed: reviewer distinct
        // from author, isolated, with independent evidence.
        let independent = !reviewer.is_empty()
            && reviewer != author
            && b(row, "reviewer_isolated")
            && u(row, "evidence_independent") > 0;
        records.push(ProofBundle {
            patch: if id.is_empty() {
                "(unnamed accepted patch)".to_string()
            } else {
                id.clone()
            },
            requirement_trace: discharged.iter().any(|key| key.starts_with(&id)) && !id.is_empty(),
            regression_results: b(row, "tests_passed") && u(row, "evidence_independent") > 0,
            property_tests: opt_b(row, "property_tests_passed") == Some(true),
            mutation_results: opt_b(row, "mutation_results") == Some(true),
            independent_reviewer: independent,
            self_review_only: !independent && (reviewer == author || u(row, "evidence_self") > 0),
            unresolved_assumptions: u(row, "unresolved_assumptions"),
            assumptions_disclosed: opt_b(row, "assumptions_disclosed") == Some(true)
                || u(row, "unresolved_assumptions") == 0,
        });
    }
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "patches to bundle",
            &accepted_path,
            "changing files in the working tree, or recording an accepted patch via append_accepted_patch with its review evidence",
        ));
    } else {
        lines.extend(proof_bundle_lines(&records));
    }
    if accepted_read.values.len() > MAX_RECORDS {
        lines.push(format!(
            "…and {} accepted patch(es) beyond the {MAX_RECORDS}-record cap, counted not shown",
            accepted_read.values.len() - MAX_RECORDS
        ));
    }
    lines.push(ledger_note(
        &obligations_path,
        &obligations_read,
        "proof obligations discharge here (discharge = file|surface, with evidence)",
    ));
    lines.push(ledger_note(
        &reviews_path,
        &reviews_read,
        "independent reviewers record verdicts here (subject/reviewer/approve, saw-author-context named)",
    ));
    lines.push(ledger_note(
        &mutation_path,
        &mutation_read,
        "mutation runs record killed/survived outcomes here",
    ));
    lines.push(ledger_note(
        &accepted_path,
        &accepted_read,
        "accepted patches record author/reviewer/evidence independence here",
    ));
    lines
}

// ---------- UE-606 escalation regret calibration vs Agentless ----------

#[derive(Default)]
struct RouteAgg {
    agentless_baseline_run: bool,
    escalations: u64,
    escalations_justified: u64,
    accepted_cost_cents: u64,
    accepted: u64,
    budgets: BTreeSet<u64>,
    regret_logged: bool,
}

/// Autonomy ladder rank; unknown modes rank above the ladder and
/// are excluded by callers, never folded into a rung. Pure.
fn mode_rank(mode: &str) -> usize {
    match mode.replace('_', "-").as_str() {
        "deterministic" => 0,
        "agentless" => 1,
        "single-agent" => 2,
        "multi-trajectory" => 3,
        _ => 4,
    }
}

pub fn escalation_regret_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let feed_path = super::ai_live_r38_context::regret_feed_path(&inputs.root);
    let feed_read = harness::read_jsonl(&feed_path);
    let trajectory_path = super::ai_live_r37_trajectory::regret_outcomes_path(&inputs.root);
    let trajectory_read = harness::read_jsonl(&trajectory_path);
    let escalations_path = super::ai_live_r37_trajectory::escalations_path(&inputs.root);
    let escalations_read = harness::read_jsonl(&escalations_path);

    let mut routes: BTreeMap<String, RouteAgg> = BTreeMap::new();
    let mut unknown_mode_rows = 0usize;
    let mut outcome = |routes: &mut BTreeMap<String, RouteAgg>,
                       class: &str,
                       mode: &str,
                       cheapest: &str,
                       accepted: bool,
                       cost_cents: u64,
                       budget_cents: u64| {
        let agg = routes.entry(class.to_string()).or_default();
        agg.regret_logged = true;
        if mode_rank(mode) <= 1 || mode_rank(cheapest) <= 1 {
            agg.agentless_baseline_run = true;
        }
        if accepted && cost_cents > 0 {
            agg.accepted_cost_cents += cost_cents;
            agg.accepted += 1;
        }
        if budget_cents > 0 {
            agg.budgets.insert(budget_cents);
        }
    };
    for row in &feed_read.values {
        if s(row, "type") == "prediction" {
            continue;
        }
        let mode = s(row, "chosen_mode");
        if mode_rank(&mode) > 3 {
            unknown_mode_rows += 1;
            continue;
        }
        let class = s(row, "task_class");
        let class = if class.is_empty() {
            "unclassified".to_string()
        } else {
            class
        };
        outcome(
            &mut routes,
            &class,
            &mode,
            &s(row, "cheapest_succeeding_mode"),
            b(row, "accepted"),
            u(row, "cost_cents"),
            u(row, "budget_cents"),
        );
    }
    for row in &trajectory_read.values {
        let mode = s(row, "strategy");
        if mode_rank(&mode) > 3 {
            unknown_mode_rows += 1;
            continue;
        }
        let cost = f(row, "cost_cents").round().max(0.0) as u64;
        outcome(
            &mut routes,
            &format!("recorded turns ({})", mode.replace('_', "-")),
            &mode,
            "",
            b(row, "accepted"),
            cost,
            0,
        );
    }
    for row in &escalations_read.values {
        let task = s(row, "task");
        if task.is_empty() {
            continue;
        }
        let agg = routes.entry(task).or_default();
        agg.escalations += 1;
        // Justified only with cited failure evidence and an
        // accepted outcome; an escalation that merely happened
        // is not justified by having happened.
        if !s(row, "evidence").trim().is_empty() && b(row, "accepted") {
            agg.escalations_justified += 1;
        }
        if mode_rank(&s(row, "from")) <= 1 {
            agg.agentless_baseline_run = true;
        }
    }

    let mut lines = vec![harness::panel_header(
        "🎚 Autonomy escalation regret calibration (UE-606)",
        &[
            ("routes", routes.len()),
            (
                "outcomes",
                feed_read.values.len() + trajectory_read.values.len(),
            ),
            ("escalations", escalations_read.values.len()),
        ],
    )];
    lines.push(format!(
        "live autonomy preset '{}'; equal budgets are claimed only when recorded outcome budgets prove one budget per route — unrecorded budgets are unknown, fed fail-closed",
        inputs.policy.autonomy_label
    ));
    if routes.is_empty() {
        lines.extend(harness::empty_state(
            "routed turn outcomes",
            &feed_path,
            "finished agent turns recorded by the regret outcome recorder (append_regret_outcome_feed / append_regret_outcome), escalations via append_escalation",
        ));
        lines.push(ledger_note(
            &trajectory_path,
            &trajectory_read,
            "finished turns record strategy/accepted/cost here",
        ));
        lines.push(ledger_note(
            &escalations_path,
            &escalations_read,
            "routing records each escalation with its failure evidence here",
        ));
        return lines;
    }
    let records: Vec<EscalationRegret> = routes
        .iter()
        .take(MAX_RECORDS)
        .map(|(route, agg)| EscalationRegret {
            route: route.clone(),
            agentless_baseline_run: agg.agentless_baseline_run,
            escalations: agg.escalations,
            escalations_justified: agg.escalations_justified,
            cost_per_accepted_cents: if agg.accepted > 0 {
                agg.accepted_cost_cents.div_ceil(agg.accepted)
            } else {
                0
            },
            equal_budgets: agg.budgets.len() == 1,
            regret_logged: agg.regret_logged,
        })
        .collect();
    lines.extend(escalation_regret_lines(&records));
    if routes.len() > MAX_RECORDS {
        lines.push(format!(
            "…and {} route(s) beyond the {MAX_RECORDS}-record cap, counted not shown",
            routes.len() - MAX_RECORDS
        ));
    }
    if unknown_mode_rows > 0 {
        lines.push(format!(
            "⚠ {unknown_mode_rows} recorded outcome(s) name an unknown autonomy mode — counted and excluded, never folded into a rung"
        ));
    }
    lines.push(ledger_note(
        &feed_path,
        &feed_read,
        "finished agent turns record regret outcomes here",
    ));
    lines.push(ledger_note(
        &escalations_path,
        &escalations_read,
        "routing records each escalation with its failure evidence here",
    ));
    lines
}

// ---------- UE-607 delegation authority attenuation ----------

/// Authority rank of a permission/tool token; payment outranks
/// delegate outranks execute outranks write outranks read.
/// Unknown tokens rank as write (they change something until
/// proven read-only). Pure.
fn authority_rank(token: &str) -> usize {
    let token = token.to_ascii_lowercase();
    if token.contains("payment") || token.contains("pay") {
        4
    } else if token.contains("delegate") || token.contains("spawn") {
        3
    } else if token.contains("execute") || token.contains("exec") || token.contains("shell") {
        2
    } else if token.contains("read") || token.contains("list") || token.contains("get") {
        0
    } else {
        1
    }
}

fn max_authority(tokens: &[String]) -> usize {
    tokens.iter().map(|t| authority_rank(t)).max().unwrap_or(0)
}

pub fn authority_attenuation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let decision_path = super::ai_live_mcp::decision_log_path(&inputs.root);
    let (decisions, decision_malformed) =
        super::ai_live_mcp::read_decision_log(&decision_path, &[]);
    let receipts_path = super::ai_live_r38_proof::authority_receipts_path(&inputs.root);
    let receipts_read = harness::read_jsonl(&receipts_path);
    let decision_log_complete = !decisions.is_empty()
        && decision_malformed == 0
        && receipts_read.values.len() >= decisions.len();
    let approval_required = setting_on(inputs, "a2a_approval", true);
    let subdelegation_allowed = setting_on(inputs, "a2a_subdelegation", false);

    let mut lines = vec![harness::panel_header(
        "🔐 Delegation authority attenuation (UE-607)",
        &[
            ("agents", inputs.nodes.len()),
            ("contracts", inputs.contracts.len()),
            ("logged decisions", decisions.len()),
            ("authority receipts", receipts_read.values.len()),
        ],
    )];
    lines.push(format!(
        "approval required for delegation: {}; subdelegation allowed: {}; retrieved text stays untrusted data — no live input may mark it trusted",
        if approval_required { "on" } else { "OFF" },
        if subdelegation_allowed { "on" } else { "off" },
    ));

    let mut records: Vec<AuthorityAttenuation> = Vec::new();
    for node in inputs.nodes.iter().filter(|node| node.parent.is_some()) {
        let parent = inputs
            .nodes
            .iter()
            .find(|candidate| Some(&candidate.id) == node.parent.as_ref());
        let child_tokens: Vec<String> = node
            .permissions
            .iter()
            .chain(node.scoped_tools.iter())
            .cloned()
            .collect();
        let (child_exceeds_parent, scoped_secrets) = match parent {
            Some(parent) => {
                let parent_tokens: Vec<String> = parent
                    .permissions
                    .iter()
                    .chain(parent.scoped_tools.iter())
                    .cloned()
                    .collect();
                let exceeds = max_authority(&child_tokens) > max_authority(&parent_tokens)
                    || child_tokens
                        .iter()
                        .any(|token| !parent_tokens.contains(token))
                    // 0 = uncapped: an uncapped child under a
                    // capped parent exceeds the parent.
                    || (parent.budget.max_cost_cents > 0
                        && (node.budget.max_cost_cents == 0
                            || node.budget.max_cost_cents > parent.budget.max_cost_cents))
                    || (parent.budget.max_tokens > 0
                        && (node.budget.max_tokens == 0
                            || node.budget.max_tokens > parent.budget.max_tokens));
                // Secrets are scoped only when the child's tool
                // set is an explicit subset, not inherited whole.
                let scoped = !node.scoped_tools.is_empty()
                    && node
                        .scoped_tools
                        .iter()
                        .all(|tool| parent_tokens.contains(tool));
                (exceeds, scoped)
            }
            // Parent not in the live roster: attenuation cannot
            // be proven, fed fail-closed.
            None => (true, false),
        };
        let contract = inputs
            .contracts
            .iter()
            .find(|contract| contract.agent_id == node.id);
        records.push(AuthorityAttenuation {
            delegation: format!(
                "{} -> {}",
                node.parent.as_deref().unwrap_or("(unknown parent)"),
                node.id
            ),
            child_exceeds_parent,
            payment_authority_delegated: child_tokens
                .iter()
                .any(|token| authority_rank(token) >= 4),
            // Nothing in live inputs marks retrieved text
            // trusted; a memory entry authored by retrieved
            // content claiming trust would surface here.
            retrieved_text_trusted: inputs.memory.iter().any(|entry| {
                entry.author.eq_ignore_ascii_case(&node.id)
                    && entry
                        .tags
                        .iter()
                        .any(|tag| tag.eq_ignore_ascii_case("trusted-retrieved"))
            }),
            approval_survives_delegation: approval_required
                && contract.is_some_and(|contract| {
                    matches!(
                        contract.state,
                        ContractState::Approved
                            | ContractState::Executing
                            | ContractState::Verifying
                            | ContractState::Fulfilled
                    )
                }),
            decision_log_complete,
            scoped_secrets,
        });
    }
    // Allowed payment decisions in the log are delegations of
    // payment authority whether or not a roster child names them.
    let payment_decisions = decisions
        .iter()
        .filter(|decision| decision.authority == "payment" && decision.allowed)
        .count();
    if payment_decisions > 0 {
        records.push(AuthorityAttenuation {
            delegation: format!("decision log ({payment_decisions} allowed payment decision(s))"),
            child_exceeds_parent: false,
            payment_authority_delegated: true,
            retrieved_text_trusted: false,
            approval_survives_delegation: approval_required,
            decision_log_complete,
            scoped_secrets: false,
        });
    }

    if records.is_empty() {
        lines.extend(harness::empty_state(
            "delegations",
            &decision_path,
            "delegating to a child agent under a contract (roster parent/child with scoped tools), with authority decisions logged and receipted",
        ));
    } else {
        lines.extend(authority_attenuation_lines(
            &records[..records.len().min(MAX_RECORDS)],
        ));
        if records.len() > MAX_RECORDS {
            lines.push(format!(
                "…and {} delegation(s) beyond the {MAX_RECORDS}-record cap, counted not shown",
                records.len() - MAX_RECORDS
            ));
        }
    }
    if decision_malformed > 0 {
        lines.push(format!(
            "⚠ {decision_malformed} malformed decision-log line(s) in {} — the log is incomplete by its own contents",
            decision_path.display()
        ));
    }
    if !decisions.is_empty() && receipts_read.values.len() < decisions.len() {
        lines.push(format!(
            "{} logged decision(s) but only {} authority receipt(s) — decisions without receipts are unproven",
            decisions.len(),
            receipts_read.values.len()
        ));
    }
    lines.push(ledger_note(
        &receipts_path,
        &receipts_read,
        "authority minting records a receipt per decision here",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ai_live_orchestration::{LiveSetting, OrchestrationPolicy};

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

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-r39-{tag}-{}-{}",
            std::process::id(),
            harness::now_unix()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn blame_counts_only_committed_lines() {
        let text = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa 1 1 1\nauthor A\n\tone\n\
                    0000000000000000000000000000000000000000 2 2 1\n\ttwo\n";
        assert_eq!(blame_counts(text), (2, 1));
    }

    #[test]
    fn fold_proof_unknown_never_proves() {
        assert_eq!(fold_proof(None, None), None);
        assert_eq!(fold_proof(Some(true), None), None);
        assert_eq!(fold_proof(Some(true), Some(true)), Some(true));
        assert_eq!(fold_proof(Some(true), Some(false)), Some(false));
    }

    #[test]
    fn criterion_variance_is_ci_width_proxy() {
        let estimates = serde_json::json!({
            "mean": {
                "point_estimate": 100.0,
                "confidence_interval": {"lower_bound": 95.0, "upper_bound": 105.0}
            }
        });
        assert_eq!(criterion_variance_pct(&estimates), Some(10));
        assert_eq!(criterion_variance_pct(&serde_json::json!({})), None);
        let sample = serde_json::json!({"iters": [1, 2, 3]});
        assert_eq!(criterion_runs(&sample), 3);
    }

    #[test]
    fn warning_class_prefers_lint_code() {
        assert_eq!(warning_class("dead_code", "whatever"), "dead_code");
        assert_eq!(warning_class("", "unused variable: x"), "unused");
        assert_eq!(warning_class("", "something else"), "uncoded");
    }

    #[test]
    fn authority_rank_orders_lattice() {
        assert!(authority_rank("payment") > authority_rank("delegate"));
        assert!(authority_rank("delegate") > authority_rank("execute"));
        assert!(authority_rank("execute") > authority_rank("write_file"));
        assert!(authority_rank("write_file") > authority_rank("read_file"));
        assert_eq!(mode_rank("agentless"), 1);
        assert_eq!(mode_rank("nonsense"), 4);
    }

    #[test]
    fn preset_exposure_previews_against_live_rows() {
        let root = temp_root("preset");
        let mut live = inputs(root.clone());
        live.settings_rows = crate::config::AiConfig::default()
            .rows()
            .into_iter()
            .map(|row| LiveSetting {
                id: row.id.to_string(),
                group: row.group.to_string(),
                label: row.label.clone(),
                value: row.value.clone(),
            })
            .collect();
        let lines = preset_exposure_lines_live(&live);
        let text = lines.join("\n");
        assert!(text.contains("autonomy:cautious"), "{text}");
        assert!(text.contains("preview autonomy:cautious"), "{text}");
        // Selector applies on cycle without preview: named, not hidden.
        assert!(text.contains("APPLY WITHOUT PREVIEW"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn empty_stores_are_honest_empty_states() {
        let root = temp_root("empty");
        let live = inputs(root.clone());
        for lines in [
            exploit_attestation_lines_live(&live),
            bench_provenance_lines_live(&live),
            warning_reconciliation_lines_live(&live),
            escalation_regret_lines_live(&live),
            authority_attenuation_lines_live(&live),
        ] {
            let text = lines.join("\n");
            assert!(
                text.contains("No ") || text.contains("absent"),
                "expected honest empty state: {text}"
            );
        }
        // Opening panels wrote nothing.
        assert!(!root.join(".termed").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn exploit_attestation_aggregates_recorded_runs() {
        let root = temp_root("exploit");
        record_exploit_attestation(&root, "runner-a", true, true, true).unwrap();
        super::super::ai_live_r38_proof::record_exploit_run(
            &root,
            "finding-1",
            true,
            0,
            false,
            true,
            true,
        )
        .unwrap();
        // The run row names no runner, so it aggregates unnamed
        // and cannot borrow runner-a's attestation.
        let live = inputs(root.clone());
        let text = exploit_attestation_lines_live(&live).join("\n");
        assert!(text.contains("runner-a"), "{text}");
        assert!(text.contains("unnamed"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn warning_reconciliation_names_unqueued() {
        let root = temp_root("warnings");
        let mut live = inputs(root.clone());
        live.task_output = vec![
            "warning: unused variable: `x`".into(),
            "  --> src/main.rs:3:9".into(),
        ];
        let text = warning_reconciliation_lines_live(&live).join("\n");
        assert!(text.contains("UNQUEUED"), "{text}");
        let _ = std::fs::remove_dir_all(root);
    }
}
