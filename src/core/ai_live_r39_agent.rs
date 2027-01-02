//! UE round 39 packet P1: live-input adapters for the roster /
//! economics / enrichment / context / proof spines (UE-220, UE-354,
//! UE-362, UE-363, UE-366, UE-383, UE-393, UE-400).
//!
//! What was fake before this packet:
//! - UE-354 roster nodes were seeded with invented budgets
//!   (200k/500, 60k/150) and no model/activity evidence; the panel
//!   showed the seed as if it were the live delegation graph.
//! - UE-393 registered every seeded node as live at panel-open time
//!   with a manufactured heartbeat, so health/eligibility always
//!   read fresh and healthy.
//! - UE-366 recorded each spine attempt as `record_attempt(0, 0.0)`
//!   in memory only; cost-per-accepted could never move.
//! - UE-383 rendered `UsageLedger::default()` and a forecast against
//!   an invented $10 budget / 20 planned events.
//! - UE-220/UE-400 built an enrichment request with a hardcoded cap
//!   of 12 and `Risk::Edit` ceiling, then discarded it — no model
//!   reply was ever read back or applied.
//! - UE-362 claims were re-added on every panel open (duplicates
//!   across opens were deduped in memory only), carried no real
//!   revision, and were never injected into agent prompts.
//! - UE-363 proof carried one static-analysis result seeded from the
//!   active file's diagnostic count and nothing else.
//!
//! This module feeds the same engines from real state, reusing
//! [`LiveInputs`] gathered once by the handler:
//! - configured providers/sub-agent profiles, roster/contracts,
//!   agent trace (activity, tokens, cost), edit transactions,
//!   diagnostics, buffers, memory, AI policy/settings;
//! - the git working tree (`scm::status`, real diff stat);
//! - persisted ledgers under `<workspace>/.termed/` via the shared
//!   harness: `agent-heartbeats.jsonl` (external sub-agent processes
//!   self-register here; see [`record_agent_heartbeat`]),
//!   `run-economics.jsonl` (attempt/outcome records),
//!   `provider-usage.jsonl` (per-call usage; see
//!   [`record_provider_usage`]), `menu-enrichment.jsonl` (model
//!   replies keyed by context fingerprint; see
//!   [`record_enrichment_reply`]), `repo-context-claims.jsonl`
//!   (compiled claim snapshots, deduped by fingerprint), plus the
//!   existing `orchestration-provider-outcomes.jsonl` and
//!   `proof-accepted-patches.jsonl`.
//!
//! Honesty rules match ai_live_r38_*: an absent ledger is an honest
//! empty state naming the path and what populates it; malformed
//! lines are counted; unknown quantities (unreported cost, review
//! minutes, model identity for trace-only spend, health of an agent
//! that never heartbeated) are named unknown, never invented.
//! Opening a panel never manufactures a heartbeat, an approval, or
//! an acceptance record: the only panel-open write is the
//! RepoContext claim snapshot, appended only when its fingerprint
//! changes, and it records observed facts, not consent.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::{
    AgentBudget, AgentHealth, AgentNode, AgentRole, AgentStatus, LiveRoster, Roster,
};
use super::agent_trace::TraceEventKind;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::{LiveInputs, provider_outcomes_path};
use super::ai_menu::{InventedEntry, MenuContext, Risk, apply_enrichment, enrichment_request};
use super::edit_transactions::TxState;
use super::research::{
    ClaimKind, PatchProof, ProviderUsageEvent, RepoContext, RunEconomics, UsageLedger,
    VerificationKind, VerificationResult,
};
use super::scm;

/// Changed files / claims / subjects shown per panel; the rest are
/// counted and named, never silently dropped.
const MAX_SHOWN: usize = 24;

// ---------- persisted ledgers (.termed/) ----------

pub fn heartbeats_path(root: &Path) -> PathBuf {
    harness::store_path(root, "agent-heartbeats.jsonl")
}
pub fn run_economics_path(root: &Path) -> PathBuf {
    harness::store_path(root, "run-economics.jsonl")
}
pub fn provider_usage_path(root: &Path) -> PathBuf {
    harness::store_path(root, "provider-usage.jsonl")
}
pub fn menu_enrichment_path(root: &Path) -> PathBuf {
    harness::store_path(root, "menu-enrichment.jsonl")
}
pub fn repo_context_claims_path(root: &Path) -> PathBuf {
    harness::store_path(root, "repo-context-claims.jsonl")
}
fn accepted_patches_path(root: &Path) -> PathBuf {
    harness::store_path(root, "proof-accepted-patches.jsonl")
}

/// UE-393 writer: an external sub-agent process (or the built-in
/// agent loop when it spawns one) records its own registration /
/// heartbeat. Panels only read this store; opening a panel never
/// writes a heartbeat, so liveness can never be manufactured.
#[allow(clippy::too_many_arguments)]
pub fn record_agent_heartbeat(
    root: &Path,
    id: &str,
    name: &str,
    role: &str,
    endpoint: &str,
    health: &str,
    status: &str,
) -> Result<(), String> {
    harness::append_jsonl(
        &heartbeats_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "id": id,
            "name": name,
            "role": role,
            "endpoint": endpoint,
            "health": health,
            "status": status,
        }),
    )
}

/// UE-366 writer: record one real attempt (spine task / agent turn)
/// at dispatch. Tokens/cost are unknown at dispatch and are NOT
/// recorded as zero-as-measured; they join from trace/provider
/// usage when the turn reports them. `outcome` rows
/// (`accepted`/`rejected`/`false_accept`/`false_reject`) are
/// appended by whoever learns the outcome.
pub fn record_run_attempt(root: &Path, kind: &str, agent: &str) -> Result<(), String> {
    harness::append_jsonl(
        &run_economics_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "event": "attempt",
            "kind": kind,
            "agent": agent,
        }),
    )
}

pub fn record_run_outcome(
    root: &Path,
    kind: &str,
    outcome: &str,
    review_minutes: Option<f64>,
) -> Result<(), String> {
    harness::append_jsonl(
        &run_economics_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "event": "outcome",
            "kind": kind,
            "outcome": outcome,
            "review_minutes": review_minutes,
        }),
    )
}

/// UE-383 writer: one provider call's measured usage. Cost is the
/// provider-reported figure; callers that do not know it must not
/// call this with an invented number.
#[allow(clippy::too_many_arguments)]
pub fn record_provider_usage(
    root: &Path,
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cost_usd: f64,
    latency_ms: u64,
    accepted: bool,
) -> Result<(), String> {
    harness::append_jsonl(
        &provider_usage_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "model": model,
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "cost_usd": cost_usd,
            "latency_ms": latency_ms,
            "accepted": accepted,
        }),
    )
}

/// UE-400 writer: the agent/provider path records a model
/// enrichment reply against the request fingerprint it answered.
/// The panel applies it only if the fingerprint still matches the
/// current menu context (stale replies are discarded wholesale by
/// `apply_enrichment`).
pub fn record_enrichment_reply(
    root: &Path,
    fingerprint: u64,
    model_lines: &str,
) -> Result<(), String> {
    harness::append_jsonl(
        &menu_enrichment_path(root),
        &serde_json::json!({
            "ts": harness::now_unix(),
            "fingerprint": format!("{fingerprint:016x}"),
            "model_lines": model_lines,
        }),
    )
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
fn f(row: &Value, key: &str) -> Option<f64> {
    row.get(key).and_then(Value::as_f64)
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn store_note(read: &harness::JsonlRead, path: &Path, populated_by: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if !read.present {
        lines.extend(harness::empty_state("records", path, populated_by));
    }
    if let Some(line) = harness::malformed_line(read, path) {
        lines.push(line);
    }
    lines
}

/// Per-agent trace activity: (events, tokens, cost_cents, last_ms,
/// cost-reporting events). Cost 0 on an event means unreported, so
/// reporting events are counted separately from the sum.
#[derive(Default, Clone, Copy)]
struct TraceActivity {
    events: usize,
    tokens: u64,
    cost_cents: u64,
    cost_events: usize,
    last_ms: u64,
}

fn trace_activity(inputs: &LiveInputs) -> BTreeMap<String, TraceActivity> {
    let mut map: BTreeMap<String, TraceActivity> = BTreeMap::new();
    for event in &inputs.trace {
        let entry = map.entry(event.agent_id.clone()).or_default();
        entry.events += 1;
        entry.tokens = entry.tokens.saturating_add(event.tokens);
        entry.cost_cents = entry.cost_cents.saturating_add(event.cost_cents);
        if event.cost_cents > 0 {
            entry.cost_events += 1;
        }
        entry.last_ms = entry.last_ms.max(event.unix_ms);
    }
    map
}

fn role_from_token(token: &str) -> Option<AgentRole> {
    match token.trim().to_ascii_lowercase().as_str() {
        "planner" => Some(AgentRole::Planner),
        "coder" => Some(AgentRole::Coder),
        "reviewer" => Some(AgentRole::Reviewer),
        "tester" => Some(AgentRole::Tester),
        "researcher" => Some(AgentRole::Researcher),
        "adversary" => Some(AgentRole::Adversary),
        "root" => Some(AgentRole::Root),
        _ => None,
    }
}

fn health_from_token(token: &str) -> AgentHealth {
    match token.trim().to_ascii_lowercase().as_str() {
        "healthy" => AgentHealth::Healthy,
        "degraded" => AgentHealth::Degraded,
        "unhealthy" => AgentHealth::Unhealthy,
        _ => AgentHealth::Unknown,
    }
}

fn status_from_token(token: &str) -> AgentStatus {
    match token.trim().to_ascii_lowercase().as_str() {
        "working" => AgentStatus::Working,
        "done" => AgentStatus::Done,
        other if other.starts_with("blocked") => {
            AgentStatus::Blocked(other.trim_start_matches("blocked").trim().to_string())
        }
        other if other.starts_with("failed") => {
            AgentStatus::Failed(other.trim_start_matches("failed").trim().to_string())
        }
        _ => AgentStatus::Idle,
    }
}

/// Latest heartbeat record per agent id, plus per-id record count.
fn latest_heartbeats(read: &harness::JsonlRead) -> BTreeMap<String, (Value, usize)> {
    let mut map: BTreeMap<String, (Value, usize)> = BTreeMap::new();
    for row in &read.values {
        let id = s(row, "id");
        if id.is_empty() {
            continue;
        }
        let entry = map.entry(id).or_insert_with(|| (row.clone(), 0));
        entry.1 += 1;
        if u(row, "ts") >= u(&entry.0, "ts") {
            entry.0 = row.clone();
        }
    }
    map
}

fn budget_label(budget: &AgentBudget) -> String {
    let tokens = if budget.max_tokens > 0 {
        format!("{} tok cap", budget.max_tokens)
    } else {
        "token cap unknown/uncapped in settings".to_string()
    };
    let cost = if budget.max_cost_cents > 0 {
        format!("{}c cap", budget.max_cost_cents)
    } else {
        "cost cap unknown/uncapped in settings".to_string()
    };
    format!("{tokens}, {cost}")
}

// ---------- UE-354: roster + delegation graph, live ----------

/// UE-354: delegation graph over the configured roster (primary +
/// enabled sub-agent profiles, budgets from AI settings), each node
/// annotated with measured trace activity, its contracts, and its
/// last recorded heartbeat. A node with no trace activity and no
/// heartbeat is named configured-only — never presented as a live
/// process.
pub fn roster_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let activity = trace_activity(inputs);
    let hb_path = heartbeats_path(&inputs.root);
    let hb_read = harness::read_jsonl(&hb_path);
    let heartbeats = latest_heartbeats(&hb_read);

    let roster = Roster {
        nodes: inputs.nodes.clone(),
    };
    let mut lines = vec![harness::panel_header(
        "agent roster + delegation graph (UE-354)",
        &[
            ("configured", inputs.nodes.len()),
            ("contracts", inputs.contracts.len()),
            ("trace agents", activity.len()),
            ("heartbeating", heartbeats.len()),
        ],
    )];
    if inputs.nodes.is_empty() {
        lines.push(
            "no agents configured — enable a sub-agent profile in settings; \
             nothing is seeded"
                .into(),
        );
    }
    lines.extend(roster.delegation_tree_lines());
    for node in &inputs.nodes {
        let model = if node.model_hint.is_empty() {
            "model unknown".to_string()
        } else {
            node.model_hint.clone()
        };
        lines.push(format!(
            "{} [{}] {} · budget {}",
            node.id,
            node.role.title(),
            model,
            budget_label(&node.budget)
        ));
        match activity.get(&node.id) {
            Some(act) => lines.push(format!(
                "  trace: {} event(s), {} tok, cost {} ({} cost-reporting event(s))",
                act.events,
                act.tokens,
                if act.cost_events > 0 {
                    format!("{}c", act.cost_cents)
                } else {
                    "unknown — no event reported cost".to_string()
                },
                act.cost_events
            )),
            None => lines.push("  trace: no recorded activity this session".into()),
        }
        match heartbeats.get(&node.id) {
            Some((row, count)) => lines.push(format!(
                "  heartbeat: {} record(s), last ts {}, health {}, endpoint {}",
                count,
                u(row, "ts"),
                health_from_token(&s(row, "health")).title(),
                {
                    let endpoint = s(row, "endpoint");
                    if endpoint.is_empty() {
                        "unknown".to_string()
                    } else {
                        endpoint
                    }
                }
            )),
            None => lines.push(
                "  heartbeat: none recorded — configured profile, not a \
                 self-registered live process"
                    .into(),
            ),
        }
        let contracts: Vec<&str> = inputs
            .contracts
            .iter()
            .filter(|c| c.agent_id == node.id)
            .map(|c| c.id.as_str())
            .collect();
        if !contracts.is_empty() {
            lines.push(format!("  contracts: {}", contracts.join(", ")));
        }
        if !node.scoped_tools.is_empty() {
            lines.push(format!("  scoped tools: {}", node.scoped_tools.join(", ")));
        }
    }
    // Trace agents that are not on the configured roster are real
    // activity too; name them instead of dropping them.
    for (id, act) in &activity {
        if !inputs.nodes.iter().any(|n| &n.id == id) {
            lines.push(format!(
                "unrostered trace agent {id}: {} event(s), {} tok — activity \
                 without a configured profile",
                act.events, act.tokens
            ));
        }
    }
    lines.extend(store_note(
        &hb_read,
        &hb_path,
        "external sub-agent processes calling record_agent_heartbeat \
         (or appending the same JSON shape) when they register/heartbeat",
    ));
    lines
}

// ---------- UE-393: live registration, heartbeats, eligibility ----------

/// UE-393: live roster built ONLY from evidence — heartbeat records
/// in the store and in-session trace activity. Configured profiles
/// with neither are listed as not live, with the eligibility
/// blockers the engine computes. Staleness bound comes from the
/// agent stall-timeout setting (`policy.stall_secs`), named in the
/// output; health of trace-only agents is unknown, not healthy.
pub fn live_roster_lines_live(inputs: &LiveInputs, now_unix: i64) -> Vec<String> {
    let stale_after = if inputs.policy.stall_secs > 0 {
        inputs.policy.stall_secs as i64
    } else {
        120
    };
    let hb_path = heartbeats_path(&inputs.root);
    let hb_read = harness::read_jsonl(&hb_path);
    let heartbeats = latest_heartbeats(&hb_read);
    let activity = trace_activity(inputs);

    let mut live = LiveRoster::new(stale_after);
    // Heartbeat-store agents: register at their latest record, then
    // apply the recorded health/status. heartbeat_count reflects
    // the real record count via repeated heartbeat() calls.
    for (id, (row, count)) in &heartbeats {
        let configured = inputs.nodes.iter().find(|n| &n.id == id);
        let role = role_from_token(&s(row, "role"))
            .or_else(|| configured.map(|n| n.role))
            .unwrap_or(AgentRole::Coder);
        let name = {
            let recorded = s(row, "name");
            if !recorded.is_empty() {
                recorded
            } else if let Some(node) = configured {
                node.name.clone()
            } else {
                id.clone()
            }
        };
        let mut node = AgentNode::new(id.clone(), name, role);
        if let Some(configured) = configured {
            node.budget = configured.budget.clone();
            node.model_hint = configured.model_hint.clone();
        }
        let ts = u(row, "ts") as i64;
        let endpoint = {
            let recorded = s(row, "endpoint");
            if recorded.is_empty() {
                "unknown endpoint".to_string()
            } else {
                recorded
            }
        };
        if live.register(node, endpoint, ts).is_ok() {
            for _ in 1..*count {
                let _ = live.heartbeat(id, health_from_token(&s(row, "health")), ts);
            }
            let _ = live.heartbeat(id, health_from_token(&s(row, "health")), ts);
            let _ = live.set_status(id, status_from_token(&s(row, "status")));
            if let Some(act) = activity.get(id) {
                let _ = live.record_usage(id, act.tokens, act.cost_cents);
            }
        }
    }
    // Trace-only agents: real in-session activity is liveness
    // evidence, but health was never reported — unknown.
    for (id, act) in &activity {
        if heartbeats.contains_key(id) || act.last_ms == 0 {
            continue;
        }
        let configured = inputs.nodes.iter().find(|n| &n.id == id);
        let role = configured.map(|n| n.role).unwrap_or(AgentRole::Root);
        let name = configured
            .map(|n| n.name.clone())
            .unwrap_or_else(|| id.clone());
        let mut node = AgentNode::new(id.clone(), name, role);
        if let Some(configured) = configured {
            node.budget = configured.budget.clone();
        }
        let ts = (act.last_ms / 1000) as i64;
        if live
            .register(node, "in-process (trace evidence)", ts)
            .is_ok()
        {
            let _ = live.heartbeat(id, AgentHealth::Unknown, ts);
            let _ = live.record_usage(id, act.tokens, act.cost_cents);
        }
    }

    let report = live.health_report(now_unix);
    let mut lines = vec![format!(
        "staleness bound: {stale_after}s (agent stall-timeout setting{}); \
         liveness from heartbeat store + trace only",
        if inputs.policy.stall_secs > 0 {
            ""
        } else {
            " unset, default shown"
        }
    )];
    lines.extend(report.lines);
    // Eligibility per configured profile, blockers named by engine.
    for node in &inputs.nodes {
        let verdict = live.eligibility(&node.id, Some(node.role), 0, 0, now_unix);
        if verdict.eligible {
            lines.push(format!(
                "  {}: eligible for {} delegation",
                node.id,
                node.role.title()
            ));
        } else {
            lines.push(format!(
                "  {}: NOT eligible — {}",
                node.id,
                verdict.blockers.join("; ")
            ));
        }
    }
    if live.is_empty() {
        lines.push(
            "no live agents: no heartbeat records and no trace activity — \
             configured profiles alone do not register themselves"
                .into(),
        );
    }
    lines.extend(store_note(
        &hb_read,
        &hb_path,
        "external sub-agent processes self-registering via \
         record_agent_heartbeat; in-session agents join from trace activity",
    ));
    lines
}

// ---------- UE-366: run economics, live ----------

/// UE-366: cost per accepted result from recorded attempts
/// (run-economics store), trace spend, provider outcomes, and edit
/// transactions. Attempts and acceptances are counted from their
/// own records — never paired up by assumption — and any quantity
/// no source reported (cost, review minutes) is named unknown
/// instead of entering the ratio as zero.
pub fn run_economics_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = run_economics_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let mut attempts_by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut review_minutes: Option<f64> = None;
    for row in &read.values {
        match s(row, "event").as_str() {
            "attempt" => {
                *attempts_by_kind.entry(s(row, "kind")).or_default() += 1;
            }
            "outcome" => {
                *outcomes.entry(s(row, "outcome")).or_default() += 1;
                if let Some(minutes) = f(row, "review_minutes") {
                    *review_minutes.get_or_insert(0.0) += minutes;
                }
            }
            _ => {}
        }
    }
    let recorded_attempts: usize = attempts_by_kind.values().sum();
    let trace_turns = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::TurnStarted)
        .count();
    let activity = trace_activity(inputs);
    let trace_tokens: u64 = activity.values().map(|a| a.tokens).sum();
    let trace_cost_cents: u64 = activity.values().map(|a| a.cost_cents).sum();
    let cost_events: usize = activity.values().map(|a| a.cost_events).sum();

    let applied = inputs
        .transactions
        .iter()
        .filter(|t| t.state == TxState::Applied)
        .count();
    let rejected_tx = inputs
        .transactions
        .iter()
        .filter(|t| t.state == TxState::Rejected)
        .count();
    let accepted_outcomes = outcomes.get("accepted").copied().unwrap_or(0);
    // Accepted = recorded outcome acceptances plus applied edit
    // transactions. The two sources are named separately below so
    // the sum is auditable, not a blended guess.
    let accepted = accepted_outcomes + applied;

    let mut economics = RunEconomics {
        attempts: recorded_attempts as u32,
        accepted: accepted as u32,
        tokens: trace_tokens,
        cost_usd: trace_cost_cents as f64 / 100.0,
        human_review_minutes: review_minutes.unwrap_or(0.0),
        false_accepts: outcomes.get("false_accept").copied().unwrap_or(0) as u32,
        false_rejects: outcomes.get("false_reject").copied().unwrap_or(0) as u32,
    };
    if economics.attempts == 0 && trace_turns > 0 {
        // No attempt records yet: trace turn starts are the honest
        // attempt count, labelled as such below.
        economics.attempts = trace_turns as u32;
    }

    let mut lines = vec![harness::panel_header(
        "run economics — cost per accepted result (UE-366)",
        &[
            ("attempts", economics.attempts as usize),
            ("accepted", accepted),
            ("trace events", inputs.trace.len()),
        ],
    )];
    lines.push(format!(
        "attempts: {} recorded{} · trace turn starts: {}",
        recorded_attempts,
        if attempts_by_kind.is_empty() {
            String::new()
        } else {
            format!(
                " ({})",
                attempts_by_kind
                    .iter()
                    .map(|(k, n)| format!("{k} {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
        trace_turns
    ));
    lines.push(format!(
        "accepted: {accepted} = {accepted_outcomes} recorded outcome(s) + \
         {applied} applied edit transaction(s); rejected transactions: {rejected_tx}"
    ));
    lines.push(format!(
        "tokens (trace): {trace_tokens} · cost: {}",
        if cost_events > 0 {
            format!(
                "${:.2} over {cost_events} cost-reporting event(s)",
                economics.cost_usd
            )
        } else {
            "unknown — no trace event reported cost; cost/accepted is \
             unknown, not $0"
                .to_string()
        }
    ));
    if cost_events > 0 {
        lines.push(format!(
            "cost per accepted: {}",
            economics
                .cost_per_accepted()
                .map(|c| format!("${c:.2}"))
                .unwrap_or_else(|| "n/a — nothing accepted yet".into())
        ));
    }
    lines.push(format!(
        "human review minutes: {} · false accepts: {} · false rejects: {}",
        review_minutes
            .map(|m| format!("{m:.1} recorded"))
            .unwrap_or_else(|| "unknown — no outcome recorded review time".into()),
        economics.false_accepts,
        economics.false_rejects
    ));
    if inputs.trace_dropped > 0 {
        lines.push(format!(
            "⚠ {} trace event(s) evicted from the ring — trace spend is a floor",
            inputs.trace_dropped
        ));
    }
    lines.extend(store_note(
        &read,
        &path,
        "spine tasks/agent turns recording attempts at dispatch \
         (record_run_attempt) and outcomes when results land",
    ));
    lines
}

// ---------- UE-383: provider-usage ledger, live ----------

/// Build the usage ledger from every recorded source: the
/// provider-usage store (per-call model/tokens/cost) and the
/// provider-outcomes ledger (accepted/latency/cost per finished
/// turn). Rows are not merged across sources — a turn recorded in
/// both would double-count, so outcome rows carrying
/// `"usage_recorded": true` are skipped and the source counts are
/// reported.
fn build_usage_ledger(inputs: &LiveInputs) -> (UsageLedger, Vec<String>) {
    let mut ledger = UsageLedger::default();
    let mut notes = Vec::new();

    let usage_path = provider_usage_path(&inputs.root);
    let usage = harness::read_jsonl(&usage_path);
    let mut usage_rows = 0usize;
    for row in &usage.values {
        let model = s(row, "model");
        if model.is_empty() {
            continue;
        }
        usage_rows += 1;
        ledger.record(ProviderUsageEvent {
            model,
            input_tokens: u(row, "input_tokens"),
            output_tokens: u(row, "output_tokens"),
            cost_usd: f(row, "cost_usd").unwrap_or(0.0),
            latency_ms: u(row, "latency_ms"),
            accepted: b(row, "accepted"),
        });
    }
    notes.push(format!(
        "provider-usage store: {usage_rows} call(s) from {}",
        usage_path.display()
    ));
    notes.extend(store_note(
        &usage,
        &usage_path,
        "finished provider calls recording measured usage \
         (record_provider_usage)",
    ));

    let outcomes_path = provider_outcomes_path(&inputs.root);
    let outcomes = harness::read_jsonl(&outcomes_path);
    let mut outcome_rows = 0usize;
    let mut skipped = 0usize;
    for row in &outcomes.values {
        let provider = s(row, "provider");
        if provider.is_empty() {
            continue;
        }
        if b(row, "usage_recorded") {
            skipped += 1;
            continue;
        }
        outcome_rows += 1;
        ledger.record(ProviderUsageEvent {
            model: provider,
            input_tokens: u(row, "input_tokens"),
            output_tokens: u(row, "output_tokens"),
            cost_usd: f(row, "cost_usd")
                .unwrap_or_else(|| f(row, "cost_cents").unwrap_or(0.0) / 100.0),
            latency_ms: u(row, "latency_ms"),
            accepted: b(row, "accepted"),
        });
    }
    notes.push(format!(
        "provider-outcomes ledger: {outcome_rows} turn(s) from {}{}",
        outcomes_path.display(),
        if skipped > 0 {
            format!(" ({skipped} skipped: usage already recorded)")
        } else {
            String::new()
        }
    ));
    if let Some(line) = harness::malformed_line(&outcomes, &outcomes_path) {
        notes.push(line);
    }
    (ledger, notes)
}

/// UE-383: per-model cost-per-accepted from recorded usage, budget
/// forecast against the configured AI budget setting
/// (`policy.budget_cost_cents`) — not an invented budget. Planned
/// volume is unknown, so the forecast projects remaining
/// events/accepted at the observed burn rate and says so.
pub fn usage_ledger_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let (ledger, notes) = build_usage_ledger(inputs);
    let mut lines = ledger.lines();
    // Configured providers with no recorded usage are named, so an
    // absent model is not mistaken for a free one.
    let measured: BTreeSet<String> = ledger.rollups().into_iter().map(|r| r.model).collect();
    for provider in &inputs.providers {
        let key = format!("{}/{}", provider.provider, provider.model);
        if !measured.contains(&key) && !measured.contains(&provider.name) {
            lines.push(format!(
                "  {} ({key}): no recorded usage — cost unknown, not $0",
                provider.name
            ));
        }
    }
    if inputs.policy.budget_cost_cents > 0 {
        let budget_usd = inputs.policy.budget_cost_cents as f64 / 100.0;
        lines.push(format!(
            "budget: ${budget_usd:.2} from AI budget setting ({}c)",
            inputs.policy.budget_cost_cents
        ));
        // planned_events = 0: future volume is unknown; the
        // forecast's remaining-events/accepted projections carry
        // the information without inventing a plan.
        lines.extend(ledger.forecast(budget_usd, 0).lines());
        lines.push(
            "planned future volume unknown — projections are at the \
             observed burn rate only"
                .into(),
        );
    } else {
        lines.push(
            "budget forecast unavailable: AI budget setting is uncapped/unknown \
             (0c) — no budget is invented here"
                .into(),
        );
    }
    lines.extend(notes);
    lines
}

// ---------- UE-220 / UE-400: invented-menu enrichment, live ----------

/// UE-220 + UE-400: the live enrichment round for the current menu
/// context. Cap comes from the user's ai_menu_cap setting (passed
/// in), the model risk ceiling is read-only (a model suggests, it
/// never arms an edit), and any recorded model reply for this
/// context fingerprint is applied through `apply_enrichment`
/// (stale-context replies discarded, dedupe + caps enforced).
/// Every resulting entry is listed with its risk label and the
/// guardrail class its prompt carries. No reply recorded yet is an
/// honest state naming the store and the writer.
pub fn menu_enrichment_lines_live(
    inputs: &LiveInputs,
    ctx: &MenuContext,
    base: &[InventedEntry],
    cap: usize,
) -> Vec<String> {
    let mut lines = vec![harness::panel_header(
        "invented-menu enrichment (UE-220/UE-400)",
        &[("heuristic entries", base.len()), ("cap setting", cap)],
    )];
    // Risk audit of the heuristic menu itself (UE-220).
    let count_risk = |risk: Risk| base.iter().filter(|e| e.risk == risk).count();
    lines.push(format!(
        "risk mix: {} read-only · {} edits via approval · {} edits + runs \
         via approval; every hint carries its risk label",
        count_risk(Risk::ReadOnly),
        count_risk(Risk::Edit),
        count_risk(Risk::EditAndRun)
    ));
    let invent_more = base
        .iter()
        .any(|e| e.title.to_ascii_lowercase().contains("invent more"));
    lines.push(format!(
        "invent-more entry: {}",
        if invent_more {
            "present — on-demand model path for further tailored actions"
        } else {
            "absent from this context's heuristic menu"
        }
    ));

    let Some(request) = enrichment_request(ctx, base, cap, Risk::ReadOnly) else {
        lines.push("enrichment off: cap setting is 0 for this menu origin".into());
        return lines;
    };
    lines.push(format!(
        "context fingerprint {:016x}; model may add at most {} entr(ies), \
         risk capped at read-only, total cap {}",
        request.fingerprint, request.max_model_entries, request.cap
    ));

    let path = menu_enrichment_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let fingerprint = format!("{:016x}", request.fingerprint);
    let reply = read
        .values
        .iter()
        .rev()
        .find(|row| s(row, "fingerprint") == fingerprint);
    match reply {
        Some(row) => {
            let merged = apply_enrichment(ctx, base.to_vec(), &request, &s(row, "model_lines"));
            let model_added = merged.len().saturating_sub(base.len().min(request.cap));
            lines.push(format!(
                "model reply recorded for this fingerprint: {} entr(ies) after \
                 merge ({} model-added, dedupe/risk/cap enforced)",
                merged.len(),
                model_added
            ));
            for entry in merged.iter().take(MAX_SHOWN) {
                lines.push(format!("  {} · {}", entry.title, entry.hint()));
            }
            if merged.len() > MAX_SHOWN {
                lines.push(format!(
                    "  … {} more entr(ies) not shown",
                    merged.len() - MAX_SHOWN
                ));
            }
        }
        None => {
            lines.push(
                "no model reply recorded for this context yet — heuristic \
                 entries above are the live menu; enrichment merges in when \
                 the agent path records a reply for this fingerprint"
                    .into(),
            );
            for entry in base.iter().take(MAX_SHOWN) {
                lines.push(format!("  {} · {}", entry.title, entry.hint()));
            }
        }
    }
    let stale = read
        .values
        .iter()
        .filter(|row| s(row, "fingerprint") != fingerprint)
        .count();
    if stale > 0 {
        lines.push(format!(
            "{stale} recorded repl(ies) for other contexts ignored — stale \
             suggestions never surface in a moved context"
        ));
    }
    lines.extend(store_note(
        &read,
        &path,
        "the agent/provider path answering an enrichment request and \
         recording it via record_enrichment_reply",
    ));
    lines
}

// ---------- UE-362: RepoContext compile + prompt injection ----------

/// Compile RepoContext claims from live signals: git branch/status,
/// changed files (each with its real status codes as revision),
/// dirty buffers, diagnostics by file, agent-memory decisions,
/// contract states, and transaction states. Facts, decisions, and
/// evidence stay separated; every claim carries provenance.
pub fn compile_repo_context(inputs: &LiveInputs) -> RepoContext {
    let mut context = RepoContext::default();
    match scm::status(&inputs.root) {
        Ok(status) => {
            context.add(
                ClaimKind::Fact,
                format!(
                    "branch {}, {} changed file(s) ({} staged, {} unstaged, \
                     {} untracked, {} conflicted), ahead {}, behind {}",
                    status.branch.as_deref().unwrap_or("detached HEAD"),
                    status.entries.len(),
                    status.staged_count(),
                    status.unstaged_count(),
                    status.untracked_count(),
                    status.conflicted_count(),
                    status.ahead,
                    status.behind
                ),
                None,
            );
            for entry in status.entries.iter().take(MAX_SHOWN) {
                context.add(
                    ClaimKind::Evidence,
                    format!(
                        "working tree change in {} (index {}, worktree {})",
                        entry.path, entry.index, entry.worktree
                    ),
                    Some((
                        entry.path.clone(),
                        format!("{}{}", entry.index, entry.worktree),
                    )),
                );
            }
            if status.entries.len() > MAX_SHOWN {
                context.add(
                    ClaimKind::Evidence,
                    format!(
                        "{} further changed file(s) not itemised",
                        status.entries.len() - MAX_SHOWN
                    ),
                    None,
                );
            }
        }
        Err(err) => {
            context.add(
                ClaimKind::Fact,
                format!("git status unavailable: {err}"),
                None,
            );
        }
    }
    for buffer in inputs.buffers.iter().filter(|b| b.dirty) {
        context.add(
            ClaimKind::Evidence,
            format!(
                "unsaved buffer {} ({} lines, version {})",
                buffer.path, buffer.lines, buffer.version
            ),
            Some((buffer.path.clone(), format!("buffer-v{}", buffer.version))),
        );
    }
    if let Some(active) = inputs.buffers.iter().find(|b| b.active) {
        if !active.path.is_empty() {
            context.add(
                ClaimKind::Fact,
                format!(
                    "active buffer {} lines {}-{} selected",
                    active.path, active.sel_start, active.sel_end
                ),
                Some((active.path.clone(), format!("buffer-v{}", active.version))),
            );
        }
    }
    let mut diag_by_file: BTreeMap<&str, usize> = BTreeMap::new();
    for diag in &inputs.diagnostics {
        *diag_by_file.entry(diag.file.as_str()).or_default() += 1;
    }
    for (file, count) in diag_by_file {
        context.add(
            ClaimKind::Evidence,
            format!("{count} LSP diagnostic(s) in {file}"),
            Some((file.to_string(), "lsp".to_string())),
        );
    }
    for entry in inputs.memory.iter().take(MAX_SHOWN) {
        context.add(
            ClaimKind::Decision,
            format!("agent memory ({}): {}", entry.author, entry.text),
            None,
        );
    }
    for contract in &inputs.contracts {
        context.add(
            ClaimKind::Decision,
            format!(
                "contract {} for {} is {}: {}",
                contract.id,
                contract.agent_id,
                contract.state.title(),
                contract.title
            ),
            None,
        );
    }
    for tx in inputs.transactions.iter().take(MAX_SHOWN) {
        context.add(
            ClaimKind::Evidence,
            format!(
                "edit transaction {} by {} is {:?}: {}",
                tx.id, tx.agent, tx.state, tx.summary
            ),
            None,
        );
    }
    context
}

/// Fingerprint of the compiled claim set, for snapshot dedupe.
fn claims_fingerprint(context: &RepoContext) -> String {
    harness::fnv1a_hex(&context.lines().join("\n"))
}

/// UE-362 panel lines: compiled claims plus the persisted snapshot
/// state. The snapshot appends only when the claim fingerprint
/// changes, so reopening the panel does not duplicate claims or
/// churn the store; it records observed facts, never consent.
pub fn repo_context_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let context = compile_repo_context(inputs);
    let mut lines = context.lines();
    let path = repo_context_claims_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let fingerprint = claims_fingerprint(&context);
    let already = read
        .values
        .iter()
        .any(|row| s(row, "fingerprint") == fingerprint);
    if already {
        lines.push(format!(
            "claim snapshot {fingerprint} already recorded in {} — no duplicate append",
            path.display()
        ));
    } else {
        match harness::append_jsonl(
            &path,
            &serde_json::json!({
                "ts": harness::now_unix(),
                "fingerprint": fingerprint,
                "claims": context.claim_count(),
                "summary": context.summary(),
            }),
        ) {
            Ok(()) => lines.push(format!(
                "claim snapshot {fingerprint} recorded to {} ({} prior snapshot(s))",
                path.display(),
                read.values.len()
            )),
            Err(err) => lines.push(format!("claim snapshot not recorded: {err}")),
        }
    }
    if let Some(line) = harness::malformed_line(&read, &path) {
        lines.push(line);
    }
    lines.push(
        "claims are injected into agent prompts as a RepoContext block \
         (auto-context), budgeted by the context setting"
            .into(),
    );
    lines
}

/// UE-362 prompt injection: the compiled claims as a bounded text
/// block for agent context. Budget is the context-budget setting;
/// truncation is named inside the block, never silent.
pub fn repo_context_prompt_block(inputs: &LiveInputs) -> Option<String> {
    let context = compile_repo_context(inputs);
    if context.claim_count() == 0 {
        return None;
    }
    let budget = if inputs.policy.context_budget_chars > 0 {
        inputs.policy.context_budget_chars
    } else {
        4_000
    };
    let mut block = String::from(
        "RepoContext (compiled from live git/buffer/diagnostic/memory state; \
         facts, decisions, and evidence are labelled and provenance-bearing):\n",
    );
    let mut truncated = 0usize;
    for line in context.lines() {
        if block.len() + line.len() + 1 > budget {
            truncated += 1;
            continue;
        }
        block.push_str(&line);
        block.push('\n');
    }
    if truncated > 0 {
        block.push_str(&format!(
            "[{truncated} claim line(s) omitted at the {budget}-char context budget]\n"
        ));
    }
    Some(block)
}

// ---------- UE-363: PatchProof bundle, live ----------

/// UE-363: verifier-carrying bundle for the working tree, fed from
/// every execution-evidence source that actually ran: git status +
/// diff stat, LSP diagnostics across all open buffers, the last
/// test run's passed/failed counts, trace verification steps,
/// applied/rejected edit transactions, and the accepted-patches
/// ledger. A verification kind with no recorded execution stays
/// missing evidence — it is never seeded as a pass. Policy gates
/// (which kinds the settings require) are named in assumptions.
pub fn patch_proof_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let status = scm::status(&inputs.root);
    let changed: Vec<String> = match &status {
        Ok(status) => status.entries.iter().map(|e| e.path.clone()).collect(),
        Err(_) => Vec::new(),
    };
    let mut proof = PatchProof {
        requirement: "working-tree change".into(),
        files_changed: changed.clone(),
        ..Default::default()
    };

    // Static analysis: diagnostics across ALL open buffers (the old
    // panel counted only the active file). No open buffers = no
    // static evidence at all, named as an assumption.
    if inputs.buffers.is_empty() {
        proof
            .assumptions
            .push("static analysis unknown: no open buffers carry LSP diagnostics".into());
    } else {
        let errors = inputs
            .diagnostics
            .iter()
            .filter(|d| d.severity == 1)
            .count();
        proof.results.push(VerificationResult {
            kind: VerificationKind::StaticAnalysis,
            passed: errors == 0,
            detail: format!(
                "{} diagnostic(s) across {} open buffer(s), {} error(s)",
                inputs.diagnostics.len(),
                inputs.buffers.len(),
                errors
            ),
        });
    }

    // Regression tests: only when a test run actually recorded
    // results. 0/0 means no run, not a pass.
    if inputs.tests_passed + inputs.tests_failed > 0 {
        proof.results.push(VerificationResult {
            kind: VerificationKind::RegressionTests,
            passed: inputs.tests_failed == 0,
            detail: format!(
                "last test run: {} passed, {} failed",
                inputs.tests_passed, inputs.tests_failed
            ),
        });
    } else {
        proof
            .assumptions
            .push("regression tests not run this session — no execution evidence".into());
    }

    // Trace verification steps: real recorded steps, counted.
    let verify_steps: Vec<_> = inputs
        .trace
        .iter()
        .filter(|e| e.kind == TraceEventKind::VerificationStep)
        .collect();
    if !verify_steps.is_empty() {
        let failed = verify_steps
            .iter()
            .filter(|e| {
                let summary = e.summary.to_ascii_lowercase();
                summary.contains("fail") || summary.contains("error")
            })
            .count();
        proof.results.push(VerificationResult {
            kind: VerificationKind::SelfReview,
            passed: failed == 0,
            detail: format!(
                "{} recorded verification step(s) in trace, {} naming failure",
                verify_steps.len(),
                failed
            ),
        });
    }

    // Independent review evidence: applied transactions are
    // human-approved outcomes; rejected ones are named, not hidden.
    let applied = inputs
        .transactions
        .iter()
        .filter(|t| t.state == TxState::Applied)
        .count();
    let rejected = inputs
        .transactions
        .iter()
        .filter(|t| t.state == TxState::Rejected)
        .count();
    if applied + rejected > 0 {
        proof.results.push(VerificationResult {
            kind: VerificationKind::IndependentReview,
            passed: rejected == 0,
            detail: format!(
                "{applied} applied / {rejected} rejected edit transaction(s) \
                 through the approval flow"
            ),
        });
    }

    // Accepted-patches ledger: prior accepted evidence on record.
    let accepted_path = accepted_patches_path(&inputs.root);
    let accepted = harness::read_jsonl(&accepted_path);
    if !accepted.values.is_empty() {
        proof.assumptions.push(format!(
            "{} accepted-patch record(s) in {}",
            accepted.values.len(),
            accepted_path.display()
        ));
    }

    // Policy gates from settings: which evidence classes are
    // required before this bundle may call itself ready.
    let mut required = Vec::new();
    if inputs.policy.verify_regression {
        required.push("regression");
    }
    if inputs.policy.verify_hidden {
        required.push("hidden");
    }
    if inputs.policy.verify_property {
        required.push("property");
    }
    if inputs.policy.verify_mutation {
        required.push("mutation");
    }
    if inputs.policy.verify_static {
        required.push("static");
    }
    if inputs.policy.verify_security {
        required.push("security");
    }
    proof.assumptions.push(format!(
        "verification policy ({}) requires: {}",
        inputs.policy.verification_label,
        if required.is_empty() {
            "no kinds enabled in settings".to_string()
        } else {
            required.join(", ")
        }
    ));
    if inputs.policy.independent_review {
        proof.assumptions.push(format!(
            "independent review required, confidence floor {:.0}%",
            inputs.policy.min_confidence * 100.0
        ));
    }

    let mut lines = Vec::new();
    match &status {
        Ok(status) => lines.push(format!(
            "git: {} · diff stat: {}",
            status.summary(),
            scm::diff_stat(&inputs.root, false)
                .map(|stat| {
                    let stat = stat.trim().to_string();
                    if stat.is_empty() {
                        "no unstaged diff".to_string()
                    } else {
                        stat.lines().last().unwrap_or_default().trim().to_string()
                    }
                })
                .unwrap_or_else(|err| format!("unavailable ({err})"))
        )),
        Err(err) => lines.push(format!("git status unavailable: {err}")),
    }
    if changed.is_empty() {
        lines.push(
            "working tree clean — bundle describes an empty change; \
             evidence below is about the current tree state"
                .into(),
        );
    }
    lines.extend(proof.report().lines().map(str::to_string));
    for gap in proof.missing_evidence() {
        lines.push(format!("  missing: {gap}"));
    }
    lines.push(format!(
        "ready for review: {} (confidence {:.0}%)",
        if proof.ready_for_review() {
            "yes"
        } else {
            "no — missing evidence above is exactly what readiness requires"
        },
        proof.confidence() * 100.0
    ));
    lines.extend(store_note(
        &accepted,
        &accepted_path,
        "accepted patches recording their evidence bundle at acceptance time",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ai_live_orchestration::{
        LiveBuffer, LiveDiagnostic, LiveProvider, OrchestrationPolicy,
    };

    fn policy() -> OrchestrationPolicy {
        OrchestrationPolicy {
            privacy_required: false,
            autonomy_label: "test".into(),
            verification_label: "standard".into(),
            independent_review: true,
            min_confidence: 0.7,
            budget_tokens: 0,
            budget_cost_cents: 500,
            budget_wall_secs: 0,
            trajectory_enabled: true,
            max_patch_oscillations: 3,
            max_steps_since_milestone: 10,
            max_repeated_observations: 3,
            budget_ask_fraction: 0.8,
            context_budget_chars: 4_000,
            contract_deadline_secs: 0,
            stall_secs: 120,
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
    fn live_roster_never_manufactures_heartbeats() {
        let root = temp_root("roster");
        let mut live = inputs(root.clone());
        live.nodes
            .push(AgentNode::new("coder", "Coder", AgentRole::Coder));
        let lines = live_roster_lines_live(&live, 1_000);
        assert!(
            lines.iter().any(|l| l.contains("no live agents")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("NOT eligible")),
            "{lines:?}"
        );
        // A recorded heartbeat makes exactly that agent live.
        record_agent_heartbeat(&root, "coder", "Coder", "coder", "local", "healthy", "idle")
            .unwrap();
        let lines = live_roster_lines_live(&live, harness::now_unix() as i64);
        assert!(
            lines.iter().any(|l| l.contains("eligible for Coder")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn usage_ledger_reads_recorded_calls_and_settings_budget() {
        let root = temp_root("usage");
        let mut live = inputs(root.clone());
        live.providers.push(LiveProvider {
            name: "primary".into(),
            provider: "local".into(),
            model: "qwen".into(),
            read_only: false,
            private: true,
        });
        let lines = usage_ledger_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("no recorded usage")),
            "{lines:?}"
        );
        record_provider_usage(&root, "local/qwen", 100, 50, 0.25, 900, true).unwrap();
        let lines = usage_ledger_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("local/qwen: 1 events")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("budget: $5.00")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn run_economics_counts_recorded_attempts_only() {
        let root = temp_root("econ");
        let live = inputs(root.clone());
        let lines = run_economics_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("attempts: 0 recorded")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("cost: unknown")),
            "{lines:?}"
        );
        record_run_attempt(&root, "semantic-diff", "root").unwrap();
        record_run_outcome(&root, "semantic-diff", "accepted", Some(2.0)).unwrap();
        let lines = run_economics_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("attempts: 1 recorded")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("accepted: 1 = 1 recorded")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn enrichment_applies_only_matching_fingerprint_reply() {
        let root = temp_root("enrich");
        let live = inputs(root.clone());
        let ctx = MenuContext {
            file_name: "main.rs".into(),
            rel_path: "src/main.rs".into(),
            ..Default::default()
        };
        let base = crate::core::ai_menu::generate(&ctx, 8);
        let lines = menu_enrichment_lines_live(&live, &ctx, &base, 8);
        assert!(
            lines.iter().any(|l| l.contains("no model reply recorded")),
            "{lines:?}"
        );
        let request = enrichment_request(&ctx, &base, 8, Risk::ReadOnly).unwrap();
        record_enrichment_reply(
            &root,
            request.fingerprint,
            "Audit the parser boundary | check error paths | edit-and-run",
        )
        .unwrap();
        let lines = menu_enrichment_lines_live(&live, &ctx, &base, 8);
        assert!(
            lines.iter().any(|l| l.contains("model reply recorded")),
            "{lines:?}"
        );
        // Model-armed risk is capped to read-only in the merged menu.
        assert!(
            lines
                .iter()
                .any(|l| l.contains("Audit the parser boundary") && l.contains("read-only")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn repo_context_snapshot_dedupes_and_prompt_block_bounds() {
        let root = temp_root("ctx");
        let mut live = inputs(root.clone());
        live.buffers.push(LiveBuffer {
            path: "src/main.rs".into(),
            dirty: true,
            version: 3,
            lines: 10,
            sel_start: 1,
            sel_end: 2,
            active: true,
            text: String::new(),
        });
        live.diagnostics.push(LiveDiagnostic {
            file: "src/main.rs".into(),
            line: 4,
            severity: 1,
            message: "boom".into(),
        });
        let first = repo_context_lines_live(&live);
        assert!(first.iter().any(|l| l.contains("recorded to")), "{first:?}");
        let second = repo_context_lines_live(&live);
        assert!(
            second.iter().any(|l| l.contains("already recorded")),
            "{second:?}"
        );
        let block = repo_context_prompt_block(&live).unwrap();
        assert!(block.contains("RepoContext"), "{block}");
        assert!(block.len() <= 4_000 + 200, "{}", block.len());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn patch_proof_missing_evidence_is_honest_without_runs() {
        let root = temp_root("proof");
        let live = inputs(root.clone());
        let lines = patch_proof_lines_live(&live);
        assert!(
            lines.iter().any(|l| l.contains("ready for review: no")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|l| l.contains("regression tests not run")),
            "{lines:?}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
