//! UE round 34: live-input adapters for the A2A delegation spines
//! (UE-391, 412..414, 432..434, 452, 465, 472, 474, 485, 492, 493,
//! 512, 513, 532, 533, 548, 552). Their engines were fed static or
//! empty panels (`&[]`, hardcoded bids/terms, zero counts); this
//! module feeds them from real state instead:
//!
//! - the live agent roster (`agent_roster::AgentNode`: role, parent,
//!   status, budget, permissions, scoped tools) and the standing
//!   delegation contracts (`AgentContract`: scope, budget,
//!   verification criteria, state);
//! - configured A2A peers + contract defaults from settings
//!   (deadline, max depth, subdelegation, budget) and the agent
//!   stall timeout — settings now change what these panels compute;
//! - persisted ledgers under `<workspace>/.termed/`, one JSON object
//!   per line: `a2a-outcomes.jsonl` (accepted/rejected/false_accept
//!   per peer), `a2a-canary.jsonl` (probe verdicts),
//!   `a2a-checkpoints.jsonl`, `a2a-amendments.jsonl`,
//!   `a2a-rollback.jsonl`, `a2a-drills.jsonl`,
//!   `a2a-heartbeats.jsonl`, `a2a-escrow.jsonl` (milestone/evidence/
//!   release records), `a2a-task-events.jsonl` (streamed task
//!   states), and `a2a-contract-baseline.jsonl` (approved terms the
//!   amendment audit diffs against; established on first panel open,
//!   corrupt lines named, never silently overwritten).
//!
//! Honesty rules match ai_live_mcp: an absent ledger is an honest
//! empty state naming the path and what populates it; unknown
//! quantities (peer latency before any canary, skill fit before any
//! probe) are named unknown with the prior used stated, never
//! dressed up as measured. Append helpers are the writers future
//! delegation execution records through. Nothing here auto-applies
//! an edit or releases escrow; panels decide, Michael approves.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::a2a::{reduce_task_stream, A2aTask, StreamEvent, TaskState};
use super::agent_roster::{AgentContract, AgentNode, AgentStatus, ContractState};
use super::ai_assurance::{CanaryRecord, EscrowMilestone};
use super::ai_custody::{EscrowRelease, TaskHeartbeat};
use super::ai_frontier::{CheckpointState, DelegationCheckpoint, PeerBid, TrustRecord};
use super::ai_governance::{EscrowBinding, EvidenceGate, PeerTrust};
use super::ai_orchestration::{ContractTerms, DagTask, SkillProbe};
use super::ai_stewardship::{ContractAmendment, RollbackStep, SubdelegationNode};
use super::ai_synthesis::CanaryProbe;
use super::ai_verdict::{FailureDrill, HeartbeatSchedule};

/// One configured A2A peer as settings carry it (id, advertised
/// skills, authority-ceiling rank 0=read..5=payment, enabled).
#[derive(Clone, Debug)]
pub struct LivePeer {
    pub id: String,
    pub skills: Vec<String>,
    pub ceiling_rank: u8,
    pub enabled: bool,
}

/// Settings that must change real behavior in these panels.
#[derive(Clone, Copy, Debug)]
pub struct LivePolicy {
    pub deadline_secs: u64,
    pub max_depth: usize,
    pub allow_subdelegation: bool,
    pub default_budget_cents: u64,
    pub stall_secs: u64,
}

pub fn now_day() -> i64 {
    (super::ai_live_mcp::now_unix() / 86_400) as i64
}

// ---------- persisted ledgers (.termed/) ----------

fn ledger_path(root: &Path, name: &str) -> PathBuf {
    super::ai_live_mcp::termed_dir(root).join(name)
}
pub fn outcomes_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-outcomes.jsonl")
}
pub fn canary_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-canary.jsonl")
}
pub fn checkpoints_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-checkpoints.jsonl")
}
pub fn amendments_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-amendments.jsonl")
}
pub fn rollback_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-rollback.jsonl")
}
pub fn drills_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-drills.jsonl")
}
pub fn heartbeats_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-heartbeats.jsonl")
}
pub fn escrow_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-escrow.jsonl")
}
pub fn task_events_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-task-events.jsonl")
}
pub fn contract_baseline_path(root: &Path) -> PathBuf {
    ledger_path(root, "a2a-contract-baseline.jsonl")
}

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

/// Append one record to a ledger (the writer delegation execution
/// records outcomes/canary/checkpoints through). Creates `.termed/`.
pub fn append_ledger(path: &Path, record: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(f, "{record}")?;
    f.sync_data()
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
fn i(row: &Value, key: &str) -> i64 {
    row.get(key).and_then(Value::as_i64).unwrap_or(0)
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

// ---------- shared live projections ----------

struct OutcomeTally {
    accepted: u32,
    rejected: u32,
    false_accepts: u32,
    last_day: Option<i64>,
}

fn outcome_tallies(root: &Path) -> (BTreeMap<String, OutcomeTally>, Ledger) {
    let ledger = read_ledger(&outcomes_path(root));
    let mut map: BTreeMap<String, OutcomeTally> = BTreeMap::new();
    for row in &ledger.rows {
        let peer = s(row, "peer");
        if peer.is_empty() {
            continue;
        }
        let t = map.entry(peer).or_insert(OutcomeTally {
            accepted: 0,
            rejected: 0,
            false_accepts: 0,
            last_day: None,
        });
        match s(row, "outcome").as_str() {
            "accepted" => t.accepted += 1,
            "rejected" => t.rejected += 1,
            "false_accept" => t.false_accepts += 1,
            _ => {}
        }
        let day = i(row, "day");
        t.last_day = Some(t.last_day.map_or(day, |d: i64| d.max(day)));
    }
    (map, ledger)
}

fn canary_records(root: &Path) -> (Vec<CanaryRecord>, Ledger) {
    let ledger = read_ledger(&canary_path(root));
    let records = ledger
        .rows
        .iter()
        .filter(|r| !s(r, "peer").is_empty())
        .map(|r| CanaryRecord {
            peer: s(r, "peer"),
            skill: s(r, "skill"),
            passed: b(r, "passed"),
            latency_ms: u(r, "latency_ms"),
            day: i(r, "day"),
        })
        .collect();
    (records, ledger)
}

/// Skills a roster node advertises: its role plus scoped tools.
fn node_skills(node: &AgentNode) -> Vec<String> {
    let mut skills = vec![node.role.title().to_ascii_lowercase()];
    skills.extend(node.scoped_tools.iter().cloned());
    skills
}

fn status_label(status: &AgentStatus) -> String {
    match status {
        AgentStatus::Idle => "idle".into(),
        AgentStatus::Working => "working".into(),
        AgentStatus::Blocked(why) => format!("blocked: {why}"),
        AgentStatus::Done => "done".into(),
        AgentStatus::Failed(why) => format!("failed: {why}"),
    }
}

// ---------- UE-391 task stream reducer ----------

/// Fold persisted task-stream events through the reducer per task.
/// Events: {"task","state","final"} in arrival order (duplicates and
/// out-of-order states are exactly what the reducer tolerates).
pub fn task_stream_lines(root: &Path, now_unix: i64) -> Vec<String> {
    let path = task_events_path(root);
    let ledger = read_ledger(&path);
    let mut lines = vec![ledger_note(
        &path,
        &ledger,
        "streamed A2A task updates append here as peers report",
    )];
    let mut by_task: BTreeMap<String, Vec<StreamEvent>> = BTreeMap::new();
    for row in &ledger.rows {
        let task = s(row, "task");
        if task.is_empty() {
            continue;
        }
        let state = match s(row, "state").as_str() {
            "working" => TaskState::Working,
            "input-required" => TaskState::InputRequired,
            "completed" => TaskState::Completed,
            "failed" => TaskState::Failed,
            "canceled" => TaskState::Canceled,
            "rejected" => TaskState::Rejected,
            "auth-required" => TaskState::AuthRequired,
            _ => TaskState::Submitted,
        };
        by_task
            .entry(task.clone())
            .or_default()
            .push(StreamEvent::StatusUpdate {
                task_id: task,
                state,
                message: None,
                final_: b(row, "final"),
            });
    }
    if by_task.is_empty() {
        lines.push(
            "no peer task events recorded yet — attach a peer stream and its updates fold here"
                .into(),
        );
        return lines;
    }
    for (task_id, events) in &by_task {
        let task = A2aTask::new(task_id.clone(), "live", now_unix);
        let (reduced, report) = reduce_task_stream(task, events, now_unix);
        lines.push(format!(
            "task {task_id}: {} event(s) -> state {:?}",
            events.len(),
            reduced.state
        ));
        lines.extend(report.lines());
    }
    lines
}

// ---------- UE-412 negotiation / UE-413 trust / UE-492 decay ----------

/// Bids from live state: cost = remaining budget cents, trust from
/// the outcomes ledger, skill fit = canary pass rate (0.5 prior,
/// named, before any probe), latency = mean canary latency (named
/// unknown -> 0 until measured), authority-widening = a configured
/// peer whose ceiling exceeds delegate rank or a node holding
/// payment/delegate permissions.
pub fn negotiation_lines(
    root: &Path,
    nodes: &[AgentNode],
    peers: &[LivePeer],
    today: i64,
) -> Vec<String> {
    let (tallies, outcomes) = outcome_tallies(root);
    let (canary, canary_ledger) = canary_records(root);
    let mut lines = vec![
        ledger_note(
            &outcomes_path(root),
            &outcomes,
            "delegation outcomes append here",
        ),
        ledger_note(
            &canary_path(root),
            &canary_ledger,
            "canary verdicts append here",
        ),
    ];
    let fit = |peer: &str| -> (f64, Option<u64>) {
        let mine: Vec<&CanaryRecord> = canary.iter().filter(|c| c.peer == peer).collect();
        if mine.is_empty() {
            return (0.5, None);
        }
        let passed = mine.iter().filter(|c| c.passed).count() as f64;
        let latency = mine.iter().map(|c| c.latency_ms).sum::<u64>() / mine.len() as u64;
        (passed / mine.len() as f64, Some(latency))
    };
    let trust = |peer: &str| -> f64 {
        match tallies.get(peer) {
            Some(t) => TrustRecord {
                peer: peer.into(),
                accepted: t.accepted,
                rejected: t.rejected,
                false_accepts: t.false_accepts,
                days_since_seen: t.last_day.map_or(0.0, |d| (today - d).max(0) as f64),
            }
            .trust(),
            None => 0.5,
        }
    };
    let mut bids: Vec<PeerBid> = Vec::new();
    for node in nodes {
        let (skill_fit, latency) = fit(&node.id);
        if latency.is_none() {
            lines.push(format!(
                "{}: latency unknown (no canary yet), fit is the 0.5 prior",
                node.id
            ));
        }
        bids.push(PeerBid {
            peer: node.id.clone(),
            skill_fit,
            cost_cents: node
                .budget
                .max_cost_cents
                .saturating_sub(node.budget.used_cost_cents),
            latency_ms: latency.unwrap_or(0),
            trust: trust(&node.id),
            widens_authority: node
                .permissions
                .iter()
                .any(|p| p == "payment" || p == "delegate"),
        });
    }
    for peer in peers.iter().filter(|p| p.enabled) {
        let (skill_fit, latency) = fit(&peer.id);
        bids.push(PeerBid {
            peer: peer.id.clone(),
            skill_fit,
            cost_cents: 0,
            latency_ms: latency.unwrap_or(0),
            trust: trust(&peer.id),
            // Ceiling above delegate (rank 4) asks for payment
            // authority: a widening bid, rejected outright.
            widens_authority: peer.ceiling_rank > 4,
        });
        lines.push(format!(
            "peer {}: {} advertised skill(s), cost unknown until it bids (0 shown)",
            peer.id,
            peer.skills.len()
        ));
    }
    if bids.is_empty() {
        lines.push("no roster agents or enabled peers to bid".into());
        return lines;
    }
    lines.extend(super::ai_frontier::negotiate(&bids));
    lines
}

pub fn trust_ledger_lines(root: &Path, nodes: &[AgentNode], today: i64) -> Vec<String> {
    let (tallies, outcomes) = outcome_tallies(root);
    let mut lines = vec![ledger_note(
        &outcomes_path(root),
        &outcomes,
        "verified delegation outcomes append here",
    )];
    let mut seen: Vec<String> = Vec::new();
    for node in nodes {
        seen.push(node.id.clone());
        let record = match tallies.get(&node.id) {
            Some(t) => TrustRecord {
                peer: node.id.clone(),
                accepted: t.accepted,
                rejected: t.rejected,
                false_accepts: t.false_accepts,
                days_since_seen: t.last_day.map_or(0.0, |d| (today - d).max(0) as f64),
            },
            None => TrustRecord {
                peer: node.id.clone(),
                accepted: 0,
                rejected: 0,
                false_accepts: 0,
                days_since_seen: 0.0,
            },
        };
        lines.extend(record.lines());
    }
    for peer in tallies.keys().filter(|p| !seen.contains(p)) {
        let t = &tallies[peer];
        lines.extend(
            TrustRecord {
                peer: peer.clone(),
                accepted: t.accepted,
                rejected: t.rejected,
                false_accepts: t.false_accepts,
                days_since_seen: t.last_day.map_or(0.0, |d| (today - d).max(0) as f64),
            }
            .lines(),
        );
    }
    if nodes.is_empty() && tallies.is_empty() {
        lines.push("no peers recorded yet".into());
    }
    lines
}

pub fn peer_trust_decay_lines(root: &Path, nodes: &[AgentNode], today: i64) -> Vec<String> {
    let (tallies, outcomes) = outcome_tallies(root);
    let (canary, _) = canary_records(root);
    let mut lines = vec![ledger_note(
        &outcomes_path(root),
        &outcomes,
        "delegation outcomes append here",
    )];
    let quarantined = |peer: &str| -> bool {
        // Two consecutive canary failures quarantine (UE-472 rule).
        let mine: Vec<&CanaryRecord> = canary.iter().filter(|c| c.peer == peer).collect();
        mine.len() >= 2 && !mine[mine.len() - 1].passed && !mine[mine.len() - 2].passed
    };
    let mut peers: Vec<PeerTrust> = Vec::new();
    let mut ids: Vec<String> = nodes.iter().map(|n| n.id.clone()).collect();
    for id in tallies.keys() {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    for id in ids {
        let (successes, failures, ago) = match tallies.get(&id) {
            Some(t) => (
                t.accepted as usize,
                (t.rejected + t.false_accepts) as usize,
                t.last_day.map_or(0, |d| (today - d).max(0) as u64),
            ),
            None => (0, 0, 0),
        };
        peers.push(PeerTrust {
            peer: id.clone(),
            successes,
            failures,
            last_seen_days_ago: ago,
            quarantined: quarantined(&id),
        });
    }
    lines.extend(super::ai_governance::peer_trust_decay_lines(&peers));
    lines
}

// ---------- UE-414 checkpoints ----------

pub fn checkpoint_lines(root: &Path, contracts: &[AgentContract]) -> Vec<String> {
    let path = checkpoints_path(root);
    let ledger = read_ledger(&path);
    let mut lines = vec![ledger_note(
        &path,
        &ledger,
        "delegation checkpoints append here as tasks pause",
    )];
    let mut shown = 0usize;
    for row in &ledger.rows {
        let state = match s(row, "state").as_str() {
            "running" => CheckpointState::Running,
            "resuming" => CheckpointState::Resuming,
            "done" => CheckpointState::Done,
            "abandoned" => CheckpointState::Abandoned,
            _ => CheckpointState::Checkpointed,
        };
        let cp = DelegationCheckpoint {
            task_id: s(row, "task"),
            state,
            steps_done: u(row, "steps_done") as u32,
            tokens_spent: u(row, "tokens_spent"),
            last_idempotency_key: s(row, "idempotency_key"),
        };
        lines.extend(cp.lines());
        shown += 1;
    }
    for contract in contracts {
        lines.push(format!(
            "contract {} ({}): state {:?}, budget {}c/{} tokens spent {}c/{} — {}",
            contract.id,
            contract.agent_id,
            contract.state,
            contract.budget.max_cost_cents,
            contract.budget.max_tokens,
            contract.budget.used_cost_cents,
            contract.budget.used_tokens,
            if shown == 0 {
                "no checkpoint recorded; resume would restart, not replay"
            } else {
                "checkpoint above governs resume"
            }
        ));
    }
    if shown == 0 && contracts.is_empty() {
        lines.push("no checkpoints and no contracts — nothing to resume".into());
    }
    lines
}

// ---------- UE-432 DAG scheduler ----------

/// Delegation DAG from the roster parent graph plus each contract's
/// plan-step chain. Estimate basis named: remaining token budget
/// scaled, never presented as measured duration.
pub fn dag_lines(nodes: &[AgentNode], contracts: &[AgentContract]) -> Vec<String> {
    let mut tasks: Vec<DagTask> = nodes
        .iter()
        .map(|n| DagTask {
            id: n.id.clone(),
            depends_on: n.parent.iter().cloned().collect(),
            est_ms: (n.budget.max_tokens.saturating_sub(n.budget.used_tokens) / 10).max(1),
        })
        .collect();
    for contract in contracts {
        let mut prev: Option<String> = None;
        for (idx, step) in contract.plan_steps.iter().enumerate() {
            let id = format!("{}:step{}", contract.id, idx + 1);
            let _ = step;
            tasks.push(DagTask {
                id: id.clone(),
                depends_on: prev
                    .clone()
                    .into_iter()
                    .chain(std::iter::once(contract.agent_id.clone()))
                    .collect(),
                est_ms: 5_000,
            });
            prev = Some(id);
        }
    }
    let mut lines = vec![format!(
        "estimate basis: remaining token budget / 10 ms per agent ({} agent(s), {} contract step(s)); plan steps 5000 ms nominal",
        nodes.len(),
        tasks.len().saturating_sub(nodes.len())
    )];
    if tasks.is_empty() {
        lines.push("no roster agents or contract steps to schedule".into());
        return lines;
    }
    lines.extend(super::ai_orchestration::dag_schedule(&tasks));
    lines
}

// ---------- UE-433 amendment / UE-512 amendment audit ----------

fn contract_terms(contract: &AgentContract, policy: &LivePolicy) -> ContractTerms {
    ContractTerms {
        scope_files: contract.scope_paths.len(),
        budget_cents: contract.budget.max_cost_cents,
        authority_rank: 1,
        max_depth: policy.max_depth.min(u8::MAX as usize) as u8,
    }
}

/// Diff live contract terms against the approved baseline ledger;
/// first open establishes the baseline from live contracts (named),
/// later widening without a reapproved amendment record is flagged
/// by the audit engine.
pub fn amendment_lines(
    root: &Path,
    contracts: &[AgentContract],
    policy: &LivePolicy,
) -> Vec<String> {
    let base_path = contract_baseline_path(root);
    let baseline = read_ledger(&base_path);
    let mut lines = vec![ledger_note(
        &base_path,
        &baseline,
        "approved contract terms are recorded here",
    )];
    if contracts.is_empty() {
        lines.push("no standing contracts to amend".into());
        return lines;
    }
    let mut base: BTreeMap<String, ContractTerms> = BTreeMap::new();
    for row in &baseline.rows {
        base.insert(
            s(row, "contract"),
            ContractTerms {
                scope_files: u(row, "scope_files") as usize,
                budget_cents: u(row, "budget_cents"),
                authority_rank: u(row, "authority_rank") as u8,
                max_depth: u(row, "max_depth") as u8,
            },
        );
    }
    for contract in contracts {
        let live = contract_terms(contract, policy);
        match base.get(&contract.id) {
            Some(old) => lines.push(format!(
                "{}: {}",
                contract.id,
                super::ai_orchestration::amendment_verdict(old, &live)
            )),
            None => {
                let record = serde_json::json!({
                    "contract": contract.id,
                    "scope_files": live.scope_files,
                    "budget_cents": live.budget_cents,
                    "authority_rank": live.authority_rank,
                    "max_depth": live.max_depth,
                });
                match append_ledger(&base_path, &record) {
                    Ok(()) => lines.push(format!(
                        "{}: no approved baseline yet — established from live terms (scope {} path(s), {}c, depth {}); future widening will be audited against it",
                        contract.id, live.scope_files, live.budget_cents, live.max_depth
                    )),
                    Err(e) => lines.push(format!(
                        "{}: baseline could not be written ({e}); amendment state unknown, not assumed",
                        contract.id
                    )),
                }
            }
        }
    }
    lines
}

pub fn amendment_audit_lines(root: &Path, contracts: &[AgentContract]) -> Vec<String> {
    let path = amendments_path(root);
    let ledger = read_ledger(&path);
    let mut lines = vec![ledger_note(
        &path,
        &ledger,
        "post-approval contract amendments append here",
    )];
    let amendments: Vec<ContractAmendment> = ledger
        .rows
        .iter()
        .map(|r| ContractAmendment {
            contract: s(r, "contract"),
            field: s(r, "field"),
            old_value: s(r, "old_value"),
            new_value: s(r, "new_value"),
            widens: b(r, "widens"),
            reapproved: b(r, "reapproved"),
        })
        .collect();
    for contract in contracts {
        lines.push(format!(
            "contract {} state {:?}: {} recorded amendment(s)",
            contract.id,
            contract.state,
            amendments
                .iter()
                .filter(|a| a.contract == contract.id)
                .count()
        ));
    }
    lines.extend(super::ai_stewardship::contract_amendment_lines(&amendments));
    lines
}

// ---------- UE-434 attestation / UE-452 canary plan / UE-472 verdicts ----------

pub fn attestation_lines(root: &Path, nodes: &[AgentNode], peers: &[LivePeer]) -> Vec<String> {
    let (canary, ledger) = canary_records(root);
    let mut lines = vec![ledger_note(
        &canary_path(root),
        &ledger,
        "canary probe verdicts append here",
    )];
    let mut probes: Vec<SkillProbe> = Vec::new();
    let mut add = |peer: &str, skills: &[String]| {
        for skill in skills {
            let mine: Vec<&CanaryRecord> = canary
                .iter()
                .filter(|c| c.peer == peer && &c.skill == skill)
                .collect();
            probes.push(SkillProbe {
                peer: peer.into(),
                skill: skill.clone(),
                probes: mine.len() as u64,
                passed: mine.iter().filter(|c| c.passed).count() as u64,
            });
        }
    };
    for node in nodes {
        add(&node.id, &node_skills(node));
    }
    for peer in peers.iter().filter(|p| p.enabled) {
        add(&peer.id, &peer.skills);
    }
    if probes.is_empty() {
        lines.push("no advertised skills on roster or enabled peers".into());
        return lines;
    }
    lines.extend(super::ai_orchestration::attestation_skill_lines(&probes));
    lines
}

/// Canary plan: every advertised skill without a passing verdict in
/// the ledger is scheduled (cheapest known latency first; unknown
/// latency named, nominal 1000 ms), skills already proven are
/// listed as proven, not re-probed silently.
pub fn canary_plan_lines(root: &Path, nodes: &[AgentNode], peers: &[LivePeer]) -> Vec<String> {
    let (canary, ledger) = canary_records(root);
    let mut lines = vec![ledger_note(
        &canary_path(root),
        &ledger,
        "canary probe verdicts append here",
    )];
    let mut plan: Vec<CanaryProbe> = Vec::new();
    let mut consider = |peer: &str, skills: &[String], lines: &mut Vec<String>| {
        for skill in skills {
            let mine: Vec<&CanaryRecord> = canary
                .iter()
                .filter(|c| c.peer == peer && &c.skill == skill)
                .collect();
            let last = mine.last();
            match last {
                Some(r) if r.passed => lines.push(format!(
                    "{peer}/{skill}: proven on day {} ({} ms) — not re-probed",
                    r.day, r.latency_ms
                )),
                _ => plan.push(CanaryProbe {
                    peer: peer.into(),
                    skill: skill.clone(),
                    est_ms: last.map_or(1_000, |r| r.latency_ms.max(1)),
                    passed: last.map(|r| r.passed),
                }),
            }
        }
    };
    for node in nodes {
        consider(&node.id, &node_skills(node), &mut lines);
    }
    for peer in peers.iter().filter(|p| p.enabled) {
        consider(&peer.id, &peer.skills, &mut lines);
    }
    if plan.is_empty() {
        lines.push("every advertised skill is proven; canary plan is empty".into());
        return lines;
    }
    lines.push("unproven skills scheduled below; 1000 ms nominal where latency unknown".into());
    lines.extend(super::ai_synthesis::canary_probe_lines(&plan));
    lines
}

pub fn canary_verdict_lines(root: &Path) -> Vec<String> {
    let (records, ledger) = canary_records(root);
    let mut lines = vec![ledger_note(
        &canary_path(root),
        &ledger,
        "canary probe verdicts append here",
    )];
    lines.extend(super::ai_assurance::canary_verdict_ledger_lines(&records));
    lines
}

// ---------- UE-465 escrow / UE-485 binding / UE-493 evidence / UE-533 release ----------

struct EscrowState {
    milestones: Vec<EscrowMilestone>,
    bindings: Vec<EscrowBinding>,
    evidence: BTreeMap<String, Vec<(String, bool, bool)>>, // contract -> (evidence, independent, passed)
    releases: Vec<EscrowRelease>,
    ledger: Ledger,
}

fn escrow_state(root: &Path, today: i64) -> EscrowState {
    let ledger = read_ledger(&escrow_path(root));
    let mut st = EscrowState {
        milestones: Vec::new(),
        bindings: Vec::new(),
        evidence: BTreeMap::new(),
        releases: Vec::new(),
        ledger,
    };
    for row in &st.ledger.rows {
        match s(row, "kind").as_str() {
            "milestone" => st.milestones.push(EscrowMilestone {
                name: s(row, "name"),
                amount_cents: u(row, "amount_cents"),
                verified: b(row, "verified"),
                failed: b(row, "failed"),
            }),
            "binding" => st.bindings.push(EscrowBinding {
                contract: s(row, "contract"),
                milestone: s(row, "milestone"),
                budget_cents: u(row, "budget_cents"),
                released_cents: u(row, "released_cents"),
                verified: b(row, "verified"),
                evidence: s(row, "evidence"),
            }),
            "evidence" => st.evidence.entry(s(row, "contract")).or_default().push((
                s(row, "evidence"),
                b(row, "independent"),
                b(row, "passed"),
            )),
            "release" => st.releases.push(EscrowRelease {
                delegation: s(row, "delegation"),
                delegate: s(row, "delegate"),
                required_evidence: Vec::new(),
                presented_evidence: Vec::new(),
                gates_passed: Vec::new(),
                gates_failed: Vec::new(),
                amount_cents: u(row, "amount_cents"),
                approver: s(row, "approver"),
                requested_day: i(row, "requested_day") as u64,
                expires_day: i(row, "expires_day") as u64,
                now_day: today.max(0) as u64,
            }),
            _ => {}
        }
    }
    st
}

/// Milestones: ledger records when present; otherwise each standing
/// contract's verification criteria split its budget evenly and are
/// named unverified until evidence records land.
pub fn escrow_lines(root: &Path, contracts: &[AgentContract], policy: &LivePolicy) -> Vec<String> {
    let st = escrow_state(root, now_day());
    let mut lines = vec![ledger_note(
        &escrow_path(root),
        &st.ledger,
        "escrow milestone/evidence/release records append here",
    )];
    if !st.milestones.is_empty() {
        let budget: u64 = st.milestones.iter().map(|m| m.amount_cents).sum();
        lines.extend(super::ai_assurance::delegation_escrow_lines(
            budget,
            &st.milestones,
        ));
        return lines;
    }
    if contracts.is_empty() {
        lines.extend(super::ai_assurance::delegation_escrow_lines(
            policy.default_budget_cents,
            &[],
        ));
        lines.push(format!(
            "budget shown is the configured default {}c; no contract to escrow against",
            policy.default_budget_cents
        ));
        return lines;
    }
    for contract in contracts {
        let criteria = if contract.verification_criteria.is_empty() {
            vec!["(no verification criteria on contract)".to_string()]
        } else {
            contract.verification_criteria.clone()
        };
        let each = contract.budget.max_cost_cents / criteria.len() as u64;
        let milestones: Vec<EscrowMilestone> = criteria
            .iter()
            .map(|c| EscrowMilestone {
                name: format!("{}: {c}", contract.id),
                amount_cents: each,
                verified: false,
                failed: false,
            })
            .collect();
        lines.push(format!(
            "contract {}: criteria split {}c evenly, all unverified until evidence records land",
            contract.id, contract.budget.max_cost_cents
        ));
        lines.extend(super::ai_assurance::delegation_escrow_lines(
            contract.budget.max_cost_cents,
            &milestones,
        ));
    }
    lines
}

pub fn escrow_binding_lines(root: &Path, contracts: &[AgentContract]) -> Vec<String> {
    let st = escrow_state(root, now_day());
    let mut lines = vec![ledger_note(
        &escrow_path(root),
        &st.ledger,
        "escrow binding records append here",
    )];
    if !st.bindings.is_empty() {
        lines.extend(super::ai_governance::escrow_binding_lines(&st.bindings));
        return lines;
    }
    // Derive bindings from live contracts + evidence records:
    // released stays 0 until a release record exists (named).
    let mut bindings: Vec<EscrowBinding> = Vec::new();
    for contract in contracts {
        let evidence = st
            .evidence
            .get(&contract.id)
            .map(|rows| {
                rows.iter()
                    .map(|(name, _, _)| name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let verified = st.evidence.get(&contract.id).is_some_and(|rows| {
            rows.iter()
                .all(|(_, independent, passed)| *independent && *passed)
        });
        bindings.push(EscrowBinding {
            contract: contract.id.clone(),
            milestone: contract
                .verification_criteria
                .first()
                .cloned()
                .unwrap_or_else(|| "(none)".into()),
            budget_cents: contract.budget.max_cost_cents,
            released_cents: 0,
            verified,
            evidence,
        });
    }
    if bindings.is_empty() {
        lines.push("no contracts to bind escrow against".into());
        return lines;
    }
    lines.push(
        "bindings derived from live contracts; released 0c until a release record lands".into(),
    );
    lines.extend(super::ai_governance::escrow_binding_lines(&bindings));
    lines
}

pub fn evidence_gate_lines(root: &Path, contracts: &[AgentContract]) -> Vec<String> {
    let st = escrow_state(root, now_day());
    let mut lines = vec![ledger_note(
        &escrow_path(root),
        &st.ledger,
        "evidence records append here",
    )];
    let mut gates: Vec<EvidenceGate> = Vec::new();
    for contract in contracts {
        let presented = st.evidence.get(&contract.id);
        for criterion in &contract.verification_criteria {
            let matched = presented.and_then(|rows| {
                rows.iter()
                    .find(|(name, _, _)| name == criterion)
                    .map(|(_, independent, passed)| (*independent, *passed))
            });
            gates.push(EvidenceGate {
                contract: contract.id.clone(),
                requirement: criterion.clone(),
                evidence: if matched.is_some() {
                    criterion.clone()
                } else {
                    String::new()
                },
                independent: matched.is_some_and(|(ind, _)| ind),
                passed: matched.is_some_and(|(_, passed)| passed),
            });
        }
    }
    if gates.is_empty() {
        lines.push("no contract verification criteria to gate".into());
        return lines;
    }
    lines.extend(super::ai_governance::evidence_gate_lines(&gates));
    lines
}

pub fn escrow_release_lines(root: &Path, contracts: &[AgentContract], today: i64) -> Vec<String> {
    let st = escrow_state(root, today);
    let mut lines = vec![ledger_note(
        &escrow_path(root),
        &st.ledger,
        "escrow release requests append here",
    )];
    if !st.releases.is_empty() {
        lines.extend(super::ai_custody::escrow_release_lines(&st.releases));
        return lines;
    }
    // No release requested: show what a release would need per live
    // contract, approver unnamed because Michael approves.
    let releases: Vec<EscrowRelease> = contracts
        .iter()
        .map(|contract| {
            let presented: Vec<String> = st
                .evidence
                .get(&contract.id)
                .map(|rows| rows.iter().map(|(name, _, _)| name.clone()).collect())
                .unwrap_or_default();
            EscrowRelease {
                delegation: contract.id.clone(),
                delegate: contract.agent_id.clone(),
                required_evidence: contract.verification_criteria.clone(),
                presented_evidence: presented,
                gates_passed: Vec::new(),
                gates_failed: Vec::new(),
                amount_cents: contract.budget.max_cost_cents,
                approver: String::new(),
                requested_day: today.max(0) as u64,
                expires_day: (today + 7).max(0) as u64,
                now_day: today.max(0) as u64,
            }
        })
        .collect();
    if releases.is_empty() {
        lines.push("no contracts; no escrow release can be requested".into());
        return lines;
    }
    lines.push(
        "no release requested yet — below is what each contract's release would require; approver is Michael, unnamed until he approves"
            .into(),
    );
    lines.extend(super::ai_custody::escrow_release_lines(&releases));
    lines
}

// ---------- UE-474 rollback / UE-513 subdelegation / UE-548 drills ----------

pub fn rollback_lines(root: &Path, contracts: &[AgentContract]) -> Vec<String> {
    let path = rollback_path(root);
    let ledger = read_ledger(&path);
    let mut lines = vec![ledger_note(
        &path,
        &ledger,
        "delegated steps with inverse actions append here",
    )];
    let steps: Vec<RollbackStep> = ledger
        .rows
        .iter()
        .map(|r| RollbackStep {
            seq: u(r, "seq"),
            action: s(r, "action"),
            inverse: s(r, "inverse"),
            idempotency_key: s(r, "idempotency_key"),
            verified: b(r, "verified"),
        })
        .collect();
    if steps.is_empty() {
        for contract in contracts {
            lines.push(format!(
                "contract {}: {} plan step(s), no rollback inverses recorded — a landing without inverses cannot be rolled back",
                contract.id,
                contract.plan_steps.len()
            ));
        }
    }
    lines.extend(super::ai_stewardship::delegation_rollback_lines(&steps));
    lines
}

pub fn subdelegation_lines(
    nodes: &[AgentNode],
    contracts: &[AgentContract],
    policy: &LivePolicy,
) -> Vec<String> {
    let tree: Vec<SubdelegationNode> = nodes
        .iter()
        .map(|n| SubdelegationNode {
            agent: n.id.clone(),
            parent: n.parent.clone().unwrap_or_default(),
            budget_cents: n.budget.max_cost_cents,
        })
        .collect();
    let mut lines = vec![format!(
        "policy from settings: subdelegation {}, max depth {}; {} contract(s) governed",
        if policy.allow_subdelegation {
            "allowed"
        } else {
            "not allowed"
        },
        policy.max_depth,
        contracts.len()
    )];
    if !policy.allow_subdelegation && nodes.iter().any(|n| n.parent.is_some()) {
        lines.push(
            "note: roster children exist under root while contract subdelegation is off — roster delegation and contract subdelegation are separate gates"
                .into(),
        );
    }
    lines.extend(super::ai_stewardship::subdelegation_governor_lines(
        &tree,
        policy.max_depth,
        6,
    ));
    lines
}

pub fn failure_drill_lines(root: &Path, contracts: &[AgentContract]) -> Vec<String> {
    let path = drills_path(root);
    let ledger = read_ledger(&path);
    let mut lines = vec![ledger_note(
        &path,
        &ledger,
        "failure-injection drill results append here",
    )];
    let drills: Vec<FailureDrill> = ledger
        .rows
        .iter()
        .map(|r| FailureDrill {
            contract: s(r, "contract"),
            fault: s(r, "fault"),
            applied_once: b(r, "applied_once"),
            budget_respected: b(r, "budget_respected"),
            provenance_kept: b(r, "provenance_kept"),
            recovered: b(r, "recovered"),
        })
        .collect();
    if drills.is_empty() {
        for contract in contracts {
            lines.push(format!(
                "contract {} ({:?}): no drills recorded — undrilled faults will be named below",
                contract.id, contract.state
            ));
        }
    }
    lines.extend(super::ai_verdict::failure_drill_lines(&drills));
    lines
}

// ---------- UE-532 heartbeats / UE-552 heartbeat schedule ----------

pub fn heartbeat_lines(root: &Path, nodes: &[AgentNode], policy: &LivePolicy) -> Vec<String> {
    let path = heartbeats_path(root);
    let ledger = read_ledger(&path);
    let mut lines = vec![ledger_note(
        &path,
        &ledger,
        "task heartbeat reports append here",
    )];
    let mut beats: Vec<TaskHeartbeat> = ledger
        .rows
        .iter()
        .map(|r| TaskHeartbeat {
            task: s(r, "task"),
            peer: s(r, "peer"),
            expected_interval_secs: u(r, "expected_interval_secs"),
            last_beat_secs_ago: u(r, "last_beat_secs_ago"),
            last_progress_secs_ago: u(r, "last_progress_secs_ago"),
            progress_pct: u(r, "progress_pct"),
            beats_received: u(r, "beats_received"),
            beats_missed: u(r, "beats_missed"),
            reconnect_attempts: u(r, "reconnect_attempts"),
            state: s(r, "state"),
        })
        .collect();
    if beats.is_empty() {
        // Live roster state is the honest seed: working agents owe
        // beats inside the stall timeout; idle agents owe none.
        for node in nodes {
            beats.push(TaskHeartbeat {
                task: format!("roster:{}", node.id),
                peer: node.id.clone(),
                expected_interval_secs: (policy.stall_secs / 3).max(1),
                last_beat_secs_ago: 0,
                last_progress_secs_ago: 0,
                progress_pct: 0,
                beats_received: 0,
                beats_missed: 0,
                reconnect_attempts: 0,
                state: status_label(&node.status),
            });
        }
        lines.push(format!(
            "no heartbeat reports yet — seeded from live roster status; expected interval = stall timeout {}s / 3 from settings",
            policy.stall_secs
        ));
    }
    lines.extend(super::ai_custody::task_heartbeat_lines(&beats));
    lines
}

pub fn heartbeat_schedule_lines(
    contracts: &[AgentContract],
    nodes: &[AgentNode],
    policy: &LivePolicy,
) -> Vec<String> {
    let deadline_ms = policy.deadline_secs.saturating_mul(1_000);
    let stall_ms = policy.stall_secs.saturating_mul(1_000);
    let interval_ms = (stall_ms / 3).max(1);
    let mut schedules: Vec<HeartbeatSchedule> = contracts
        .iter()
        .filter(|c| {
            matches!(
                c.state,
                ContractState::Approved | ContractState::Executing | ContractState::Verifying
            )
        })
        .map(|c| HeartbeatSchedule {
            task: c.id.clone(),
            deadline_ms,
            stall_threshold_ms: stall_ms,
            interval_ms,
            missed: 0,
            elapsed_ms: 0,
        })
        .collect();
    let mut lines = vec![format!(
        "from settings: contract deadline {}s, stall timeout {}s, emission interval = stall/3 = {} ms; missed/elapsed unknown until beats report (0 shown)",
        policy.deadline_secs, policy.stall_secs, interval_ms
    )];
    if schedules.is_empty() {
        schedules = nodes
            .iter()
            .filter(|n| matches!(n.status, AgentStatus::Working))
            .map(|n| HeartbeatSchedule {
                task: format!("roster:{}", n.id),
                deadline_ms,
                stall_threshold_ms: stall_ms,
                interval_ms,
                missed: 0,
                elapsed_ms: 0,
            })
            .collect();
        if schedules.is_empty() {
            lines.push(
                "no approved/executing contracts and no working agents — nothing owes heartbeats"
                    .into(),
            );
            return lines;
        }
        lines.push("seeded from working roster agents".into());
    }
    lines.extend(super::ai_verdict::heartbeat_schedule_lines(&schedules));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termed-live-a2a-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn policy() -> LivePolicy {
        LivePolicy {
            deadline_secs: 3600,
            max_depth: 2,
            allow_subdelegation: false,
            default_budget_cents: 250,
            stall_secs: 150,
        }
    }

    #[test]
    fn outcomes_drive_trust_and_negotiation() {
        let root = temp_root("outcomes");
        for outcome in ["accepted", "accepted", "false_accept"] {
            append_ledger(
                &outcomes_path(&root),
                &serde_json::json!({"peer":"coder","outcome":outcome,"day":100}),
            )
            .unwrap();
        }
        let lines = trust_ledger_lines(&root, &[], 110);
        assert!(lines.iter().any(|l| l.contains("coder")), "{lines:?}");
        let decay = peer_trust_decay_lines(&root, &[], 110);
        assert!(decay.iter().any(|l| l.contains("coder")), "{decay:?}");
    }

    #[test]
    fn corrupt_ledger_lines_named_not_overwritten() {
        let root = temp_root("corrupt");
        std::fs::create_dir_all(root.join(".termed")).unwrap();
        std::fs::write(canary_path(&root), "not json\n{\"peer\":\"coder\",\"skill\":\"rust\",\"passed\":true,\"latency_ms\":10,\"day\":1}\n").unwrap();
        let lines = canary_verdict_lines(&root);
        assert!(lines.iter().any(|l| l.contains("1 corrupt")), "{lines:?}");
        assert!(std::fs::read_to_string(canary_path(&root))
            .unwrap()
            .contains("not json"));
    }

    #[test]
    fn amendment_baseline_established_then_audited() {
        let root = temp_root("baseline");
        let contract = AgentContract::new("c1", "coder", "t")
            .with_scope_paths(vec!["src".into()])
            .with_budget(super::super::agent_roster::AgentBudget::new(1000, 100));
        let first = amendment_lines(&root, &[contract.clone()], &policy());
        assert!(first.iter().any(|l| l.contains("established")), "{first:?}");
        let second = amendment_lines(&root, &[contract], &policy());
        assert!(
            !second.iter().any(|l| l.contains("established")),
            "{second:?}"
        );
    }

    #[test]
    fn task_stream_folds_duplicates() {
        let root = temp_root("stream");
        for state in ["working", "working", "completed"] {
            append_ledger(
                &task_events_path(&root),
                &serde_json::json!({"task":"t1","state":state,"final":state=="completed"}),
            )
            .unwrap();
        }
        let lines = task_stream_lines(&root, 1_000);
        assert!(lines.iter().any(|l| l.contains("t1")), "{lines:?}");
    }

    #[test]
    fn escrow_release_names_missing_evidence() {
        let root = temp_root("escrow");
        let contract = AgentContract::new("c1", "coder", "t")
            .with_verification_criteria(vec!["release build passes".into()]);
        let lines = escrow_release_lines(&root, &[contract], 100);
        assert!(
            lines.iter().any(|l| l.contains("no release requested")),
            "{lines:?}"
        );
    }
}
