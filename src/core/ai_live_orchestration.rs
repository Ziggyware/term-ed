//! UE round 35: live-input adapters for the orchestration spines
//! (UE-415..420, 423, 435..440, 453..459). Their engines in
//! ai_frontier / ai_orchestration / ai_synthesis were fed static,
//! fabricated or empty panels (`&[]`, hardcoded provider quality,
//! `changed.len() * 3` callers, whole-file "leases" expiring at
//! `u64::MAX / 2`, a single invented working-tree merge candidate);
//! this module feeds them from real state instead:
//!
//! - open buffers (path, dirty, document version, selection region),
//!   LSP diagnostics on open files, and the git working tree
//!   (status, branches, per-branch footprints, worktrees, real diff);
//! - the live agent roster + delegation contracts, the agent trace
//!   log, the persisted agent-memory store, and open edit
//!   transactions;
//! - configured providers (primary + sub-agent profiles) and AI
//!   policy settings — verification portfolio, budgets, trajectory
//!   thresholds, contract deadline, stall timeout now change what
//!   these panels compute;
//! - persisted ledgers under `<workspace>/.termed/`, one JSON object
//!   per line: `orchestration-leases.jsonl`,
//!   `orchestration-traces.jsonl`, `orchestration-provider-outcomes.jsonl`,
//!   `orchestration-reviews.jsonl`, `orchestration-heal.jsonl`,
//!   `orchestration-memory-decisions.jsonl`,
//!   `orchestration-warnings.jsonl`, plus the warning-budget ratchet
//!   `orchestration-warning-budget.json` (established on first open,
//!   only ever lowered, corrupt state named and left untouched).
//!
//! Honesty rules match ai_live_mcp / ai_live_a2a: an absent ledger is
//! an honest empty state naming the path and what populates it;
//! unknown quantities (provider quality before any recorded outcome,
//! a branch author git does not record here, a reviewer's model when
//! no profile names one) are named unknown, never dressed up as
//! measured. Append helpers are the writers execution paths record
//! through. Nothing here auto-applies an edit, lands a branch, or
//! deletes a setting; panels decide, Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_memory::MemoryEntry;
use super::agent_roster::{AgentContract, AgentNode, AgentRole, ContractState};
use super::agent_trace::{TraceEvent, TraceEventKind};
use super::ai_frontier::{
    AI_PRESETS, EditLease, IntentGraph, ProviderOption, SettingAudit, TraceStep, lease_conflicts,
    pareto_frontier, sandbox_recipe, settings_audit, stale_plan, trace_diff,
};
use super::ai_governance::parse_build_warnings;
use super::ai_orchestration::{
    HealIteration, LeaseRequest, MergeCandidate, ReviewVote, blast_radius_lines, dead_code_triage,
    heal_loop_lines, lease_verdict, merge_queue_lines, settings_migration, tournament_verdict,
};
use super::ai_synthesis::{
    LandingBranch, MemoryDecision, ReviewerCandidate, landing_sequence_lines,
    memory_consolidation_lines, performance_prophecy_lines, semantic_diff_lines, spec_mining_lines,
    tournament_spawn_lines, warning_budget_lines,
};
use super::edit_transactions::{Transaction, TxState};
use super::scm;
use super::workspace_index::IndexEntry;

/// Hard iteration stop for the self-healing loop when a heal ledger
/// record does not carry its own cap. A named policy constant, not a
/// measurement; every panel that uses it says so.
pub const HEAL_MAX_ITERS: usize = 5;
/// Branches examined per merge-queue / landing panel (one git diff
/// each); the rest are counted and named, never silently dropped.
pub const MAX_BRANCHES_EXAMINED: usize = 12;

// ---------- live inputs (gathered by the app handler) ----------

/// One open buffer as the lease / intent / spec panels see it.
#[derive(Clone, Debug)]
pub struct LiveBuffer {
    /// Root-relative path when inside the workspace, else display path.
    pub path: String,
    pub dirty: bool,
    /// Document version (bumps on every mutation): the lease base rev.
    pub version: u64,
    pub lines: usize,
    /// 1-based selection region (start == end for a bare caret).
    pub sel_start: usize,
    pub sel_end: usize,
    pub active: bool,
    /// Buffer text, capped by the handler; only filled for the active
    /// buffer (other buffers are read from disk when needed).
    pub text: String,
}

/// One LSP diagnostic on an open file (1-based line).
#[derive(Clone, Debug)]
pub struct LiveDiagnostic {
    pub file: String,
    pub line: usize,
    pub severity: u8,
    pub message: String,
}

/// One configured provider endpoint (primary agent or sub-agent
/// profile). `private` = local ONNX (no network egress).
#[derive(Clone, Debug)]
pub struct LiveProvider {
    pub name: String,
    pub provider: String,
    pub model: String,
    pub read_only: bool,
    pub private: bool,
}

/// One AI-settings row (id/group/label/value) from the shared
/// settings model both surfaces render.
#[derive(Clone, Debug)]
pub struct LiveSetting {
    pub id: String,
    pub group: String,
    pub label: String,
    pub value: String,
}

/// AI policy settings these panels consume. Every field changes a
/// panel outcome; the settings audit (UE-420) maps rows to consumers.
#[derive(Clone, Debug)]
pub struct OrchestrationPolicy {
    /// Primary provider is local-only: cloud options are excluded
    /// from the Pareto frontier, not downgraded silently.
    pub privacy_required: bool,
    pub autonomy_label: String,
    pub verification_label: String,
    pub independent_review: bool,
    pub min_confidence: f64,
    pub budget_tokens: u64,
    pub budget_cost_cents: u64,
    pub budget_wall_secs: u64,
    pub trajectory_enabled: bool,
    pub max_patch_oscillations: u32,
    pub max_steps_since_milestone: u32,
    pub max_repeated_observations: u32,
    pub budget_ask_fraction: f64,
    pub context_budget_chars: usize,
    pub contract_deadline_secs: u64,
    pub stall_secs: u64,
    pub verify_regression: bool,
    pub verify_hidden: bool,
    pub verify_property: bool,
    pub verify_mutation: bool,
    pub verify_static: bool,
    pub verify_security: bool,
}

/// Everything the round-35 panels compute from, gathered once by the
/// handler from live app state. Git state is read inside the module
/// from `root` so both surfaces see the same working tree.
#[derive(Clone, Debug)]
pub struct LiveInputs {
    pub root: PathBuf,
    pub buffers: Vec<LiveBuffer>,
    pub diagnostics: Vec<LiveDiagnostic>,
    pub nodes: Vec<AgentNode>,
    pub contracts: Vec<AgentContract>,
    pub trace: Vec<TraceEvent>,
    pub trace_dropped: u64,
    pub memory: Vec<MemoryEntry>,
    pub transactions: Vec<Transaction>,
    pub providers: Vec<LiveProvider>,
    pub settings_rows: Vec<LiveSetting>,
    /// Default AI-settings rows (AiConfig::default) — the preset
    /// baseline round-36 settings panels diff live rows against.
    pub default_settings_rows: Vec<LiveSetting>,
    /// Settings files to audit for legacy keys (workspace + user).
    pub settings_files: Vec<PathBuf>,
    pub root_files: Vec<String>,
    /// Recent task/build output lines (warning feed source).
    pub task_output: Vec<String>,
    /// Passed/failed counts from the last test run, when one ran.
    pub tests_passed: usize,
    pub tests_failed: usize,
    pub policy: OrchestrationPolicy,
}

impl LiveInputs {
    fn active_buffer(&self) -> Option<&LiveBuffer> {
        self.buffers.iter().find(|b| b.active)
    }
    /// Review quorum from the verification portfolio: independent
    /// review required means at least two reviewers; the strict
    /// portfolio raises it to three.
    fn review_quorum(&self) -> usize {
        if self.policy.verification_label == "strict" {
            3
        } else if self.policy.independent_review {
            2
        } else {
            1
        }
    }
}

// ---------- persisted ledgers (.termed/) ----------

fn ledger_path(root: &Path, name: &str) -> PathBuf {
    super::ai_live_mcp::termed_dir(root).join(name)
}
pub fn leases_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-leases.jsonl")
}
pub fn traces_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-traces.jsonl")
}
pub fn provider_outcomes_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-provider-outcomes.jsonl")
}
pub fn reviews_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-reviews.jsonl")
}
pub fn heal_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-heal.jsonl")
}
pub fn memory_decisions_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-memory-decisions.jsonl")
}
pub fn warnings_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-warnings.jsonl")
}
pub fn warning_budget_path(root: &Path) -> PathBuf {
    ledger_path(root, "orchestration-warning-budget.json")
}

/// Append one record to a ledger (the writer execution paths record
/// leases / trace steps / outcomes / votes / heal iterations through).
pub use super::ai_live_a2a::append_ledger;

struct Ledger {
    rows: Vec<Value>,
    corrupt: usize,
    present: bool,
}

fn read_ledger(path: &Path) -> Ledger {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ledger {
            rows: Vec::new(),
            corrupt: 0,
            present: false,
        };
    };
    let mut rows = Vec::new();
    let mut corrupt = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(line) {
            Ok(v) if v.is_object() => rows.push(v),
            _ => corrupt += 1,
        }
    }
    Ledger {
        rows,
        corrupt,
        present: true,
    }
}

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

fn ledger_note(path: &Path, ledger: &Ledger, populates: &str) -> String {
    if !ledger.present {
        format!(
            "ledger {} absent — {populates}; nothing invented in its place",
            path.display()
        )
    } else if ledger.corrupt > 0 {
        format!(
            "ledger {}: {} record(s), {} corrupt line(s) skipped and named, file left untouched",
            path.display(),
            ledger.rows.len(),
            ledger.corrupt
        )
    } else {
        format!("ledger {}: {} record(s)", path.display(), ledger.rows.len())
    }
}

fn now_unix() -> u64 {
    super::ai_live_mcp::now_unix()
}

// ---------- git working tree (shared) ----------

struct WorkingTree {
    branch: Option<String>,
    /// (path, staged, unstaged, untracked)
    changed: Vec<(String, bool, bool, bool)>,
    error: Option<String>,
}

fn working_tree(root: &Path) -> WorkingTree {
    match scm::status(root) {
        Ok(status) => WorkingTree {
            branch: status.branch,
            changed: status
                .entries
                .iter()
                .map(|e| (e.path.clone(), e.staged(), e.unstaged(), e.untracked()))
                .collect(),
            error: None,
        },
        Err(e) => WorkingTree {
            branch: None,
            changed: Vec::new(),
            error: Some(e),
        },
    }
}

fn changed_paths(tree: &WorkingTree) -> Vec<String> {
    tree.changed.iter().map(|(p, ..)| p.clone()).collect()
}

/// One diff line with its new-file line number.
struct DiffLine {
    file: String,
    line: usize,
    text: String,
    added: bool,
}

/// Parse `git diff HEAD` into (file, new-line, text, added) rows,
/// context lines included so loop-nesting depth has real context.
fn parse_diff(text: &str) -> Vec<DiffLine> {
    let mut out = Vec::new();
    let mut file = String::new();
    let mut new_line = 0usize;
    for raw in text.lines() {
        if let Some(rest) = raw.strip_prefix("+++ b/") {
            file = rest.trim().to_string();
        } else if raw.starts_with("@@") {
            // @@ -a,b +c,d @@
            if let Some(plus) = raw.split('+').nth(1) {
                let digits: String = plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                new_line = digits.parse().unwrap_or(0);
            }
        } else if file.is_empty() || new_line == 0 {
            continue;
        } else if let Some(rest) = raw.strip_prefix('+') {
            if !raw.starts_with("+++") {
                out.push(DiffLine {
                    file: file.clone(),
                    line: new_line,
                    text: rest.to_string(),
                    added: true,
                });
                new_line += 1;
            }
        } else if raw.starts_with('-') {
            // Removed line: no new-file position.
        } else if let Some(rest) = raw.strip_prefix(' ') {
            out.push(DiffLine {
                file: file.clone(),
                line: new_line,
                text: rest.to_string(),
                added: false,
            });
            new_line += 1;
        }
    }
    out
}

fn live_diff(root: &Path) -> Vec<DiffLine> {
    scm::diff_text(root)
        .map(|t| parse_diff(&t))
        .unwrap_or_default()
}

/// Read a workspace file capped, for lexical scans.
fn read_capped(root: &Path, rel: &str, cap: usize) -> Option<String> {
    let text = std::fs::read_to_string(root.join(rel)).ok()?;
    Some(text.chars().take(cap).collect())
}

// ---------- UE-415 / UE-423 co-edit leases ----------

/// Human leases: the active buffer's selection region (or whole file
/// when dirty with no selection), plus every other dirty buffer
/// whole-file. Base rev is the real document version.
fn human_leases(inputs: &LiveInputs) -> Vec<EditLease> {
    let mut leases = Vec::new();
    for buf in &inputs.buffers {
        if buf.path.is_empty() {
            continue;
        }
        if buf.active && buf.sel_end > buf.sel_start {
            leases.push(EditLease {
                owner: "human".into(),
                file: buf.path.clone(),
                start_line: buf.sel_start,
                end_line: buf.sel_end,
                base_rev: buf.version,
            });
        } else if buf.dirty {
            leases.push(EditLease {
                owner: "human".into(),
                file: buf.path.clone(),
                start_line: 1,
                end_line: buf.lines.max(1),
                base_rev: buf.version,
            });
        }
    }
    leases
}

/// Agent leases: open edit transactions (whole-file; the ledger
/// records files, not regions — named in the panel), executing
/// contracts' scope paths, and persisted lease records.
fn agent_leases(inputs: &LiveInputs) -> (Vec<EditLease>, Ledger) {
    let mut leases = Vec::new();
    for tx in &inputs.transactions {
        if tx.state.is_open() {
            for file in &tx.files {
                leases.push(EditLease {
                    owner: tx.agent.clone(),
                    file: file.clone(),
                    start_line: 1,
                    end_line: usize::MAX / 2,
                    base_rev: 0,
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
                // Scope paths may be directories; only file-like
                // scopes can hold a region lease.
                if scope.contains('.') {
                    leases.push(EditLease {
                        owner: contract.agent_id.clone(),
                        file: scope.clone(),
                        start_line: 1,
                        end_line: usize::MAX / 2,
                        base_rev: 0,
                    });
                }
            }
        }
    }
    let ledger = read_ledger(&leases_path(&inputs.root));
    for row in &ledger.rows {
        let owner = s(row, "owner");
        let file = s(row, "file");
        if owner.is_empty() || file.is_empty() {
            continue;
        }
        leases.push(EditLease {
            owner,
            file,
            start_line: (u(row, "start") as usize).max(1),
            end_line: (u(row, "end") as usize).max(1),
            base_rev: u(row, "base_rev"),
        });
    }
    (leases, ledger)
}

/// UE-415: human-agent co-edit leases + stale-plan check, from open
/// buffers, open transactions, executing contracts and the lease
/// ledger. A lease whose base rev no longer matches the buffer
/// version is a stale plan: pause, rebase, replan.
pub fn co_edit_lease_lines(inputs: &LiveInputs) -> Vec<String> {
    let human = human_leases(inputs);
    let (agent, ledger) = agent_leases(inputs);
    let mut lines = vec![format!(
        "leases: {} human (open buffers), {} agent (open transactions / executing contracts / ledger)",
        human.len(),
        agent.len()
    )];
    for lease in human.iter().chain(agent.iter()).take(16) {
        lines.push(format!(
            "  {} holds {}:{}-{} (base rev {})",
            lease.owner,
            lease.file,
            lease.start_line,
            if lease.end_line >= usize::MAX / 2 {
                "end".to_string()
            } else {
                lease.end_line.to_string()
            },
            lease.base_rev
        ));
    }
    let mut all = human.clone();
    all.extend(agent.iter().cloned());
    lines.extend(lease_conflicts(&all));
    // Stale-plan check: any lease pinned to a buffer version that has
    // since moved is planning against a file that no longer exists.
    let mut stale = 0usize;
    for lease in &all {
        if lease.base_rev == 0 {
            continue;
        }
        if let Some(buf) = inputs.buffers.iter().find(|b| b.path == lease.file)
            && stale_plan(lease, buf.version)
        {
            stale += 1;
            lines.push(format!(
                "STALE PLAN: {} lease on {} pinned to rev {}, buffer is at rev {} — pause, rebase, replan",
                lease.owner, lease.file, lease.base_rev, buf.version
            ));
        }
    }
    if stale == 0 {
        lines.push("no stale plans: every pinned lease matches its buffer version".into());
    }
    lines.push(ledger_note(
        &leases_path(&inputs.root),
        &ledger,
        "delegation execution records region leases through append_ledger",
    ));
    lines
}

/// UE-423: lease acquisition verdicts for every pending delegation
/// (proposed/approved contracts requesting write leases on their
/// scope, open transactions on their files) against the human leases
/// actually held. Human heartbeat window = stall timeout; contract
/// lease term = configured contract deadline.
pub fn lease_acquisition_lines(inputs: &LiveInputs) -> Vec<String> {
    let now = now_unix();
    let human_expiry = now + inputs.policy.stall_secs.max(1);
    let held: Vec<LeaseRequest> = human_leases(inputs)
        .iter()
        .map(|l| LeaseRequest {
            owner: l.owner.clone(),
            file: l.file.clone(),
            start: l.start_line,
            end: l.end_line,
            write: true,
            expires_at: human_expiry,
        })
        .collect();
    // Persisted leases join the held set with their real expiries;
    // expired ones free their region without a release.
    let ledger = read_ledger(&leases_path(&inputs.root));
    let mut held = held;
    let mut expired = 0usize;
    for row in &ledger.rows {
        let expires_at = u(row, "expires_at");
        if expires_at <= now {
            expired += 1;
            continue;
        }
        held.push(LeaseRequest {
            owner: s(row, "owner"),
            file: s(row, "file"),
            start: (u(row, "start") as usize).max(1),
            end: (u(row, "end") as usize).max(1),
            write: b(row, "write"),
            expires_at,
        });
    }
    let term = inputs.policy.contract_deadline_secs.max(1);
    let mut requests: Vec<LeaseRequest> = Vec::new();
    for contract in &inputs.contracts {
        if matches!(
            contract.state,
            ContractState::Proposed | ContractState::Approved
        ) {
            for scope in &contract.scope_paths {
                if scope.contains('.') {
                    requests.push(LeaseRequest {
                        owner: contract.agent_id.clone(),
                        file: scope.clone(),
                        start: 1,
                        end: usize::MAX / 2,
                        write: true,
                        expires_at: now + term,
                    });
                }
            }
        }
    }
    for tx in &inputs.transactions {
        if tx.state == TxState::Proposed {
            for file in &tx.files {
                requests.push(LeaseRequest {
                    owner: tx.agent.clone(),
                    file: file.clone(),
                    start: 1,
                    end: usize::MAX / 2,
                    write: true,
                    expires_at: now + term,
                });
            }
        }
    }
    let mut lines = vec![format!(
        "held leases: {} (human heartbeat window {}s from settings stall timeout; {} expired ledger lease(s) freed without release)",
        held.len(),
        inputs.policy.stall_secs,
        expired
    )];
    if requests.is_empty() {
        lines.push(
            "no pending delegation requests a lease — propose a contract or edit transaction and its verdict appears here"
                .into(),
        );
    }
    for req in requests.iter().take(16) {
        lines.push(lease_verdict(&held, req, now));
    }
    lines.push(format!(
        "lease term for granted delegations: {term}s (settings contract deadline); expiry frees without release, heartbeat renews"
    ));
    lines.push(ledger_note(
        &leases_path(&inputs.root),
        &ledger,
        "delegation execution records granted leases through append_ledger",
    ));
    lines
}

// ---------- UE-416 trace replay diff ----------

fn trace_steps(events: &[&TraceEvent]) -> Vec<TraceStep> {
    events
        .iter()
        .map(|e| TraceStep {
            label: match &e.tool {
                Some(tool) if !tool.trim().is_empty() => {
                    format!("{} {}", e.kind.label(), tool.trim())
                }
                _ => e.kind.label().to_string(),
            },
            tokens: e.tokens,
            latency_ms: e.latency_ms,
            ok: !matches!(
                e.kind,
                TraceEventKind::Error | TraceEventKind::PermissionDenied
            ),
        })
        .collect()
}

/// UE-416: replay diff between the two most recent agent traces in
/// the live trace log (or the last two persisted traces), with the
/// trajectory thresholds from settings applied to the newer trace:
/// repeated observations and steps since a verification milestone.
pub fn trace_replay_lines(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_ledger(&traces_path(&inputs.root));
    // Persisted traces win when at least two were recorded: replay is
    // about comparing runs, and the ledger is the run archive.
    let mut by_trace: BTreeMap<String, Vec<TraceStep>> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for row in &ledger.rows {
        let trace = s(row, "trace");
        if trace.is_empty() {
            continue;
        }
        if !by_trace.contains_key(&trace) {
            order.push(trace.clone());
        }
        by_trace.entry(trace).or_default().push(TraceStep {
            label: s(row, "label"),
            tokens: u(row, "tokens"),
            latency_ms: u(row, "latency_ms"),
            ok: b(row, "ok"),
        });
    }
    if order.len() >= 2 {
        let a_id = &order[order.len() - 2];
        let b_id = &order[order.len() - 1];
        let mut lines = vec![format!(
            "replay diff: persisted trace {a_id} (A) vs {b_id} (B) from {}",
            traces_path(&inputs.root).display()
        )];
        lines.extend(trace_diff(&by_trace[a_id], &by_trace[b_id]));
        return lines;
    }
    // Live trace: split by agent, compare the two most recent agents;
    // a single agent compares its last two turns.
    let mut agents: Vec<String> = Vec::new();
    for e in &inputs.trace {
        if !agents.contains(&e.agent_id) {
            agents.push(e.agent_id.clone());
        }
    }
    let mut lines = Vec::new();
    if agents.len() >= 2 {
        let a_id = &agents[agents.len() - 2];
        let b_id = &agents[agents.len() - 1];
        let a: Vec<&TraceEvent> = inputs
            .trace
            .iter()
            .filter(|e| &e.agent_id == a_id)
            .collect();
        let b: Vec<&TraceEvent> = inputs
            .trace
            .iter()
            .filter(|e| &e.agent_id == b_id)
            .collect();
        lines.push(format!(
            "replay diff: live trace of {a_id} (A, {} events) vs {b_id} (B, {} events)",
            a.len(),
            b.len()
        ));
        lines.extend(trace_diff(&trace_steps(&a), &trace_steps(&b)));
    } else if agents.len() == 1 {
        let events: Vec<&TraceEvent> = inputs.trace.iter().collect();
        let starts: Vec<usize> = events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == TraceEventKind::TurnStarted)
            .map(|(i, _)| i)
            .collect();
        if starts.len() >= 2 {
            let prev = &events[starts[starts.len() - 2]..starts[starts.len() - 1]];
            let last = &events[starts[starts.len() - 1]..];
            lines.push(format!(
                "replay diff: {} previous turn (A, {} events) vs latest turn (B, {} events)",
                agents[0],
                prev.len(),
                last.len()
            ));
            lines.extend(trace_diff(&trace_steps(prev), &trace_steps(last)));
        } else {
            lines.push(format!(
                "only one turn of {} in the live trace ({} events) — a second turn or agent gives the replay diff its B side",
                agents[0],
                events.len()
            ));
        }
    } else {
        lines.push(
            "live trace is empty — run an agent turn and its steps become replayable here".into(),
        );
    }
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "trace ring dropped {} oldest event(s); replay covers retained history only",
            inputs.trace_dropped
        ));
    }
    // Trajectory thresholds (settings) over the retained trace.
    if inputs.policy.trajectory_enabled && !inputs.trace.is_empty() {
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for e in &inputs.trace {
            *seen
                .entry(format!("{}:{}", e.kind.label(), e.summary))
                .or_default() += 1;
        }
        let repeated = seen.values().filter(|n| **n > 1).count();
        let since_milestone = inputs
            .trace
            .iter()
            .rev()
            .take_while(|e| e.kind != TraceEventKind::VerificationStep)
            .count();
        lines.push(format!(
            "trajectory (settings thresholds): {repeated} repeated-observation cluster(s) (compress at {}), {since_milestone} step(s) since verification milestone (relocalize after {}), patch-oscillation stop at {}",
            inputs.policy.max_repeated_observations,
            inputs.policy.max_steps_since_milestone,
            inputs.policy.max_patch_oscillations
        ));
    } else if !inputs.policy.trajectory_enabled {
        lines.push("trajectory monitor disabled in settings — thresholds not applied".into());
    }
    lines.push(ledger_note(
        &traces_path(&inputs.root),
        &ledger,
        "completed runs record trace steps through append_ledger for cross-session replay",
    ));
    lines
}

// ---------- UE-417 provider Pareto frontier ----------

/// UE-417: Pareto frontier over configured providers, measured from
/// the provider-outcomes ledger (accepted rate = quality, mean
/// latency, mean cost). Providers with no recorded outcome are named
/// unknown and kept off the frontier — no routing priors dressed as
/// measurements.
pub fn provider_pareto_lines(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_ledger(&provider_outcomes_path(&inputs.root));
    // (attempts, accepted, latency_total, cost_total_cents)
    let mut stats: BTreeMap<String, (u64, u64, u64, f64)> = BTreeMap::new();
    for row in &ledger.rows {
        let provider = s(row, "provider");
        if provider.is_empty() {
            continue;
        }
        let entry = stats.entry(provider).or_default();
        entry.0 += 1;
        if b(row, "accepted") {
            entry.1 += 1;
        }
        entry.2 += u(row, "latency_ms");
        entry.3 += row.get("cost_cents").and_then(Value::as_f64).unwrap_or(0.0);
    }
    let mut options: Vec<ProviderOption> = Vec::new();
    let mut unmeasured: Vec<String> = Vec::new();
    for provider in &inputs.providers {
        // Outcomes may be keyed by profile name or provider/model.
        let key = [
            provider.name.clone(),
            format!("{}/{}", provider.provider, provider.model),
        ]
        .into_iter()
        .find(|k| stats.contains_key(k));
        match key.and_then(|k| stats.get(&k).copied()) {
            Some((attempts, accepted, latency, cost)) if attempts > 0 => {
                options.push(ProviderOption {
                    name: format!(
                        "{} ({}/{}, {attempts} measured outcome(s))",
                        provider.name, provider.provider, provider.model
                    ),
                    quality: accepted as f64 / attempts as f64,
                    latency_ms: latency / attempts,
                    cost_cents: cost / attempts as f64,
                    private: provider.private,
                });
            }
            _ => unmeasured.push(format!(
                "{} ({}/{}): quality/latency/cost unknown — no recorded outcome",
                provider.name, provider.provider, provider.model
            )),
        }
    }
    let mut lines = vec![format!(
        "configured providers: {} (autonomy: {}); measured: {}",
        inputs.providers.len(),
        inputs.policy.autonomy_label,
        options.len()
    )];
    if options.is_empty() {
        lines.push(
            "frontier is empty until an outcome is recorded — measured quality replaces priors, priors are not shown as data"
                .into(),
        );
    } else {
        lines.extend(pareto_frontier(&options, inputs.policy.privacy_required));
    }
    for line in unmeasured {
        lines.push(format!("  unmeasured: {line}"));
    }
    if inputs.policy.privacy_required {
        lines.push(
            "privacy posture from settings: primary provider is local, cloud options excluded"
                .into(),
        );
    }
    lines.push(ledger_note(
        &provider_outcomes_path(&inputs.root),
        &ledger,
        "finished turns record provider outcomes (accepted/latency/cost) through append_ledger",
    ));
    lines
}

// ---------- UE-418 symbol intent graph ----------

/// Lexical call graph over the given (file, text) sources: a symbol
/// is a `fn name` definition; an edge caller -> callee exists when
/// `callee(` appears inside the caller's brace-delimited body. Named
/// lexical in the panel — it bounds blast radius, it is not a type
/// checker.
fn lexical_call_graph(sources: &[(String, String)]) -> IntentGraph {
    // First pass: symbol definitions with body spans per file.
    struct Def {
        name: String,
        file: usize,
        start: usize,
        end: usize,
    }
    let mut defs: Vec<Def> = Vec::new();
    let mut names: BTreeSet<String> = BTreeSet::new();
    for (fi, (_, text)) in sources.iter().enumerate() {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i + 3 < bytes.len() {
            if &bytes[i..i + 3] == b"fn " && (i == 0 || !is_ident(bytes[i - 1])) {
                let mut j = i + 3;
                while j < bytes.len() && is_ident(bytes[j]) {
                    j += 1;
                }
                if j > i + 3 {
                    let name = text[i + 3..j].to_string();
                    // Body: first '{' before the next ';' at paren depth 0.
                    let mut k = j;
                    let mut body_start = None;
                    while k < bytes.len() && k < j + 512 {
                        match bytes[k] {
                            b'{' => {
                                body_start = Some(k);
                                break;
                            }
                            b';' => break,
                            _ => k += 1,
                        }
                    }
                    if let Some(start) = body_start {
                        let mut depth = 0i64;
                        let mut end = bytes.len();
                        for (off, ch) in bytes[start..].iter().enumerate() {
                            match ch {
                                b'{' => depth += 1,
                                b'}' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        end = start + off;
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                        names.insert(name.clone());
                        defs.push(Def {
                            name,
                            file: fi,
                            start,
                            end,
                        });
                    }
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
    }
    let mut edges: Vec<(String, String)> = Vec::new();
    for def in &defs {
        let body = &sources[def.file].1[def.start..def.end.min(sources[def.file].1.len())];
        for callee in &names {
            if *callee == def.name {
                continue;
            }
            let needle = format!("{callee}(");
            if body.contains(&needle) {
                let edge = (def.name.clone(), callee.clone());
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
        }
    }
    IntentGraph { edges }
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Sources for lexical scans: active buffer text plus changed files
/// read from disk, capped by the context budget setting.
fn scan_sources(inputs: &LiveInputs, tree: &WorkingTree) -> Vec<(String, String)> {
    let cap = inputs.policy.context_budget_chars.max(10_000);
    let mut sources = Vec::new();
    let mut spent = 0usize;
    if let Some(buf) = inputs.active_buffer()
        && !buf.text.is_empty()
    {
        spent += buf.text.len();
        sources.push((buf.path.clone(), buf.text.clone()));
    }
    for path in changed_paths(tree) {
        if spent >= cap || sources.len() >= 24 {
            break;
        }
        if sources.iter().any(|(p, _)| *p == path) {
            continue;
        }
        if let Some(text) = read_capped(&inputs.root, &path, 200_000) {
            spent += text.len();
            sources.push((path, text));
        }
    }
    sources
}

/// UE-418: symbol intent graph over the active buffer + git-changed
/// files (lexical call edges), focus = symbol under the selection
/// when the selection names one, else the most load-bearing symbol.
pub fn intent_graph_lines(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let sources = scan_sources(inputs, &tree);
    let graph = lexical_call_graph(&sources);
    let focus = inputs
        .active_buffer()
        .and_then(|buf| {
            // Selection text naming a known symbol wins; the handler
            // passes buffer text, so recover the selected word from
            // the selection lines when it is a single identifier.
            let line = buf
                .text
                .lines()
                .nth(buf.sel_start.saturating_sub(1))
                .unwrap_or_default();
            line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .find(|w| graph.edges.iter().any(|(_, to)| to == w))
                .map(str::to_string)
        })
        .or_else(|| graph.centrality().first().map(|(n, _)| n.clone()))
        .unwrap_or_default();
    let mut lines = vec![format!(
        "lexical call graph over {} source(s) (active buffer + git-changed files, context budget {} chars from settings)",
        sources.len(),
        inputs.policy.context_budget_chars
    )];
    if sources.is_empty() {
        lines.push(
            "no buffer or changed file to scan — open a file or change one and the graph computes"
                .into(),
        );
    }
    lines.extend(graph.lines(&focus));
    if let Some(err) = &tree.error {
        lines.push(format!("git status unavailable: {err}"));
    }
    lines
}

// ---------- UE-419 sandbox recipe ----------

/// UE-419: isolated worktree sandbox recipe for the live toolchain,
/// named for the current branch/contract, with the existing worktree
/// inventory, dirty-tree warning, pinned-file presence, and the
/// verification portfolio from settings deciding the gate steps.
pub fn sandbox_recipe_lines(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let recipe = super::ai_frontier::infer_toolchain(&inputs.root_files);
    let slug = inputs
        .contracts
        .iter()
        .find(|c| {
            matches!(
                c.state,
                ContractState::Approved | ContractState::Executing | ContractState::Proposed
            )
        })
        .map(|c| c.id.clone())
        .or_else(|| tree.branch.clone())
        .unwrap_or_else(|| "candidate-patch".to_string());
    let sandbox = sandbox_recipe(&slug, &recipe);
    let mut lines = vec![format!(
        "toolchain: {} (from workspace root files); task slug: {slug}",
        recipe.language
    )];
    lines.extend(sandbox.lines());
    for pin in &recipe.pinned {
        lines.push(format!(
            "  pinned {pin}: {}",
            if inputs.root_files.iter().any(|f| f == pin) {
                "present in workspace root"
            } else {
                "ABSENT — sandbox build is not hermetic until it exists"
            }
        ));
    }
    if !tree.changed.is_empty() {
        lines.push(format!(
            "warning: {} uncommitted change(s) in the main tree will NOT be in the sandbox worktree",
            tree.changed.len()
        ));
    }
    match scm::worktrees(&inputs.root) {
        Ok(worktrees) => {
            lines.push(format!("existing worktrees: {}", worktrees.len()));
            for (path, branch) in worktrees.iter().take(8) {
                lines.push(format!(
                    "  {path} [{}]",
                    branch.as_deref().unwrap_or("detached")
                ));
            }
        }
        Err(e) => lines.push(format!("worktree inventory unavailable: {e}")),
    }
    let p = &inputs.policy;
    let mut gate: Vec<&str> = Vec::new();
    if p.verify_regression {
        gate.push("regression tests");
    }
    if p.verify_hidden {
        gate.push("hidden tests");
    }
    if p.verify_property {
        gate.push("property tests");
    }
    if p.verify_mutation {
        gate.push("mutation testing");
    }
    if p.verify_static {
        gate.push("static analysis");
    }
    if p.verify_security {
        gate.push("security scan");
    }
    if p.independent_review {
        gate.push("independent review");
    }
    lines.push(format!(
        "verification gate in sandbox (settings portfolio {}): {}",
        p.verification_label,
        if gate.is_empty() {
            "no checks enabled — enable some in AI settings".to_string()
        } else {
            gate.join(", ")
        }
    ));
    if p.budget_wall_secs > 0 {
        lines.push(format!(
            "sandbox wall budget: {}s (settings budget); token cap {}, cost cap {}c",
            p.budget_wall_secs, p.budget_tokens, p.budget_cost_cents
        ));
    }
    lines
}

// ---------- UE-420 settings preset compiler + no-op audit ----------

/// Which consumer makes each AI-settings row change real behavior.
/// Grep-derived 2027-01-01 and extended by this round's wiring; a row
/// missing here is a genuine no-op and the audit flags it for
/// deletion instead of pretending otherwise.
pub(crate) fn setting_consumer(id: &str) -> Option<&'static str> {
    Some(match id {
        "autonomy_preset" => "preset compiler (this panel) + routing panels",
        "autonomy_mode" => "AutonomyConfig::route caps/floors the router",
        "verification_preset" => "preset compiler + review quorum (UE-435/453)",
        "verify_regression" => "sandbox gate (UE-419) + PatchProof portfolio",
        "verify_hidden" => "sandbox gate (UE-419) + PatchProof portfolio",
        "verify_property" => "sandbox gate (UE-419) + PatchProof portfolio",
        "verify_mutation" => "sandbox gate (UE-419)",
        "verify_static" => "sandbox gate (UE-419)",
        "verify_security" => "sandbox gate (UE-419)",
        "verify_independent" => "review quorum (UE-435/453) + sandbox gate",
        "verify_self" => "PatchProof portfolio (never sufficient alone)",
        "min_confidence" => "tournament approval floor (UE-435)",
        "budget_preset" => "preset compiler (this panel)",
        "budget_tokens" => "contract budgets + sandbox budget line (UE-419)",
        "budget_cost" => "contract budgets + sandbox budget line (UE-419)",
        "budget_wall" => "sandbox wall budget (UE-419)",
        "trajectory_enabled" => "trace replay thresholds (UE-416)",
        "traj_oscillations" => "trace replay thresholds (UE-416)",
        "traj_steps" => "trace replay thresholds (UE-416)",
        "traj_repeated" => "trace replay thresholds (UE-416)",
        "context_chars" => "intent-graph scan cap (UE-418)",
        "mcp_sampling_budget" => "sampling governor (UE-431/471/490)",
        "mcp_sampling_approval" => "sampling governor (UE-431)",
        "mcp_trace_capacity" => "MCP trace log capacity",
        "a2a_deadline" => "lease term (UE-423) + heartbeat schedule (UE-552)",
        "a2a_subdelegation" => "subdelegation governor (UE-513)",
        "a2a_approval" => "contract approval gate",
        "a2a_max_depth" => "subdelegation governor (UE-513)",
        "a2a_budget_tokens" => "contract budget stamping",
        "a2a_budget_cost" => "contract budget stamping",
        _ => return None,
    })
}

/// UE-420: compile the live AI settings rows against their consumers:
/// presets named, every row audited for a real consumer, duplicates
/// (same label) and no-ops flagged for deletion by the engine.
pub fn settings_audit_lines(inputs: &LiveInputs) -> Vec<String> {
    let mut lines: Vec<String> = AI_PRESETS
        .iter()
        .map(|(n, d)| format!("preset {n}: {d}"))
        .collect();
    lines.push(format!(
        "compiled from live settings: autonomy {}, verification {}",
        inputs.policy.autonomy_label, inputs.policy.verification_label
    ));
    let mut seen_labels: BTreeMap<&str, &str> = BTreeMap::new();
    let mut audits: Vec<SettingAudit> = Vec::new();
    for row in &inputs.settings_rows {
        let duplicate_of = seen_labels
            .insert(row.label.as_str(), row.id.as_str())
            .map(str::to_string);
        audits.push(SettingAudit {
            name: format!("{} = {} ({})", row.id, row.value, row.group),
            changes_behavior: setting_consumer(&row.id).is_some(),
            duplicate_of,
        });
    }
    // Engine verdicts: flagged rows in full, keepers summarized by
    // group with their consumer so the panel stays readable.
    let engine = settings_audit(&audits);
    for line in &engine {
        if line.starts_with("DELETE") || line.contains("to delete") || line.contains("preserved") {
            lines.push(line.clone());
        }
    }
    let mut by_group: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &inputs.settings_rows {
        *by_group.entry(row.group.as_str()).or_default() += 1;
        if let Some(consumer) = setting_consumer(&row.id) {
            lines.push(format!(
                "  keep {} = {} — consumed by {consumer}",
                row.id, row.value
            ));
        }
    }
    lines.push(format!(
        "rows audited: {} across {} group(s); a row with no consumer is flagged DELETE above, not kept on faith",
        inputs.settings_rows.len(),
        by_group.len()
    ));
    lines
}

// ---------- UE-435 / UE-453 adversarial review tournament ----------

fn review_votes(inputs: &LiveInputs) -> (Vec<ReviewVote>, Ledger) {
    let ledger = read_ledger(&reviews_path(&inputs.root));
    let votes = ledger
        .rows
        .iter()
        .filter(|r| !s(r, "reviewer").is_empty())
        .map(|r| ReviewVote {
            reviewer: s(r, "reviewer"),
            // Role strings are interned to the engine's closed set;
            // anything else is recorded as correctness review.
            role: match s(r, "role").as_str() {
                "security" => "security",
                "performance" => "performance",
                "architecture" => "architecture",
                _ => "correctness",
            },
            approve: b(r, "approve"),
            blocker: {
                let blocker = s(r, "blocker");
                if blocker.is_empty() {
                    None
                } else {
                    Some(blocker)
                }
            },
        })
        .collect();
    (votes, ledger)
}

/// Roster nodes eligible to review, with the review role their agent
/// role maps to. The author of a diff is never its reviewer; roster
/// coders are excluded here for exactly that reason.
fn eligible_reviewers(inputs: &LiveInputs) -> Vec<(&AgentNode, &'static str)> {
    inputs
        .nodes
        .iter()
        .filter_map(|node| {
            let role = match node.role {
                AgentRole::Reviewer => "correctness",
                AgentRole::Adversary => "security",
                AgentRole::Tester => "performance",
                AgentRole::Researcher | AgentRole::Planner => "architecture",
                AgentRole::Coder | AgentRole::Root => return None,
            };
            Some((node, role))
        })
        .collect()
}

/// Model a roster node would review on: its model hint, else the
/// configured profile of the same name/id, else honestly unknown
/// (shared "unknown" makes clone quorums flag weaker, as they are).
fn reviewer_model(inputs: &LiveInputs, node: &AgentNode) -> String {
    if !node.model_hint.trim().is_empty() {
        return node.model_hint.clone();
    }
    for provider in &inputs.providers {
        if provider.name.eq_ignore_ascii_case(&node.id)
            || provider.name.eq_ignore_ascii_case(&node.name)
        {
            return if provider.model.is_empty() {
                format!("{}/default", provider.provider)
            } else {
                format!("{}/{}", provider.provider, provider.model)
            };
        }
    }
    "unknown".to_string()
}

/// UE-435: tournament verdict over recorded review votes, quorum and
/// confidence floor from the verification settings, eligible
/// reviewers from the live roster.
pub fn tournament_lines(inputs: &LiveInputs) -> Vec<String> {
    let (votes, ledger) = review_votes(inputs);
    let quorum = inputs.review_quorum();
    let mut lines = vec![format!(
        "quorum {quorum} from settings (verification {}, independent review {}); confidence floor {:.0}%",
        inputs.policy.verification_label,
        if inputs.policy.independent_review {
            "required"
        } else {
            "not required"
        },
        inputs.policy.min_confidence * 100.0
    )];
    lines.extend(tournament_verdict(&votes, quorum));
    if !votes.is_empty() {
        let approvals = votes.iter().filter(|v| v.approve).count();
        let fraction = approvals as f64 / votes.len() as f64;
        lines.push(format!(
            "approval fraction {:.0}% vs settings confidence floor {:.0}%: {}",
            fraction * 100.0,
            inputs.policy.min_confidence * 100.0,
            if fraction >= inputs.policy.min_confidence {
                "floor met"
            } else {
                "BELOW FLOOR — held regardless of quorum"
            }
        ));
    }
    let eligible = eligible_reviewers(inputs);
    lines.push(format!(
        "eligible reviewers on roster: {}",
        eligible
            .iter()
            .map(|(n, role)| format!("{} [{role}]", n.id))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    lines.push(ledger_note(
        &reviews_path(&inputs.root),
        &ledger,
        "review execution records votes (reviewer/role/approve/blocker) through append_ledger",
    ));
    lines
}

/// UE-453: tournament reviewer spawning plan from the live roster
/// (role diversity by agent role, model diversity by configured
/// profile), quorum from settings.
pub fn tournament_spawn_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let candidates: Vec<ReviewerCandidate> = eligible_reviewers(inputs)
        .into_iter()
        .map(|(node, role)| ReviewerCandidate {
            agent: node.id.clone(),
            role,
            model: reviewer_model(inputs, node),
        })
        .collect();
    let mut lines = tournament_spawn_lines(&candidates, inputs.review_quorum());
    if candidates.iter().any(|c| c.model == "unknown") {
        lines.push(
            "some reviewers have no configured model profile — model shown unknown, diversity judged on that basis"
                .into(),
        );
    }
    lines
}

// ---------- UE-436 / UE-454 merge queue + landing sequencer ----------

struct BranchCandidate {
    branch: String,
    files: Vec<String>,
    /// Recorded review approvals for this branch (subject = branch).
    approvals: usize,
    blockers: usize,
    verified: bool,
    contains_head: bool,
}

/// Non-current local branches with their real footprints and review
/// state. Verified = approvals meet quorum with no blocker.
fn branch_candidates(inputs: &LiveInputs) -> (Vec<BranchCandidate>, usize, Option<String>) {
    let (votes, _) = review_votes(inputs);
    let ledger = read_ledger(&reviews_path(&inputs.root));
    let quorum = inputs.review_quorum();
    let branches = match scm::branches(&inputs.root) {
        Ok(branches) => branches,
        Err(e) => return (Vec::new(), 0, Some(e)),
    };
    let others: Vec<String> = branches
        .into_iter()
        .filter(|(_, current)| !current)
        .map(|(name, _)| name)
        .collect();
    let skipped = others.len().saturating_sub(MAX_BRANCHES_EXAMINED);
    let mut out = Vec::new();
    for branch in others.into_iter().take(MAX_BRANCHES_EXAMINED) {
        let files = scm::branch_changed_files(&inputs.root, &branch).unwrap_or_default();
        let mut approvals = 0usize;
        let mut blockers = 0usize;
        for row in &ledger.rows {
            if s(row, "subject") == branch {
                if b(row, "approve") {
                    approvals += 1;
                }
                if !s(row, "blocker").is_empty() {
                    blockers += 1;
                }
            }
        }
        let _ = &votes;
        out.push(BranchCandidate {
            verified: approvals >= quorum && blockers == 0,
            contains_head: scm::branch_contains_head(&inputs.root, &branch).unwrap_or(false),
            branch,
            files,
            approvals,
            blockers,
        });
    }
    (out, skipped, None)
}

/// UE-436: verified merge queue over real local branches (footprint
/// from git diff against the merge base, verification from recorded
/// review votes), plus the dirty working tree as an unverified
/// candidate that cannot enter the queue head.
pub fn merge_queue_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let (branches, skipped, error) = branch_candidates(inputs);
    let mut queue: Vec<MergeCandidate> = branches
        .iter()
        .map(|c| MergeCandidate {
            branch: c.branch.clone(),
            // Git does not record which agent authored a branch here.
            agent: "author unknown (not recorded)".into(),
            files: c.files.clone(),
            verified: c.verified,
        })
        .collect();
    if !tree.changed.is_empty() {
        queue.push(MergeCandidate {
            branch: format!(
                "working-tree on {}",
                tree.branch.as_deref().unwrap_or("detached HEAD")
            ),
            agent: "human".into(),
            files: changed_paths(&tree),
            verified: false,
        });
    }
    let mut lines = merge_queue_lines(&queue);
    for c in &branches {
        lines.push(format!(
            "  {}: {} file(s), {} approval(s), {} blocker(s) recorded",
            c.branch,
            c.files.len(),
            c.approvals,
            c.blockers
        ));
    }
    if skipped > 0 {
        lines.push(format!(
            "{skipped} further branch(es) not examined this open (cap {MAX_BRANCHES_EXAMINED})"
        ));
    }
    if let Some(e) = error {
        lines.push(format!("branch inventory unavailable: {e}"));
    }
    lines
}

/// UE-454: landing sequencer over the same live branches; a branch
/// counts as verified on head only when its recorded approvals meet
/// quorum AND it already contains HEAD (git merge-base), so overlap
/// with landed branches forces re-verification.
pub fn landing_sequence_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (branches, skipped, error) = branch_candidates(inputs);
    let landing: Vec<LandingBranch> = branches
        .iter()
        .map(|c| LandingBranch {
            branch: c.branch.clone(),
            files: c.files.clone(),
            verified_on_head: c.verified && c.contains_head,
        })
        .collect();
    let mut lines = landing_sequence_lines(&landing);
    for c in &branches {
        lines.push(format!(
            "  {}: verified {}, contains HEAD {}, {} file(s)",
            c.branch,
            if c.verified { "yes" } else { "no" },
            if c.contains_head { "yes" } else { "no" },
            c.files.len()
        ));
    }
    if skipped > 0 {
        lines.push(format!(
            "{skipped} further branch(es) not examined this open (cap {MAX_BRANCHES_EXAMINED})"
        ));
    }
    if let Some(e) = error {
        lines.push(format!("branch inventory unavailable: {e}"));
    }
    lines
}

// ---------- UE-437 counterfactual blast radius ----------

/// UE-437: counterfactual risk before apply, from the real changed
/// set, lexical callers of changed symbols, covering tests (test
/// symbols in changed files + last test run), and live diagnostics.
pub fn blast_radius_lines_live(inputs: &LiveInputs, index: Option<&[IndexEntry]>) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let changed = changed_paths(&tree);
    let sources = scan_sources(inputs, &tree);
    let graph = lexical_call_graph(&sources);
    // Symbols defined in changed files, and their caller reach.
    let mut changed_symbols: BTreeSet<String> = BTreeSet::new();
    if let Some(entries) = index {
        for entry in entries {
            if changed.contains(&entry.path) {
                changed_symbols.insert(entry.name.clone());
            }
        }
    }
    if changed_symbols.is_empty() {
        for (_, to) in &graph.edges {
            changed_symbols.insert(to.clone());
        }
    }
    let mut callers: BTreeSet<String> = BTreeSet::new();
    for symbol in &changed_symbols {
        for caller in graph.blast_radius(symbol) {
            callers.insert(caller);
        }
    }
    let test_symbols = index
        .map(|entries| {
            entries
                .iter()
                .filter(|e| {
                    changed.contains(&e.path)
                        && (e.name.starts_with("test_") || e.path.contains("test"))
                })
                .count()
        })
        .unwrap_or(0);
    let tests_covering = test_symbols + inputs.tests_passed;
    let mut lines = blast_radius_lines(
        &changed,
        callers.len(),
        tests_covering,
        inputs.diagnostics.len(),
    );
    lines.push(format!(
        "inputs: {} changed file(s), {} changed symbol(s), {} lexical caller(s) reached, {} covering test(s) ({} test symbol(s) in changed files + {} passed last run, {} failed), {} diagnostic(s)",
        changed.len(),
        changed_symbols.len(),
        callers.len(),
        tests_covering,
        test_symbols,
        inputs.tests_passed,
        inputs.tests_failed,
        inputs.diagnostics.len()
    ));
    if index.is_none() {
        lines.push(
            "workspace index not built yet — changed symbols taken from the lexical graph only"
                .into(),
        );
    }
    if let Some(err) = &tree.error {
        lines.push(format!("git status unavailable: {err}"));
    }
    lines
}

// ---------- UE-438 self-healing build loop ----------

/// UE-438: heal-loop plan from recorded heal iterations plus the
/// current live diagnostics as the latest (unrecorded) iteration.
/// Sandbox-only; the iteration cap is the named policy constant
/// unless a ledger record carries its own.
pub fn heal_loop_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_ledger(&heal_path(&inputs.root));
    let mut iters: Vec<HealIteration> = ledger
        .rows
        .iter()
        .filter(|r| !s(r, "diagnosis").is_empty())
        .map(|r| HealIteration {
            diagnosis: s(r, "diagnosis"),
            files_touched: u(r, "files_touched") as usize,
            green: b(r, "green"),
        })
        .collect();
    let max_iters = ledger
        .rows
        .iter()
        .map(|r| u(r, "max_iters") as usize)
        .filter(|n| *n > 0)
        .last()
        .unwrap_or(HEAL_MAX_ITERS);
    let mut lines = Vec::new();
    if !inputs.diagnostics.is_empty() {
        let files: BTreeSet<&str> = inputs.diagnostics.iter().map(|d| d.file.as_str()).collect();
        let first = &inputs.diagnostics[0];
        iters.push(HealIteration {
            diagnosis: format!(
                "{} diagnostic(s) across {} file(s); first: {}:{} {}",
                inputs.diagnostics.len(),
                files.len(),
                first.file,
                first.line,
                first.message
            ),
            files_touched: files.len(),
            green: false,
        });
        lines.push(
            "latest iteration is the live diagnostic state (unrecorded until a heal run appends it)"
                .into(),
        );
    }
    lines.extend(heal_loop_lines(&iters, max_iters));
    lines.push(format!(
        "iteration cap {max_iters} ({}); sandbox-only, scope doubling escalates, budget ask at {:.0}% of budget (settings trajectory)",
        if max_iters == HEAL_MAX_ITERS {
            "named policy constant HEAL_MAX_ITERS"
        } else {
            "from heal ledger"
        },
        inputs.policy.budget_ask_fraction * 100.0
    ));
    lines.push(ledger_note(
        &heal_path(&inputs.root),
        &ledger,
        "heal execution records iterations (diagnosis/files_touched/green) through append_ledger",
    ));
    lines
}

// ---------- UE-439 dead-code triage ----------

fn word_counts(text: &str, counts: &mut BTreeMap<String, usize>) {
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
        } else {
            if word.len() >= 3 {
                *counts.entry(std::mem::take(&mut word)).or_default() += 1;
            } else {
                word.clear();
            }
        }
    }
    if word.len() >= 3 {
        *counts.entry(word).or_default() += 1;
    }
}

/// UE-439: dead-code triage over the AI/agent/MCP source files in
/// this workspace: public functions whose name occurs nowhere else
/// in the source tree, classified wire (named in the incomplete
/// inventory) / keep (test-only reference) / delete (no caller, no
/// surface, no test) by the engine.
pub fn dead_code_triage_lines(inputs: &LiveInputs) -> Vec<String> {
    // Collect Rust sources under src/ (capped), tokenize once.
    let mut files: Vec<(String, String)> = Vec::new();
    let mut stack = vec![inputs.root.join("src")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs")
                && files.len() < 400
                && let Ok(text) = std::fs::read_to_string(&path)
                && text.len() <= 1_000_000
            {
                let rel = path
                    .strip_prefix(&inputs.root)
                    .unwrap_or(&path)
                    .display()
                    .to_string();
                files.push((rel, text));
            }
        }
    }
    if files.is_empty() {
        return vec![format!(
            "no Rust sources under {}/src — dead-code triage scans the AI paths of this workspace",
            inputs.root.display()
        )];
    }
    let mut all_words: BTreeMap<String, usize> = BTreeMap::new();
    let mut test_words: BTreeMap<String, usize> = BTreeMap::new();
    for (_, text) in &files {
        word_counts(text, &mut all_words);
        if let Some(idx) = text.find("#[cfg(test)]") {
            word_counts(&text[idx..], &mut test_words);
        }
    }
    // Planned surfaces: names the incomplete inventory still wants.
    let mut planned_words: BTreeMap<String, usize> = BTreeMap::new();
    if let Ok(doc) = std::fs::read_to_string(inputs.root.join("docs/features-incomplete.md")) {
        word_counts(&doc, &mut planned_words);
    }
    let is_ai_path = |rel: &str| {
        let base = rel.rsplit('/').next().unwrap_or(rel);
        base.starts_with("ai_")
            || base.starts_with("agent_")
            || base == "mcp_hub.rs"
            || base == "a2a.rs"
            || rel.contains("/mcp/")
    };
    // (symbol, tests_only, planned) for pub fns with no non-test,
    // non-definition reference: total occurrences == definition (1)
    // plus test occurrences.
    let mut items: Vec<(String, bool, bool)> = Vec::new();
    let mut scanned = 0usize;
    for (rel, text) in &files {
        if !is_ai_path(rel) {
            continue;
        }
        for line in text.lines() {
            let trimmed = line.trim_start();
            let Some(rest) = trimmed
                .strip_prefix("pub fn ")
                .or_else(|| trimmed.strip_prefix("pub async fn "))
            else {
                continue;
            };
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if name.len() < 3 {
                continue;
            }
            scanned += 1;
            let total = all_words.get(&name).copied().unwrap_or(0);
            let tests = test_words.get(&name).copied().unwrap_or(0);
            if total <= 1 + tests {
                items.push((
                    format!("{rel}::{name}"),
                    tests > 0,
                    planned_words.contains_key(&name),
                ));
            }
        }
    }
    let refs: Vec<(&str, bool, bool)> = items
        .iter()
        .take(40)
        .map(|(n, t, p)| (n.as_str(), *t, *p))
        .collect();
    let mut lines = vec![format!(
        "scanned {scanned} pub fn(s) in AI/agent/MCP paths across {} source file(s); {} with no caller outside tests",
        files.len(),
        items.len()
    )];
    lines.extend(dead_code_triage(&refs));
    if items.len() > 40 {
        lines.push(format!(
            "{} further candidate(s) not listed this open",
            items.len() - 40
        ));
    }
    lines
}

// ---------- UE-440 settings migration compiler ----------

/// Flatten a settings JSON object into dotted keys with scalar
/// values rendered; nested objects recurse, arrays count as leaves.
fn flatten_settings(value: &Value, prefix: &str, out: &mut BTreeMap<String, String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let dotted = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_settings(child, &dotted, out);
            }
        }
        Value::Array(items) => {
            out.insert(prefix.to_string(), format!("[{} item(s)]", items.len()));
        }
        Value::String(text) => {
            // Never render a value that looks like a secret.
            let lower = prefix.to_ascii_lowercase();
            let shown = if lower.contains("key")
                || lower.contains("token")
                || lower.contains("secret")
                || lower.contains("password")
            {
                "[redacted]".to_string()
            } else {
                text.clone()
            };
            out.insert(prefix.to_string(), shown);
        }
        other => {
            out.insert(prefix.to_string(), other.to_string());
        }
    }
}

/// UE-440: settings migration over the real settings files: legacy
/// and unknown keys extracted from disk, mapped losslessly by the
/// engine, unmapped named. Corrupt files are named, never rewritten.
pub fn settings_migration_lines_live(inputs: &LiveInputs) -> Vec<String> {
    // Top-level keys the current Preferences schema owns; anything
    // else at top level is legacy/unknown and must be named.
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
    const LEGACY_KEYS: &[&str] = &[
        "autonomy_level",
        "verify_mode",
        "token_budget",
        "mcp_enabled",
        "a2a_peers",
        "trajectory_guard",
    ];
    let mut legacy: BTreeMap<String, String> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut known_count = 0usize;
    for path in &inputs.settings_files {
        let Ok(text) = std::fs::read_to_string(path) else {
            lines.push(format!("settings file {} absent", path.display()));
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            lines.push(format!(
                "settings file {} is not valid JSON — left untouched, migration not judged against it",
                path.display()
            ));
            continue;
        };
        let mut flat = BTreeMap::new();
        flatten_settings(&value, "", &mut flat);
        let mut file_legacy = 0usize;
        for (key, val) in &flat {
            let top = key.split('.').next().unwrap_or(key);
            let leaf = key.rsplit('.').next().unwrap_or(key);
            if LEGACY_KEYS.contains(&leaf) {
                legacy.insert(leaf.to_string(), val.clone());
                file_legacy += 1;
            } else if !KNOWN_TOP.contains(&top) {
                legacy.insert(key.clone(), val.clone());
                file_legacy += 1;
            } else {
                known_count += 1;
            }
        }
        lines.push(format!(
            "settings file {}: {} key(s), {} legacy/unknown",
            path.display(),
            flat.len(),
            file_legacy
        ));
    }
    lines.extend(settings_migration(&legacy));
    lines.push(format!(
        "{known_count} current-schema key(s) already in place; presets sit in front, knobs under custom"
    ));
    lines
}

// ---------- UE-455 agent-memory consolidation ----------

/// UE-455: consolidation over the live agent-memory store plus the
/// recorded-decisions ledger: topic = first tag or memory kind,
/// ruling = entry text, session = author. Contradictions surface
/// for a human ruling; nothing is overwritten.
pub fn memory_consolidation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_ledger(&memory_decisions_path(&inputs.root));
    let mut decisions: Vec<MemoryDecision> = inputs
        .memory
        .iter()
        .map(|entry| MemoryDecision {
            topic: entry
                .tags
                .first()
                .cloned()
                .unwrap_or_else(|| entry.kind.slug().to_string()),
            ruling: entry.text.clone(),
            session: if entry.author.trim().is_empty() {
                "unknown author".to_string()
            } else {
                entry.author.clone()
            },
        })
        .collect();
    for row in &ledger.rows {
        let topic = s(row, "topic");
        if topic.is_empty() {
            continue;
        }
        decisions.push(MemoryDecision {
            topic,
            ruling: s(row, "ruling"),
            session: s(row, "session"),
        });
    }
    let total = decisions.len();
    // Latest 60 keep the panel readable; the count names the rest.
    let shown: Vec<MemoryDecision> = decisions.into_iter().rev().take(60).rev().collect();
    let mut lines = memory_consolidation_lines(&shown);
    if total > shown.len() {
        lines.push(format!(
            "showing latest {} of {total} decision(s) (memory store + ledger)",
            shown.len()
        ));
    }
    if total == 0 {
        lines.push(
            "agent memory is empty — remember a decision and consolidation governs it here".into(),
        );
    }
    lines.push(ledger_note(
        &memory_decisions_path(&inputs.root),
        &ledger,
        "sessions record decisions (topic/ruling/session) through append_ledger",
    ));
    lines
}

// ---------- UE-456 semantic-diff risk reviewer ----------

/// UE-456: semantic-diff risk over the real git diff's added lines
/// (untracked files count as fully added, named as such).
pub fn semantic_diff_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let mut hunks: Vec<(String, String)> = live_diff(&inputs.root)
        .into_iter()
        .filter(|d| d.added)
        .map(|d| (d.file, d.text))
        .collect();
    let mut untracked_files = 0usize;
    for (path, _, _, untracked) in &tree.changed {
        if *untracked && hunks.len() < 400 {
            if let Some(text) = read_capped(&inputs.root, path, 100_000) {
                untracked_files += 1;
                for line in text.lines().take(200) {
                    hunks.push((path.clone(), line.to_string()));
                }
            }
        }
    }
    let total = hunks.len();
    hunks.truncate(400);
    let mut lines = semantic_diff_lines(&hunks);
    // Engine lists every hunk; keep the highest-risk head readable.
    if lines.len() > 42 {
        let dropped = lines.len() - 41;
        lines.truncate(41);
        lines.push(format!(
            "{dropped} lower-risk hunk line(s) not listed this open"
        ));
    }
    if untracked_files > 0 {
        lines.push(format!(
            "includes {untracked_files} untracked file(s) counted as fully added"
        ));
    }
    if total == 0 {
        lines.push("working tree clean — no diff to review".into());
    }
    lines
}

// ---------- UE-457 specification mining ----------

/// UE-457: spec mining over real signatures — workspace-index
/// entries in changed files first, else fn lines from the active
/// buffer and changed files.
pub fn spec_mining_lines_live(inputs: &LiveInputs, index: Option<&[IndexEntry]>) -> Vec<String> {
    let tree = working_tree(&inputs.root);
    let changed = changed_paths(&tree);
    let mut signatures: Vec<String> = Vec::new();
    let mut source = "active buffer + changed files";
    if let Some(entries) = index {
        for entry in entries {
            if changed.contains(&entry.path) && !entry.signature.is_empty() {
                signatures.push(entry.signature.clone());
            }
        }
        if !signatures.is_empty() {
            source = "workspace index (changed files)";
        }
    }
    if signatures.is_empty() {
        for (_, text) in scan_sources(inputs, &tree) {
            for line in text.lines() {
                let trimmed = line.trim_start();
                if trimmed.starts_with("fn ")
                    || trimmed.contains("pub fn ")
                    || trimmed.starts_with("pub async fn ")
                {
                    signatures.push(trimmed.trim().to_string());
                }
            }
        }
    }
    signatures.truncate(40);
    let mut lines = vec![format!("signatures from {source}")];
    lines.extend(spec_mining_lines(&signatures));
    if signatures.is_empty() {
        lines.push(
            "no signatures in the changed set — change a file with functions and properties mine from it"
                .into(),
        );
    }
    lines
}

// ---------- UE-458 performance prophecy ----------

/// UE-458: performance prophecy over the real diff hunks (added +
/// context lines with new-file line numbers), so nesting depth has
/// actual context; benchmark command from the live toolchain.
pub fn performance_prophecy_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let diff = live_diff(&inputs.root);
    let changed: Vec<(String, usize, String)> = diff
        .into_iter()
        .take(2_000)
        .map(|d| (d.file, d.line, d.text))
        .collect();
    let mut lines = performance_prophecy_lines(&changed);
    if changed.is_empty() {
        lines.push("working tree clean — prophecy runs over the next diff".into());
    }
    let recipe = super::ai_frontier::infer_toolchain(&inputs.root_files);
    if !recipe.test.is_empty() {
        lines.push(format!(
            "verify with benchmarks before merge; toolchain test command: {}",
            recipe.test
        ));
    }
    lines
}

// ---------- UE-459 warning-budget governor ----------

/// UE-459: warning budget over real warnings — parsed from recent
/// task/build output plus the warnings ledger — against a persisted
/// ratchet that is established on first open and only ever lowered.
/// Corrupt ratchet state is named and left untouched.
pub fn warning_budget_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_ledger(&warnings_path(&inputs.root));
    let mut warnings: Vec<(String, String)> = Vec::new();
    for warning in parse_build_warnings(&inputs.task_output.join("\n")) {
        let path = if warning.file.is_empty() {
            "build output".to_string()
        } else if warning.line > 0 {
            format!("{}:{}", warning.file, warning.line)
        } else {
            warning.file
        };
        warnings.push((path, warning.message));
    }
    for row in &ledger.rows {
        let path = s(row, "path");
        let message = s(row, "message");
        if !message.is_empty() {
            warnings.push((
                if path.is_empty() {
                    "ledger".to_string()
                } else {
                    path
                },
                message,
            ));
        }
    }
    // Dedupe identical (path, message) pairs from overlapping feeds.
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    warnings.retain(|w| seen.insert(w.clone()));

    let budget_path = warning_budget_path(&inputs.root);
    let mut notes: Vec<String> = Vec::new();
    let budget = match std::fs::read_to_string(&budget_path) {
        Ok(text) => match serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("budget").and_then(Value::as_u64))
        {
            Some(stored) => {
                let stored = stored as usize;
                if warnings.len() < stored {
                    // Ratchet down: persist the tighter budget.
                    let record = serde_json::json!({
                        "budget": warnings.len(),
                        "ratcheted_from": stored,
                        "unix": now_unix(),
                    });
                    match write_budget(&budget_path, &record) {
                        Ok(()) => notes.push(format!(
                            "budget ratcheted down {stored} -> {} and persisted to {}",
                            warnings.len(),
                            budget_path.display()
                        )),
                        Err(e) => notes.push(format!("budget ratchet not persisted: {e}")),
                    }
                    warnings.len()
                } else {
                    stored
                }
            }
            None => {
                notes.push(format!(
                    "warning budget file {} is corrupt — left untouched, budget judged against current count",
                    budget_path.display()
                ));
                warnings.len()
            }
        },
        Err(_) => {
            let record = serde_json::json!({
                "budget": warnings.len(),
                "established_unix": now_unix(),
            });
            match write_budget(&budget_path, &record) {
                Ok(()) => notes.push(format!(
                    "warning budget established at {} in {} (first open; only ratchets down from here)",
                    warnings.len(),
                    budget_path.display()
                )),
                Err(e) => notes.push(format!("warning budget not persisted: {e}")),
            }
            warnings.len()
        }
    };
    let mut lines = warning_budget_lines(&warnings, budget);
    if warnings.is_empty() {
        lines.push(
            "no warnings in recent task output or the warnings ledger — run a build and its warnings feed this governor"
                .into(),
        );
    }
    lines.extend(notes);
    lines.push(ledger_note(
        &warnings_path(&inputs.root),
        &ledger,
        "build runs record warnings (path/message) through append_ledger",
    ));
    lines
}

fn write_budget(path: &Path, record: &Value) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        writeln!(f, "{record}")?;
        f.sync_data()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-live-orchestration-{tag}-{}",
            std::process::id()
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
    fn lease_conflict_and_stale_plan_from_buffers() {
        let root = temp_root("leases");
        let mut live = inputs(root.clone());
        live.buffers.push(LiveBuffer {
            path: "src/lib.rs".into(),
            dirty: true,
            version: 7,
            lines: 100,
            sel_start: 10,
            sel_end: 20,
            active: true,
            text: String::new(),
        });
        append_ledger(
            &leases_path(&root),
            &serde_json::json!({"owner":"coder","file":"src/lib.rs","start":15,"end":25,"write":true,"expires_at":u64::MAX/2,"base_rev":3}),
        )
        .unwrap();
        let lines = co_edit_lease_lines(&live);
        assert!(lines.iter().any(|l| l.contains("conflict")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("STALE PLAN")), "{lines:?}");
        // Acquisition: the human selection denies a coder write lease.
        live.contracts.push(
            AgentContract::new("c1", "coder", "t").with_scope_paths(vec!["src/lib.rs".into()]),
        );
        let verdicts = lease_acquisition_lines(&live);
        assert!(
            verdicts.iter().any(|l| l.contains("DENIED")),
            "{verdicts:?}"
        );
    }

    #[test]
    fn pareto_uses_measured_outcomes_only() {
        let root = temp_root("pareto");
        let mut live = inputs(root.clone());
        live.providers = vec![
            LiveProvider {
                name: "primary".into(),
                provider: "local".into(),
                model: "qwen".into(),
                read_only: false,
                private: true,
            },
            LiveProvider {
                name: "reviewer".into(),
                provider: "custom".into(),
                model: "big".into(),
                read_only: true,
                private: false,
            },
        ];
        let before = provider_pareto_lines(&live);
        assert!(
            before.iter().any(|l| l.contains("frontier is empty")),
            "{before:?}"
        );
        for accepted in [true, true, false] {
            append_ledger(
                &provider_outcomes_path(&root),
                &serde_json::json!({"provider":"primary","accepted":accepted,"latency_ms":300,"cost_cents":0.0}),
            )
            .unwrap();
        }
        let after = provider_pareto_lines(&live);
        assert!(after.iter().any(|l| l.contains("FRONTIER")), "{after:?}");
        assert!(
            after.iter().any(|l| l.contains("unmeasured: reviewer")),
            "{after:?}"
        );
    }

    #[test]
    fn tournament_votes_and_spawn_from_roster() {
        let root = temp_root("tournament");
        let mut live = inputs(root.clone());
        live.nodes = vec![
            AgentNode::new("reviewer", "Reviewer", AgentRole::Reviewer),
            AgentNode::new("adversary", "Adversary", AgentRole::Adversary),
            AgentNode::new("coder", "Coder", AgentRole::Coder),
        ];
        append_ledger(
            &reviews_path(&root),
            &serde_json::json!({"reviewer":"reviewer","role":"correctness","approve":true,"subject":"feature"}),
        )
        .unwrap();
        append_ledger(
            &reviews_path(&root),
            &serde_json::json!({"reviewer":"adversary","role":"security","approve":false,"blocker":"auth bypass","subject":"feature"}),
        )
        .unwrap();
        let lines = tournament_lines(&live);
        assert!(lines.iter().any(|l| l.contains("BLOCKER")), "{lines:?}");
        let spawn = tournament_spawn_lines_live(&live);
        assert!(
            spawn.iter().any(|l| l.contains("spawn reviewer")),
            "{spawn:?}"
        );
        assert!(
            !spawn.iter().any(|l| l.contains("spawn coder")),
            "{spawn:?}"
        );
    }

    #[test]
    fn settings_migration_names_legacy_and_unknown() {
        let root = temp_root("settings");
        std::fs::create_dir_all(root.join(".termed")).unwrap();
        let settings = root.join(".termed/settings.json");
        std::fs::write(
            &settings,
            r#"{"version":5,"token_budget":1234,"mystery_knob":true,"agent":{"api_key_env":"X"}}"#,
        )
        .unwrap();
        let mut live = inputs(root);
        live.settings_files = vec![settings];
        let lines = settings_migration_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("token_budget=1234")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("mystery_knob")),
            "{lines:?}"
        );
    }

    #[test]
    fn warning_budget_establishes_then_ratchets() {
        let root = temp_root("warnings");
        let mut live = inputs(root.clone());
        live.task_output = vec![
            "warning: function `dead` is never used".into(),
            "  --> src/core/ai_x.rs:10:5".into(),
            "warning: unused variable `y`".into(),
            "  --> src/core/ai_x.rs:20:9".into(),
        ];
        let first = warning_budget_lines_live(&live);
        assert!(
            first.iter().any(|l| l.contains("established at 2")),
            "{first:?}"
        );
        live.task_output = vec![
            "warning: function `dead` is never used".into(),
            "  --> src/core/ai_x.rs:10:5".into(),
        ];
        let second = warning_budget_lines_live(&live);
        assert!(
            second.iter().any(|l| l.contains("ratcheted down 2 -> 1")),
            "{second:?}"
        );
    }

    #[test]
    fn diff_parser_tracks_new_line_numbers() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -10,3 +10,4 @@\n context\n-old\n+new line\n more\n";
        let parsed = parse_diff(diff);
        assert_eq!(parsed.len(), 3);
        assert!(parsed[1].added);
        assert_eq!(parsed[1].line, 11);
        assert_eq!(parsed[1].file, "src/a.rs");
    }

    #[test]
    fn memory_consolidation_surfaces_conflicts() {
        let root = temp_root("memory");
        let mut live = inputs(root);
        live.memory = vec![
            MemoryEntry::new(
                super::super::agent_memory::MemoryKind::Decision,
                "use sqlite",
                "coder",
                1,
            )
            .with_tags(vec!["storage".into()]),
            MemoryEntry::new(
                super::super::agent_memory::MemoryKind::Decision,
                "use postgres",
                "reviewer",
                2,
            )
            .with_tags(vec!["storage".into()]),
        ];
        let lines = memory_consolidation_lines_live(&live);
        assert!(lines.iter().any(|l| l.contains("CONFLICT")), "{lines:?}");
    }
}
