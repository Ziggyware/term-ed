//! Round 37 packet C: live-input adapters for the trajectory /
//! routing spines (UE-405, 425, 443, 444, 463, 464, 484, 503, 504).
//! Their engines in ai_frontier / ai_orchestration / ai_synthesis /
//! ai_assurance / ai_governance / ai_stewardship were fed invented
//! arms and priors, `trace.len() * 250` token estimates, a hardcoded
//! 100_000 budget, a zeroed `local-onnx` provider row, and `&[]`;
//! this module feeds them from real state instead:
//!
//! - the live agent trace (kinds, timestamps, reported tokens/cost),
//!   edit transactions (patch fingerprints), roster + contracts
//!   (budgets actually spent, terminal states), configured providers,
//!   and AI policy settings (token/cost budgets, trajectory
//!   thresholds, budget-ask fraction now change panel outcomes);
//! - persisted ledgers under `<workspace>/.termed/`:
//!   `trajectory-regret-outcomes.jsonl` (one turn outcome per line:
//!   strategy/accepted/cost_cents/tokens/source_id — the regret
//!   recorder harvests terminal contracts and decided transactions
//!   into it, deduplicated by source_id, and execution paths record
//!   deterministic/agentless outcomes through
//!   [`append_regret_outcome`]), `trajectory-escalations.jsonl`
//!   (task/from/to/evidence/extra_cost_cents/accepted, written via
//!   [`append_escalation`]), plus the round-35
//!   `orchestration-provider-outcomes.jsonl` for measured provider
//!   quality.
//!
//! Honesty: an absent ledger is an honest empty state naming the
//! path and what populates it; malformed lines are counted; token
//! totals are sums of *reported* trace tokens (zero means unreported,
//! named as such, never estimated from event counts); the portfolio's
//! neutral 0.5 prior and equal cost weight for unmeasured arms are
//! labelled uninformative, not dressed up as measurements. Nothing
//! here auto-applies an edit or changes a route; panels decide,
//! Michael approves.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_roster::ContractState;
use super::agent_trace::{TraceEvent, TraceEventKind};
use super::ai_assurance::TurnOutcome;
use super::ai_frontier::TrajectoryArm;
use super::ai_governance::TrajectorySignal as RecoverySignal;
use super::ai_live_harness as harness;
use super::ai_live_orchestration::LiveInputs;
use super::ai_orchestration::ProviderStats;
use super::ai_stewardship::{AutonomyEscalation, TrajectoryBudget};
use super::ai_synthesis::{StrategyOutcome, TrajectorySignal};
use super::edit_transactions::TxState;

// ---------- persisted ledgers (.termed/) ----------

pub fn regret_outcomes_path(root: &Path) -> PathBuf {
    harness::store_path(root, "trajectory-regret-outcomes.jsonl")
}
pub fn escalations_path(root: &Path) -> PathBuf {
    harness::store_path(root, "trajectory-escalations.jsonl")
}

/// Writer execution paths record a finished turn's outcome through
/// (deterministic / agentless rungs especially, which leave no
/// contract or transaction for the recorder to harvest).
pub fn append_regret_outcome(
    root: &Path,
    strategy: &str,
    accepted: bool,
    cost_cents: f64,
    tokens: usize,
    source_id: &str,
) -> Result<(), String> {
    harness::append_jsonl(
        &regret_outcomes_path(root),
        &serde_json::json!({
            "strategy": strategy,
            "accepted": accepted,
            "cost_cents": cost_cents,
            "tokens": tokens,
            "source_id": source_id,
            "recorded_unix": harness::now_unix(),
        }),
    )
}

/// Writer routing execution records an autonomy escalation through:
/// every rung up must cite its failure evidence at record time.
pub fn append_escalation(root: &Path, e: &AutonomyEscalation) -> Result<(), String> {
    harness::append_jsonl(
        &escalations_path(root),
        &serde_json::json!({
            "task": e.task,
            "from": e.from,
            "to": e.to,
            "evidence": e.evidence,
            "extra_cost_cents": e.extra_cost_cents,
            "accepted": e.accepted,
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
fn f(row: &Value, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}
fn b(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Canonical autonomy ladder rungs, cheapest first. Ledger rows
/// naming anything else are counted and named, never silently
/// folded into a rung they do not name.
pub const STRATEGIES: [&str; 4] = [
    "deterministic",
    "agentless",
    "single-agent",
    "multi-trajectory",
];

fn canonical_strategy(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "deterministic" => Some("deterministic"),
        "agentless" => Some("agentless"),
        "single" | "single-agent" => Some("single-agent"),
        "multi" | "multi-agent" | "multi-trajectory" => Some("multi-trajectory"),
        _ => None,
    }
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

fn trajectory_gate(inputs: &LiveInputs) -> Option<String> {
    (!inputs.policy.trajectory_enabled).then(|| {
        "trajectory monitor is disabled in settings — signals below are computed \
         for display only and arm no intervention"
            .to_string()
    })
}

// ---------- regret-outcome ledger (UE-405 / 443 / 463 shared) ----------

struct RegretLedger {
    outcomes: Vec<TurnOutcome>,
    source_ids: BTreeSet<String>,
    unknown_strategy: usize,
    read: harness::JsonlRead,
}

fn parse_regret_rows(rows: &[Value]) -> (Vec<TurnOutcome>, BTreeSet<String>, usize) {
    let mut outcomes = Vec::new();
    let mut source_ids = BTreeSet::new();
    let mut unknown = 0usize;
    for row in rows {
        let source = s(row, "source_id");
        if !source.is_empty() {
            source_ids.insert(source);
        }
        match canonical_strategy(&s(row, "strategy")) {
            Some(strategy) => outcomes.push(TurnOutcome {
                strategy: strategy.to_string(),
                accepted: b(row, "accepted"),
                cost_cents: f(row, "cost_cents"),
                tokens: u(row, "tokens") as usize,
            }),
            None => unknown += 1,
        }
    }
    (outcomes, source_ids, unknown)
}

fn read_regret_ledger(root: &Path) -> RegretLedger {
    let read = harness::read_jsonl(&regret_outcomes_path(root));
    let (outcomes, source_ids, unknown_strategy) = parse_regret_rows(&read.values);
    RegretLedger {
        outcomes,
        source_ids,
        unknown_strategy,
        read,
    }
}

fn aggregate_strategy_outcomes(outcomes: &[TurnOutcome]) -> Vec<StrategyOutcome> {
    STRATEGIES
        .iter()
        .filter_map(|strategy| {
            let rows: Vec<&TurnOutcome> = outcomes
                .iter()
                .filter(|o| o.strategy == *strategy)
                .collect();
            (!rows.is_empty()).then(|| StrategyOutcome {
                strategy,
                attempts: rows.len(),
                accepted: rows.iter().filter(|o| o.accepted).count(),
                cost_cents: rows.iter().map(|o| o.cost_cents).sum(),
            })
        })
        .collect()
}

// ---------- trace analysis (UE-444 / 464 / 484 / 504 shared) ----------

struct TraceAnalysis {
    signals: Vec<TrajectorySignal>,
    repeated_max: usize,
    repeated_kinds: usize,
    oscillations: usize,
    patches: usize,
    steps_since_milestone: usize,
    /// Sum of *reported* trace tokens after the last verification
    /// step; 0 with events present means tokens went unreported.
    tokens_since_milestone: u64,
    tokens_reported: bool,
    last_milestone_ms: Option<u64>,
    milestones: Vec<String>,
    permission_denied: usize,
    delegations: usize,
    model_routes: usize,
    errors: usize,
}

fn observe_key(event: &TraceEvent) -> String {
    let detail = event
        .tool
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(event.summary.trim());
    let detail: String = detail.chars().take(80).collect();
    format!("{}: {detail}", event.kind.label())
}

fn analyze_trace(inputs: &LiveInputs) -> TraceAnalysis {
    // Merge trace events and edit transactions chronologically:
    // a transaction is a patch, fingerprinted by summary + files so
    // an A->B->A re-application is visible as oscillation.
    let mut timed: Vec<(u64, u64, TrajectorySignal)> = Vec::new();
    let mut milestones = Vec::new();
    let mut last_milestone_ms = None;
    let (mut denied, mut delegations, mut routes, mut errors) = (0, 0, 0, 0);
    for event in &inputs.trace {
        match event.kind {
            TraceEventKind::VerificationStep => {
                last_milestone_ms = Some(event.unix_ms);
                milestones.push(if event.summary.trim().is_empty() {
                    format!("#{} verification step", event.seq)
                } else {
                    event.summary.trim().to_string()
                });
                timed.push((
                    event.unix_ms,
                    event.seq,
                    TrajectorySignal::VerifiedMilestone,
                ));
            }
            TraceEventKind::TurnStarted | TraceEventKind::TurnEnded => {}
            kind => {
                match kind {
                    TraceEventKind::PermissionDenied => denied += 1,
                    TraceEventKind::Delegation => delegations += 1,
                    TraceEventKind::ModelRouted => routes += 1,
                    TraceEventKind::Error => errors += 1,
                    _ => {}
                }
                timed.push((
                    event.unix_ms,
                    event.seq,
                    TrajectorySignal::Observe(observe_key(event)),
                ));
            }
        }
    }
    for (i, tx) in inputs.transactions.iter().enumerate() {
        let fingerprint = harness::fnv1a_hex(&format!("{}|{}", tx.summary, tx.files.join(",")));
        timed.push((
            tx.created_ms,
            u64::MAX / 2 + i as u64,
            TrajectorySignal::Patch(fingerprint),
        ));
    }
    timed.sort_by_key(|(ms, order, _)| (*ms, *order));
    let signals: Vec<TrajectorySignal> = timed.into_iter().map(|(_, _, s)| s).collect();

    let mut obs_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut patches: Vec<&str> = Vec::new();
    let mut steps_since = 0usize;
    for signal in &signals {
        match signal {
            TrajectorySignal::Observe(k) => {
                *obs_counts.entry(k.as_str()).or_default() += 1;
                steps_since += 1;
            }
            TrajectorySignal::Patch(p) => {
                patches.push(p.as_str());
                steps_since += 1;
            }
            TrajectorySignal::VerifiedMilestone => steps_since = 0,
        }
    }
    let oscillations = patches
        .windows(3)
        .filter(|w| w[0] == w[2] && w[0] != w[1])
        .count();
    let tokens_since: u64 = inputs
        .trace
        .iter()
        .filter(|e| last_milestone_ms.map_or(true, |ms| e.unix_ms > ms))
        .map(|e| e.tokens)
        .sum();
    TraceAnalysis {
        repeated_max: obs_counts.values().copied().max().unwrap_or(0),
        repeated_kinds: obs_counts.values().filter(|n| **n >= 3).count(),
        oscillations,
        patches: patches.len(),
        steps_since_milestone: steps_since,
        tokens_since_milestone: tokens_since,
        tokens_reported: inputs.trace.iter().any(|e| e.tokens > 0),
        last_milestone_ms,
        milestones,
        permission_denied: denied,
        delegations,
        model_routes: routes,
        errors,
        signals,
    }
}

fn tokens_per_minute(tokens: u64, span_ms: u64) -> u64 {
    if tokens == 0 || span_ms < 60_000 {
        0
    } else {
        tokens.saturating_mul(60_000) / span_ms
    }
}

// ---------- UE-405 multi-trajectory portfolio ----------

/// Portfolio arms measured from the regret-outcome ledger: attempts,
/// successes and mean cost per attempt are recorded outcomes; an arm
/// with no outcomes keeps a labelled neutral prior and equal cost
/// weight. The budget split is the settings cost budget.
pub fn trajectory_portfolio_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_regret_ledger(&inputs.root);
    let mut lines = vec![harness::panel_header(
        "trajectory portfolio (measured arms)",
        &[
            ("recorded outcomes", ledger.outcomes.len()),
            ("trace events", inputs.trace.len()),
        ],
    )];
    if let Some(gate) = trajectory_gate(inputs) {
        lines.push(gate);
    }
    let arms: Vec<TrajectoryArm> = STRATEGIES
        .iter()
        .map(|strategy| {
            let rows: Vec<&TurnOutcome> = ledger
                .outcomes
                .iter()
                .filter(|o| o.strategy == *strategy)
                .collect();
            let mean_cost = if rows.is_empty() {
                None
            } else {
                Some(rows.iter().map(|o| o.cost_cents).sum::<f64>() / rows.len() as f64)
            };
            lines.push(match mean_cost {
                Some(cost) => format!(
                    "  {strategy}: {} attempt(s), {} accepted, mean {cost:.1}c/attempt (measured)",
                    rows.len(),
                    rows.iter().filter(|o| o.accepted).count()
                ),
                None => format!(
                    "  {strategy}: no recorded outcome — neutral 0.5 prior, equal cost \
                     weight (uninformative, not a measurement)"
                ),
            });
            TrajectoryArm {
                strategy: strategy.to_string(),
                prior_success: 0.5,
                // Unmeasured arms get equal weight; a measured arm
                // with zero recorded cost (local/deterministic) is
                // floored so value density stays finite, and named.
                cost_per_attempt: mean_cost.filter(|c| *c > 0.0).unwrap_or(1.0),
                attempts: rows.len() as u32,
                successes: rows.iter().filter(|o| o.accepted).count() as u32,
            }
        })
        .collect();
    let budget = inputs.policy.budget_cost_cents as f64;
    if budget <= 0.0 {
        lines.push(
            "no cost budget configured in settings (budget_cost_cents = 0) — \
             shares below split a zero budget; set a budget to price the split"
                .into(),
        );
    } else {
        lines.push(format!(
            "splitting the settings cost budget of {budget:.0}c (autonomy: {})",
            inputs.policy.autonomy_label
        ));
    }
    lines.extend(super::ai_frontier::portfolio_lines(&arms, budget));
    if ledger.unknown_strategy > 0 {
        lines.push(format!(
            "⚠ {} ledger row(s) name a strategy off the ladder — excluded, not folded in",
            ledger.unknown_strategy
        ));
    }
    lines.push(ledger_note(
        &regret_outcomes_path(&inputs.root),
        &ledger.read,
        "the regret outcome recorder harvests terminal contracts/transactions; \
         deterministic/agentless turns record through append_regret_outcome",
    ));
    lines
}

// ---------- UE-444 trajectory oscillation ----------

/// Oscillation over the real trace + transaction patches, judged
/// against the settings trajectory thresholds.
pub fn trajectory_oscillation_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let analysis = analyze_trace(inputs);
    let mut lines = vec![harness::panel_header(
        "trajectory oscillation (live trace)",
        &[
            ("trace events", inputs.trace.len()),
            ("patches", analysis.patches),
            ("dropped trace events", inputs.trace_dropped as usize),
        ],
    )];
    if let Some(gate) = trajectory_gate(inputs) {
        lines.push(gate);
    }
    if inputs.trace.is_empty() && inputs.transactions.is_empty() {
        lines.push(
            "no agent trace or edit transactions this session — oscillation has \
             nothing to measure yet; run an agent turn and reopen"
                .into(),
        );
        return lines;
    }
    lines.extend(super::ai_synthesis::oscillation_lines(&analysis.signals));
    let p = &inputs.policy;
    lines.push(format!(
        "settings thresholds: max {} patch oscillation(s) — observed {}; \
         max {} repeated observation(s) — worst {}; \
         max {} step(s) since milestone — observed {}",
        p.max_patch_oscillations,
        analysis.oscillations,
        p.max_repeated_observations,
        analysis.repeated_max,
        p.max_steps_since_milestone,
        analysis.steps_since_milestone
    ));
    if analysis.oscillations > p.max_patch_oscillations as usize
        || analysis.repeated_max > p.max_repeated_observations as usize
        || analysis.steps_since_milestone > p.max_steps_since_milestone as usize
    {
        lines.push(
            "⚠ a settings trajectory threshold is exceeded — intervention above is \
             armed, not advisory"
                .into(),
        );
    }
    lines
}

// ---------- UE-464 verified-milestone clock ----------

/// Elapsed time and reported tokens since the last verification
/// step in the trace, against the settings token budget.
pub fn milestone_clock_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let analysis = analyze_trace(inputs);
    let now_ms = harness::now_unix().saturating_mul(1000);
    let (anchor_ms, anchor_label) = match analysis.last_milestone_ms {
        Some(ms) => (ms, "last verified milestone"),
        None => (
            inputs.trace.first().map(|e| e.unix_ms).unwrap_or(now_ms),
            "trajectory start (no verified milestone recorded)",
        ),
    };
    let elapsed_secs = now_ms.saturating_sub(anchor_ms) / 1000;
    let mut milestones = analysis.milestones.clone();
    if inputs.tests_passed + inputs.tests_failed > 0 {
        milestones.push(format!(
            "last test run: {} passed, {} failed",
            inputs.tests_passed, inputs.tests_failed
        ));
    }
    let mut lines = vec![harness::panel_header(
        "verified-milestone clock (live trace)",
        &[
            ("trace events", inputs.trace.len()),
            ("verified milestones", analysis.milestones.len()),
            ("steps since milestone", analysis.steps_since_milestone),
        ],
    )];
    if let Some(gate) = trajectory_gate(inputs) {
        lines.push(gate);
    }
    lines.push(format!("clock anchored at {anchor_label}"));
    if !analysis.tokens_reported && !inputs.trace.is_empty() {
        lines.push(
            "trace events report no token counts — token burn below is 0 because it \
             is unreported, not because nothing was spent"
                .into(),
        );
    }
    if inputs.policy.budget_tokens == 0 {
        lines.push(
            "no token budget configured in settings (budget_tokens = 0) — burn \
             percentage cannot be priced"
                .into(),
        );
    }
    lines.extend(super::ai_assurance::milestone_clock_lines(
        elapsed_secs,
        analysis.tokens_since_milestone as usize,
        inputs.policy.budget_tokens as usize,
        &milestones,
    ));
    if analysis.steps_since_milestone > inputs.policy.max_steps_since_milestone as usize {
        lines.push(format!(
            "⚠ {} step(s) since milestone exceeds the settings limit of {}",
            analysis.steps_since_milestone, inputs.policy.max_steps_since_milestone
        ));
    }
    lines
}

// ---------- UE-484 trajectory recovery planner ----------

/// Recovery signals derived from the trace, diagnostics and
/// contracts — only distress that actually occurred is signalled.
pub fn trajectory_recovery_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let analysis = analyze_trace(inputs);
    let tokens = analysis.tokens_since_milestone;
    let mut signals: Vec<RecoverySignal> = Vec::new();
    if analysis.repeated_kinds > 0 {
        signals.push(RecoverySignal {
            kind: "repeated-observation".into(),
            count: analysis.repeated_kinds,
            tokens_since_milestone: tokens,
        });
    }
    if analysis.oscillations > 0 {
        signals.push(RecoverySignal {
            kind: "patch-oscillation".into(),
            count: analysis.oscillations,
            tokens_since_milestone: tokens,
        });
    }
    let dirty_with_diagnostics = inputs
        .buffers
        .iter()
        .filter(|buf| buf.dirty && inputs.diagnostics.iter().any(|d| d.file == buf.path))
        .count();
    if dirty_with_diagnostics > 0 {
        signals.push(RecoverySignal {
            kind: "stale-context".into(),
            count: dirty_with_diagnostics,
            tokens_since_milestone: tokens,
        });
    }
    if analysis.last_milestone_ms.is_none() && analysis.steps_since_milestone > 0 {
        signals.push(RecoverySignal {
            kind: "unverified-milestone".into(),
            count: analysis.steps_since_milestone,
            tokens_since_milestone: tokens,
        });
    }
    let breached = inputs
        .contracts
        .iter()
        .filter(|c| matches!(c.state, ContractState::Breached(_)))
        .count();
    if breached + analysis.permission_denied > 0 {
        signals.push(RecoverySignal {
            kind: "scope-drift".into(),
            count: breached + analysis.permission_denied,
            tokens_since_milestone: tokens,
        });
    }
    let mut lines = vec![harness::panel_header(
        "trajectory recovery (live signals)",
        &[
            ("trace events", inputs.trace.len()),
            ("diagnostics", inputs.diagnostics.len()),
            ("contracts", inputs.contracts.len()),
        ],
    )];
    if let Some(gate) = trajectory_gate(inputs) {
        lines.push(gate);
    }
    lines.push(format!(
        "signal sources: {} repeated kind(s), {} oscillation(s), {} dirty buffer(s) \
         carrying diagnostics, {} breached contract(s), {} permission denial(s), \
         {} error event(s)",
        analysis.repeated_kinds,
        analysis.oscillations,
        dirty_with_diagnostics,
        breached,
        analysis.permission_denied,
        analysis.errors
    ));
    if !analysis.tokens_reported && !inputs.trace.is_empty() {
        lines.push(
            "token burn is unreported by the trace — budget pressure below reads \
             0 tokens and understates the trajectory"
                .into(),
        );
    }
    lines.extend(super::ai_governance::trajectory_recovery_lines(
        &signals,
        inputs.policy.budget_tokens,
    ));
    lines
}

// ---------- UE-504 trajectory budget governor ----------

/// One governed trajectory per contract (its own budget and spend),
/// or the root trajectory against the settings budget when no
/// contract exists. Burn rate is reported tokens over trace span.
pub fn trajectory_budget_governor_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let analysis = analyze_trace(inputs);
    let span_ms = match (inputs.trace.first(), inputs.trace.last()) {
        (Some(first), Some(last)) => last.unix_ms.saturating_sub(first.unix_ms),
        _ => 0,
    };
    let mut budgets: Vec<TrajectoryBudget> = inputs
        .contracts
        .iter()
        .map(|contract| {
            let agent_events: Vec<&TraceEvent> = inputs
                .trace
                .iter()
                .filter(|e| e.agent_id == contract.agent_id)
                .collect();
            let agent_tokens: u64 = agent_events.iter().map(|e| e.tokens).sum();
            let agent_span = match (agent_events.first(), agent_events.last()) {
                (Some(first), Some(last)) => last.unix_ms.saturating_sub(first.unix_ms),
                _ => 0,
            };
            TrajectoryBudget {
                task: format!("{} ({})", contract.title, contract.state.title()),
                budget_tokens: if contract.budget.max_tokens > 0 {
                    contract.budget.max_tokens
                } else {
                    inputs.policy.budget_tokens
                },
                used_tokens: contract.budget.used_tokens,
                tokens_per_minute: tokens_per_minute(agent_tokens, agent_span),
                verified_milestones: agent_events
                    .iter()
                    .filter(|e| e.kind == TraceEventKind::VerificationStep)
                    .count(),
            }
        })
        .collect();
    if budgets.is_empty() {
        budgets.push(TrajectoryBudget {
            task: "root agent trajectory (settings budget)".into(),
            budget_tokens: inputs.policy.budget_tokens,
            used_tokens: inputs.trace.iter().map(|e| e.tokens).sum(),
            tokens_per_minute: tokens_per_minute(
                inputs.trace.iter().map(|e| e.tokens).sum(),
                span_ms,
            ),
            verified_milestones: analysis.milestones.len(),
        });
    }
    let mut lines = vec![harness::panel_header(
        "trajectory budget governor (live budgets)",
        &[
            ("contracts", inputs.contracts.len()),
            ("trace events", inputs.trace.len()),
        ],
    )];
    if let Some(gate) = trajectory_gate(inputs) {
        lines.push(gate);
    }
    if !analysis.tokens_reported && !inputs.trace.is_empty() {
        lines.push(
            "trace token counts are unreported — used/burn figures read 0 and the \
             governor can only enforce declared contract spend"
                .into(),
        );
    }
    lines.extend(super::ai_stewardship::trajectory_budget_lines(&budgets));
    // The settings ask-fraction arms an earlier human checkpoint
    // than the engine's fixed 90% ASK rung.
    let ask = inputs.policy.budget_ask_fraction;
    if ask > 0.0 && ask < 1.0 {
        for budget in &budgets {
            if budget.budget_tokens > 0
                && budget.used_tokens as f64 / budget.budget_tokens as f64 >= ask
            {
                lines.push(format!(
                    "⚠ {} crossed the settings budget-ask fraction ({:.0}%) — human \
                     checkpoint armed before the governor's ASK rung",
                    budget.task,
                    ask * 100.0
                ));
            }
        }
    }
    lines
}

// ---------- UE-425 measured provider quality ----------

fn ewma_success(outcomes: &[bool], alpha: f64) -> f64 {
    let mut ewma: Option<f64> = None;
    for accepted in outcomes {
        let value = if *accepted { 1.0 } else { 0.0 };
        ewma = Some(match ewma {
            None => value,
            Some(prev) => alpha * value + (1.0 - alpha) * prev,
        });
    }
    ewma.unwrap_or(0.0)
}

/// Provider quality measured from the round-35 provider-outcomes
/// ledger (EWMA over recorded order, Wilson bound in the engine);
/// configured providers with no outcome are named unmeasured.
pub fn provider_quality_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = super::ai_live_orchestration::provider_outcomes_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    // provider -> (outcomes in recorded order, total cost cents)
    let mut by_provider: BTreeMap<String, (Vec<bool>, f64)> = BTreeMap::new();
    for row in &read.values {
        let provider = s(row, "provider");
        if provider.is_empty() {
            continue;
        }
        let entry = by_provider.entry(provider).or_default();
        entry.0.push(b(row, "accepted"));
        entry.1 += f(row, "cost_cents");
    }
    let mut lines = vec![harness::panel_header(
        "measured provider quality (recorded outcomes)",
        &[
            ("configured providers", inputs.providers.len()),
            ("providers with outcomes", by_provider.len()),
        ],
    )];
    let mut measured_keys: BTreeSet<String> = BTreeSet::new();
    for provider in &inputs.providers {
        let key = [
            provider.name.clone(),
            format!("{}/{}", provider.provider, provider.model),
        ]
        .into_iter()
        .find(|k| by_provider.contains_key(k));
        match key {
            Some(key) => {
                measured_keys.insert(key.clone());
                let (outcomes, cost) = &by_provider[&key];
                let accepted = outcomes.iter().filter(|a| **a).count() as u64;
                lines.push(format!(
                    "  {}",
                    ProviderStats {
                        provider: format!(
                            "{} ({}/{}{})",
                            provider.name,
                            provider.provider,
                            provider.model,
                            if provider.private { ", local" } else { "" }
                        ),
                        attempts: outcomes.len() as u64,
                        accepted,
                        ewma_success: ewma_success(outcomes, 0.3),
                        cost_per_accepted_cents: if accepted > 0 {
                            cost / accepted as f64
                        } else {
                            0.0
                        },
                    }
                    .lines()
                ));
                if accepted == 0 {
                    lines.push("    cost per accepted is unknown — no accepted outcome yet".into());
                }
            }
            None => lines.push(format!(
                "  {} ({}/{}): quality unknown — no recorded outcome, no prior shown as data",
                provider.name, provider.provider, provider.model
            )),
        }
    }
    // Outcomes recorded under a provider no longer configured still
    // count as evidence; name them rather than dropping them.
    for (provider, (outcomes, cost)) in &by_provider {
        if measured_keys.contains(provider) {
            continue;
        }
        let accepted = outcomes.iter().filter(|a| **a).count() as u64;
        lines.push(format!(
            "  {} (not currently configured)",
            ProviderStats {
                provider: provider.clone(),
                attempts: outcomes.len() as u64,
                accepted,
                ewma_success: ewma_success(outcomes, 0.3),
                cost_per_accepted_cents: if accepted > 0 {
                    cost / accepted as f64
                } else {
                    0.0
                },
            }
            .lines()
        ));
    }
    if inputs.policy.privacy_required {
        lines.push(
            "privacy posture from settings: primary provider is local — cloud \
             quality rows inform, they do not route"
                .into(),
        );
    }
    lines.push("EWMA alpha 0.3 over recorded order; Wilson lower bound in each row".into());
    lines.push(ledger_note(
        &path,
        &read,
        "finished turns record provider outcomes (provider/accepted/latency_ms/cost_cents)",
    ));
    lines
}

// ---------- UE-443 autonomy regret ledger ----------

/// Cost per accepted artifact by strategy, aggregated from the
/// regret-outcome ledger the recorder maintains.
pub fn autonomy_regret_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let ledger = read_regret_ledger(&inputs.root);
    let mut lines = vec![harness::panel_header(
        "autonomy regret (recorded outcomes)",
        &[
            ("recorded outcomes", ledger.outcomes.len()),
            ("contracts", inputs.contracts.len()),
            ("transactions", inputs.transactions.len()),
        ],
    )];
    lines.push(format!(
        "current autonomy posture from settings: {}",
        inputs.policy.autonomy_label
    ));
    if ledger.outcomes.is_empty() {
        lines.extend(harness::empty_state(
            "regret outcomes",
            &regret_outcomes_path(&inputs.root),
            "opening the regret outcome recorder harvests terminal contracts and \
             decided transactions; deterministic/agentless turns record through \
             append_regret_outcome",
        ));
    } else {
        lines.extend(super::ai_synthesis::autonomy_regret_lines(
            &aggregate_strategy_outcomes(&ledger.outcomes),
        ));
    }
    if ledger.unknown_strategy > 0 {
        lines.push(format!(
            "⚠ {} ledger row(s) name a strategy off the ladder — excluded, not folded in",
            ledger.unknown_strategy
        ));
    }
    lines.push(ledger_note(
        &regret_outcomes_path(&inputs.root),
        &ledger.read,
        "the regret outcome recorder maintains this ledger",
    ));
    lines
}

// ---------- UE-463 regret outcome recorder ----------

/// Strategy classification from observable delegation shape only:
/// work done while other contracts run in parallel is a
/// multi-trajectory outcome; a lone contract/transaction is
/// single-agent. Deterministic/agentless outcomes leave no contract
/// and arrive through [`append_regret_outcome`] instead.
fn classify_strategy(parallel_contracts: usize) -> &'static str {
    if parallel_contracts > 1 {
        "multi-trajectory"
    } else {
        "single-agent"
    }
}

/// Recorder: opening this panel harvests terminal contracts
/// (fulfilled = accepted; rejected/breached = not) and decided
/// transactions (applied = accepted; rejected/rolled-back = not)
/// into the regret ledger, deduplicated by source_id, then prices
/// the recorded outcomes. Cost/tokens are the contract's declared
/// spend; transaction cost is unrecorded and stays 0, named below.
pub fn regret_outcome_recorder_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = regret_outcomes_path(&inputs.root);
    let before = read_regret_ledger(&inputs.root);
    let strategy = classify_strategy(inputs.contracts.len());
    let mut harvested = 0usize;
    let mut harvest_errors: Vec<String> = Vec::new();
    let mut record = |source_id: String, accepted: bool, cost: f64, tokens: usize| {
        if before.source_ids.contains(&source_id) {
            return;
        }
        match append_regret_outcome(&inputs.root, strategy, accepted, cost, tokens, &source_id) {
            Ok(()) => harvested += 1,
            Err(e) => harvest_errors.push(e),
        }
    };
    for contract in &inputs.contracts {
        let accepted = match contract.state {
            ContractState::Fulfilled => Some(true),
            ContractState::Rejected(_) | ContractState::Breached(_) => Some(false),
            _ => None,
        };
        if let Some(accepted) = accepted {
            record(
                format!("contract:{}", contract.id),
                accepted,
                contract.budget.used_cost_cents as f64,
                contract.budget.used_tokens as usize,
            );
        }
    }
    for tx in &inputs.transactions {
        let accepted = match tx.state {
            TxState::Applied => Some(true),
            TxState::Rejected | TxState::RolledBack => Some(false),
            TxState::Proposed | TxState::Approved => None,
        };
        if let Some(accepted) = accepted {
            record(format!("transaction:{}", tx.id), accepted, 0.0, 0);
        }
    }
    let ledger = read_regret_ledger(&inputs.root);
    let mut lines = vec![harness::panel_header(
        "regret outcome recorder (harvest + price)",
        &[
            ("recorded outcomes", ledger.outcomes.len()),
            ("harvested this open", harvested),
            ("contracts", inputs.contracts.len()),
            ("transactions", inputs.transactions.len()),
        ],
    )];
    lines.push(format!(
        "harvest classification: '{strategy}' from {} contract(s) in the roster — \
         deterministic/agentless outcomes record through append_regret_outcome",
        inputs.contracts.len()
    ));
    lines.push(
        "transaction outcomes carry no recorded cost/tokens (0) — cost-per-accepted \
         understates until execution paths record spend"
            .into(),
    );
    for error in &harvest_errors {
        lines.push(format!("⚠ harvest append failed: {error}"));
    }
    if ledger.outcomes.is_empty() {
        lines.extend(harness::empty_state(
            "turn outcomes",
            &path,
            "terminal contracts and decided transactions are harvested on open; \
             none exist yet",
        ));
    } else {
        lines.extend(super::ai_assurance::regret_outcome_lines(&ledger.outcomes));
    }
    if ledger.unknown_strategy > 0 {
        lines.push(format!(
            "⚠ {} ledger row(s) name a strategy off the ladder — excluded, not folded in",
            ledger.unknown_strategy
        ));
    }
    lines.push(ledger_note(
        &path,
        &ledger.read,
        "this recorder maintains the ledger",
    ));
    lines
}

// ---------- UE-503 autonomy escalation audit ----------

/// Escalations audited from the escalations ledger; live delegation
/// and model-routing trace events are named as unaudited candidates
/// because the trace does not carry from/to/evidence/accepted.
pub fn autonomy_escalation_audit_lines_live(inputs: &LiveInputs) -> Vec<String> {
    let path = escalations_path(&inputs.root);
    let read = harness::read_jsonl(&path);
    let escalations: Vec<AutonomyEscalation> = read
        .values
        .iter()
        .map(|row| AutonomyEscalation {
            task: s(row, "task"),
            from: s(row, "from"),
            to: s(row, "to"),
            evidence: s(row, "evidence"),
            extra_cost_cents: u(row, "extra_cost_cents"),
            accepted: b(row, "accepted"),
        })
        .collect();
    let analysis = analyze_trace(inputs);
    let mut lines = vec![harness::panel_header(
        "autonomy escalation audit (recorded escalations)",
        &[
            ("recorded escalations", escalations.len()),
            ("delegation events", analysis.delegations),
            ("model-routed events", analysis.model_routes),
        ],
    )];
    lines.push(format!(
        "current autonomy posture from settings: {}",
        inputs.policy.autonomy_label
    ));
    if escalations.is_empty() {
        lines.extend(harness::empty_state(
            "recorded escalations",
            &path,
            "routing execution records each rung up (task/from/to/evidence/\
             extra_cost_cents/accepted) through append_escalation",
        ));
    } else {
        lines.extend(super::ai_stewardship::autonomy_escalation_lines(
            &escalations,
        ));
    }
    if analysis.delegations + analysis.model_routes > 0 {
        lines.push(format!(
            "⚠ {} delegation / {} model-routed trace event(s) are unaudited — the \
             trace carries no from/to/evidence/accepted, so they are named here \
             instead of being priced on invented fields",
            analysis.delegations, analysis.model_routes
        ));
    }
    lines.push(ledger_note(
        &path,
        &read,
        "append_escalation records escalations at routing time",
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_strategy_maps_aliases_and_rejects_unknown() {
        assert_eq!(canonical_strategy(" Single "), Some("single-agent"));
        assert_eq!(canonical_strategy("multi"), Some("multi-trajectory"));
        assert_eq!(canonical_strategy("deterministic"), Some("deterministic"));
        assert_eq!(canonical_strategy("balanced"), None);
        assert_eq!(canonical_strategy(""), None);
    }

    #[test]
    fn regret_rows_parse_and_count_unknown_strategies() {
        let rows = vec![
            serde_json::json!({"strategy":"agentless","accepted":true,"cost_cents":12.5,"tokens":900,"source_id":"t1"}),
            serde_json::json!({"strategy":"mystery","accepted":true,"cost_cents":1.0,"tokens":1}),
            serde_json::json!({"strategy":"single-agent","accepted":false,"cost_cents":40.0,"tokens":2000,"source_id":"contract:c1"}),
        ];
        let (outcomes, source_ids, unknown) = parse_regret_rows(&rows);
        assert_eq!(outcomes.len(), 2);
        assert_eq!(unknown, 1);
        assert!(source_ids.contains("contract:c1"));
        let aggregated = aggregate_strategy_outcomes(&outcomes);
        assert_eq!(aggregated.len(), 2);
        assert_eq!(aggregated[0].strategy, "agentless");
        assert_eq!(aggregated[0].accepted, 1);
        assert_eq!(aggregated[1].attempts, 1);
        assert_eq!(aggregated[1].accepted, 0);
    }

    #[test]
    fn ewma_weights_recent_outcomes() {
        assert_eq!(ewma_success(&[], 0.3), 0.0);
        assert!((ewma_success(&[true], 0.3) - 1.0).abs() < 1e-9);
        // Recent failure drags below the plain 2/3 rate.
        assert!(ewma_success(&[true, true, false], 0.3) < 2.0 / 3.0);
        assert!(ewma_success(&[false, true, true], 0.3) > ewma_success(&[true, true, false], 0.3));
    }

    #[test]
    fn tokens_per_minute_needs_a_real_span() {
        assert_eq!(tokens_per_minute(0, 600_000), 0);
        assert_eq!(tokens_per_minute(5_000, 30_000), 0);
        assert_eq!(tokens_per_minute(6_000, 120_000), 3_000);
    }

    #[test]
    fn classify_strategy_uses_parallel_shape_only() {
        assert_eq!(classify_strategy(0), "single-agent");
        assert_eq!(classify_strategy(1), "single-agent");
        assert_eq!(classify_strategy(3), "multi-trajectory");
    }

    #[test]
    fn observe_key_prefers_tool_name() {
        let event = TraceEvent {
            seq: 1,
            unix_ms: 0,
            agent_id: "root".into(),
            kind: TraceEventKind::ToolCall,
            summary: "reading things".into(),
            tool: Some("read_file".into()),
            tokens: 0,
            cost_cents: 0,
            latency_ms: 0,
        };
        assert_eq!(observe_key(&event), "tool call: read_file");
    }
}
