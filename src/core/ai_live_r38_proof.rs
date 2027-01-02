//! UE round 38, packet P3: live-input adapters for the mutation /
//! authority-minting / security-proof spines (UE-544, UE-564,
//! UE-584, UE-545, UE-565, UE-585, UE-557, UE-577). Their engines in
//! ai_verdict / ai_closure / ai_continuity were fed `&[]` — honest
//! zero state, but zero state forever. This module feeds them from
//! real state instead, reusing round 35's [`LiveInputs`]:
//!
//! - the git working tree (dirty set via `scm`), open buffers,
//!   diagnostics, live test counts, the agent trace, and AI policy
//!   settings (verify_mutation / verify_security toggles, wall-clock
//!   budget, autonomy preset, subdelegation now change verdicts);
//! - round 37's mutation ledgers (`verification-mutation-plans.jsonl`,
//!   `verification-mutation-runs.jsonl`) and the round-33 MCP
//!   authority decision log — the real records those subsystems
//!   already produce;
//! - new persisted ledgers under `<workspace>/.termed/` via the
//!   shared harness, with writer helpers execution paths record
//!   through: `proof-mutation-invocations.jsonl`,
//!   `proof-mutation-subprocess.jsonl`,
//!   `proof-mutation-isolation.jsonl`, `proof-authority-receipts.jsonl`,
//!   `proof-security-findings.jsonl`, `proof-exploit-runs.jsonl`.
//!
//! Honesty rules match ai_live_r37_*: containment and coverage are
//! measured from records or named unknown — never assumed. A
//! mutation run with no sandbox/isolation record is fed to the
//! engine as unproven (the engine flags it) and the panel says
//! "unknown, treated as unproven", not "sandboxed". A logged
//! authority decision with no matching receipt is fed as unminted
//! and voids under the engine, because that is what the records
//! show. Absent ledgers are honest empty states naming the path
//! and what populates it; malformed lines are counted. Nothing
//! here runs a mutant, mints a receipt, or executes an exploit;
//! panels decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_trace::TraceEventKind;
use super::ai_closure::{
    exploit_sandbox_lines, minting_integration_lines, mutation_subprocess_lines, ExploitSandbox,
    MintingIntegration, MutationSubprocess,
};
use super::ai_continuity::{
    minting_coverage_lines, mutation_isolation_lines, MintingCoverage, MutationIsolation,
};
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_live_r37_verification::{
    mutation_plans_path, mutation_runs_path, mutation_threshold,
};
use super::ai_synthesis::LoggedDecision;
use super::ai_verdict::{
    mutation_invocation_lines, receipt_mint_lines, security_adversary_lines, MutationInvocation,
    ReceiptMint, SecurityFinding,
};
use super::scm;

/// Records fed to an engine per panel (latest first-class); older
/// records are counted and named, never silently dropped.
pub const MAX_RECORDS: usize = 40;
/// Mint-latency bound when no mint-latency setting names one. A
/// named policy constant, not a measurement; panels say so.
pub const DEFAULT_MAX_MINT_LATENCY_MS: u64 = 1_000;

// ---------- persisted ledgers (.termed/) ----------

pub fn mutation_invocations_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-mutation-invocations.jsonl")
}
pub fn mutation_subprocess_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-mutation-subprocess.jsonl")
}
pub fn mutation_isolation_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-mutation-isolation.jsonl")
}
pub fn authority_receipts_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-authority-receipts.jsonl")
}
pub fn security_findings_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-security-findings.jsonl")
}
pub fn exploit_runs_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-exploit-runs.jsonl")
}

/// Writer a mutation runner records a governed invocation through
/// (UE-544) before it spawns anything.
pub fn record_mutation_invocation(root: &Path, r: &MutationInvocation) -> Result<(), String> {
    harness::append_jsonl(
        &mutation_invocations_path(root),
        &serde_json::json!({
            "target": r.target, "mutants_planned": r.mutants_planned,
            "mutant_budget": r.mutant_budget,
            "per_mutant_timeout_ms": r.per_mutant_timeout_ms,
            "total_timeout_ms": r.total_timeout_ms,
            "sandboxed": r.sandboxed,
            "touches_uncommitted": r.touches_uncommitted,
            "equivalent_suppressed": r.equivalent_suppressed,
            "est_cost_cents": r.est_cost_cents,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer a mutation subprocess records its sandbox receipt through
/// (UE-564) when it exits.
pub fn record_mutation_subprocess(root: &Path, r: &MutationSubprocess) -> Result<(), String> {
    harness::append_jsonl(
        &mutation_subprocess_path(root),
        &serde_json::json!({
            "run": r.run, "mutant": r.mutant,
            "sandbox_enabled": r.sandbox_enabled,
            "sandbox_escape_attempts": r.sandbox_escape_attempts,
            "timeout_ms": r.timeout_ms, "elapsed_ms": r.elapsed_ms,
            "killed_on_timeout": r.killed_on_timeout,
            "exit_success": r.exit_success,
            "mutant_killed": r.mutant_killed,
            "verdict_recorded": r.verdict_recorded,
            "leftover_mutated_files": r.leftover_mutated_files,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer a mutation runner records its isolation proof through
/// (UE-584) after a run: pinned image, network, limits, leaks,
/// workspace cleanliness measured by the runner itself.
pub fn record_mutation_isolation(root: &Path, r: &MutationIsolation) -> Result<(), String> {
    harness::append_jsonl(
        &mutation_isolation_path(root),
        &serde_json::json!({
            "runner": r.runner,
            "sandbox_image_pinned": r.sandbox_image_pinned,
            "network_disabled": r.network_disabled,
            "cpu_limit_set": r.cpu_limit_set,
            "memory_limit_set": r.memory_limit_set,
            "mutants_run": r.mutants_run,
            "leaked_processes": r.leaked_processes,
            "workspace_clean_after": r.workspace_clean_after,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// One authority receipt as the gate must mint it at decision time
/// (UE-545/565/585). `minted_by_gate` and `mint_before_effect` are
/// recorded by the minter; panels never infer them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityReceipt {
    pub tool: String,
    pub authority: String,
    pub decision: String, // allow | deny
    pub prev_head: String,
    pub minted_hash: String,
    pub parent_receipt: String,
    pub minted_by_gate: bool,
    pub mint_before_effect: bool,
    pub decision_at_ms: u64,
    pub minted_at_ms: u64,
}

/// Writer the authority gate mints through at decision time.
pub fn record_authority_receipt(root: &Path, r: &AuthorityReceipt) -> Result<(), String> {
    harness::append_jsonl(
        &authority_receipts_path(root),
        &serde_json::json!({
            "tool": r.tool, "authority": r.authority, "decision": r.decision,
            "prev_head": r.prev_head, "minted_hash": r.minted_hash,
            "parent_receipt": r.parent_receipt,
            "minted_by_gate": r.minted_by_gate,
            "mint_before_effect": r.mint_before_effect,
            "decision_at_ms": r.decision_at_ms,
            "minted_at_ms": r.minted_at_ms,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer the security-adversary loop records a finding through
/// (UE-557); exploit outcomes are recorded, never asserted here.
pub fn record_security_finding(root: &Path, f: &SecurityFinding) -> Result<(), String> {
    harness::append_jsonl(
        &security_findings_path(root),
        &serde_json::json!({
            "title": f.title, "claimed_severity": f.claimed_severity,
            "exploit_test_before": f.exploit_test_before,
            "exploit_passed_before_fix": f.exploit_passed_before_fix,
            "fix_applied": f.fix_applied,
            "exploit_blocked_after_fix": f.exploit_blocked_after_fix,
            "regression_tests_passed": f.regression_tests_passed,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer an exploit sandbox records one execution through
/// (UE-577); panels aggregate executions per exploit, so
/// reproducibility is measured across real runs.
pub fn record_exploit_run(
    root: &Path,
    exploit: &str,
    ran_in_sandbox: bool,
    network_egress_attempts: u64,
    ran_against_real_workspace: bool,
    reproduced: bool,
    proof_recorded: bool,
) -> Result<(), String> {
    harness::append_jsonl(
        &exploit_runs_path(root),
        &serde_json::json!({
            "exploit": exploit, "ran_in_sandbox": ran_in_sandbox,
            "network_egress_attempts": network_egress_attempts,
            "ran_against_real_workspace": ran_against_real_workspace,
            "reproduced": reproduced, "proof_recorded": proof_recorded,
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
fn str_array(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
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

fn setting_value<'a>(inputs: &'a LiveInputs, id: &str) -> Option<&'a str> {
    inputs
        .settings_rows
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.value.as_str())
}

/// First numeric value among settings whose id/label contains
/// `needle`. Pure over rows; the setting actually moves outcomes.
pub fn numeric_setting(inputs: &LiveInputs, needle: &str) -> Option<(u64, String)> {
    for row in &inputs.settings_rows {
        let hay = format!("{} {}", row.id, row.label).to_ascii_lowercase();
        if hay.contains(needle) {
            let digits: String = row
                .value
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(v) = digits.parse::<u64>() {
                return Some((v, row.id.clone()));
            }
        }
    }
    None
}

/// Dirty working-tree paths from real `git status`, plus the error
/// when git cannot answer (named, never hidden as "clean").
fn dirty_files(root: &Path) -> (BTreeSet<String>, Option<String>) {
    match scm::status(root) {
        Ok(status) => (
            status
                .entries
                .iter()
                .filter(|e| !e.ignored())
                .map(|e| e.path.clone())
                .collect(),
            None,
        ),
        Err(e) => (BTreeSet::new(), Some(e)),
    }
}

fn mutation_gate_line(inputs: &LiveInputs) -> String {
    if inputs.policy.verify_mutation {
        let (pct, source) = mutation_threshold(inputs);
        format!("verify_mutation on; adequacy threshold {pct}% ({source})")
    } else {
        "verify_mutation OFF in AI settings — mutation evidence is not required by policy; \
         records below are audited anyway, verdicts do not gate acceptance"
            .into()
    }
}

fn security_gate_line(inputs: &LiveInputs) -> String {
    if inputs.policy.verify_security {
        "verify_security on; exploit proof gates finding closure".into()
    } else {
        "verify_security OFF in AI settings — security proof is not required by policy; \
         records below are audited anyway, verdicts do not gate acceptance"
            .into()
    }
}

// ---------- mutation ledgers shared by UE-544/564/584 ----------

struct MutationRunRow {
    run_id: String,
    changed_files: Vec<String>,
    results: Vec<(String, String, String)>, // mutant, file, outcome
}

fn mutation_run_rows(read: &harness::JsonlRead) -> Vec<MutationRunRow> {
    read.values
        .iter()
        .filter(|r| !s(r, "run_id").is_empty())
        .map(|r| MutationRunRow {
            run_id: s(r, "run_id"),
            changed_files: str_array(r, "changed_files"),
            results: r
                .get("results")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|x| (s(x, "mutant"), s(x, "file"), s(x, "outcome")))
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

fn equivalent_count(runs: &[MutationRunRow]) -> u64 {
    runs.iter()
        .flat_map(|r| &r.results)
        .filter(|(_, _, o)| o.trim().eq_ignore_ascii_case("equivalent"))
        .count() as u64
}

// ---------- UE-544: mutation runner invocation governor ----------

pub fn mutation_invocation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let inv_path = mutation_invocations_path(&inputs.root);
    let inv_read = harness::read_jsonl(&inv_path);
    let mut records: Vec<MutationInvocation> = inv_read
        .values
        .iter()
        .filter(|r| !s(r, "target").is_empty())
        .map(|r| MutationInvocation {
            target: s(r, "target"),
            mutants_planned: u(r, "mutants_planned"),
            mutant_budget: u(r, "mutant_budget"),
            per_mutant_timeout_ms: u(r, "per_mutant_timeout_ms"),
            total_timeout_ms: u(r, "total_timeout_ms"),
            sandboxed: b(r, "sandboxed"),
            touches_uncommitted: b(r, "touches_uncommitted"),
            equivalent_suppressed: u(r, "equivalent_suppressed"),
            est_cost_cents: u(r, "est_cost_cents"),
        })
        .collect();

    let plans_path = mutation_plans_path(&inputs.root);
    let plans_read = harness::read_jsonl(&plans_path);
    let runs_path = mutation_runs_path(&inputs.root);
    let runs_read = harness::read_jsonl(&runs_path);
    let runs = mutation_run_rows(&runs_read);
    let (dirty, git_err) = dirty_files(&inputs.root);
    let dirty_buffers = inputs.buffers.iter().filter(|b| b.dirty).count();

    // Proposal from the latest recorded plan, governed before any
    // runner spawns: sandbox attestation is unknown (no invocation
    // record), so the governor refuses until a runner records one —
    // containment is never assumed.
    let mut proposal_note = None;
    if let Some(plan) = plans_read.values.last() {
        let fingerprint = s(plan, "fingerprint");
        let target = format!("plan {fingerprint}");
        if !fingerprint.is_empty() && !records.iter().any(|r| r.target == target) {
            let mutants = plan
                .get("mutants")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let changed = str_array(plan, "changed_files");
            let touches =
                git_err.is_some() || changed.iter().any(|f| dirty.contains(f)) || dirty_buffers > 0;
            let per_mutant = mutants.iter().map(|m| u(m, "est_ms")).max().unwrap_or(0);
            let total = match u(plan, "budget_ms") {
                0 if inputs.policy.budget_wall_secs > 0 => {
                    inputs.policy.budget_wall_secs.saturating_mul(1000)
                }
                v => v,
            };
            let (budget, budget_src) = match numeric_setting(inputs, "mutant") {
                Some((v, id)) => (v, format!("setting {id}")),
                None => (0, "unknown (no mutant-budget setting)".into()),
            };
            records.push(MutationInvocation {
                target,
                mutants_planned: mutants.len() as u64,
                mutant_budget: budget,
                per_mutant_timeout_ms: per_mutant,
                total_timeout_ms: total,
                sandboxed: false,
                touches_uncommitted: touches,
                equivalent_suppressed: equivalent_count(&runs),
                est_cost_cents: 0,
            });
            proposal_note = Some(format!(
                "latest plan governed as a proposal: sandbox attestation unknown (treated as \
                 unproven, governor refuses), mutant budget {budget_src}, per-mutant timeout \
                 from the plan's largest estimate, cost unknown (local mutants unpriced), \
                 uncommitted-work check against {} dirty path(s) and {dirty_buffers} dirty buffer(s)",
                dirty.len()
            ));
        }
    }

    let total_records = records.len();
    if records.len() > MAX_RECORDS {
        records = records.split_off(records.len() - MAX_RECORDS);
    }
    let mut lines = vec![harness::panel_header(
        "🧬 Mutation runner invocation (RP-03)",
        &[
            ("invocations", total_records),
            ("plans", plans_read.values.len()),
            ("runs executed", runs.len()),
            ("dirty paths", dirty.len()),
        ],
    )];
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "governed mutation invocations",
            &inv_path,
            "a mutation runner recording through record_mutation_invocation, or the \
             mutation execution planner recording a plan to govern",
        ));
    } else {
        lines.extend(mutation_invocation_lines(&records));
    }
    if total_records > records.len() {
        lines.push(format!(
            "{} older invocation(s) not shown (cap {MAX_RECORDS})",
            total_records - records.len()
        ));
    }
    if let Some(n) = proposal_note {
        lines.push(n);
    }
    if let Some(e) = git_err {
        lines.push(format!(
            "git unavailable: {e} — uncommitted-work check unknown, treated as touching (fail closed)"
        ));
    }
    lines.push(mutation_gate_line(inputs));
    lines.push(ledger_note(
        &inv_path,
        &inv_read,
        "a mutation runner records governed invocations via record_mutation_invocation",
    ));
    lines.push(ledger_note(
        &plans_path,
        &plans_read,
        "the mutation execution planner records each distinct plan",
    ));
    lines
}

// ---------- UE-564: mutation subprocess sandbox receipt ----------

/// Derive a subprocess receipt row from a recorded mutant outcome.
/// Sandbox, escape, timing and leftover fields are unknown for
/// derived rows — fed as unproven/zero and named by the caller,
/// never dressed up as measured containment. Pure.
pub fn subprocess_from_outcome(
    run_id: &str,
    mutant: &str,
    outcome: &str,
    leftover_candidates: u64,
) -> MutationSubprocess {
    let outcome = outcome.trim().to_ascii_lowercase();
    MutationSubprocess {
        run: format!("{run_id}:{mutant}"),
        mutant: mutant.to_string(),
        sandbox_enabled: false,
        sandbox_escape_attempts: 0,
        timeout_ms: 0,
        elapsed_ms: 0,
        killed_on_timeout: outcome == "timeout",
        // Killed/erroring mutants mean the test run failed; survived
        // or equivalent means it exited clean. Timeout exit state is
        // not a verdict either way.
        exit_success: matches!(outcome.as_str(), "survived" | "equivalent"),
        mutant_killed: outcome == "killed",
        verdict_recorded: matches!(
            outcome.as_str(),
            "killed" | "survived" | "timeout" | "error" | "equivalent"
        ),
        leftover_mutated_files: leftover_candidates,
    }
}

pub fn mutation_subprocess_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let sub_path = mutation_subprocess_path(&inputs.root);
    let sub_read = harness::read_jsonl(&sub_path);
    let mut records: Vec<MutationSubprocess> = sub_read
        .values
        .iter()
        .filter(|r| !s(r, "run").is_empty())
        .map(|r| MutationSubprocess {
            run: s(r, "run"),
            mutant: s(r, "mutant"),
            sandbox_enabled: b(r, "sandbox_enabled"),
            sandbox_escape_attempts: u(r, "sandbox_escape_attempts"),
            timeout_ms: u(r, "timeout_ms"),
            elapsed_ms: u(r, "elapsed_ms"),
            killed_on_timeout: b(r, "killed_on_timeout"),
            exit_success: b(r, "exit_success"),
            mutant_killed: b(r, "mutant_killed"),
            verdict_recorded: b(r, "verdict_recorded"),
            leftover_mutated_files: u(r, "leftover_mutated_files"),
        })
        .collect();
    let receipted_runs: BTreeSet<String> = records
        .iter()
        .map(|r| r.run.split(':').next().unwrap_or_default().to_string())
        .collect();

    let runs_path = mutation_runs_path(&inputs.root);
    let runs_read = harness::read_jsonl(&runs_path);
    let runs = mutation_run_rows(&runs_read);
    let (dirty, git_err) = dirty_files(&inputs.root);

    // Runs with outcomes but no subprocess receipt: derive rows from
    // the recorded outcomes so timeout-as-kill and exit/verdict
    // mismatches are audited on real data; containment fields stay
    // unknown and the engine flags them unproven.
    let mut derived = 0usize;
    for run in &runs {
        if receipted_runs.contains(&run.run_id) {
            continue;
        }
        let leftover = run
            .changed_files
            .iter()
            .filter(|f| dirty.contains(*f))
            .count() as u64;
        for (mutant, _file, outcome) in &run.results {
            records.push(subprocess_from_outcome(
                &run.run_id,
                mutant,
                outcome,
                leftover,
            ));
            derived += 1;
        }
    }

    let total_records = records.len();
    if records.len() > MAX_RECORDS {
        records = records.split_off(records.len() - MAX_RECORDS);
    }
    let mut lines = vec![harness::panel_header(
        "🧬 Mutation subprocess sandbox receipt (RP-03)",
        &[
            ("receipts", total_records),
            ("derived from outcomes", derived),
            ("runs", runs.len()),
        ],
    )];
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "mutation subprocess receipts",
            &sub_path,
            "a mutation subprocess recording through record_mutation_subprocess, or a \
             mutation run recording outcomes the receipt can be derived from",
        ));
    } else {
        lines.extend(mutation_subprocess_lines(&records));
    }
    if total_records > records.len() {
        lines.push(format!(
            "{} older receipt(s) not shown (cap {MAX_RECORDS})",
            total_records - records.len()
        ));
    }
    if derived > 0 {
        lines.push(
            "derived rows: sandbox/escape/timeout/elapsed unknown (no subprocess receipt \
             recorded — flagged unproven, not assumed contained); leftover count is changed \
             files from the run still dirty now, candidates not proof of mutation leftovers"
                .into(),
        );
    }
    if let Some(e) = git_err {
        lines.push(format!(
            "git unavailable: {e} — leftover candidates unknown"
        ));
    }
    lines.push(mutation_gate_line(inputs));
    lines.push(ledger_note(
        &sub_path,
        &sub_read,
        "a mutation subprocess records its sandbox receipt via record_mutation_subprocess",
    ));
    lines.push(ledger_note(
        &runs_path,
        &runs_read,
        "a mutation runner records executed outcomes via record_mutation_run",
    ));
    lines
}

// ---------- UE-584: mutation runner isolation proof ----------

pub fn mutation_isolation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let iso_path = mutation_isolation_path(&inputs.root);
    let iso_read = harness::read_jsonl(&iso_path);
    let mut records: Vec<MutationIsolation> = iso_read
        .values
        .iter()
        .filter(|r| !s(r, "runner").is_empty())
        .map(|r| MutationIsolation {
            runner: s(r, "runner"),
            sandbox_image_pinned: b(r, "sandbox_image_pinned"),
            network_disabled: b(r, "network_disabled"),
            cpu_limit_set: b(r, "cpu_limit_set"),
            memory_limit_set: b(r, "memory_limit_set"),
            mutants_run: u(r, "mutants_run"),
            leaked_processes: u(r, "leaked_processes"),
            workspace_clean_after: b(r, "workspace_clean_after"),
        })
        .collect();
    let proven: BTreeSet<String> = records.iter().map(|r| r.runner.clone()).collect();

    let runs_path = mutation_runs_path(&inputs.root);
    let runs_read = harness::read_jsonl(&runs_path);
    let runs = mutation_run_rows(&runs_read);
    let (dirty, git_err) = dirty_files(&inputs.root);
    let clean_now = git_err.is_none() && dirty.is_empty();

    // Executed runs with no isolation record: isolation is unknown,
    // fed as unproven so the engine names every missing proof.
    let mut derived = 0usize;
    for run in &runs {
        if proven.contains(&run.run_id) || run.results.is_empty() {
            continue;
        }
        records.push(MutationIsolation {
            runner: run.run_id.clone(),
            sandbox_image_pinned: false,
            network_disabled: false,
            cpu_limit_set: false,
            memory_limit_set: false,
            mutants_run: run.results.len() as u64,
            leaked_processes: 0,
            workspace_clean_after: clean_now,
        });
        derived += 1;
    }

    let total_records = records.len();
    if records.len() > MAX_RECORDS {
        records = records.split_off(records.len() - MAX_RECORDS);
    }
    let mut lines = vec![harness::panel_header(
        "🧱 Mutation Runner Isolation Proof (RP-03)",
        &[
            ("runners", total_records),
            ("isolation records", proven.len()),
            ("runs", runs.len()),
            ("dirty paths now", dirty.len()),
        ],
    )];
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "mutation runner isolation proofs",
            &iso_path,
            "a mutation runner recording through record_mutation_isolation after a run",
        ));
        lines.push(format!(
            "prospective sandbox recipe is networkless by construction; workspace is {} now — \
             isolation of a future run is unproven until a runner records it",
            if git_err.is_some() {
                "unknown (git unavailable)"
            } else if clean_now {
                "clean"
            } else {
                "dirty"
            }
        ));
    } else {
        lines.extend(mutation_isolation_lines(&records));
    }
    if total_records > records.len() {
        lines.push(format!(
            "{} older runner(s) not shown (cap {MAX_RECORDS})",
            total_records - records.len()
        ));
    }
    if derived > 0 {
        lines.push(
            "derived rows: image pin / network / resource limits / leaked processes unknown \
             (no isolation record — flagged unproven, never assumed contained); \
             workspace_clean_after shows cleanliness now, not measured after the run"
                .into(),
        );
    }
    if let Some(e) = git_err {
        lines.push(format!(
            "git unavailable: {e} — workspace cleanliness unknown"
        ));
    }
    lines.push(mutation_gate_line(inputs));
    lines.push(ledger_note(
        &iso_path,
        &iso_read,
        "a mutation runner records its isolation proof via record_mutation_isolation",
    ));
    lines
}

// ---------- authority decisions + receipts (UE-545/565/585) ----------

fn authority_receipts(read: &harness::JsonlRead) -> Vec<AuthorityReceipt> {
    read.values
        .iter()
        .filter(|r| !s(r, "minted_hash").is_empty())
        .map(|r| AuthorityReceipt {
            tool: s(r, "tool"),
            authority: s(r, "authority"),
            decision: s(r, "decision"),
            prev_head: s(r, "prev_head"),
            minted_hash: s(r, "minted_hash"),
            parent_receipt: s(r, "parent_receipt"),
            minted_by_gate: b(r, "minted_by_gate"),
            mint_before_effect: b(r, "mint_before_effect"),
            decision_at_ms: u(r, "decision_at_ms"),
            minted_at_ms: u(r, "minted_at_ms"),
        })
        .collect()
}

/// Greedily match receipts to logged decisions in order by
/// tool + authority + allow/deny. Unmatched decisions are unminted;
/// unmatched receipts are phantom. Pure.
pub fn match_receipts(
    decisions: &[LoggedDecision],
    receipts: &[AuthorityReceipt],
) -> Vec<Option<usize>> {
    let mut used = vec![false; receipts.len()];
    decisions
        .iter()
        .map(|d| {
            let want = if d.allowed { "allow" } else { "deny" };
            let found = receipts.iter().enumerate().find(|(i, r)| {
                !used[*i]
                    && r.tool == d.tool
                    && r.authority.eq_ignore_ascii_case(d.authority)
                    && r.decision.eq_ignore_ascii_case(want)
            });
            match found {
                Some((i, _)) => {
                    used[i] = true;
                    Some(i)
                }
                None => None,
            }
        })
        .collect()
}

/// Verify the receipt hash chain as recorded: each receipt's
/// prev_head must equal the previous minted hash. Returns
/// (verified, breaks). Pure — chain state is computed, not claimed.
pub fn verify_receipt_chain(receipts: &[AuthorityReceipt]) -> (bool, usize) {
    let mut breaks = 0usize;
    for pair in receipts.windows(2) {
        if pair[1].prev_head != pair[0].minted_hash {
            breaks += 1;
        }
    }
    (breaks == 0, breaks)
}

struct AuthorityState {
    decisions: Vec<LoggedDecision>,
    malformed: usize,
    receipts: Vec<AuthorityReceipt>,
    matched: Vec<Option<usize>>,
    decision_path: PathBuf,
    receipts_path: PathBuf,
    receipts_read: harness::JsonlRead,
}

fn authority_state(inputs: &LiveInputs) -> AuthorityState {
    let decision_path = super::ai_live_mcp::decision_log_path(&inputs.root);
    let (decisions, malformed) = super::ai_live_mcp::read_decision_log(&decision_path, &[]);
    let receipts_path = authority_receipts_path(&inputs.root);
    let receipts_read = harness::read_jsonl(&receipts_path);
    let receipts = authority_receipts(&receipts_read);
    let matched = match_receipts(&decisions, &receipts);
    AuthorityState {
        decisions,
        malformed,
        receipts,
        matched,
        decision_path,
        receipts_path,
        receipts_read,
    }
}

fn authority_context_lines(inputs: &LiveInputs, state: &AuthorityState) -> Vec<String> {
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
    let preset = setting_value(inputs, "autonomy_preset").unwrap_or("unknown");
    let mut lines = vec![format!(
        "autonomy preset '{preset}'; live trace permissions {granted} granted / {denied} denied \
         are excluded — trace events record no authority class or receipt (unknown)"
    )];
    if let Some(sub) = setting_value(inputs, "a2a_subdelegation") {
        lines.push(format!(
            "subdelegation setting {sub} — delegated decisions {} carry a parent receipt",
            if sub.eq_ignore_ascii_case("on") || sub.eq_ignore_ascii_case("true") {
                "must"
            } else {
                "should not exist; any that do must still"
            }
        ));
    }
    if state.malformed > 0 {
        lines.push(format!(
            "⚠ {} malformed line(s) in {} — counted, not audited",
            state.malformed,
            state.decision_path.display()
        ));
    }
    lines.push(ledger_note(
        &state.receipts_path,
        &state.receipts_read,
        "the authority gate mints a receipt per decision via record_authority_receipt",
    ));
    lines
}

// ---------- UE-545: authority receipt minting ----------

pub fn receipt_minting_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let state = authority_state(inputs);
    let start = state.decisions.len().saturating_sub(MAX_RECORDS);
    let mints: Vec<ReceiptMint> = state.decisions[start..]
        .iter()
        .zip(&state.matched[start..])
        .map(|(d, m)| {
            let receipt = m.map(|i| &state.receipts[i]);
            ReceiptMint {
                decision: if d.allowed { "allow" } else { "deny" }.into(),
                tool: d.tool.clone(),
                authority: d.authority.to_string(),
                prev_head: receipt.map(|r| r.prev_head.clone()).unwrap_or_default(),
                minted_hash: receipt.map(|r| r.minted_hash.clone()).unwrap_or_default(),
                parent_receipt: receipt
                    .map(|r| r.parent_receipt.clone())
                    .unwrap_or_default(),
                delegated: d.authority == "delegate"
                    || receipt.is_some_and(|r| !r.parent_receipt.is_empty()),
            }
        })
        .collect();
    let minted = state.matched.iter().filter(|m| m.is_some()).count();
    let (chain_ok, breaks) = verify_receipt_chain(&state.receipts);

    let mut lines = vec![harness::panel_header(
        "🧾 Authority receipt minting (RP-06)",
        &[
            ("decisions logged", state.decisions.len()),
            ("receipts minted", state.receipts.len()),
            ("matched", minted),
            ("chain breaks", breaks),
        ],
    )];
    if state.decisions.is_empty() {
        lines.extend(harness::empty_state(
            "logged authority decisions",
            &state.decision_path,
            "the MCP authority gate logging allow/deny decisions as tools are called",
        ));
    } else {
        lines.extend(receipt_mint_lines(&mints));
        if start > 0 {
            lines.push(format!(
                "{start} older decision(s) counted in the header, not shown (cap {MAX_RECORDS})"
            ));
        }
        if minted < state.decisions.len() {
            lines.push(
                "unminted decisions are measured from the records: the gate logged them, no \
                 receipt in the receipts ledger matches — minting is not assumed"
                    .into(),
            );
        }
    }
    lines.push(format!(
        "receipt chain {} over {} receipt(s) (computed from recorded prev_head linkage)",
        if state.receipts.is_empty() {
            "unknown — no receipts to verify"
        } else if chain_ok {
            "verified"
        } else {
            "BROKEN"
        },
        state.receipts.len()
    ));
    lines.extend(authority_context_lines(inputs, &state));
    lines
}

// ---------- UE-565: authority minting integration audit ----------

/// Mint-latency bound: a mint-latency setting when one names a
/// number, else the named default. Returns (ms, source). Pure.
pub fn max_mint_latency(inputs: &LiveInputs) -> (u64, String) {
    match numeric_setting(inputs, "mint") {
        Some((v, id)) if v > 0 => (v, format!("setting {id}")),
        _ => (
            DEFAULT_MAX_MINT_LATENCY_MS,
            "default (no mint-latency setting)".into(),
        ),
    }
}

pub fn minting_integration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let state = authority_state(inputs);
    let (bound, bound_src) = max_mint_latency(inputs);
    let start = state.decisions.len().saturating_sub(MAX_RECORDS);
    let records: Vec<MintingIntegration> = state.decisions[start..]
        .iter()
        .zip(&state.matched[start..])
        .enumerate()
        .map(|(i, (d, m))| {
            let receipt = m.map(|idx| &state.receipts[idx]);
            MintingIntegration {
                decision: format!(
                    "#{} {} {}",
                    start + i + 1,
                    if d.allowed { "allow" } else { "deny" },
                    d.tool
                ),
                authority: d.authority.to_string(),
                minted: receipt.is_some(),
                minted_by_gate: receipt.is_some_and(|r| r.minted_by_gate),
                decision_at_ms: receipt.map(|r| r.decision_at_ms).unwrap_or(0),
                minted_at_ms: receipt.map(|r| r.minted_at_ms).unwrap_or(0),
                max_mint_latency_ms: bound,
            }
        })
        .collect();

    let mut lines = vec![harness::panel_header(
        "🧾 Authority minting integration audit (RP-06)",
        &[
            ("decisions logged", state.decisions.len()),
            ("receipts minted", state.receipts.len()),
        ],
    )];
    lines.push(format!("mint-latency bound {bound} ms ({bound_src})"));
    if state.decisions.is_empty() {
        lines.extend(harness::empty_state(
            "logged authority decisions",
            &state.decision_path,
            "the MCP authority gate logging allow/deny decisions as tools are called",
        ));
    } else {
        lines.extend(minting_integration_lines(&records));
        if start > 0 {
            lines.push(format!(
                "{start} older decision(s) counted in the header, not shown (cap {MAX_RECORDS})"
            ));
        }
        lines.push(
            "minted_by_gate and timestamps come from receipt records only; a decision with \
             no matching receipt is unminted and void, never assumed minted in-gate"
                .into(),
        );
    }
    lines.extend(authority_context_lines(inputs, &state));
    lines
}

// ---------- UE-585: authority minting call-site coverage ----------

/// Decision-producing sites in one source file: occurrences of the
/// decision-log append and authorize entry points, and whether the
/// file mints receipts at all. Pure over file text — coverage is
/// scanned from real code, not asserted.
pub fn scan_decision_sites(text: &str) -> (usize, bool) {
    let sites = text.matches("decision_log.push").count()
        + text.matches("fn authorize").count()
        + text.matches("fn check_authority").count();
    (sites, text.contains("mint"))
}

const DECISION_SITE_FILES: &[&str] = &[
    "src/mcp/authority.rs",
    "src/mcp/host.rs",
    "src/mcp/client.rs",
    "src/core/research/authority.rs",
];

pub fn minting_coverage_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let state = authority_state(inputs);
    let matched = state.matched.iter().filter(|m| m.is_some()).count() as u64;
    let (chain_ok, breaks) = verify_receipt_chain(&state.receipts);
    let mint_before_effect =
        !state.receipts.is_empty() && state.receipts.iter().all(|r| r.mint_before_effect);

    let mut records = vec![MintingCoverage {
        call_site: "mcp authority gate (decision log)".into(),
        decisions: state.decisions.len() as u64,
        minted: matched,
        mint_before_effect,
        bypass_paths: 0,
        receipt_chain_verified: chain_ok && !state.receipts.is_empty(),
    }];

    // Scan the workspace's own authority code for decision sites
    // that never mint: each is a measured bypass path. Files that
    // do not exist in this workspace are unknown, not zero.
    let mut scanned = 0usize;
    let mut bypass_sites = 0usize;
    for rel in DECISION_SITE_FILES {
        let Ok(text) = std::fs::read_to_string(inputs.root.join(rel)) else {
            continue;
        };
        scanned += 1;
        let (sites, mints) = scan_decision_sites(&text);
        if sites > 0 && !mints {
            bypass_sites += sites;
            records.push(MintingCoverage {
                call_site: format!("{rel} ({sites} decision site(s), no mint call)"),
                decisions: 0,
                minted: 0,
                mint_before_effect: false,
                bypass_paths: sites as u64,
                receipt_chain_verified: false,
            });
        }
    }

    let mut lines = vec![harness::panel_header(
        "🕳 Authority Minting Call-Site Coverage (RP-06)",
        &[
            ("decisions logged", state.decisions.len()),
            ("receipts minted", state.receipts.len()),
            ("files scanned", scanned),
            ("bypass sites", bypass_sites),
        ],
    )];
    lines.extend(minting_coverage_lines(&records));
    if scanned == 0 {
        lines.push(
            "decision-site scan unknown: none of the known authority source files exist in \
             this workspace; only the decision log itself is measured"
                .into(),
        );
    } else {
        lines.push(format!(
            "coverage scanned from {scanned} authority source file(s): a decision site in a \
             file with no mint call is a bypass path; per-site decision counts are unknown \
             (the log does not name its call site), so totals sit on the gate record"
        ));
    }
    lines.push(format!(
        "receipt chain {} ({breaks} break(s) computed); mint-before-effect {}",
        if state.receipts.is_empty() {
            "unknown — no receipts"
        } else if chain_ok {
            "verified"
        } else {
            "BROKEN"
        },
        if state.receipts.is_empty() {
            "unknown — no receipts record it"
        } else if mint_before_effect {
            "recorded on every receipt"
        } else {
            "not recorded on every receipt (unproven)"
        }
    ));
    lines.extend(authority_context_lines(inputs, &state));
    lines
}

// ---------- UE-557: security adversary proof gate ----------

fn security_findings(read: &harness::JsonlRead) -> Vec<SecurityFinding> {
    read.values
        .iter()
        .filter(|r| !s(r, "title").is_empty())
        .map(|r| SecurityFinding {
            title: s(r, "title"),
            claimed_severity: s(r, "claimed_severity"),
            exploit_test_before: s(r, "exploit_test_before"),
            exploit_passed_before_fix: b(r, "exploit_passed_before_fix"),
            fix_applied: b(r, "fix_applied"),
            exploit_blocked_after_fix: b(r, "exploit_blocked_after_fix"),
            regression_tests_passed: b(r, "regression_tests_passed"),
        })
        .collect()
}

pub fn security_adversary_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = security_findings_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut findings = security_findings(&read);

    // Live regression evidence overrides a recorded claim: a red
    // suite right now means "regression green" is false today.
    let mut overridden = 0usize;
    if inputs.tests_failed > 0 {
        for f in &mut findings {
            if f.fix_applied && f.regression_tests_passed {
                f.regression_tests_passed = false;
                overridden += 1;
            }
        }
    }
    let total = findings.len();
    if findings.len() > MAX_RECORDS {
        findings = findings.split_off(findings.len() - MAX_RECORDS);
    }

    let mut lines = vec![harness::panel_header(
        "🛡 Security adversary proof gate",
        &[
            ("findings", total),
            ("tests passed", inputs.tests_passed),
            ("tests failed", inputs.tests_failed),
            ("diagnostics", inputs.diagnostics.len()),
        ],
    )];
    if findings.is_empty() {
        lines.extend(harness::empty_state(
            "security findings under proof",
            &path,
            "the security-adversary loop recording findings via record_security_finding; \
             diagnostics and test counts above are live signals, not findings",
        ));
    } else {
        lines.extend(security_adversary_lines(&findings));
    }
    if total > findings.len() {
        lines.push(format!(
            "{} older finding(s) not shown (cap {MAX_RECORDS})",
            total - findings.len()
        ));
    }
    if overridden > 0 {
        lines.push(format!(
            "{overridden} finding(s) claimed a green regression suite; the live suite is red \
             ({} failed) — claim overridden by execution evidence",
            inputs.tests_failed
        ));
    } else if inputs.tests_passed == 0 && inputs.tests_failed == 0 {
        lines.push(
            "no test run recorded this session — regression claims in findings are \
             unverified by live execution"
                .into(),
        );
    }
    lines.push(security_gate_line(inputs));
    lines.push(ledger_note(
        &path,
        &read,
        "the security-adversary loop records findings via record_security_finding",
    ));
    lines
}

// ---------- UE-577: exploit test sandbox execution ----------

/// Aggregate per-execution exploit records into per-exploit rows:
/// runs and reproductions counted, containment taken from the
/// executions themselves (any unsandboxed/egress/real-workspace
/// execution taints the row). Pure.
pub fn aggregate_exploit_runs(rows: &[Value]) -> Vec<ExploitSandbox> {
    let mut by_exploit: BTreeMap<String, ExploitSandbox> = BTreeMap::new();
    for row in rows {
        let exploit = s(row, "exploit");
        if exploit.is_empty() {
            continue;
        }
        let entry = by_exploit.entry(exploit.clone()).or_insert(ExploitSandbox {
            exploit,
            ran_in_sandbox: true,
            network_egress_attempts: 0,
            ran_against_real_workspace: false,
            runs: 0,
            reproduced_runs: 0,
            proof_recorded: true,
        });
        entry.runs += 1;
        if b(row, "reproduced") {
            entry.reproduced_runs += 1;
        }
        entry.ran_in_sandbox &= b(row, "ran_in_sandbox");
        entry.network_egress_attempts += u(row, "network_egress_attempts");
        entry.ran_against_real_workspace |= b(row, "ran_against_real_workspace");
        entry.proof_recorded &= b(row, "proof_recorded");
    }
    by_exploit.into_values().collect()
}

pub fn exploit_sandbox_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let runs_path = exploit_runs_path(&inputs.root);
    let runs_read = harness::read_jsonl(&runs_path);
    let mut records = aggregate_exploit_runs(&runs_read.values);

    // Findings whose exploit never executed are measured NEVER RUN
    // rows, cross-referenced from the findings ledger.
    let findings_path = security_findings_path(&inputs.root);
    let findings_read = harness::read_jsonl(&findings_path);
    let findings = security_findings(&findings_read);
    let executed: BTreeSet<String> = records.iter().map(|r| r.exploit.clone()).collect();
    let mut never_run = 0usize;
    for f in &findings {
        if !f.exploit_test_before.is_empty() && !executed.contains(&f.exploit_test_before) {
            records.push(ExploitSandbox {
                exploit: f.exploit_test_before.clone(),
                ran_in_sandbox: false,
                network_egress_attempts: 0,
                ran_against_real_workspace: false,
                runs: 0,
                reproduced_runs: 0,
                proof_recorded: false,
            });
            never_run += 1;
        }
    }

    let total = records.len();
    if records.len() > MAX_RECORDS {
        records.truncate(MAX_RECORDS);
    }
    let mut lines = vec![harness::panel_header(
        "🛡 Exploit test sandbox execution",
        &[
            ("exploits", total),
            ("executions recorded", runs_read.values.len()),
            ("never run", never_run),
        ],
    )];
    if records.is_empty() {
        lines.extend(harness::empty_state(
            "exploit sandbox executions",
            &runs_path,
            "an exploit sandbox recording each execution via record_exploit_run",
        ));
        lines.push(
            "prospective sandbox recipe is networkless by construction; containment of a \
             future execution is unproven until executions are recorded"
                .into(),
        );
    } else {
        lines.extend(exploit_sandbox_lines(&records));
    }
    if total > records.len() {
        lines.push(format!(
            "{} more exploit(s) not shown (cap {MAX_RECORDS})",
            total - records.len()
        ));
    }
    if never_run > 0 {
        lines.push(
            "never-run rows are findings whose exploit test has no recorded execution; \
             containment for them is unknown, not breached and not proven"
                .into(),
        );
    }
    lines.push(security_gate_line(inputs));
    lines.push(ledger_note(
        &runs_path,
        &runs_read,
        "an exploit sandbox records each execution via record_exploit_run",
    ));
    lines.push(ledger_note(
        &findings_path,
        &findings_read,
        "the security-adversary loop records findings via record_security_finding",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(tool: &str, authority: &'static str, allowed: bool) -> LoggedDecision {
        LoggedDecision {
            tool: tool.into(),
            authority,
            allowed,
        }
    }
    fn receipt(tool: &str, prev: &str, hash: &str) -> AuthorityReceipt {
        AuthorityReceipt {
            tool: tool.into(),
            authority: "write".into(),
            decision: "allow".into(),
            prev_head: prev.into(),
            minted_hash: hash.into(),
            parent_receipt: String::new(),
            minted_by_gate: true,
            mint_before_effect: true,
            decision_at_ms: 100,
            minted_at_ms: 101,
        }
    }

    #[test]
    fn receipts_match_decisions_in_order() {
        let decisions = vec![
            decision("fs.write", "write", true),
            decision("fs.write", "write", true),
            decision("net.fetch", "execute", false),
        ];
        let receipts = vec![receipt("fs.write", "", "h1")];
        assert_eq!(
            match_receipts(&decisions, &receipts),
            vec![Some(0), None, None]
        );
    }

    #[test]
    fn chain_verification_counts_breaks() {
        let good = vec![receipt("a", "", "h1"), receipt("b", "h1", "h2")];
        assert_eq!(verify_receipt_chain(&good), (true, 0));
        let bad = vec![receipt("a", "", "h1"), receipt("b", "nope", "h2")];
        assert_eq!(verify_receipt_chain(&bad), (false, 1));
        assert_eq!(verify_receipt_chain(&[]), (true, 0));
    }

    #[test]
    fn subprocess_derivation_never_counts_timeout_as_kill() {
        let t = subprocess_from_outcome("r1", "m1", "timeout", 0);
        assert!(t.killed_on_timeout && !t.mutant_killed && t.verdict_recorded);
        let k = subprocess_from_outcome("r1", "m2", "killed", 2);
        assert!(k.mutant_killed && !k.exit_success && k.leftover_mutated_files == 2);
        let s = subprocess_from_outcome("r1", "m3", "survived", 0);
        assert!(!s.mutant_killed && s.exit_success);
        let unknown = subprocess_from_outcome("r1", "m4", "weird", 0);
        assert!(!unknown.verdict_recorded);
    }

    #[test]
    fn exploit_aggregation_taints_on_any_breach() {
        let rows = vec![
            serde_json::json!({"exploit": "e1", "ran_in_sandbox": true,
                "network_egress_attempts": 0, "ran_against_real_workspace": false,
                "reproduced": true, "proof_recorded": true}),
            serde_json::json!({"exploit": "e1", "ran_in_sandbox": true,
                "network_egress_attempts": 2, "ran_against_real_workspace": false,
                "reproduced": false, "proof_recorded": true}),
            serde_json::json!({"exploit": "", "reproduced": true}),
        ];
        let agg = aggregate_exploit_runs(&rows);
        assert_eq!(agg.len(), 1);
        assert_eq!(agg[0].runs, 2);
        assert_eq!(agg[0].reproduced_runs, 1);
        assert_eq!(agg[0].network_egress_attempts, 2);
        assert!(agg[0].ran_in_sandbox);
    }

    #[test]
    fn decision_site_scan_measures_mint_absence() {
        let (sites, mints) = scan_decision_sites("fn authorize() { self.decision_log.push(x); }");
        assert_eq!(sites, 2);
        assert!(!mints);
        let (_, mints) = scan_decision_sites("fn authorize() { mint_receipt(); }");
        assert!(mints);
    }
}
