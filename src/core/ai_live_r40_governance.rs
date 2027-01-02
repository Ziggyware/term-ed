//! UE round 40 packet: live-input adapters for the governance
//! spines UE-608 (RP-07 contract budget/scope/subdelegation burn)
//! and UE-609 (RP-08 stale-plan rebase on human edits, diff-scoped
//! approval). Their panels were the last sentinel panels still fed
//! `&[]` zero-state (`ai_contract_burn_list`, `ai_stale_plan_list`);
//! this module feeds the existing engines in `ai_sentinel` from
//! real state, reusing round 35's [`LiveInputs`] gathered once by
//! the handler:
//!
//! - UE-608: delegation contracts from the agent roster
//!   (`AgentContract` budget/scope/state/verification criteria),
//!   roster parent chains for subdelegation depth against the
//!   live `a2a_max_depth` / `a2a_subdelegation` settings rows,
//!   edit transactions by the contract's agent (files actually
//!   touched, in/out of scope, rollback proof, verification
//!   evidence), the agent trace log (per-agent spend/tokens/
//!   delegation events), the git working tree (changed files
//!   inside vs outside every executing contract's scope), and
//!   `.termed/governance-contract-burn.jsonl` for contracts no
//!   longer on the roster plus explicit rollback/evidence proof
//!   rows execution paths record through [`record_contract_burn`].
//! - UE-609: live plans = approved/executing/verifying contracts
//!   plus open (proposed/approved) edit transactions, judged
//!   against `.termed/governance-plan-bases.jsonl` base rows
//!   (base HEAD + files already dirty at plan time, recorded by
//!   [`record_plan_base`] at approval; `kind="replan"` rows from
//!   [`record_plan_replan`]), the current git HEAD + working
//!   tree, dirty open buffers (the human's in-flight edits), and
//!   cross-agent transaction file overlap for ownership
//!   conflicts.
//!
//! Honesty rules match ai_live_r39_*: an absent ledger is an
//! honest empty state naming the path and what populates it;
//! malformed lines are counted, never dropped silently;
//! quantities nobody measured (a plan base nobody recorded, trace
//! spend shared by several contracts of one agent) are named
//! unknown and fed fail-closed or not fed at all. Opening a
//! panel writes nothing: no base, proof, or snapshot is
//! manufactured by looking. The `record_*` writers are for
//! execution paths and dedupe by fingerprint so a retried
//! execution cannot double-record. Nothing here approves,
//! applies, rolls back, or replans anything; panels decide,
//! Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::ContractState;
use super::agent_trace::TraceEventKind;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_sentinel::{ContractBurn, StalePlan};
use super::edit_transactions::TxState;
use super::scm;

/// Subdelegation depth limit when no `a2a_max_depth` settings row
/// is live: the `DelegationContract::new` / A2A config default
/// (`max_subdelegation_depth: 2`, `max_depth: 2`). A named code
/// default, stated in the panel, not a measurement.
const DEFAULT_MAX_DEPTH: u64 = 2;

// ---------- persisted ledgers (.termed/) ----------

pub fn contract_burn_path(root: &Path) -> PathBuf {
    harness::store_path(root, "governance-contract-burn.jsonl")
}
pub fn plan_bases_path(root: &Path) -> PathBuf {
    harness::store_path(root, "governance-plan-bases.jsonl")
}
pub fn governance_snapshot_path(root: &Path) -> PathBuf {
    harness::store_path(root, "governance-audit-snapshot.json")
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

/// Record one contract-burn fact (UE-608 audits these). Two row
/// shapes: a full burn row for a contract leaving the roster
/// (`contract`, `budget_cents`, `spent_cents`,
/// `scope_files_touched`, `scope_files_allowed`,
/// `subdelegation_depth`, `subdelegation_limit`,
/// `rollback_ready`, `evidence_before_accept`), or a proof row
/// supplementing a live contract (`contract` plus
/// `rollback_proven: true` and/or `evidence_recorded: true`).
pub fn record_contract_burn(root: &Path, record: &Value) -> Result<bool, String> {
    append_deduped(&contract_burn_path(root), record)
}

/// Record a plan's base at approval time (UE-609 audits these):
/// `plan` (contract id or `tx:<id>`), `base_head` (git HEAD the
/// plan was made against), `dirty_files` (files already dirty at
/// plan time, so later human edits are not double-counted), and
/// optionally `approval_diff_hash` when approval was scoped to
/// one exact diff. Execution/approval paths call this; opening
/// the panel never establishes a base.
pub fn record_plan_base(root: &Path, record: &Value) -> Result<bool, String> {
    append_deduped(&plan_bases_path(root), record)
}

/// Record that a plan was replanned against current state
/// (UE-609 clears STALE BASE / HUMAN EDITS IGNORED only on this
/// evidence, never on the panel being opened): `plan`, plus the
/// new `base_head` / `dirty_files` the replan was made against.
pub fn record_plan_replan(root: &Path, record: &Value) -> Result<bool, String> {
    let mut record = record.clone();
    if let Some(obj) = record.as_object_mut() {
        obj.insert("kind".into(), "replan".into());
    }
    append_deduped(&plan_bases_path(root), &record)
}

/// Persist a point-in-time governance audit snapshot (counts +
/// verdict fingerprints for both panels) via the harness atomic
/// rotated write. A pre-existing snapshot that no longer parses
/// as JSON is quarantined as evidence, never overwritten.
/// Execution paths call this; opening a panel writes nothing.
/// Returns Ok(true) when the snapshot changed on disk.
pub fn snapshot_governance_audit(inputs: &LiveInputs) -> Result<bool, String> {
    let path = governance_snapshot_path(&inputs.root);
    if let Ok(existing) = std::fs::read_to_string(&path) {
        if serde_json::from_str::<Value>(&existing).is_err() {
            harness::quarantine(&path)?;
        }
    }
    let burn = contract_burn_lines_live(inputs);
    let stale = stale_plan_lines_live(inputs);
    let snapshot = serde_json::json!({
        "recorded_unix": harness::now_unix(),
        "contracts": inputs.contracts.len(),
        "roster_agents": inputs.nodes.len(),
        "transactions": inputs.transactions.len(),
        "trace_events": inputs.trace.len(),
        "contract_burn_fingerprint": harness::fnv1a_hex(&burn.join("\n")),
        "stale_plan_fingerprint": harness::fnv1a_hex(&stale.join("\n")),
    });
    harness::atomic_write_rotated(&path, &snapshot.to_string(), 3)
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
fn str_list(row: &Value, key: &str) -> Vec<String> {
    row.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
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

fn setting<'a>(inputs: &'a LiveInputs, id: &str) -> Option<&'a str> {
    inputs
        .settings_rows
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.value.as_str())
}

// ---------- git working tree (shared) ----------

struct WorkingTree {
    branch: Option<String>,
    changed: BTreeSet<String>,
    conflicted: BTreeSet<String>,
    head: Option<String>,
    error: Option<String>,
}

fn git_head(root: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let head = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!head.is_empty()).then_some(head)
}

fn working_tree(root: &Path) -> WorkingTree {
    match scm::status(root) {
        Ok(status) => WorkingTree {
            branch: status.branch,
            changed: status.entries.iter().map(|e| e.path.clone()).collect(),
            conflicted: status
                .entries
                .iter()
                .filter(|e| e.conflicted())
                .map(|e| e.path.clone())
                .collect(),
            head: git_head(root),
            error: None,
        },
        Err(e) => WorkingTree {
            branch: None,
            changed: BTreeSet::new(),
            conflicted: BTreeSet::new(),
            head: git_head(root),
            error: Some(e),
        },
    }
}

fn tree_note(tree: &WorkingTree) -> String {
    match &tree.error {
        Some(e) => format!("working tree unreadable ({e}) — git-side counts unknown, not zero"),
        None => format!(
            "working tree: branch {}, HEAD {}, {} changed file(s), {} conflicted",
            tree.branch.as_deref().unwrap_or("detached HEAD"),
            tree.head
                .as_deref()
                .map(|h| h.chars().take(12).collect::<String>())
                .unwrap_or_else(|| "unknown (no git HEAD)".into()),
            tree.changed.len(),
            tree.conflicted.len()
        ),
    }
}

/// Depth of `agent_id` in the roster parent chain (root = 0).
/// `None` when the agent is not on the roster or the chain
/// cycles / leaves the roster — unknown, never guessed.
fn roster_depth(inputs: &LiveInputs, agent_id: &str) -> Option<u64> {
    let mut depth = 0u64;
    let mut current = agent_id.to_string();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    loop {
        if !seen.insert(current.clone()) {
            return None;
        }
        let node = inputs.nodes.iter().find(|n| n.id == current)?;
        match &node.parent {
            None => return Some(depth),
            Some(parent) => {
                depth += 1;
                current = parent.clone();
            }
        }
    }
}

// ---------- UE-608 contract budget/scope/subdelegation burn ----------

/// UE-608: every delegation contract term-ed actually holds —
/// roster contracts judged on their own budget/scope/state, the
/// files their agent's transactions really touched, roster
/// depth vs the live subdelegation settings, trace spend, and
/// rollback/evidence proof — plus burn-ledger rows for contracts
/// that have left the roster. A cap of 0 is uncapped (roster
/// semantics); an unrecorded proof is unproven, never assumed.
pub fn contract_burn_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = contract_burn_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let tree = working_tree(&inputs.root);

    // Subdelegation limit from live settings rows; the settings
    // model renders allow as on/off and max depth as a number.
    let subdelegation_off = setting(inputs, "a2a_subdelegation") == Some("off");
    let (depth_limit, limit_source) = if subdelegation_off {
        (0, "a2a_subdelegation off in settings".to_string())
    } else {
        match setting(inputs, "a2a_max_depth").and_then(|v| v.trim().parse::<u64>().ok()) {
            Some(limit) => (limit, "a2a_max_depth setting".to_string()),
            None => (
                DEFAULT_MAX_DEPTH,
                "DelegationContract/config default; no a2a_max_depth row live".to_string(),
            ),
        }
    };

    // Trace spend per agent (the trace log is per agent, not per
    // contract — attribution below says so where it matters).
    let mut trace_cost: BTreeMap<&str, u64> = BTreeMap::new();
    let mut trace_tokens: BTreeMap<&str, u64> = BTreeMap::new();
    let mut delegations = 0usize;
    for event in &inputs.trace {
        *trace_cost.entry(event.agent_id.as_str()).or_insert(0) += event.cost_cents;
        *trace_tokens.entry(event.agent_id.as_str()).or_insert(0) += event.tokens;
        if event.kind == TraceEventKind::Delegation {
            delegations += 1;
        }
    }
    let contracts_per_agent: BTreeMap<&str, usize> =
        inputs
            .contracts
            .iter()
            .fold(BTreeMap::new(), |mut acc: BTreeMap<&str, usize>, c| {
                *acc.entry(c.agent_id.as_str()).or_insert(0) += 1;
                acc
            });

    // Ledger proof rows supplement live contracts; full burn rows
    // for contracts off the roster become records of their own.
    let mut proof_rollback: BTreeSet<String> = BTreeSet::new();
    let mut proof_evidence: BTreeSet<String> = BTreeSet::new();
    let mut ledger_only: Vec<&Value> = Vec::new();
    let mut anonymous = 0usize;
    for row in &read.values {
        let contract = s(row, "contract");
        if contract.trim().is_empty() {
            anonymous += 1;
            continue;
        }
        if b(row, "rollback_proven") || b(row, "rollback_ready") {
            proof_rollback.insert(contract.clone());
        }
        if b(row, "evidence_recorded") || b(row, "evidence_before_accept") {
            proof_evidence.insert(contract.clone());
        }
        if !inputs.contracts.iter().any(|c| c.id == contract) && row.get("budget_cents").is_some() {
            ledger_only.push(row);
        }
    }

    let mut lines = vec![harness::panel_header(
        "Delegation contract budget burn (UE-608)",
        &[
            ("contracts", inputs.contracts.len()),
            ("ledger-only", ledger_only.len()),
            ("roster agents", inputs.nodes.len()),
            ("transactions", inputs.transactions.len()),
            ("trace events", inputs.trace.len()),
            ("delegation events", delegations),
        ],
    )];
    if inputs.contracts.is_empty() && ledger_only.is_empty() {
        lines.extend(harness::empty_state(
            "delegation contracts",
            &path,
            "contracts proposed/approved on the agent roster, and burn rows recorded via record_contract_burn as contracts finish",
        ));
        if anonymous > 0 {
            lines.push(format!(
                "{anonymous} ledger row(s) name no contract — counted, not attributed"
            ));
        }
        lines.push(tree_note(&tree));
        lines.push(ledger_note(
            &path,
            &read,
            "finished contracts and rollback/evidence proof append via record_contract_burn",
        ));
        return lines;
    }

    let mut records: Vec<ContractBurn> = Vec::new();
    let mut detail: Vec<String> = Vec::new();
    for contract in &inputs.contracts {
        let agent_txs: Vec<_> = inputs
            .transactions
            .iter()
            .filter(|tx| tx.agent == contract.agent_id)
            .collect();
        // Files the agent actually touched, split by the
        // contract's own scope check (segment-prefix, `*`/`./`
        // unbounded). The engine compares touched vs allowed, so
        // allowed = touched files inside scope: touched exceeds
        // allowed exactly when an out-of-scope file was touched,
        // whatever shape the scope paths take.
        let touched: BTreeSet<&str> = agent_txs
            .iter()
            .flat_map(|tx| tx.files.iter().map(String::as_str))
            .collect();
        let in_scope = touched.iter().filter(|f| contract.scope_allows(f)).count();
        let out_of_scope: Vec<&str> = touched
            .iter()
            .filter(|f| !contract.scope_allows(f))
            .copied()
            .collect();
        // Spend: the contract's own burn first. Trace spend is
        // per agent; it substitutes only when the contract
        // recorded none and the agent holds exactly one contract
        // (otherwise attribution would double-count).
        let agent_trace_cost = trace_cost
            .get(contract.agent_id.as_str())
            .copied()
            .unwrap_or(0);
        let sole_contract = contracts_per_agent
            .get(contract.agent_id.as_str())
            .copied()
            .unwrap_or(0)
            == 1;
        let (spent_cents, spend_source) = if contract.budget.used_cost_cents > 0 {
            (contract.budget.used_cost_cents, "contract burn")
        } else if sole_contract && agent_trace_cost > 0 {
            (agent_trace_cost, "trace log (sole contract of agent)")
        } else {
            (0, "none recorded")
        };
        let depth = roster_depth(inputs, &contract.agent_id);
        let rollback_ready = proof_rollback.contains(&contract.id)
            || agent_txs
                .iter()
                .any(|tx| matches!(tx.state, TxState::Applied | TxState::RolledBack));
        let tx_evidence = agent_txs.iter().any(|tx| !tx.verification.is_empty());
        let evidence_before_accept = proof_evidence.contains(&contract.id)
            || (!contract.verification_criteria.is_empty()
                && (contract.state != ContractState::Fulfilled || tx_evidence));
        records.push(ContractBurn {
            contract: contract.id.clone(),
            budget_cents: contract.budget.max_cost_cents,
            spent_cents,
            scope_files_touched: touched.len() as u64,
            scope_files_allowed: in_scope as u64,
            subdelegation_depth: depth.unwrap_or(0),
            subdelegation_limit: depth_limit,
            rollback_ready,
            evidence_before_accept,
        });
        detail.push(format!(
            "  {} [{}] agent {}: budget {}c spent {}c ({spend_source}), tokens {}/{}, scope {} path(s), touched {} file(s) ({} in scope), depth {}, limit {depth_limit} ({limit_source})",
            contract.id,
            contract.state.title(),
            contract.agent_id,
            contract.budget.max_cost_cents,
            spent_cents,
            contract.budget.used_tokens,
            contract.budget.max_tokens,
            contract.scope_paths.len(),
            touched.len(),
            in_scope,
            depth
                .map(|d| d.to_string())
                .unwrap_or_else(|| "unknown (agent off roster or chain broken)".into()),
        ));
        if contract.budget.max_tokens > 0
            && contract.budget.used_tokens > contract.budget.max_tokens
        {
            detail.push(format!(
                "  ⚠ {} token burn {} over cap {} (engine judges cents; tokens named here)",
                contract.id, contract.budget.used_tokens, contract.budget.max_tokens
            ));
        }
        if !out_of_scope.is_empty() {
            detail.push(format!(
                "  ⚠ {} out-of-scope file(s): {}",
                contract.id,
                out_of_scope.join(", ")
            ));
        }
        if !sole_contract && contract.budget.used_cost_cents == 0 && agent_trace_cost > 0 {
            detail.push(format!(
                "  {} trace spend {agent_trace_cost}c is shared by {} contracts of agent {} — per-contract share unknown, not split by guess",
                contract.id,
                contracts_per_agent
                    .get(contract.agent_id.as_str())
                    .copied()
                    .unwrap_or(0),
                contract.agent_id
            ));
        }
        if contract.budget.max_cost_cents == 0 {
            detail.push(format!(
                "  {} cost budget uncapped (cap 0) — burn visible, nothing to overrun",
                contract.id
            ));
        }
    }
    for row in &ledger_only {
        records.push(ContractBurn {
            contract: s(row, "contract"),
            budget_cents: u(row, "budget_cents"),
            spent_cents: u(row, "spent_cents"),
            scope_files_touched: u(row, "scope_files_touched"),
            scope_files_allowed: u(row, "scope_files_allowed"),
            subdelegation_depth: u(row, "subdelegation_depth"),
            subdelegation_limit: u(row, "subdelegation_limit"),
            rollback_ready: b(row, "rollback_ready") || b(row, "rollback_proven"),
            evidence_before_accept: b(row, "evidence_before_accept") || b(row, "evidence_recorded"),
        });
        detail.push(format!(
            "  {} [ledger-only, off roster]: judged on its recorded burn row",
            s(row, "contract")
        ));
    }

    lines.extend(super::ai_sentinel::contract_burn_lines(&records));
    lines.extend(detail);
    // Git cross-check: changed files no executing contract's
    // scope covers are unattributed work — named, not assigned.
    let executing: Vec<_> = inputs
        .contracts
        .iter()
        .filter(|c| matches!(c.state, ContractState::Executing | ContractState::Verifying))
        .collect();
    if tree.error.is_none() {
        let uncovered = tree
            .changed
            .iter()
            .filter(|f| !executing.iter().any(|c| c.scope_allows(f)))
            .count();
        lines.push(format!(
            "git cross-check: {} changed file(s), {} outside every executing contract's scope ({} executing) — unattributed, not assigned to a contract",
            tree.changed.len(),
            uncovered,
            executing.len()
        ));
    }
    lines.push(tree_note(&tree));
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "⚠ {} trace event(s) dropped before this panel — trace spend is a floor, not a total",
            inputs.trace_dropped
        ));
    }
    if anonymous > 0 {
        lines.push(format!(
            "{anonymous} ledger row(s) name no contract — counted, not attributed"
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "finished contracts and rollback/evidence proof append via record_contract_burn",
    ));
    lines
}

// ---------- UE-609 stale-plan rebase / diff-scoped approval ----------

/// One recorded plan base (latest base/replan row per plan).
struct PlanBase {
    base_head: String,
    dirty_at_base: BTreeSet<String>,
    approval_diff_hash: String,
    replanned: bool,
}

/// UE-609: live plans (approved/executing/verifying contracts,
/// open edit transactions) judged against their recorded base,
/// the current HEAD/working tree, the human's dirty buffers, and
/// cross-agent file overlap. A plan with no recorded base has
/// unknown currency and is fed fail-closed — the fix is
/// recording the base at approval, not trusting the plan.
pub fn stale_plan_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = plan_bases_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let tree = working_tree(&inputs.root);

    // Latest base row per plan wins; a replan row replaces the
    // base and marks the plan replanned.
    let mut bases: BTreeMap<String, PlanBase> = BTreeMap::new();
    let mut anonymous = 0usize;
    for row in &read.values {
        let plan = s(row, "plan");
        if plan.trim().is_empty() {
            anonymous += 1;
            continue;
        }
        bases.insert(
            plan,
            PlanBase {
                base_head: s(row, "base_head"),
                dirty_at_base: str_list(row, "dirty_files").into_iter().collect(),
                approval_diff_hash: s(row, "approval_diff_hash"),
                replanned: s(row, "kind") == "replan",
            },
        );
    }

    let live_contracts: Vec<_> = inputs
        .contracts
        .iter()
        .filter(|c| {
            matches!(
                c.state,
                ContractState::Approved | ContractState::Executing | ContractState::Verifying
            )
        })
        .collect();
    let open_txs: Vec<_> = inputs
        .transactions
        .iter()
        .filter(|tx| matches!(tx.state, TxState::Proposed | TxState::Approved))
        .collect();
    // Ledger bases for plans no longer live are still audited:
    // a recorded base with no live plan is a plan that vanished
    // without a verdict.
    let live_ids: BTreeSet<String> = live_contracts
        .iter()
        .map(|c| c.id.clone())
        .chain(open_txs.iter().map(|tx| format!("tx:{}", tx.id)))
        .collect();
    let orphan_bases: Vec<&String> = bases
        .keys()
        .filter(|p| !live_ids.contains(p.as_str()))
        .collect();

    let dirty_buffers: BTreeSet<&str> = inputs
        .buffers
        .iter()
        .filter(|buf| buf.dirty)
        .map(|buf| buf.path.as_str())
        .collect();

    let mut lines = vec![harness::panel_header(
        "Dual-control stale-plan rebase (UE-609)",
        &[
            ("live contract plans", live_contracts.len()),
            ("open transactions", open_txs.len()),
            ("recorded bases", bases.len()),
            ("dirty buffers", dirty_buffers.len()),
            ("changed files", tree.changed.len()),
        ],
    )];
    if live_contracts.is_empty() && open_txs.is_empty() && orphan_bases.is_empty() {
        lines.extend(harness::empty_state(
            "live plans",
            &path,
            "approved/executing contracts and open edit transactions, with bases recorded via record_plan_base at approval",
        ));
        if anonymous > 0 {
            lines.push(format!(
                "{anonymous} ledger row(s) name no plan — counted, not attributed"
            ));
        }
        lines.push(tree_note(&tree));
        lines.push(ledger_note(
            &path,
            &read,
            "plan bases append via record_plan_base, replans via record_plan_replan",
        ));
        return lines;
    }

    // Human-side edits inside a file set: dirty buffers plus
    // working-tree changes, minus what was already dirty when
    // the base was recorded, minus files an applied transaction
    // already accounts for. Attribution is a named proxy: agent
    // edits land through transactions, so unaccounted dirt in
    // scope is treated as human-side until proven otherwise.
    let applied_files: BTreeSet<&str> = inputs
        .transactions
        .iter()
        .filter(|tx| tx.state == TxState::Applied)
        .flat_map(|tx| tx.files.iter().map(String::as_str))
        .collect();
    let human_edits = |in_scope: &dyn Fn(&str) -> bool, base: Option<&PlanBase>| -> Vec<String> {
        let mut files: BTreeSet<String> = BTreeSet::new();
        for f in dirty_buffers
            .iter()
            .copied()
            .chain(tree.changed.iter().map(String::as_str))
        {
            if !in_scope(f) || applied_files.contains(f) {
                continue;
            }
            if base.is_some_and(|base| base.dirty_at_base.contains(f)) {
                continue;
            }
            files.insert(f.to_string());
        }
        files.into_iter().collect()
    };
    let base_current = |base: Option<&PlanBase>| -> bool {
        match (base, &tree.head) {
            (Some(base), Some(head)) => !base.base_head.is_empty() && &base.base_head == head,
            _ => false,
        }
    };

    let mut records: Vec<StalePlan> = Vec::new();
    let mut detail: Vec<String> = Vec::new();
    for contract in &live_contracts {
        let base = bases.get(&contract.id);
        let edits = human_edits(&|f| contract.scope_allows(f), base);
        // Ownership conflicts: open transactions by other agents
        // touching this contract's scope, plus git-conflicted
        // files inside it.
        let mut conflicts: BTreeSet<String> = BTreeSet::new();
        for tx in &open_txs {
            if tx.agent == contract.agent_id {
                continue;
            }
            for f in &tx.files {
                if contract.scope_allows(f) {
                    conflicts.insert(f.clone());
                }
            }
        }
        for f in &tree.conflicted {
            if contract.scope_allows(f) {
                conflicts.insert(f.clone());
            }
        }
        // Approval is diff-scoped when a diff hash was recorded,
        // or when the agent's work is transaction-gated and no
        // in-scope change sits outside its transactions.
        let agent_tx_files: BTreeSet<&str> = inputs
            .transactions
            .iter()
            .filter(|tx| tx.agent == contract.agent_id)
            .flat_map(|tx| tx.files.iter().map(String::as_str))
            .collect();
        let unaccounted_in_scope = tree
            .changed
            .iter()
            .any(|f| contract.scope_allows(f) && !agent_tx_files.contains(f.as_str()));
        let approval_diff_scoped = base.is_some_and(|base| !base.approval_diff_hash.is_empty())
            || (!agent_tx_files.is_empty() && !unaccounted_in_scope);
        records.push(StalePlan {
            plan: contract.id.clone(),
            base_rev_current: base_current(base),
            human_edits_since_plan: edits.len() as u64,
            replanned: base.is_some_and(|base| base.replanned),
            approval_diff_scoped,
            ownership_conflicts: conflicts.len() as u64,
            optimistic_concurrency: base.is_some_and(|base| !base.base_head.is_empty()),
        });
        detail.push(format!(
            "  {} [{}] agent {}: base {}, human-side edit(s) in scope: {}, conflict file(s): {}",
            contract.id,
            contract.state.title(),
            contract.agent_id,
            match base {
                Some(base) if !base.base_head.is_empty() => format!(
                    "{} (HEAD {})",
                    base.base_head.chars().take(12).collect::<String>(),
                    if base_current(Some(base)) {
                        "current"
                    } else {
                        "moved"
                    }
                ),
                Some(_) => "recorded without a HEAD — currency unknown".into(),
                None => "none recorded — currency unknown, fed fail-closed".into(),
            },
            if edits.is_empty() {
                "none".into()
            } else {
                edits.join(", ")
            },
            if conflicts.is_empty() {
                "none".into()
            } else {
                conflicts.iter().cloned().collect::<Vec<_>>().join(", ")
            },
        ));
    }
    for tx in &open_txs {
        let plan_id = format!("tx:{}", tx.id);
        let base = bases.get(&plan_id);
        let tx_files: BTreeSet<&str> = tx.files.iter().map(String::as_str).collect();
        let edits = human_edits(&|f| tx_files.contains(f), base);
        let mut conflicts: BTreeSet<String> = BTreeSet::new();
        for other in &open_txs {
            if other.id == tx.id || other.agent == tx.agent {
                continue;
            }
            for f in &other.files {
                if tx_files.contains(f.as_str()) {
                    conflicts.insert(f.clone());
                }
            }
        }
        for f in &tx.files {
            if tree.conflicted.contains(f) {
                conflicts.insert(f.clone());
            }
        }
        records.push(StalePlan {
            plan: plan_id.clone(),
            // A transaction with no recorded base is judged on
            // the tree it proposes against: current only when
            // none of its files moved under it.
            base_rev_current: if base.is_some() {
                base_current(base)
            } else {
                edits.is_empty()
            },
            human_edits_since_plan: edits.len() as u64,
            replanned: base.is_some_and(|base| base.replanned),
            // Approval of a transaction is approval of exactly
            // its diff by construction.
            approval_diff_scoped: true,
            ownership_conflicts: conflicts.len() as u64,
            // The transaction ledger state machine (proposed ->
            // approved -> applied, decided timestamps) is the
            // concurrency guard for this plan.
            optimistic_concurrency: true,
        });
        detail.push(format!(
            "  {plan_id} [{}] agent {}: {} file(s), human-side edit(s) under it: {}, conflict file(s): {}",
            tx.state.title(),
            tx.agent,
            tx.files.len(),
            if edits.is_empty() {
                "none".into()
            } else {
                edits.join(", ")
            },
            if conflicts.is_empty() {
                "none".into()
            } else {
                conflicts.iter().cloned().collect::<Vec<_>>().join(", ")
            },
        ));
    }
    for plan in orphan_bases {
        let base = &bases[plan.as_str()];
        records.push(StalePlan {
            plan: (*plan).clone(),
            base_rev_current: base_current(Some(base)),
            human_edits_since_plan: 0,
            replanned: base.replanned,
            approval_diff_scoped: !base.approval_diff_hash.is_empty(),
            ownership_conflicts: 0,
            optimistic_concurrency: !base.base_head.is_empty(),
        });
        detail.push(format!(
            "  {plan} [base recorded, no live plan]: plan vanished without a verdict — human edits since it are unknown, counted 0 and named here"
        ));
    }

    lines.extend(super::ai_sentinel::stale_plan_lines(&records));
    lines.extend(detail);
    lines.push(
        "human-side edits = dirty buffers + working-tree changes in scope, minus files dirty at base and files an applied transaction accounts for (named proxy, not authorship proof)"
            .into(),
    );
    lines.push(tree_note(&tree));
    if anonymous > 0 {
        lines.push(format!(
            "{anonymous} ledger row(s) name no plan — counted, not attributed"
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "plan bases append via record_plan_base, replans via record_plan_replan",
    ));
    lines
}

// ---------- tests ----------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agent_roster::{AgentBudget, AgentContract, AgentNode, AgentRole};
    use crate::core::agent_trace::TraceEvent;
    use crate::core::ai_live_orchestration::{LiveBuffer, LiveSetting, OrchestrationPolicy};
    use crate::core::edit_transactions::Transaction;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termed-r40-governance-{tag}-{}-{}",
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

    fn setting_row(id: &str, value: &str) -> LiveSetting {
        LiveSetting {
            id: id.into(),
            group: "A2A".into(),
            label: id.into(),
            value: value.into(),
        }
    }

    #[test]
    fn contract_burn_flags_overrun_scope_and_depth() {
        let root = temp_root("burn");
        let mut live = inputs(root.clone());
        live.nodes = vec![
            AgentNode::new("root", "Root", AgentRole::Root),
            AgentNode::new("coder", "Coder", AgentRole::Coder).with_parent("root"),
            AgentNode::new("sub", "Sub", AgentRole::Coder).with_parent("coder"),
        ];
        live.settings_rows = vec![setting_row("a2a_max_depth", "1")];
        let mut budget = AgentBudget::new(1_000, 500);
        budget.used_tokens = 2_000;
        budget.used_cost_cents = 750;
        let mut contract = AgentContract::new("c1", "sub", "deep work")
            .with_scope_paths(vec!["src/core".into()])
            .with_budget(budget);
        contract.state = ContractState::Executing;
        live.contracts = vec![contract];
        live.transactions = vec![Transaction::new(
            "tx1",
            "sub",
            "edit",
            vec!["src/core/a.rs".into(), "src/secret.rs".into()],
            1,
        )];
        let lines = contract_burn_lines_live(&live);
        let joined = lines.join("\n");
        assert!(joined.contains("BUDGET OVERRUN"), "{joined}");
        assert!(joined.contains("SCOPE CREEP"), "{joined}");
        assert!(joined.contains("SUBDELEGATION OVERFLOW"), "{joined}");
        assert!(joined.contains("src/secret.rs"), "{joined}");
        assert!(joined.contains("token burn"), "{joined}");
        assert!(joined.contains("NO ROLLBACK"), "{joined}");
        assert!(joined.contains("ACCEPTED WITHOUT EVIDENCE"), "{joined}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn contract_burn_healthy_and_trace_spend() {
        let root = temp_root("burn-ok");
        let mut live = inputs(root.clone());
        live.nodes = vec![AgentNode::new("coder", "Coder", AgentRole::Coder)];
        let mut contract = AgentContract::new("c1", "coder", "work")
            .with_scope_paths(vec!["src".into()])
            .with_budget(AgentBudget::new(10_000, 1_000))
            .with_verification_criteria(vec!["build passes".into()]);
        contract.state = ContractState::Executing;
        live.contracts = vec![contract];
        let mut tx = Transaction::new("tx1", "coder", "edit", vec!["src/a.rs".into()], 1)
            .with_verification(vec!["build".into()]);
        tx.state = TxState::Applied;
        live.transactions = vec![tx];
        live.trace = vec![TraceEvent {
            seq: 1,
            unix_ms: 1,
            agent_id: "coder".into(),
            kind: TraceEventKind::ToolCall,
            summary: "edit".into(),
            tool: None,
            tokens: 100,
            cost_cents: 42,
            latency_ms: 1,
        }];
        let lines = contract_burn_lines_live(&live);
        let joined = lines.join("\n");
        assert!(joined.contains("CONTRACT HELD"), "{joined}");
        assert!(joined.contains("spent 42c (trace log"), "{joined}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn contract_burn_empty_and_ledger_only() {
        let root = temp_root("burn-empty");
        let lines = contract_burn_lines_live(&inputs(root.clone()));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("governance-contract-burn.jsonl")),
            "{lines:?}"
        );
        assert!(record_contract_burn(
            &root,
            &serde_json::json!({
                "contract": "old-c", "budget_cents": 100, "spent_cents": 150,
                "scope_files_touched": 1, "scope_files_allowed": 1,
                "subdelegation_depth": 0, "subdelegation_limit": 2,
                "rollback_ready": true, "evidence_before_accept": true,
            }),
        )
        .unwrap());
        // Dedupe: identical row writes nothing twice.
        assert!(!record_contract_burn(
            &root,
            &serde_json::json!({
                "contract": "old-c", "budget_cents": 100, "spent_cents": 150,
                "scope_files_touched": 1, "scope_files_allowed": 1,
                "subdelegation_depth": 0, "subdelegation_limit": 2,
                "rollback_ready": true, "evidence_before_accept": true,
            }),
        )
        .unwrap());
        let lines = contract_burn_lines_live(&inputs(root.clone()));
        let joined = lines.join("\n");
        assert!(joined.contains("BUDGET OVERRUN: old-c"), "{joined}");
        assert!(joined.contains("ledger-only"), "{joined}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stale_plan_flags_moved_base_and_human_edits() {
        let root = temp_root("stale");
        let mut live = inputs(root.clone());
        let mut contract =
            AgentContract::new("c1", "coder", "plan").with_scope_paths(vec!["src".into()]);
        contract.state = ContractState::Executing;
        live.contracts = vec![contract];
        live.buffers.push(LiveBuffer {
            path: "src/a.rs".into(),
            dirty: true,
            version: 2,
            lines: 10,
            sel_start: 1,
            sel_end: 1,
            active: true,
            text: String::new(),
        });
        record_plan_base(
            &root,
            &serde_json::json!({
                "plan": "c1",
                "base_head": "0000000000000000000000000000000000000000",
                "dirty_files": [],
            }),
        )
        .unwrap();
        let lines = stale_plan_lines_live(&live);
        let joined = lines.join("\n");
        assert!(joined.contains("STALE BASE: c1"), "{joined}");
        assert!(joined.contains("HUMAN EDITS IGNORED: c1"), "{joined}");
        assert!(joined.contains("src/a.rs"), "{joined}");
        // A recorded replan against the current tree clears both.
        record_plan_replan(
            &root,
            &serde_json::json!({
                "plan": "c1",
                "base_head": "0000000000000000000000000000000000000000",
                "dirty_files": ["src/a.rs"],
                "approval_diff_hash": "abc123",
            }),
        )
        .unwrap();
        let lines = stale_plan_lines_live(&live);
        let joined = lines.join("\n");
        assert!(!joined.contains("STALE BASE"), "{joined}");
        assert!(!joined.contains("HUMAN EDITS IGNORED"), "{joined}");
        assert!(joined.contains("PLAN CURRENT"), "{joined}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stale_plan_no_base_fails_closed_and_tx_conflict() {
        let root = temp_root("stale-tx");
        let mut live = inputs(root.clone());
        let mut contract =
            AgentContract::new("c1", "coder", "plan").with_scope_paths(vec!["src".into()]);
        contract.state = ContractState::Approved;
        live.contracts = vec![contract];
        live.transactions = vec![
            Transaction::new("tx1", "other2", "a", vec!["src/a.rs".into()], 1),
            Transaction::new("tx2", "other", "b", vec!["src/a.rs".into()], 2),
        ];
        let lines = stale_plan_lines_live(&live);
        let joined = lines.join("\n");
        assert!(joined.contains("none recorded"), "{joined}");
        assert!(joined.contains("APPROVAL UNSCOPED: c1"), "{joined}");
        assert!(joined.contains("OWNERSHIP CONFLICT"), "{joined}");
        assert!(joined.contains("tx:tx1"), "{joined}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn stale_plan_empty_state_names_ledger() {
        let root = temp_root("stale-empty");
        let lines = stale_plan_lines_live(&inputs(root.clone()));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("governance-plan-bases.jsonl")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn snapshot_quarantines_corrupt_and_rotates() {
        let root = temp_root("snapshot");
        let live = inputs(root.clone());
        let path = governance_snapshot_path(&root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        assert!(snapshot_governance_audit(&live).unwrap());
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(serde_json::from_str::<Value>(&written).is_ok());
        // Corrupt predecessor was quarantined, not overwritten.
        let quarantined = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().contains("quarantine"));
        assert!(quarantined);
        let _ = std::fs::remove_dir_all(root);
    }
}
