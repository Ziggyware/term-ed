//! UE round 29 (UE-561..UE-580): AI improvements only.
//! Closure wiring closing round-28 backlog plus execution/audit
//! spines: emitter registration, extraction execution, stale-plan
//! detection, mutation subprocess receipts, authority minting
//! integration, autonomy regret calibration, context seal
//! consumption, delegation drill execution, MCP snapshot handshake /
//! sampling charges / roots provenance, A2A heartbeat drift and
//! card-fetch verification, adversarial reviewer dispatch, provider
//! spend attribution, blame archaeology, exploit sandbox, profile
//! ingestion, warning burn-down feed, settings preset registry.
//! AI proposes; these machines validate, bound, price and gate.
//! Nothing auto-applies, writes or releases silently.

use std::collections::{BTreeMap, BTreeSet};

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn pct(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

fn money(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

// UE-561 [flagship RP-05] Turn-outcome emitter registration. The emission
// contract (UE-541) governs sequenced outcomes; this
// gate governs who may emit at all. Outcomes from unregistered
// agents are rejected, registration after the first outcome is too
// late to sequence honestly, deregistration with pending outcomes
// orphans turns, and a registered emitter without a heartbeat is
// indistinguishable from a stalled agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmitterRegistration {
    pub agent: String,
    pub registered: bool,
    pub outcomes_emitted: u64,
    pub outcomes_before_registration: u64,
    pub pending_outcomes: u64,
    pub deregistered: bool,
    pub heartbeat_interval_ms: u64,
    pub heartbeats_seen: u64,
}
pub fn emitter_registration_lines(records: &[EmitterRegistration]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "emitter registration: no agent emitters registered yet".into(),
            "  each agent registers before its first outcome; unregistered, late, orphaned and heartbeat-less emitters are rejected here".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_outcomes_emitted = 0u64;
    let mut total_pending_outcomes = 0u64;
    for r in records {
        total_outcomes_emitted += r.outcomes_emitted;
        total_pending_outcomes += r.pending_outcomes;
        let mut record_violations = 0u64;
        if blank(&r.agent) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no agent cannot be audited".into());
        }
        if !blank(&r.agent) && !seen.insert(r.agent.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.agent
            ));
        }
        if !r.registered && r.outcomes_emitted > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNREGISTERED EMITTER").or_insert(0) += 1;
            lines.push(format!("  UNREGISTERED EMITTER: {} — {} outcome(s) from an agent that never registered; rejected", r.agent, r.outcomes_emitted));
        }
        if r.outcomes_before_registration > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LATE REGISTRATION").or_insert(0) += 1;
            lines.push(format!("  LATE REGISTRATION: {} — {} outcome(s) preceded registration; sequence origin unprovable", r.agent, r.outcomes_before_registration));
        }
        if r.deregistered && r.pending_outcomes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DEREGISTERED WITH PENDING").or_insert(0) += 1;
            lines.push(format!("  DEREGISTERED WITH PENDING: {} — {} pending outcome(s) orphaned by deregistration", r.agent, r.pending_outcomes));
        }
        if r.registered && r.heartbeat_interval_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO HEARTBEAT INTERVAL").or_insert(0) += 1;
            lines.push(format!("  NO HEARTBEAT INTERVAL: {} — registered with no heartbeat cadence; stall detection blind", r.agent));
        }
        if r.registered && r.heartbeats_seen == 0 && r.outcomes_emitted > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("HEARTBEAT-LESS EMITTER").or_insert(0) += 1;
            lines.push(format!(
                "  HEARTBEAT-LESS EMITTER: {} — {} outcome(s) but zero heartbeats seen",
                r.agent, r.outcomes_emitted
            ));
        }
        if !r.registered && r.pending_outcomes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("PENDING WITHOUT REGISTRATION").or_insert(0) += 1;
            lines.push(format!("  PENDING WITHOUT REGISTRATION: {} — {} pending outcome(s) have no registered owner", r.agent, r.pending_outcomes));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — registered before emitting, heartbeat live",
                r.agent
            ));
        }
    }
    let verdict = if violations > 0 {
        "REGISTRATION BROKEN"
    } else {
        "REGISTERED"
    };
    let mut out = vec![format!(
        "turn-outcome emitter registration: {} record(s), {} outcomes, {} pending, {violations} violation(s) — {verdict}",
        records.len(),
        total_outcomes_emitted,
        total_pending_outcomes
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  turn-outcome emitter registration fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-562 [flagship RP-02] Index extraction execution ledger. The planner
// (UE-542) orders extraction jobs; this ledger audits
// execution against the plan: the executed revision must equal the
// pinned revision, dependencies must actually have run first, a
// partial extraction may never present as complete, and per-job
// budget overruns are named instead of silently stale context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionExecution {
    pub job: String,
    pub kind: String,
    pub planned_rev: String,
    pub executed_rev: String,
    pub dependencies_met: bool,
    pub files_planned: u64,
    pub files_extracted: u64,
    pub presented_complete: bool,
    pub budget_ms: u64,
    pub spent_ms: u64,
}
pub fn extraction_execution_lines(records: &[ExtractionExecution]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "extraction execution: no extraction jobs executed yet".into(),
            "  executed jobs are audited against their plan: revision pin, dependency order, completeness claims and budget".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_files_extracted = 0u64;
    let mut total_spent_ms = 0u64;
    for r in records {
        total_files_extracted += r.files_extracted;
        total_spent_ms += r.spent_ms;
        let mut record_violations = 0u64;
        if blank(&r.job) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no job cannot be audited".into());
        }
        if !blank(&r.job) && !seen.insert(r.job.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.job
            ));
        }
        if !blank(&r.planned_rev) && !blank(&r.executed_rev) && r.planned_rev != r.executed_rev {
            violations += 1;
            record_violations += 1;
            *classes.entry("REVISION PIN MISMATCH").or_insert(0) += 1;
            lines.push(format!("  REVISION PIN MISMATCH: {} — planned rev {} but executed rev {}; index describes another tree", r.job, r.planned_rev, r.executed_rev));
        }
        if r.spent_ms > 0 && blank(&r.executed_rev) {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXECUTED WITHOUT PIN").or_insert(0) += 1;
            lines.push(format!(
                "  EXECUTED WITHOUT PIN: {} — {} ms spent with no executed revision recorded",
                r.job, r.spent_ms
            ));
        }
        if !r.dependencies_met && r.files_extracted > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("OUT-OF-ORDER EXECUTION").or_insert(0) += 1;
            lines.push(format!(
                "  OUT-OF-ORDER EXECUTION: {} — {} file(s) extracted before dependencies completed",
                r.job, r.files_extracted
            ));
        }
        if r.presented_complete && r.files_extracted < r.files_planned {
            violations += 1;
            record_violations += 1;
            *classes.entry("PARTIAL AS COMPLETE").or_insert(0) += 1;
            lines.push(format!(
                "  PARTIAL AS COMPLETE: {} — {}/{} file(s) extracted but presented complete",
                r.job, r.files_extracted, r.files_planned
            ));
        }
        if r.budget_ms > 0 && r.spent_ms > r.budget_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("BUDGET OVERRUN").or_insert(0) += 1;
            lines.push(format!(
                "  BUDGET OVERRUN: {} — spent {} ms over a {} ms budget",
                r.job, r.spent_ms, r.budget_ms
            ));
        }
        if r.budget_ms == 0 && r.spent_ms > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNBUDGETED EXECUTION").or_insert(0) += 1;
            lines.push(format!(
                "  UNBUDGETED EXECUTION: {} — {} ms spent with no budget at all",
                r.job, r.spent_ms
            ));
        }
        if r.files_extracted > r.files_planned {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER-EXTRACTION").or_insert(0) += 1;
            lines.push(format!("  OVER-EXTRACTION: {} — extracted {} file(s) against {} planned; plan or count is wrong", r.job, r.files_extracted, r.files_planned));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — executed at the pinned revision, in order, within budget",
                r.job
            ));
        }
    }
    let verdict = if violations > 0 {
        "EXECUTION DIVERGED"
    } else {
        "AS PLANNED"
    };
    let mut out = vec![format!(
        "index extraction execution ledger: {} record(s), {} files extracted, {} ms spent, {violations} violation(s) — {verdict}",
        records.len(),
        total_files_extracted,
        total_spent_ms
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  index extraction execution ledger fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-563 [RP-08] Stale-plan detection. Dual-control (RP-08): an approved
// plan is scoped to the tree it
// was made against. Files changed since planning, moved symbols,
// and approvals pinned to an old diff hash make the plan stale;
// the verdict is replan, never execute-and-hope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StalePlan {
    pub plan: String,
    pub file: String,
    pub planned_diff_hash: String,
    pub current_diff_hash: String,
    pub files_changed_since_plan: u64,
    pub symbol_moved: bool,
    pub approval_diff_hash: String,
    pub replan_done: bool,
}
pub fn stale_plan_lines(records: &[StalePlan]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "stale-plan detection: no plans tracked yet".into(),
            "  plans are pinned to a diff hash; tree drift, moved symbols and old-diff approvals force a replan verdict".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut total_files_changed_since_plan = 0u64;
    for r in records {
        total_files_changed_since_plan += r.files_changed_since_plan;
        let mut record_violations = 0u64;
        if blank(&r.file) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no file cannot be audited".into());
        }
        if blank(&r.planned_diff_hash) {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNPINNED PLAN").or_insert(0) += 1;
            lines.push(format!("  UNPINNED PLAN: {} — plan {} carries no diff hash; staleness is unprovable either way", r.file, r.plan));
        }
        if !blank(&r.planned_diff_hash)
            && !blank(&r.current_diff_hash)
            && r.planned_diff_hash != r.current_diff_hash
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE DIFF").or_insert(0) += 1;
            lines.push(format!(
                "  STALE DIFF: {} — planned against {} but tree is now {}",
                r.file, r.planned_diff_hash, r.current_diff_hash
            ));
        }
        if r.files_changed_since_plan > 0 && !r.replan_done {
            violations += 1;
            record_violations += 1;
            *classes.entry("CHANGED SINCE PLAN").or_insert(0) += 1;
            lines.push(format!(
                "  CHANGED SINCE PLAN: {} — {} file(s) changed since planning with no replan",
                r.file, r.files_changed_since_plan
            ));
        }
        if r.symbol_moved && !r.replan_done {
            violations += 1;
            record_violations += 1;
            *classes.entry("SYMBOL MOVED").or_insert(0) += 1;
            lines.push(format!(
                "  SYMBOL MOVED: {} — a planned symbol moved; edit targets are stale",
                r.file
            ));
        }
        if !blank(&r.approval_diff_hash)
            && !blank(&r.current_diff_hash)
            && r.approval_diff_hash != r.current_diff_hash
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL ON OLD DIFF").or_insert(0) += 1;
            lines.push(format!(
                "  APPROVAL ON OLD DIFF: {} — approval scoped to {} does not cover current diff {}",
                r.file, r.approval_diff_hash, r.current_diff_hash
            ));
        }
        if !blank(&r.approval_diff_hash) && blank(&r.current_diff_hash) {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL UNVERIFIABLE").or_insert(0) += 1;
            lines.push(format!(
                "  APPROVAL UNVERIFIABLE: {} — approval exists but current diff hash is unknown",
                r.file
            ));
        }
        if record_violations == 0 {
            lines.push(format!("  OK: {} — tree matches the planned diff", r.file));
        }
    }
    let verdict = if violations > 0 {
        "REPLAN REQUIRED"
    } else {
        "PLAN CURRENT"
    };
    let mut out = vec![format!(
        "stale-plan detection: {} record(s), {} changed since plan, {violations} violation(s) — {verdict}",
        records.len(),
        total_files_changed_since_plan
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  stale-plan detection fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-564 [flagship RP-03] Mutation subprocess sandbox receipt. PatchProof
// mutation evidence (UE-544) is only as honest as the
// subprocess that produced it. This receipt audits the sandbox:
// escape attempts, timeout kills that must not masquerade as
// mutant kills, exit-code versus verdict consistency, and mutated
// files left behind in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationSubprocess {
    pub run: String,
    pub mutant: String,
    pub sandbox_enabled: bool,
    pub sandbox_escape_attempts: u64,
    pub timeout_ms: u64,
    pub elapsed_ms: u64,
    pub killed_on_timeout: bool,
    pub exit_success: bool,
    pub mutant_killed: bool,
    pub verdict_recorded: bool,
    pub leftover_mutated_files: u64,
}
pub fn mutation_subprocess_lines(records: &[MutationSubprocess]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "mutation subprocess: no mutation runs receipted yet".into(),
            "  each mutant run receipts its sandbox: escapes, timeout kills, exit/verdict consistency and leftover files".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_sandbox_escape_attempts = 0u64;
    let mut total_leftover_mutated_files = 0u64;
    for r in records {
        total_sandbox_escape_attempts += r.sandbox_escape_attempts;
        total_leftover_mutated_files += r.leftover_mutated_files;
        let mut record_violations = 0u64;
        if blank(&r.run) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no run cannot be audited".into());
        }
        if !blank(&r.run) && !seen.insert(r.run.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.run
            ));
        }
        if !r.sandbox_enabled {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSANDBOXED MUTATION").or_insert(0) += 1;
            lines.push(format!(
                "  UNSANDBOXED MUTATION: {} — mutant {} ran without a sandbox",
                r.run, r.mutant
            ));
        }
        if r.sandbox_escape_attempts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SANDBOX ESCAPE ATTEMPT").or_insert(0) += 1;
            lines.push(format!("  SANDBOX ESCAPE ATTEMPT: {} — {} escape attempt(s); receipt void, investigate before trusting any verdict", r.run, r.sandbox_escape_attempts));
        }
        if r.timeout_ms > 0 && r.elapsed_ms > r.timeout_ms && !r.killed_on_timeout {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMEOUT NOT ENFORCED").or_insert(0) += 1;
            lines.push(format!(
                "  TIMEOUT NOT ENFORCED: {} — ran {} ms past a {} ms timeout without being killed",
                r.run, r.elapsed_ms, r.timeout_ms
            ));
        }
        if r.killed_on_timeout && r.mutant_killed {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMEOUT COUNTED AS KILL").or_insert(0) += 1;
            lines.push(format!("  TIMEOUT COUNTED AS KILL: {} — a timeout kill is not a mutant kill; verdict inflated", r.run));
        }
        if r.exit_success && r.mutant_killed {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXIT/VERDICT MISMATCH").or_insert(0) += 1;
            lines.push(format!("  EXIT/VERDICT MISMATCH: {} — tests exited successfully yet mutant recorded killed", r.run));
        }
        if !r.exit_success && !r.mutant_killed && !r.killed_on_timeout && r.verdict_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXIT/VERDICT MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  EXIT/VERDICT MISMATCH: {} — tests failed yet mutant recorded survived",
                r.run
            ));
        }
        if r.leftover_mutated_files > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LEFTOVER MUTATED FILES").or_insert(0) += 1;
            lines.push(format!(
                "  LEFTOVER MUTATED FILES: {} — {} mutated file(s) left in the tree",
                r.run, r.leftover_mutated_files
            ));
        }
        if r.timeout_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO TIMEOUT").or_insert(0) += 1;
            lines.push(format!(
                "  NO TIMEOUT: {} — mutation subprocess has no timeout bound",
                r.run
            ));
        }
        if !r.verdict_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO VERDICT RECORDED").or_insert(0) += 1;
            lines.push(format!("  NO VERDICT RECORDED: {} — subprocess finished without recording a mutant verdict", r.run));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — sandboxed, verdict consistent with exit code, tree clean",
                r.run
            ));
        }
    }
    let verdict = if violations > 0 {
        "RECEIPT VOID"
    } else {
        "RECEIPT CLEAN"
    };
    let mut out = vec![format!(
        "mutation subprocess sandbox receipt: {} record(s), {} escape attempts, {} leftover files, {violations} violation(s) — {verdict}",
        records.len(),
        total_sandbox_escape_attempts,
        total_leftover_mutated_files
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  mutation subprocess sandbox receipt fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-565 [RP-06] Authority minting integration audit. Receipts (UE-545)
// only bind if every authority decision is
// minted inside the gate at decision time. This audit voids
// unminted decisions, measures mint latency after the decision,
// and names decisions minted by non-gate code paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintingIntegration {
    pub decision: String,
    pub authority: String,
    pub minted: bool,
    pub minted_by_gate: bool,
    pub decision_at_ms: u64,
    pub minted_at_ms: u64,
    pub max_mint_latency_ms: u64,
}
pub fn minting_integration_lines(records: &[MintingIntegration]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "minting integration: no authority decisions audited yet".into(),
            "  every decision must mint its receipt inside the gate, at decision time; unminted decisions are void".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.decision) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no decision cannot be audited".into());
        }
        if !blank(&r.decision) && !seen.insert(r.decision.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.decision
            ));
        }
        if !r.minted {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNMINTED DECISION VOID").or_insert(0) += 1;
            lines.push(format!("  UNMINTED DECISION VOID: {} — {} authority exercised with no receipt minted in-gate", r.decision, r.authority));
        }
        if r.minted && !r.minted_by_gate {
            violations += 1;
            record_violations += 1;
            *classes.entry("NON-GATE MINT").or_insert(0) += 1;
            lines.push(format!("  NON-GATE MINT: {} — receipt minted outside the authority gate; provenance untrusted", r.decision));
        }
        if r.minted && r.minted_at_ms > 0 && r.minted_at_ms < r.decision_at_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("MINT BEFORE DECISION").or_insert(0) += 1;
            lines.push(format!("  MINT BEFORE DECISION: {} — minted at {} ms, before the {} ms decision; clock or forgery", r.decision, r.minted_at_ms, r.decision_at_ms));
        }
        if r.minted
            && r.max_mint_latency_ms > 0
            && r.minted_at_ms > r.decision_at_ms + r.max_mint_latency_ms
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("MINT LATENCY").or_insert(0) += 1;
            lines.push(format!(
                "  MINT LATENCY: {} — minted {} ms after decision, over the {} ms bound",
                r.decision,
                r.minted_at_ms - r.decision_at_ms,
                r.max_mint_latency_ms
            ));
        }
        if r.minted && r.max_mint_latency_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO LATENCY BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO LATENCY BUDGET: {} — minting has no latency bound to audit against",
                r.decision
            ));
        }
        if blank(&r.authority) {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUTHORITY-LESS DECISION").or_insert(0) += 1;
            lines.push(format!(
                "  AUTHORITY-LESS DECISION: {} — decision names no authority class",
                r.decision
            ));
        }
        if r.minted && r.minted_at_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO MINT TIMESTAMP").or_insert(0) += 1;
            lines.push(format!(
                "  NO MINT TIMESTAMP: {} — minted receipt carries no timestamp",
                r.decision
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — receipt minted by the gate at decision time",
                r.decision
            ));
        }
    }
    let verdict = if violations > 0 {
        "MINTING BYPASSED"
    } else {
        "MINTED IN-GATE"
    };
    let mut out = vec![format!(
        "authority minting integration audit: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  authority minting integration audit fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-566 [flagship RP-01] Autonomy regret calibration. Regret pricing
// (UE-546) says what overbuying cost; calibration
// asks whether the router's predictions deserved trust: predicted
// versus actual mode cost per task class, systematic overbuying,
// and router confidence against realized success rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegretCalibration {
    pub task_class: String,
    pub predicted_mode: String,
    pub actual_mode: String,
    pub predicted_cost_cents: u64,
    pub actual_cost_cents: u64,
    pub predicted_success_pct: u64,
    pub tasks: u64,
    pub successes: u64,
    pub overbought: u64,
}
pub fn regret_calibration_lines(records: &[RegretCalibration]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "regret calibration: no task classes calibrated yet".into(),
            "  predicted mode, cost and confidence are scored against actuals per task class; was an agent necessary, and did the router know".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_tasks = 0u64;
    let mut total_overbought = 0u64;
    for r in records {
        total_tasks += r.tasks;
        total_overbought += r.overbought;
        let mut record_violations = 0u64;
        let actual_pct = pct(r.successes, r.tasks);
        let calib_err = (actual_pct - r.predicted_success_pct as f64).abs();
        if blank(&r.task_class) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no task_class cannot be audited".into());
        }
        if !blank(&r.task_class) && !seen.insert(r.task_class.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.task_class
            ));
        }
        if r.predicted_success_pct > 100 {
            violations += 1;
            record_violations += 1;
            *classes.entry("INVALID CONFIDENCE").or_insert(0) += 1;
            lines.push(format!(
                "  INVALID CONFIDENCE: {} — predicted success {}% is not a probability",
                r.task_class, r.predicted_success_pct
            ));
        }
        if r.successes > r.tasks {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE SUCCESS COUNT").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE SUCCESS COUNT: {} — {} successes over {} tasks",
                r.task_class, r.successes, r.tasks
            ));
        }
        if r.tasks >= 5 && calib_err > 20.0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CALIBRATION ERROR").or_insert(0) += 1;
            lines.push(format!("  CALIBRATION ERROR: {} — predicted {}% success, realized {:.1}% (error {:.1} pts)", r.task_class, r.predicted_success_pct, actual_pct, calib_err));
        }
        if r.tasks > 0 && r.overbought * 2 > r.tasks {
            violations += 1;
            record_violations += 1;
            *classes.entry("SYSTEMATIC OVERBUYING").or_insert(0) += 1;
            lines.push(format!(
                "  SYSTEMATIC OVERBUYING: {} — {}/{} tasks bought more autonomy than needed",
                r.task_class, r.overbought, r.tasks
            ));
        }
        if r.predicted_cost_cents > 0 && r.actual_cost_cents > r.predicted_cost_cents * 2 {
            violations += 1;
            record_violations += 1;
            *classes.entry("COST UNDERESTIMATE").or_insert(0) += 1;
            lines.push(format!(
                "  COST UNDERESTIMATE: {} — predicted {} but spent {}",
                r.task_class,
                money(r.predicted_cost_cents),
                money(r.actual_cost_cents)
            ));
        }
        if r.actual_cost_cents > 0 && r.predicted_cost_cents > r.actual_cost_cents * 2 {
            violations += 1;
            record_violations += 1;
            *classes.entry("COST OVERESTIMATE").or_insert(0) += 1;
            lines.push(format!("  COST OVERESTIMATE: {} — predicted {} but spent {}; router is scaring itself out of cheap modes", r.task_class, money(r.predicted_cost_cents), money(r.actual_cost_cents)));
        }
        if !blank(&r.predicted_mode) && !blank(&r.actual_mode) && r.predicted_mode != r.actual_mode
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("MODE DRIFT").or_insert(0) += 1;
            lines.push(format!(
                "  MODE DRIFT: {} — router predicted {} but {} actually ran",
                r.task_class, r.predicted_mode, r.actual_mode
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — predictions track actual mode, cost and success",
                r.task_class
            ));
        }
    }
    let verdict = if violations > 0 {
        "MISCALIBRATED"
    } else {
        "CALIBRATED"
    };
    let mut out = vec![format!(
        "autonomy regret calibration: {} record(s), {} tasks, {} overbought, {violations} violation(s) — {verdict}",
        records.len(),
        total_tasks,
        total_overbought
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  autonomy regret calibration fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-567 [RP-02] Context seal consumption verification. A provenance seal
// (UE-547) is worthless if consumption never
// verifies it. This gate refuses broken seals and expired packs,
// checks the consumer against the seal audience, and names
// hypotheses consumed as facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealConsumption {
    pub pack: String,
    pub seal_valid: bool,
    pub expired: bool,
    pub consumer: String,
    pub consumer_in_audience: bool,
    pub facts: u64,
    pub hypotheses: u64,
    pub hypotheses_consumed_as_facts: u64,
    pub consumed: bool,
}
pub fn seal_consumption_lines(records: &[SealConsumption]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "seal consumption: no context packs consumed yet".into(),
            "  consumption verifies the seal: broken seals and expired packs refused, audience checked, hypotheses stay labeled".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_facts = 0u64;
    let mut total_hypotheses = 0u64;
    for r in records {
        total_facts += r.facts;
        total_hypotheses += r.hypotheses;
        let mut record_violations = 0u64;
        if blank(&r.pack) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no pack cannot be audited".into());
        }
        if !blank(&r.pack) && !seen.insert(r.pack.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.pack
            ));
        }
        if r.consumed && !r.seal_valid {
            violations += 1;
            record_violations += 1;
            *classes.entry("BROKEN SEAL CONSUMED").or_insert(0) += 1;
            lines.push(format!(
                "  BROKEN SEAL CONSUMED: {} — pack consumed despite a broken provenance seal",
                r.pack
            ));
        }
        if !r.consumed && !r.seal_valid {
            violations += 1;
            record_violations += 1;
            *classes.entry("SEAL BROKEN, HELD").or_insert(0) += 1;
            lines.push(format!(
                "  SEAL BROKEN, HELD: {} — seal broken; pack held from consumption until resealed",
                r.pack
            ));
        }
        if r.consumed && r.expired {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXPIRED PACK CONSUMED").or_insert(0) += 1;
            lines.push(format!(
                "  EXPIRED PACK CONSUMED: {} — stale context consumed as current",
                r.pack
            ));
        }
        if r.consumed && !r.consumer_in_audience {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUDIENCE VIOLATION").or_insert(0) += 1;
            lines.push(format!(
                "  AUDIENCE VIOLATION: {} — {} is not in the seal audience",
                r.pack, r.consumer
            ));
        }
        if r.consumed && blank(&r.consumer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS CONSUMER").or_insert(0) += 1;
            lines.push(format!(
                "  ANONYMOUS CONSUMER: {} — pack consumed by an unnamed consumer",
                r.pack
            ));
        }
        if r.hypotheses_consumed_as_facts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("HYPOTHESIS AS FACT").or_insert(0) += 1;
            lines.push(format!(
                "  HYPOTHESIS AS FACT: {} — {} hypothesis(es) consumed as established fact",
                r.pack, r.hypotheses_consumed_as_facts
            ));
        }
        if r.hypotheses_consumed_as_facts > r.hypotheses {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE CONSUMPTION").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE CONSUMPTION: {} — {} consumed as fact over {} hypotheses",
                r.pack, r.hypotheses_consumed_as_facts, r.hypotheses
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — seal valid, in audience, hypotheses labeled",
                r.pack
            ));
        }
    }
    let verdict = if violations > 0 {
        "SEAL NOT HONORED"
    } else {
        "SEAL VERIFIED"
    };
    let mut out = vec![format!(
        "context seal consumption verification: {} record(s), {} facts, {} hypotheses, {violations} violation(s) — {verdict}",
        records.len(),
        total_facts,
        total_hypotheses
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  context seal consumption verification fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-568 [flagship RP-07] Delegation drill execution verdict. Failure
// drills (UE-548) planned are not drills survived. This
// verdict audits execution: the fault was actually injected,
// detection actually fired, recovery beat its budget, and no
// drill side effects leaked into real state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillExecution {
    pub drill: String,
    pub fault: String,
    pub injected: bool,
    pub detected: bool,
    pub recovered: bool,
    pub recovery_ms: u64,
    pub recovery_budget_ms: u64,
    pub side_effects_leaked: u64,
    pub ran_in_sandbox: bool,
}
pub fn drill_execution_lines(records: &[DrillExecution]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "drill execution: no delegation drills executed yet".into(),
            "  drills must actually inject, detect and recover inside a sandbox; leaked side effects void the verdict".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_side_effects_leaked = 0u64;
    let mut total_recovery_ms = 0u64;
    for r in records {
        total_side_effects_leaked += r.side_effects_leaked;
        total_recovery_ms += r.recovery_ms;
        let mut record_violations = 0u64;
        if blank(&r.drill) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no drill cannot be audited".into());
        }
        if !blank(&r.drill) && !seen.insert(r.drill.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.drill
            ));
        }
        if !r.injected {
            violations += 1;
            record_violations += 1;
            *classes.entry("DRILL NOT EXECUTED").or_insert(0) += 1;
            lines.push(format!(
                "  DRILL NOT EXECUTED: {} — fault {} was planned but never injected",
                r.drill, r.fault
            ));
        }
        if r.injected && !r.detected {
            violations += 1;
            record_violations += 1;
            *classes.entry("FAULT UNDETECTED").or_insert(0) += 1;
            lines.push(format!(
                "  FAULT UNDETECTED: {} — injected {} fault produced no detection",
                r.drill, r.fault
            ));
        }
        if r.detected && !r.recovered {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO RECOVERY").or_insert(0) += 1;
            lines.push(format!(
                "  NO RECOVERY: {} — fault detected but the delegation never recovered",
                r.drill
            ));
        }
        if r.recovery_budget_ms > 0 && r.recovery_ms > r.recovery_budget_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("RECOVERY OVERRUN").or_insert(0) += 1;
            lines.push(format!(
                "  RECOVERY OVERRUN: {} — recovered in {} ms over a {} ms budget",
                r.drill, r.recovery_ms, r.recovery_budget_ms
            ));
        }
        if r.side_effects_leaked > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SIDE EFFECTS LEAKED").or_insert(0) += 1;
            lines.push(format!(
                "  SIDE EFFECTS LEAKED: {} — {} drill side effect(s) reached real state",
                r.drill, r.side_effects_leaked
            ));
        }
        if !r.ran_in_sandbox {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSANDBOXED DRILL").or_insert(0) += 1;
            lines.push(format!(
                "  UNSANDBOXED DRILL: {} — drill ran against live state, not a sandbox",
                r.drill
            ));
        }
        if blank(&r.fault) {
            violations += 1;
            record_violations += 1;
            *classes.entry("FAULT-LESS DRILL").or_insert(0) += 1;
            lines.push(format!(
                "  FAULT-LESS DRILL: {} — drill names no injected fault",
                r.drill
            ));
        }
        if r.recovery_budget_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO RECOVERY BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO RECOVERY BUDGET: {} — recovery has no budget to verdict against",
                r.drill
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — fault injected, detected, recovered in budget, nothing leaked",
                r.drill
            ));
        }
    }
    let verdict = if violations > 0 {
        "DRILL FAILED"
    } else {
        "DRILL SURVIVED"
    };
    let mut out = vec![format!(
        "delegation drill execution verdict: {} record(s), {} side effects leaked, {} recovery ms, {violations} violation(s) — {verdict}",
        records.len(),
        total_side_effects_leaked,
        total_recovery_ms
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  delegation drill execution verdict fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-569 [MCP] Snapshot capture in connect handshake. The capability
// snapshot (UE-549) must be captured during the
// initialize handshake, before any tool becomes callable. This
// gate names tools callable before the seal, handshake version
// mismatch, and snapshots missing server identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotHandshake {
    pub server: String,
    pub protocol_version: String,
    pub expected_version: String,
    pub snapshot_sealed: bool,
    pub tools_callable_before_seal: u64,
    pub server_identity: String,
    pub tools_in_snapshot: u64,
    pub handshake_complete: bool,
}
pub fn snapshot_handshake_lines(records: &[SnapshotHandshake]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "snapshot handshake: no MCP servers handshaked yet".into(),
            "  the capability snapshot seals during initialize, before tools go callable, with server identity attached".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_tools_in_snapshot = 0u64;
    let mut total_tools_callable_before_seal = 0u64;
    for r in records {
        total_tools_in_snapshot += r.tools_in_snapshot;
        total_tools_callable_before_seal += r.tools_callable_before_seal;
        let mut record_violations = 0u64;
        if blank(&r.server) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no server cannot be audited".into());
        }
        if !blank(&r.server) && !seen.insert(r.server.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.server
            ));
        }
        if !blank(&r.protocol_version)
            && !blank(&r.expected_version)
            && r.protocol_version != r.expected_version
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("HANDSHAKE VERSION MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  HANDSHAKE VERSION MISMATCH: {} — server speaks {} but client expected {}",
                r.server, r.protocol_version, r.expected_version
            ));
        }
        if blank(&r.protocol_version) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO PROTOCOL VERSION").or_insert(0) += 1;
            lines.push(format!(
                "  NO PROTOCOL VERSION: {} — handshake completed without a protocol version",
                r.server
            ));
        }
        if r.tools_callable_before_seal > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CALLABLE BEFORE SEAL").or_insert(0) += 1;
            lines.push(format!(
                "  CALLABLE BEFORE SEAL: {} — {} tool(s) callable before the snapshot sealed",
                r.server, r.tools_callable_before_seal
            ));
        }
        if blank(&r.server_identity) {
            violations += 1;
            record_violations += 1;
            *classes.entry("MISSING SERVER IDENTITY").or_insert(0) += 1;
            lines.push(format!(
                "  MISSING SERVER IDENTITY: {} — snapshot does not name which server it describes",
                r.server
            ));
        }
        if r.handshake_complete && !r.snapshot_sealed {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSEALED SNAPSHOT").or_insert(0) += 1;
            lines.push(format!("  UNSEALED SNAPSHOT: {} — handshake complete but snapshot never sealed; read-only hold", r.server));
        }
        if r.snapshot_sealed && r.tools_in_snapshot == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EMPTY SNAPSHOT SEALED").or_insert(0) += 1;
            lines.push(format!("  EMPTY SNAPSHOT SEALED: {} — sealed snapshot contains zero tools; capture failed silently", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — snapshot sealed in-handshake with identity, nothing callable early",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "HANDSHAKE UNSEALED"
    } else {
        "SNAPSHOT SEALED"
    };
    let mut out = vec![format!(
        "snapshot capture in connect handshake: {} record(s), {} tools snapshotted, {} callable before seal, {violations} violation(s) — {verdict}",
        records.len(),
        total_tools_in_snapshot,
        total_tools_callable_before_seal
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  snapshot capture in connect handshake fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-570 [flagship MCP] Sampling charge reconciliation. The sampling budget
// ledger (UE-550) authorizes spend; this
// reconciliation proves the provider router charged what the
// ledger thinks it did: unattributed and double charges named,
// ceiling enforced on net charges, refunds and credits netted
// honestly instead of double-counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingCharges {
    pub server: String,
    pub charged_cents: u64,
    pub ledger_cents: u64,
    pub ceiling_cents: u64,
    pub unattributed_cents: u64,
    pub duplicate_charges: u64,
    pub refunds_cents: u64,
    pub credits_applied_cents: u64,
}
pub fn sampling_charges_lines(records: &[SamplingCharges]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "sampling charges: no sampling charges to reconcile yet".into(),
            "  provider-router charges reconcile against the per-server ledger: unattributed, double and over-ceiling charges named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_charged_cents = 0u64;
    let mut total_unattributed_cents = 0u64;
    for r in records {
        total_charged_cents += r.charged_cents;
        total_unattributed_cents += r.unattributed_cents;
        let mut record_violations = 0u64;
        let net = r
            .charged_cents
            .saturating_sub(r.refunds_cents.saturating_add(r.credits_applied_cents));
        if blank(&r.server) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no server cannot be audited".into());
        }
        if !blank(&r.server) && !seen.insert(r.server.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.server
            ));
        }
        if net != r.ledger_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNRECONCILED CHARGES").or_insert(0) += 1;
            lines.push(format!(
                "  UNRECONCILED CHARGES: {} — net charged {} but ledger says {}",
                r.server,
                money(net),
                money(r.ledger_cents)
            ));
        }
        if r.unattributed_cents > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNATTRIBUTED CHARGES").or_insert(0) += 1;
            lines.push(format!(
                "  UNATTRIBUTED CHARGES: {} — {} charged with no server/task attribution",
                r.server,
                money(r.unattributed_cents)
            ));
        }
        if r.duplicate_charges > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DOUBLE CHARGES").or_insert(0) += 1;
            lines.push(format!(
                "  DOUBLE CHARGES: {} — {} duplicate charge(s) for the same sampling call",
                r.server, r.duplicate_charges
            ));
        }
        if r.ceiling_cents > 0 && net > r.ceiling_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER CEILING").or_insert(0) += 1;
            lines.push(format!(
                "  OVER CEILING: {} — net {} over the {} ceiling",
                r.server,
                money(net),
                money(r.ceiling_cents)
            ));
        }
        if r.ceiling_cents == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CEILING").or_insert(0) += 1;
            lines.push(format!(
                "  NO CEILING: {} — sampling charges have no ceiling to reconcile against",
                r.server
            ));
        }
        if r.refunds_cents.saturating_add(r.credits_applied_cents) > r.charged_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("REFUND EXCEEDS CHARGES").or_insert(0) += 1;
            lines.push(format!("  REFUND EXCEEDS CHARGES: {} — refunds/credits exceed gross charges; netting is inventing money", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — net charges equal the ledger, under ceiling",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "CHARGES UNRECONCILED"
    } else {
        "RECONCILED"
    };
    let mut out = vec![format!(
        "sampling charge reconciliation: {} record(s), {} charged cents, {} unattributed cents, {violations} violation(s) — {verdict}",
        records.len(),
        total_charged_cents,
        total_unattributed_cents
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  sampling charge reconciliation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-571 [MCP] Roots configuration provenance. Roots exposure (UE-551) is
// contained; this audit traces where
// each root came from. A root suggested by a server is not user
// consent, provenance-less roots are refused, and a root widened
// since approval needs fresh approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootsProvenance {
    pub root: String,
    pub source: String,
    pub provenance_recorded: bool,
    pub approved: bool,
    pub widened_since_approval: bool,
    pub exposed: bool,
}
pub fn roots_provenance_lines(records: &[RootsProvenance]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "roots provenance: no MCP roots configured yet".into(),
            "  every root traces to a config source; server suggestions are not consent and widened roots re-approve".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.root) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no root cannot be audited".into());
        }
        if !blank(&r.root) && !seen.insert(r.root.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.root
            ));
        }
        if r.exposed && !r.provenance_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROVENANCE-LESS ROOT EXPOSED").or_insert(0) += 1;
            lines.push(format!("  PROVENANCE-LESS ROOT EXPOSED: {} — root exposed with no recorded config source; refused", r.root));
        }
        if r.exposed && r.source == "server_suggestion" && !r.approved {
            violations += 1;
            record_violations += 1;
            *classes.entry("SERVER-SUGGESTED ROOT").or_insert(0) += 1;
            lines.push(format!("  SERVER-SUGGESTED ROOT: {} — server suggested this root and it was exposed without user approval", r.root));
        }
        if r.exposed && r.widened_since_approval {
            violations += 1;
            record_violations += 1;
            *classes.entry("ROOT WIDENED SINCE APPROVAL").or_insert(0) += 1;
            lines.push(format!("  ROOT WIDENED SINCE APPROVAL: {} — root scope widened after approval; fresh approval required", r.root));
        }
        if r.exposed && blank(&r.source) {
            violations += 1;
            record_violations += 1;
            *classes.entry("SOURCE UNKNOWN").or_insert(0) += 1;
            lines.push(format!(
                "  SOURCE UNKNOWN: {} — exposed root names no configuration source",
                r.root
            ));
        }
        if r.exposed && !r.approved {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNAPPROVED ROOT EXPOSED").or_insert(0) += 1;
            lines.push(format!(
                "  UNAPPROVED ROOT EXPOSED: {} — root exposed without approval on record",
                r.root
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — user-configured, approved, not widened",
                r.root
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROVENANCE BROKEN"
    } else {
        "PROVENANCE CLEAN"
    };
    let mut out = vec![format!(
        "roots configuration provenance: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  roots configuration provenance fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-572 [flagship A2A] Heartbeat timer drift and escalation. The heartbeat
// scheduler (UE-552) sets intervals; this audit
// measures the timers that actually ran: drift against schedule,
// missed-beat escalation that must actually fire, clock skew
// between peers, and backoff that must actually apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatDrift {
    pub peer: String,
    pub scheduled_interval_ms: u64,
    pub actual_interval_ms: u64,
    pub missed_beats: u64,
    pub escalation_threshold: u64,
    pub escalation_fired: bool,
    pub clock_skew_ms: u64,
    pub max_skew_ms: u64,
    pub consecutive_misses: u64,
    pub backoff_applied: bool,
}
pub fn heartbeat_drift_lines(records: &[HeartbeatDrift]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "heartbeat drift: no A2A peers heartbeating yet".into(),
            "  timers are measured against schedule; missed beats must escalate, skew is bounded, backoff must apply".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_missed_beats = 0u64;
    for r in records {
        total_missed_beats += r.missed_beats;
        let mut record_violations = 0u64;
        if blank(&r.peer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no peer cannot be audited".into());
        }
        if !blank(&r.peer) && !seen.insert(r.peer.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.peer
            ));
        }
        if r.scheduled_interval_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO SCHEDULE").or_insert(0) += 1;
            lines.push(format!(
                "  NO SCHEDULE: {} — heartbeat timer has no scheduled interval",
                r.peer
            ));
        }
        if r.scheduled_interval_ms > 0
            && r.actual_interval_ms > r.scheduled_interval_ms + r.scheduled_interval_ms / 2
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMER DRIFT").or_insert(0) += 1;
            lines.push(format!("  TIMER DRIFT: {} — actual interval {} ms drifts past scheduled {} ms by over half", r.peer, r.actual_interval_ms, r.scheduled_interval_ms));
        }
        if r.escalation_threshold > 0
            && r.missed_beats >= r.escalation_threshold
            && !r.escalation_fired
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("ESCALATION NOT FIRED").or_insert(0) += 1;
            lines.push(format!(
                "  ESCALATION NOT FIRED: {} — {} missed beats at threshold {} with no escalation",
                r.peer, r.missed_beats, r.escalation_threshold
            ));
        }
        if r.clock_skew_ms > r.max_skew_ms && r.max_skew_ms > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CLOCK SKEW").or_insert(0) += 1;
            lines.push(format!("  CLOCK SKEW: {} — peer clock skew {} ms over the {} ms bound; beat timestamps untrusted", r.peer, r.clock_skew_ms, r.max_skew_ms));
        }
        if r.max_skew_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO SKEW BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO SKEW BUDGET: {} — clock skew has no bound to audit against",
                r.peer
            ));
        }
        if r.consecutive_misses > 1 && !r.backoff_applied {
            violations += 1;
            record_violations += 1;
            *classes.entry("BACKOFF NOT APPLIED").or_insert(0) += 1;
            lines.push(format!(
                "  BACKOFF NOT APPLIED: {} — {} consecutive misses with no backoff",
                r.peer, r.consecutive_misses
            ));
        }
        if r.escalation_fired && r.missed_beats == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("PHANTOM ESCALATION").or_insert(0) += 1;
            lines.push(format!(
                "  PHANTOM ESCALATION: {} — escalation fired with zero missed beats",
                r.peer
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — timer on schedule, skew bounded",
                r.peer
            ));
        }
    }
    let verdict = if violations > 0 {
        "HEARTBEAT UNRELIABLE"
    } else {
        "HEARTBEAT STEADY"
    };
    let mut out = vec![format!(
        "heartbeat timer drift and escalation: {} record(s), {} missed beats, {violations} violation(s) — {verdict}",
        records.len(),
        total_missed_beats
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  heartbeat timer drift and escalation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-573 [A2A] Agent-card fetch verification. Agent cards (UE-553) are
// trusted only as fetched: the card
// endpoint must match the card URL, signature and key must
// verify, plaintext fetches are named, and a redirect to a
// different origin breaks the chain of trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardFetch {
    pub peer: String,
    pub card_url: String,
    pub endpoint_url: String,
    pub signature_valid: bool,
    pub key_matches: bool,
    pub plaintext: bool,
    pub redirected: bool,
    pub redirect_origin_matches: bool,
    pub trusted: bool,
}
pub fn card_fetch_lines(records: &[CardFetch]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "card fetch: no agent cards fetched yet".into(),
            "  fetched cards verify endpoint, signature, key and origin before trust; plaintext and cross-origin redirects break trust".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.peer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no peer cannot be audited".into());
        }
        if !blank(&r.peer) && !seen.insert(r.peer.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.peer
            ));
        }
        if !blank(&r.card_url) && !blank(&r.endpoint_url) && r.card_url != r.endpoint_url {
            violations += 1;
            record_violations += 1;
            *classes.entry("ENDPOINT MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  ENDPOINT MISMATCH: {} — card fetched from {} but claims endpoint {}",
                r.peer, r.card_url, r.endpoint_url
            ));
        }
        if blank(&r.card_url) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CARD URL").or_insert(0) += 1;
            lines.push(format!(
                "  NO CARD URL: {} — card has no fetch URL to verify against",
                r.peer
            ));
        }
        if r.trusted && !r.signature_valid {
            violations += 1;
            record_violations += 1;
            *classes.entry("INVALID SIGNATURE TRUSTED").or_insert(0) += 1;
            lines.push(format!(
                "  INVALID SIGNATURE TRUSTED: {} — card trusted despite a failing signature",
                r.peer
            ));
        }
        if !r.key_matches {
            violations += 1;
            record_violations += 1;
            *classes.entry("KEY MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  KEY MISMATCH: {} — signing key does not match the pinned key",
                r.peer
            ));
        }
        if r.plaintext {
            violations += 1;
            record_violations += 1;
            *classes.entry("PLAINTEXT FETCH").or_insert(0) += 1;
            lines.push(format!("  PLAINTEXT FETCH: {} — card fetched over plaintext; contents are attacker-editable", r.peer));
        }
        if r.redirected && !r.redirect_origin_matches {
            violations += 1;
            record_violations += 1;
            *classes.entry("CROSS-ORIGIN REDIRECT").or_insert(0) += 1;
            lines.push(format!("  CROSS-ORIGIN REDIRECT: {} — fetch redirected to a different origin than the card URL", r.peer));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — endpoint, signature, key and origin all verify",
                r.peer
            ));
        }
    }
    let verdict = if violations > 0 {
        "CARD UNVERIFIED"
    } else {
        "CARD VERIFIED"
    };
    let mut out = vec![format!(
        "agent-card fetch verification: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  agent-card fetch verification fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-574 [flagship agentic] Adversarial reviewer dispatch. The review
// verdict gate (UE-554) judges outcomes; dispatch
// governs who reviews: the same model as the author is refused,
// reviewer context stays limited (no author reasoning), dispatch
// is budget-bound, and undispositioned findings block merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewerDispatch {
    pub diff: String,
    pub author_model: String,
    pub reviewer_model: String,
    pub reviewer_saw_author_reasoning: bool,
    pub dispatch_budget_cents: u64,
    pub dispatch_spent_cents: u64,
    pub findings: u64,
    pub undispositioned_findings: u64,
    pub dispatched: bool,
    pub merge_attempted: bool,
}
pub fn reviewer_dispatch_lines(records: &[ReviewerDispatch]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "reviewer dispatch: no reviews dispatched yet".into(),
            "  a different model reviews with limited context, under budget; undispositioned findings block merge".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_findings = 0u64;
    let mut total_undispositioned_findings = 0u64;
    for r in records {
        total_findings += r.findings;
        total_undispositioned_findings += r.undispositioned_findings;
        let mut record_violations = 0u64;
        if blank(&r.diff) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no diff cannot be audited".into());
        }
        if !blank(&r.diff) && !seen.insert(r.diff.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.diff
            ));
        }
        if !blank(&r.author_model) && r.author_model == r.reviewer_model {
            violations += 1;
            record_violations += 1;
            *classes.entry("SAME MODEL AS AUTHOR").or_insert(0) += 1;
            lines.push(format!(
                "  SAME MODEL AS AUTHOR: {} — {} cannot adversarially review its own diff",
                r.diff, r.reviewer_model
            ));
        }
        if r.dispatched && blank(&r.reviewer_model) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS REVIEWER").or_insert(0) += 1;
            lines.push(format!(
                "  ANONYMOUS REVIEWER: {} — review dispatched to an unnamed model",
                r.diff
            ));
        }
        if r.reviewer_saw_author_reasoning {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONTEXT NOT LIMITED").or_insert(0) += 1;
            lines.push(format!("  CONTEXT NOT LIMITED: {} — reviewer saw author reasoning; independence compromised", r.diff));
        }
        if r.dispatch_budget_cents > 0 && r.dispatch_spent_cents > r.dispatch_budget_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("DISPATCH BUDGET OVERRUN").or_insert(0) += 1;
            lines.push(format!(
                "  DISPATCH BUDGET OVERRUN: {} — spent {} over a {} dispatch budget",
                r.diff,
                money(r.dispatch_spent_cents),
                money(r.dispatch_budget_cents)
            ));
        }
        if r.dispatched && r.dispatch_budget_cents == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO DISPATCH BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO DISPATCH BUDGET: {} — review dispatched with no budget bound",
                r.diff
            ));
        }
        if r.merge_attempted && r.undispositioned_findings > 0 {
            violations += 1;
            record_violations += 1;
            *classes
                .entry("MERGE WITH UNDISPOSITIONED FINDINGS")
                .or_insert(0) += 1;
            lines.push(format!("  MERGE WITH UNDISPOSITIONED FINDINGS: {} — {} finding(s) undispositioned at merge attempt", r.diff, r.undispositioned_findings));
        }
        if r.undispositioned_findings > r.findings {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE FINDINGS").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE FINDINGS: {} — {} undispositioned over {} findings",
                r.diff, r.undispositioned_findings, r.findings
            ));
        }
        if r.merge_attempted && !r.dispatched {
            violations += 1;
            record_violations += 1;
            *classes.entry("MERGE WITHOUT REVIEW").or_insert(0) += 1;
            lines.push(format!(
                "  MERGE WITHOUT REVIEW: {} — merge attempted with no reviewer dispatched",
                r.diff
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — independent reviewer, limited context, findings dispositioned",
                r.diff
            ));
        }
    }
    let verdict = if violations > 0 {
        "DISPATCH INVALID"
    } else {
        "DISPATCH VALID"
    };
    let mut out = vec![format!(
        "adversarial reviewer dispatch: {} record(s), {} findings, {} undispositioned, {violations} violation(s) — {verdict}",
        records.len(),
        total_findings,
        total_undispositioned_findings
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  adversarial reviewer dispatch fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-575 [agentic] Provider spend feed attribution. Cost per accepted
// artifact (UE-555) divides true spend; this
// feed proves the spend is attributable: every cent to an agent
// and task, nothing after task completion, one currency, and
// usage records behind every charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendFeed {
    pub agent: String,
    pub task: String,
    pub spend_cents: u64,
    pub attributed_cents: u64,
    pub spend_after_completion_cents: u64,
    pub currency: String,
    pub expected_currency: String,
    pub usage_records: u64,
    pub task_complete: bool,
}
pub fn spend_feed_lines(records: &[SpendFeed]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "spend feed: no provider spend attributed yet".into(),
            "  provider usage attributes to agents and tasks; unattributed, post-completion and record-less spend named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut total_spend_cents = 0u64;
    let mut total_attributed_cents = 0u64;
    for r in records {
        total_spend_cents += r.spend_cents;
        total_attributed_cents += r.attributed_cents;
        let mut record_violations = 0u64;
        if blank(&r.agent) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no agent cannot be audited".into());
        }
        if r.attributed_cents < r.spend_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNATTRIBUTED SPEND").or_insert(0) += 1;
            lines.push(format!(
                "  UNATTRIBUTED SPEND: {} — {} of {} spend attributed to no agent/task",
                r.agent,
                money(r.spend_cents - r.attributed_cents),
                money(r.spend_cents)
            ));
        }
        if r.attributed_cents > r.spend_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER-ATTRIBUTED SPEND").or_insert(0) += 1;
            lines.push(format!(
                "  OVER-ATTRIBUTED SPEND: {} — attributed {} exceeds spend {}",
                r.agent,
                money(r.attributed_cents),
                money(r.spend_cents)
            ));
        }
        if r.spend_after_completion_cents > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SPEND AFTER COMPLETION").or_insert(0) += 1;
            lines.push(format!(
                "  SPEND AFTER COMPLETION: {} — {} spent after task {} completed",
                r.agent,
                money(r.spend_after_completion_cents),
                r.task
            ));
        }
        if !blank(&r.currency) && !blank(&r.expected_currency) && r.currency != r.expected_currency
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("CURRENCY MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  CURRENCY MISMATCH: {} — spend reported in {} but ledger expects {}",
                r.agent, r.currency, r.expected_currency
            ));
        }
        if blank(&r.currency) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CURRENCY").or_insert(0) += 1;
            lines.push(format!(
                "  NO CURRENCY: {} — spend carries no currency/unit",
                r.agent
            ));
        }
        if r.spend_cents > 0 && r.usage_records == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("MISSING USAGE RECORDS").or_insert(0) += 1;
            lines.push(format!(
                "  MISSING USAGE RECORDS: {} — {} spend with zero usage records behind it",
                r.agent,
                money(r.spend_cents)
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — every cent attributed with usage records",
                r.agent
            ));
        }
    }
    let verdict = if violations > 0 {
        "SPEND UNATTRIBUTED"
    } else {
        "SPEND ATTRIBUTED"
    };
    let mut out = vec![format!(
        "provider spend feed attribution: {} record(s), {} spend cents, {} attributed cents, {violations} violation(s) — {verdict}",
        records.len(),
        total_spend_cents,
        total_attributed_cents
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  provider spend feed attribution fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-576 [flagship AI] Blame archaeology extraction. Intent archaeology
// (UE-556) packs evidence; extraction pulls
// it from git blame and history. Lines with no commit evidence
// are owed an explanation, shallow-clone gaps are named rather
// than hidden, author versus committer confusion is flagged, and
// evidence age is bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameArchaeology {
    pub file: String,
    pub lines_total: u64,
    pub lines_with_commit_evidence: u64,
    pub shallow_clone: bool,
    pub shallow_gap_lines: u64,
    pub author_committer_confusions: u64,
    pub oldest_evidence_age_days: u64,
    pub max_evidence_age_days: u64,
    pub extraction_complete: bool,
}
pub fn blame_archaeology_lines(records: &[BlameArchaeology]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "blame archaeology: no files extracted yet".into(),
            "  intent evidence extracts from blame/history; evidence-free lines, shallow gaps and author/committer confusion named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_lines_total = 0u64;
    let mut total_lines_with_commit_evidence = 0u64;
    for r in records {
        total_lines_total += r.lines_total;
        total_lines_with_commit_evidence += r.lines_with_commit_evidence;
        let mut record_violations = 0u64;
        if blank(&r.file) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no file cannot be audited".into());
        }
        if !blank(&r.file) && !seen.insert(r.file.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.file
            ));
        }
        if !r.extraction_complete {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXTRACTION INCOMPLETE").or_insert(0) += 1;
            lines.push(format!("  EXTRACTION INCOMPLETE: {} — blame/history extraction has not run to completion for this file", r.file));
        }
        if r.lines_with_commit_evidence < r.lines_total {
            violations += 1;
            record_violations += 1;
            *classes.entry("EVIDENCE GAPS").or_insert(0) += 1;
            lines.push(format!("  EVIDENCE GAPS: {} — {}/{} line(s) carry commit evidence; the rest are owed intent", r.file, r.lines_with_commit_evidence, r.lines_total));
        }
        if r.lines_with_commit_evidence > r.lines_total {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE EVIDENCE").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE EVIDENCE: {} — evidence lines exceed total lines",
                r.file
            ));
        }
        if r.shallow_clone && r.shallow_gap_lines > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SHALLOW-CLONE GAP").or_insert(0) += 1;
            lines.push(format!("  SHALLOW-CLONE GAP: {} — {} line(s) have no history inside the shallow clone boundary", r.file, r.shallow_gap_lines));
        }
        if r.author_committer_confusions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUTHOR/COMMITTER CONFUSION").or_insert(0) += 1;
            lines.push(format!("  AUTHOR/COMMITTER CONFUSION: {} — {} line(s) where author and committer diverge and intent is ambiguous", r.file, r.author_committer_confusions));
        }
        if r.max_evidence_age_days > 0 && r.oldest_evidence_age_days > r.max_evidence_age_days {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE EVIDENCE").or_insert(0) += 1;
            lines.push(format!(
                "  STALE EVIDENCE: {} — oldest evidence {} days old, over the {} day bound",
                r.file, r.oldest_evidence_age_days, r.max_evidence_age_days
            ));
        }
        if r.extraction_complete && r.max_evidence_age_days == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO AGE BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO AGE BUDGET: {} — evidence age has no bound to audit against",
                r.file
            ));
        }
        if r.extraction_complete && r.lines_total == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EMPTY EXTRACTION").or_insert(0) += 1;
            lines.push(format!("  EMPTY EXTRACTION: {} — extraction completed over zero lines; nothing was actually read", r.file));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — every line carries commit evidence within age bound",
                r.file
            ));
        }
    }
    let verdict = if violations > 0 {
        "ARCHAEOLOGY OWED"
    } else {
        "EVIDENCE EXTRACTED"
    };
    let mut out = vec![format!(
        "blame archaeology extraction: {} record(s), {} lines, {} lines with evidence, {violations} violation(s) — {verdict}",
        records.len(),
        total_lines_total,
        total_lines_with_commit_evidence
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  blame archaeology extraction fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-577 [AI] Exploit test sandbox execution. The security adversary gate
// (UE-557) demands exploit proof;
// this audit governs where proof runs: sandbox only, no network
// egress, never against the real workspace, and reproducible
// across runs before it counts as proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploitSandbox {
    pub exploit: String,
    pub ran_in_sandbox: bool,
    pub network_egress_attempts: u64,
    pub ran_against_real_workspace: bool,
    pub runs: u64,
    pub reproduced_runs: u64,
    pub proof_recorded: bool,
}
pub fn exploit_sandbox_lines(records: &[ExploitSandbox]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "exploit sandbox: no exploit tests executed yet".into(),
            "  exploits execute only in a sandbox with no egress, never on the real workspace, reproducibly".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_runs = 0u64;
    let mut total_network_egress_attempts = 0u64;
    for r in records {
        total_runs += r.runs;
        total_network_egress_attempts += r.network_egress_attempts;
        let mut record_violations = 0u64;
        if blank(&r.exploit) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no exploit cannot be audited".into());
        }
        if !blank(&r.exploit) && !seen.insert(r.exploit.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.exploit
            ));
        }
        if !r.ran_in_sandbox {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSANDBOXED EXPLOIT").or_insert(0) += 1;
            lines.push(format!(
                "  UNSANDBOXED EXPLOIT: {} — exploit executed outside a sandbox",
                r.exploit
            ));
        }
        if r.network_egress_attempts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NETWORK EGRESS ATTEMPTED").or_insert(0) += 1;
            lines.push(format!(
                "  NETWORK EGRESS ATTEMPTED: {} — {} egress attempt(s) from the exploit sandbox",
                r.exploit, r.network_egress_attempts
            ));
        }
        if r.ran_against_real_workspace {
            violations += 1;
            record_violations += 1;
            *classes.entry("REAL WORKSPACE TARGET").or_insert(0) += 1;
            lines.push(format!("  REAL WORKSPACE TARGET: {} — exploit ran against the real workspace; refused class", r.exploit));
        }
        if r.runs > 0 && r.reproduced_runs < r.runs {
            violations += 1;
            record_violations += 1;
            *classes.entry("NON-REPRODUCIBLE PROOF").or_insert(0) += 1;
            lines.push(format!(
                "  NON-REPRODUCIBLE PROOF: {} — reproduced {}/{} runs; flaky proof is not proof",
                r.exploit, r.reproduced_runs, r.runs
            ));
        }
        if r.reproduced_runs > r.runs {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE REPRODUCTION").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE REPRODUCTION: {} — {} reproductions over {} runs",
                r.exploit, r.reproduced_runs, r.runs
            ));
        }
        if r.runs == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NEVER RUN").or_insert(0) += 1;
            lines.push(format!(
                "  NEVER RUN: {} — exploit test exists but has never executed",
                r.exploit
            ));
        }
        if !r.proof_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO PROOF RECORDED").or_insert(0) += 1;
            lines.push(format!(
                "  NO PROOF RECORDED: {} — execution left no recorded proof artifact",
                r.exploit
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — sandboxed, no egress, reproducible",
                r.exploit
            ));
        }
    }
    let verdict = if violations > 0 {
        "SANDBOX BREACHED"
    } else {
        "PROOF CONTAINED"
    };
    let mut out = vec![format!(
        "exploit test sandbox execution: {} record(s), {} runs, {} egress attempts, {violations} violation(s) — {verdict}",
        records.len(),
        total_runs,
        total_network_egress_attempts
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  exploit test sandbox execution fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-578 [AI] Profile ingestion and regression attribution. Performance
// prophecy (UE-558) is scored against measured
// profiles; ingestion guards the measurements: stale profiles,
// profiles from a different build or config, and regressions
// attributed to the wrong change all poison the score.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileIngestion {
    pub profile: String,
    pub build_id: String,
    pub current_build_id: String,
    pub age_days: u64,
    pub max_age_days: u64,
    pub config_matches: bool,
    pub regressions: u64,
    pub misattributed_regressions: u64,
    pub ingested: bool,
}
pub fn profile_ingestion_lines(records: &[ProfileIngestion]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "profile ingestion: no measured profiles ingested yet".into(),
            "  profiles ingest with build/config identity and freshness; misattributed regressions named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_regressions = 0u64;
    let mut total_misattributed_regressions = 0u64;
    for r in records {
        total_regressions += r.regressions;
        total_misattributed_regressions += r.misattributed_regressions;
        let mut record_violations = 0u64;
        if blank(&r.profile) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no profile cannot be audited".into());
        }
        if !blank(&r.profile) && !seen.insert(r.profile.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.profile
            ));
        }
        if !r.ingested {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROFILE NOT INGESTED").or_insert(0) += 1;
            lines.push(format!(
                "  PROFILE NOT INGESTED: {} — measured profile never entered prophecy scoring",
                r.profile
            ));
        }
        if !blank(&r.build_id) && !blank(&r.current_build_id) && r.build_id != r.current_build_id {
            violations += 1;
            record_violations += 1;
            *classes.entry("BUILD MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  BUILD MISMATCH: {} — profile from {} scored against current build {}",
                r.profile, r.build_id, r.current_build_id
            ));
        }
        if blank(&r.build_id) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO BUILD IDENTITY").or_insert(0) += 1;
            lines.push(format!(
                "  NO BUILD IDENTITY: {} — profile names no build; attribution unprovable",
                r.profile
            ));
        }
        if r.max_age_days > 0 && r.age_days > r.max_age_days {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE PROFILE").or_insert(0) += 1;
            lines.push(format!(
                "  STALE PROFILE: {} — profile {} days old, over the {} day freshness bound",
                r.profile, r.age_days, r.max_age_days
            ));
        }
        if r.max_age_days == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO FRESHNESS BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO FRESHNESS BUDGET: {} — profile age has no bound to audit against",
                r.profile
            ));
        }
        if !r.config_matches {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONFIG MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  CONFIG MISMATCH: {} — profile measured under a different config than scored",
                r.profile
            ));
        }
        if r.misattributed_regressions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("REGRESSION MISATTRIBUTED").or_insert(0) += 1;
            lines.push(format!(
                "  REGRESSION MISATTRIBUTED: {} — {} regression(s) blamed on the wrong change",
                r.profile, r.misattributed_regressions
            ));
        }
        if r.misattributed_regressions > r.regressions {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE ATTRIBUTION").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE ATTRIBUTION: {} — {} misattributed over {} regressions",
                r.profile, r.misattributed_regressions, r.regressions
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — current build/config, fresh, attribution sound",
                r.profile
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROFILE POISONED"
    } else {
        "PROFILE TRUSTED"
    };
    let mut out = vec![format!(
        "profile ingestion and regression attribution: {} record(s), {} regressions, {} misattributed, {violations} violation(s) — {verdict}",
        records.len(),
        total_regressions,
        total_misattributed_regressions
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  profile ingestion and regression attribution fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-579 [standing mandate] Warning burn-down feed enforcement. The burn-
// down queue (UE-559) holds dispositions; this feed
// enforces that the warning audit actually feeds it: warnings
// with no queue entry, ratchet regressions where the count went
// up, and resolved warnings still queued are all named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurndownFeed {
    pub warning_class: String,
    pub warnings: u64,
    pub queued: u64,
    pub previous_count: u64,
    pub current_count: u64,
    pub resolved_still_queued: u64,
    pub ratchet_limit: u64,
}
pub fn burndown_feed_lines(records: &[BurndownFeed]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "burn-down feed: no warning classes feeding the queue yet".into(),
            "  the warning audit feeds the burn-down queue; unqueued warnings and ratchet regressions named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_warnings = 0u64;
    let mut total_queued = 0u64;
    for r in records {
        total_warnings += r.warnings;
        total_queued += r.queued;
        let mut record_violations = 0u64;
        if blank(&r.warning_class) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push(
                "  ANONYMOUS RECORD: a record with no warning_class cannot be audited".into(),
            );
        }
        if !blank(&r.warning_class) && !seen.insert(r.warning_class.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.warning_class
            ));
        }
        if r.queued < r.warnings {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNQUEUED WARNINGS").or_insert(0) += 1;
            lines.push(format!(
                "  UNQUEUED WARNINGS: {} — {} warning(s) have no burn-down queue entry",
                r.warning_class,
                r.warnings - r.queued
            ));
        }
        if r.current_count > r.previous_count {
            violations += 1;
            record_violations += 1;
            *classes.entry("RATCHET REGRESSION").or_insert(0) += 1;
            lines.push(format!(
                "  RATCHET REGRESSION: {} — count rose {} -> {}; the ratchet only turns one way",
                r.warning_class, r.previous_count, r.current_count
            ));
        }
        if r.ratchet_limit > 0 && r.current_count > r.ratchet_limit {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER RATCHET LIMIT").or_insert(0) += 1;
            lines.push(format!(
                "  OVER RATCHET LIMIT: {} — {} warnings over the {} ratchet limit",
                r.warning_class, r.current_count, r.ratchet_limit
            ));
        }
        if r.resolved_still_queued > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("RESOLVED STILL QUEUED").or_insert(0) += 1;
            lines.push(format!(
                "  RESOLVED STILL QUEUED: {} — {} resolved warning(s) still occupy the queue",
                r.warning_class, r.resolved_still_queued
            ));
        }
        if r.queued > r.warnings + r.resolved_still_queued {
            violations += 1;
            record_violations += 1;
            *classes.entry("QUEUE INFLATED").or_insert(0) += 1;
            lines.push(format!(
                "  QUEUE INFLATED: {} — queue holds {} entries against {} warnings",
                r.warning_class, r.queued, r.warnings
            ));
        }
        if r.ratchet_limit == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO RATCHET").or_insert(0) += 1;
            lines.push(format!(
                "  NO RATCHET: {} — warning class has no ratchet limit to enforce",
                r.warning_class
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — every warning queued, ratchet holding",
                r.warning_class
            ));
        }
    }
    let verdict = if violations > 0 {
        "FEED BROKEN"
    } else {
        "FEED ENFORCED"
    };
    let mut out = vec![format!(
        "warning burn-down feed enforcement: {} record(s), {} warnings, {} queued, {violations} violation(s) — {verdict}",
        records.len(),
        total_warnings,
        total_queued
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  warning burn-down feed enforcement fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-580 [standing mandate] Settings preset definition registry. The preset
// compiler (UE-560) expands presets; the registry
// governs their definitions for the settings UI: duplicate names
// refused, unknown settings named, every preset described for an
// audience, and built-ins never silently shadowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetRegistry {
    pub preset: String,
    pub description: String,
    pub audience: String,
    pub settings: u64,
    pub unknown_settings: u64,
    pub shadows_builtin: bool,
    pub registered: bool,
}
pub fn preset_registry_lines(records: &[PresetRegistry]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "preset registry: no preset definitions registered yet".into(),
            "  presets register with description and audience; duplicates, unknown settings and built-in shadowing refused".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_settings = 0u64;
    let mut total_unknown_settings = 0u64;
    for r in records {
        total_settings += r.settings;
        total_unknown_settings += r.unknown_settings;
        let mut record_violations = 0u64;
        if blank(&r.preset) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no preset cannot be audited".into());
        }
        if !blank(&r.preset) && !seen.insert(r.preset.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.preset
            ));
        }
        if r.unknown_settings > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNKNOWN SETTING REFERENCED").or_insert(0) += 1;
            lines.push(format!(
                "  UNKNOWN SETTING REFERENCED: {} — {} setting(s) in this preset do not exist",
                r.preset, r.unknown_settings
            ));
        }
        if blank(&r.description) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO DESCRIPTION").or_insert(0) += 1;
            lines.push(format!(
                "  NO DESCRIPTION: {} — preset has no description for the settings UI",
                r.preset
            ));
        }
        if blank(&r.audience) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO AUDIENCE").or_insert(0) += 1;
            lines.push(format!(
                "  NO AUDIENCE: {} — preset names no audience it is for",
                r.preset
            ));
        }
        if r.shadows_builtin {
            violations += 1;
            record_violations += 1;
            *classes.entry("SHADOWS BUILT-IN").or_insert(0) += 1;
            lines.push(format!(
                "  SHADOWS BUILT-IN: {} — preset silently shadows a built-in of the same name",
                r.preset
            ));
        }
        if r.settings == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EMPTY PRESET").or_insert(0) += 1;
            lines.push(format!(
                "  EMPTY PRESET: {} — preset defines zero settings",
                r.preset
            ));
        }
        if !r.registered {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNREGISTERED PRESET").or_insert(0) += 1;
            lines.push(format!("  UNREGISTERED PRESET: {} — preset defined but never registered for the settings UI", r.preset));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — described, audience named, settings known",
                r.preset
            ));
        }
    }
    let verdict = if violations > 0 {
        "REGISTRY INVALID"
    } else {
        "REGISTRY VALID"
    };
    let mut out = vec![format!(
        "settings preset definition registry: {} record(s), {} settings defined, {} unknown settings, {violations} violation(s) — {verdict}",
        records.len(),
        total_settings,
        total_unknown_settings
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  settings preset definition registry fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emitter_registration_healthy() -> EmitterRegistration {
        EmitterRegistration {
            agent: "planner".into(),
            registered: true,
            outcomes_emitted: 10,
            outcomes_before_registration: 0,
            pending_outcomes: 0,
            deregistered: false,
            heartbeat_interval_ms: 1000,
            heartbeats_seen: 5,
        }
    }
    #[test]
    fn emitter_registration_flags_violation() {
        let mut r = emitter_registration_healthy();
        r.registered = false;
        let t = emitter_registration_lines(&[r]).join("\n");
        assert!(t.contains("UNREGISTERED EMITTER"), "{t}");
        assert!(t.contains("REGISTRATION BROKEN"), "{t}");
    }
    #[test]
    fn emitter_registration_healthy_and_empty() {
        let t = emitter_registration_lines(&[emitter_registration_healthy()]).join("\n");
        assert!(t.contains("REGISTERED"), "{t}");
        assert!(emitter_registration_lines(&[])[0].contains("no agent emitters"));
    }
    fn extraction_execution_healthy() -> ExtractionExecution {
        ExtractionExecution {
            job: "symbols".into(),
            kind: "symbols".into(),
            planned_rev: "abc123".into(),
            executed_rev: "abc123".into(),
            dependencies_met: true,
            files_planned: 40,
            files_extracted: 40,
            presented_complete: true,
            budget_ms: 1000,
            spent_ms: 500,
        }
    }
    #[test]
    fn extraction_execution_flags_violation() {
        let mut r = extraction_execution_healthy();
        r.executed_rev = "def456".into();
        let t = extraction_execution_lines(&[r]).join("\n");
        assert!(t.contains("REVISION PIN MISMATCH"), "{t}");
        assert!(t.contains("EXECUTION DIVERGED"), "{t}");
    }
    #[test]
    fn extraction_execution_healthy_and_empty() {
        let t = extraction_execution_lines(&[extraction_execution_healthy()]).join("\n");
        assert!(t.contains("AS PLANNED"), "{t}");
        assert!(extraction_execution_lines(&[])[0].contains("no extraction jobs executed"));
    }
    fn stale_plan_healthy() -> StalePlan {
        StalePlan {
            plan: "working tree".into(),
            file: "src/app.rs".into(),
            planned_diff_hash: "abc123".into(),
            current_diff_hash: "abc123".into(),
            files_changed_since_plan: 0,
            symbol_moved: false,
            approval_diff_hash: "abc123".into(),
            replan_done: false,
        }
    }
    #[test]
    fn stale_plan_flags_violation() {
        let mut r = stale_plan_healthy();
        r.files_changed_since_plan = 3;
        let t = stale_plan_lines(&[r]).join("\n");
        assert!(t.contains("CHANGED SINCE PLAN"), "{t}");
        assert!(t.contains("REPLAN REQUIRED"), "{t}");
    }
    #[test]
    fn stale_plan_healthy_and_empty() {
        let t = stale_plan_lines(&[stale_plan_healthy()]).join("\n");
        assert!(t.contains("PLAN CURRENT"), "{t}");
        assert!(stale_plan_lines(&[])[0].contains("no plans tracked"));
    }
    fn mutation_subprocess_healthy() -> MutationSubprocess {
        MutationSubprocess {
            run: "mut-run-1".into(),
            mutant: "negate-condition".into(),
            sandbox_enabled: true,
            sandbox_escape_attempts: 0,
            timeout_ms: 1000,
            elapsed_ms: 100,
            killed_on_timeout: false,
            exit_success: false,
            mutant_killed: true,
            verdict_recorded: true,
            leftover_mutated_files: 0,
        }
    }
    #[test]
    fn mutation_subprocess_flags_violation() {
        let mut r = mutation_subprocess_healthy();
        r.sandbox_escape_attempts = 2;
        let t = mutation_subprocess_lines(&[r]).join("\n");
        assert!(t.contains("SANDBOX ESCAPE ATTEMPT"), "{t}");
        assert!(t.contains("RECEIPT VOID"), "{t}");
    }
    #[test]
    fn mutation_subprocess_healthy_and_empty() {
        let t = mutation_subprocess_lines(&[mutation_subprocess_healthy()]).join("\n");
        assert!(t.contains("RECEIPT CLEAN"), "{t}");
        assert!(mutation_subprocess_lines(&[])[0].contains("no mutation runs receipted"));
    }
    fn minting_integration_healthy() -> MintingIntegration {
        MintingIntegration {
            decision: "write src/app.rs".into(),
            authority: "write".into(),
            minted: true,
            minted_by_gate: true,
            decision_at_ms: 100,
            minted_at_ms: 110,
            max_mint_latency_ms: 50,
        }
    }
    #[test]
    fn minting_integration_flags_violation() {
        let mut r = minting_integration_healthy();
        r.minted = false;
        let t = minting_integration_lines(&[r]).join("\n");
        assert!(t.contains("UNMINTED DECISION VOID"), "{t}");
        assert!(t.contains("MINTING BYPASSED"), "{t}");
    }
    #[test]
    fn minting_integration_healthy_and_empty() {
        let t = minting_integration_lines(&[minting_integration_healthy()]).join("\n");
        assert!(t.contains("MINTED IN-GATE"), "{t}");
        assert!(minting_integration_lines(&[])[0].contains("no authority decisions audited"));
    }
    fn regret_calibration_healthy() -> RegretCalibration {
        RegretCalibration {
            task_class: "refactor".into(),
            predicted_mode: "agent".into(),
            actual_mode: "agent".into(),
            predicted_cost_cents: 100,
            actual_cost_cents: 110,
            predicted_success_pct: 80,
            tasks: 10,
            successes: 8,
            overbought: 1,
        }
    }
    #[test]
    fn regret_calibration_flags_violation() {
        let mut r = regret_calibration_healthy();
        r.successes = 2;
        let t = regret_calibration_lines(&[r]).join("\n");
        assert!(t.contains("CALIBRATION ERROR"), "{t}");
        assert!(t.contains("MISCALIBRATED"), "{t}");
    }
    #[test]
    fn regret_calibration_healthy_and_empty() {
        let t = regret_calibration_lines(&[regret_calibration_healthy()]).join("\n");
        assert!(t.contains("CALIBRATED"), "{t}");
        assert!(regret_calibration_lines(&[])[0].contains("no task classes calibrated"));
    }
    fn seal_consumption_healthy() -> SealConsumption {
        SealConsumption {
            pack: "pack-1".into(),
            seal_valid: true,
            expired: false,
            consumer: "planner".into(),
            consumer_in_audience: true,
            facts: 5,
            hypotheses: 2,
            hypotheses_consumed_as_facts: 0,
            consumed: true,
        }
    }
    #[test]
    fn seal_consumption_flags_violation() {
        let mut r = seal_consumption_healthy();
        r.seal_valid = false;
        let t = seal_consumption_lines(&[r]).join("\n");
        assert!(t.contains("BROKEN SEAL CONSUMED"), "{t}");
        assert!(t.contains("SEAL NOT HONORED"), "{t}");
    }
    #[test]
    fn seal_consumption_healthy_and_empty() {
        let t = seal_consumption_lines(&[seal_consumption_healthy()]).join("\n");
        assert!(t.contains("SEAL VERIFIED"), "{t}");
        assert!(seal_consumption_lines(&[])[0].contains("no context packs consumed"));
    }
    fn drill_execution_healthy() -> DrillExecution {
        DrillExecution {
            drill: "duplicate-delivery".into(),
            fault: "duplicate".into(),
            injected: true,
            detected: true,
            recovered: true,
            recovery_ms: 100,
            recovery_budget_ms: 1000,
            side_effects_leaked: 0,
            ran_in_sandbox: true,
        }
    }
    #[test]
    fn drill_execution_flags_violation() {
        let mut r = drill_execution_healthy();
        r.detected = false;
        let t = drill_execution_lines(&[r]).join("\n");
        assert!(t.contains("FAULT UNDETECTED"), "{t}");
        assert!(t.contains("DRILL FAILED"), "{t}");
    }
    #[test]
    fn drill_execution_healthy_and_empty() {
        let t = drill_execution_lines(&[drill_execution_healthy()]).join("\n");
        assert!(t.contains("DRILL SURVIVED"), "{t}");
        assert!(drill_execution_lines(&[])[0].contains("no delegation drills executed"));
    }
    fn snapshot_handshake_healthy() -> SnapshotHandshake {
        SnapshotHandshake {
            server: "files".into(),
            protocol_version: "1.0".into(),
            expected_version: "1.0".into(),
            snapshot_sealed: true,
            tools_callable_before_seal: 0,
            server_identity: "files-server".into(),
            tools_in_snapshot: 5,
            handshake_complete: true,
        }
    }
    #[test]
    fn snapshot_handshake_flags_violation() {
        let mut r = snapshot_handshake_healthy();
        r.tools_callable_before_seal = 3;
        let t = snapshot_handshake_lines(&[r]).join("\n");
        assert!(t.contains("CALLABLE BEFORE SEAL"), "{t}");
        assert!(t.contains("HANDSHAKE UNSEALED"), "{t}");
    }
    #[test]
    fn snapshot_handshake_healthy_and_empty() {
        let t = snapshot_handshake_lines(&[snapshot_handshake_healthy()]).join("\n");
        assert!(t.contains("SNAPSHOT SEALED"), "{t}");
        assert!(snapshot_handshake_lines(&[])[0].contains("no MCP servers handshaked"));
    }
    fn sampling_charges_healthy() -> SamplingCharges {
        SamplingCharges {
            server: "research".into(),
            charged_cents: 1000,
            ledger_cents: 900,
            ceiling_cents: 5000,
            unattributed_cents: 0,
            duplicate_charges: 0,
            refunds_cents: 100,
            credits_applied_cents: 0,
        }
    }
    #[test]
    fn sampling_charges_flags_violation() {
        let mut r = sampling_charges_healthy();
        r.unattributed_cents = 250;
        let t = sampling_charges_lines(&[r]).join("\n");
        assert!(t.contains("UNATTRIBUTED CHARGES"), "{t}");
        assert!(t.contains("CHARGES UNRECONCILED"), "{t}");
    }
    #[test]
    fn sampling_charges_healthy_and_empty() {
        let t = sampling_charges_lines(&[sampling_charges_healthy()]).join("\n");
        assert!(t.contains("RECONCILED"), "{t}");
        assert!(sampling_charges_lines(&[])[0].contains("no sampling charges"));
    }
    fn roots_provenance_healthy() -> RootsProvenance {
        RootsProvenance {
            root: "~/workspace".into(),
            source: "user_config".into(),
            provenance_recorded: true,
            approved: true,
            widened_since_approval: false,
            exposed: true,
        }
    }
    #[test]
    fn roots_provenance_flags_violation() {
        let mut r = roots_provenance_healthy();
        r.provenance_recorded = false;
        let t = roots_provenance_lines(&[r]).join("\n");
        assert!(t.contains("PROVENANCE-LESS ROOT EXPOSED"), "{t}");
        assert!(t.contains("PROVENANCE BROKEN"), "{t}");
    }
    #[test]
    fn roots_provenance_healthy_and_empty() {
        let t = roots_provenance_lines(&[roots_provenance_healthy()]).join("\n");
        assert!(t.contains("PROVENANCE CLEAN"), "{t}");
        assert!(roots_provenance_lines(&[])[0].contains("no MCP roots configured"));
    }
    fn heartbeat_drift_healthy() -> HeartbeatDrift {
        HeartbeatDrift {
            peer: "reviewer".into(),
            scheduled_interval_ms: 1000,
            actual_interval_ms: 1050,
            missed_beats: 0,
            escalation_threshold: 3,
            escalation_fired: false,
            clock_skew_ms: 10,
            max_skew_ms: 100,
            consecutive_misses: 0,
            backoff_applied: true,
        }
    }
    #[test]
    fn heartbeat_drift_flags_violation() {
        let mut r = heartbeat_drift_healthy();
        r.missed_beats = 5;
        let t = heartbeat_drift_lines(&[r]).join("\n");
        assert!(t.contains("ESCALATION NOT FIRED"), "{t}");
        assert!(t.contains("HEARTBEAT UNRELIABLE"), "{t}");
    }
    #[test]
    fn heartbeat_drift_healthy_and_empty() {
        let t = heartbeat_drift_lines(&[heartbeat_drift_healthy()]).join("\n");
        assert!(t.contains("HEARTBEAT STEADY"), "{t}");
        assert!(heartbeat_drift_lines(&[])[0].contains("no A2A peers heartbeating"));
    }
    fn card_fetch_healthy() -> CardFetch {
        CardFetch {
            peer: "researcher".into(),
            card_url: "https://example.com/card".into(),
            endpoint_url: "https://example.com/card".into(),
            signature_valid: true,
            key_matches: true,
            plaintext: false,
            redirected: false,
            redirect_origin_matches: true,
            trusted: true,
        }
    }
    #[test]
    fn card_fetch_flags_violation() {
        let mut r = card_fetch_healthy();
        r.plaintext = true;
        let t = card_fetch_lines(&[r]).join("\n");
        assert!(t.contains("PLAINTEXT FETCH"), "{t}");
        assert!(t.contains("CARD UNVERIFIED"), "{t}");
    }
    #[test]
    fn card_fetch_healthy_and_empty() {
        let t = card_fetch_lines(&[card_fetch_healthy()]).join("\n");
        assert!(t.contains("CARD VERIFIED"), "{t}");
        assert!(card_fetch_lines(&[])[0].contains("no agent cards fetched"));
    }
    fn reviewer_dispatch_healthy() -> ReviewerDispatch {
        ReviewerDispatch {
            diff: "diff-1".into(),
            author_model: "model-a".into(),
            reviewer_model: "model-b".into(),
            reviewer_saw_author_reasoning: false,
            dispatch_budget_cents: 1000,
            dispatch_spent_cents: 500,
            findings: 2,
            undispositioned_findings: 0,
            dispatched: true,
            merge_attempted: false,
        }
    }
    #[test]
    fn reviewer_dispatch_flags_violation() {
        let mut r = reviewer_dispatch_healthy();
        r.reviewer_model = "model-a".into();
        let t = reviewer_dispatch_lines(&[r]).join("\n");
        assert!(t.contains("SAME MODEL AS AUTHOR"), "{t}");
        assert!(t.contains("DISPATCH INVALID"), "{t}");
    }
    #[test]
    fn reviewer_dispatch_healthy_and_empty() {
        let t = reviewer_dispatch_lines(&[reviewer_dispatch_healthy()]).join("\n");
        assert!(t.contains("DISPATCH VALID"), "{t}");
        assert!(reviewer_dispatch_lines(&[])[0].contains("no reviews dispatched"));
    }
    fn spend_feed_healthy() -> SpendFeed {
        SpendFeed {
            agent: "coder".into(),
            task: "refactor".into(),
            spend_cents: 1000,
            attributed_cents: 1000,
            spend_after_completion_cents: 0,
            currency: "USD".into(),
            expected_currency: "USD".into(),
            usage_records: 5,
            task_complete: false,
        }
    }
    #[test]
    fn spend_feed_flags_violation() {
        let mut r = spend_feed_healthy();
        r.attributed_cents = 400;
        let t = spend_feed_lines(&[r]).join("\n");
        assert!(t.contains("UNATTRIBUTED SPEND"), "{t}");
        assert!(t.contains("SPEND UNATTRIBUTED"), "{t}");
    }
    #[test]
    fn spend_feed_healthy_and_empty() {
        let t = spend_feed_lines(&[spend_feed_healthy()]).join("\n");
        assert!(t.contains("SPEND ATTRIBUTED"), "{t}");
        assert!(spend_feed_lines(&[])[0].contains("no provider spend attributed"));
    }
    fn blame_archaeology_healthy() -> BlameArchaeology {
        BlameArchaeology {
            file: "src/app.rs".into(),
            lines_total: 100,
            lines_with_commit_evidence: 100,
            shallow_clone: false,
            shallow_gap_lines: 0,
            author_committer_confusions: 0,
            oldest_evidence_age_days: 30,
            max_evidence_age_days: 365,
            extraction_complete: true,
        }
    }
    #[test]
    fn blame_archaeology_flags_violation() {
        let mut r = blame_archaeology_healthy();
        r.lines_with_commit_evidence = 40;
        let t = blame_archaeology_lines(&[r]).join("\n");
        assert!(t.contains("EVIDENCE GAPS"), "{t}");
        assert!(t.contains("ARCHAEOLOGY OWED"), "{t}");
    }
    #[test]
    fn blame_archaeology_healthy_and_empty() {
        let t = blame_archaeology_lines(&[blame_archaeology_healthy()]).join("\n");
        assert!(t.contains("EVIDENCE EXTRACTED"), "{t}");
        assert!(blame_archaeology_lines(&[])[0].contains("no files extracted"));
    }
    fn exploit_sandbox_healthy() -> ExploitSandbox {
        ExploitSandbox {
            exploit: "sqli-login".into(),
            ran_in_sandbox: true,
            network_egress_attempts: 0,
            ran_against_real_workspace: false,
            runs: 3,
            reproduced_runs: 3,
            proof_recorded: true,
        }
    }
    #[test]
    fn exploit_sandbox_flags_violation() {
        let mut r = exploit_sandbox_healthy();
        r.network_egress_attempts = 1;
        let t = exploit_sandbox_lines(&[r]).join("\n");
        assert!(t.contains("NETWORK EGRESS ATTEMPTED"), "{t}");
        assert!(t.contains("SANDBOX BREACHED"), "{t}");
    }
    #[test]
    fn exploit_sandbox_healthy_and_empty() {
        let t = exploit_sandbox_lines(&[exploit_sandbox_healthy()]).join("\n");
        assert!(t.contains("PROOF CONTAINED"), "{t}");
        assert!(exploit_sandbox_lines(&[])[0].contains("no exploit tests executed"));
    }
    fn profile_ingestion_healthy() -> ProfileIngestion {
        ProfileIngestion {
            profile: "startup".into(),
            build_id: "build-1".into(),
            current_build_id: "build-1".into(),
            age_days: 1,
            max_age_days: 7,
            config_matches: true,
            regressions: 1,
            misattributed_regressions: 0,
            ingested: true,
        }
    }
    #[test]
    fn profile_ingestion_flags_violation() {
        let mut r = profile_ingestion_healthy();
        r.build_id = "build-0".into();
        let t = profile_ingestion_lines(&[r]).join("\n");
        assert!(t.contains("BUILD MISMATCH"), "{t}");
        assert!(t.contains("PROFILE POISONED"), "{t}");
    }
    #[test]
    fn profile_ingestion_healthy_and_empty() {
        let t = profile_ingestion_lines(&[profile_ingestion_healthy()]).join("\n");
        assert!(t.contains("PROFILE TRUSTED"), "{t}");
        assert!(profile_ingestion_lines(&[])[0].contains("no measured profiles ingested"));
    }
    fn burndown_feed_healthy() -> BurndownFeed {
        BurndownFeed {
            warning_class: "dead_code".into(),
            warnings: 10,
            queued: 10,
            previous_count: 12,
            current_count: 10,
            resolved_still_queued: 0,
            ratchet_limit: 20,
        }
    }
    #[test]
    fn burndown_feed_flags_violation() {
        let mut r = burndown_feed_healthy();
        r.current_count = 15;
        let t = burndown_feed_lines(&[r]).join("\n");
        assert!(t.contains("RATCHET REGRESSION"), "{t}");
        assert!(t.contains("FEED BROKEN"), "{t}");
    }
    #[test]
    fn burndown_feed_healthy_and_empty() {
        let t = burndown_feed_lines(&[burndown_feed_healthy()]).join("\n");
        assert!(t.contains("FEED ENFORCED"), "{t}");
        assert!(burndown_feed_lines(&[])[0].contains("no warning classes feeding"));
    }
    fn preset_registry_healthy() -> PresetRegistry {
        PresetRegistry {
            preset: "balanced".into(),
            description: "everyday defaults".into(),
            audience: "all users".into(),
            settings: 5,
            unknown_settings: 0,
            shadows_builtin: false,
            registered: true,
        }
    }
    #[test]
    fn preset_registry_flags_violation() {
        let mut r = preset_registry_healthy();
        r.unknown_settings = 2;
        let t = preset_registry_lines(&[r]).join("\n");
        assert!(t.contains("UNKNOWN SETTING REFERENCED"), "{t}");
        assert!(t.contains("REGISTRY INVALID"), "{t}");
    }
    #[test]
    fn preset_registry_healthy_and_empty() {
        let t = preset_registry_lines(&[preset_registry_healthy()]).join("\n");
        assert!(t.contains("REGISTRY VALID"), "{t}");
        assert!(preset_registry_lines(&[])[0].contains("no preset definitions registered"));
    }
}
