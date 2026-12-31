//! Agent observability + capability routing (UE-360).
//!
//! Shared-core model behind the agent trace panel both surfaces render:
//! every agent turn leaves a chronological, replayable trail (reasoning,
//! tool calls, permission decisions, delegations, routing, verification,
//! errors) with token / cost / latency accounting, and every subtask
//! routes to the best model/agent under an explicit policy with auditable
//! rejection reasons. std-only, no IO, no clock reads (callers pass
//! `unix_ms`), nothing panics on user data, counters saturate, and the
//! trace is a bounded ring buffer — observability must never become the
//! memory problem it exists to diagnose.

use std::collections::VecDeque;

/// Default ring-buffer capacity (events retained) for a [`TraceLog`].
pub const DEFAULT_TRACE_CAPACITY: usize = 4096;

/// Format integer cents as dollars: `1234 -> "$12.34"`, `5 -> "$0.05"`.
pub fn format_cents(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

// Trace events
/// What happened, in agent-turn terms. Deliberately closed: a new kind
/// of agent activity is a new variant, so both surfaces render it together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TraceEventKind {
    TurnStarted,
    ReasoningSummary,
    ToolCall,
    ToolResult,
    PermissionRequested,
    PermissionGranted,
    PermissionDenied,
    Delegation,
    ModelRouted,
    VerificationStep,
    TurnEnded,
    Error,
}

impl TraceEventKind {
    pub fn label(self) -> &'static str {
        match self {
            TraceEventKind::TurnStarted => "turn started",
            TraceEventKind::ReasoningSummary => "reasoning",
            TraceEventKind::ToolCall => "tool call",
            TraceEventKind::ToolResult => "tool result",
            TraceEventKind::PermissionRequested => "permission requested",
            TraceEventKind::PermissionGranted => "permission granted",
            TraceEventKind::PermissionDenied => "permission denied",
            TraceEventKind::Delegation => "delegation",
            TraceEventKind::ModelRouted => "model routed",
            TraceEventKind::VerificationStep => "verification",
            TraceEventKind::TurnEnded => "turn ended",
            TraceEventKind::Error => "error",
        }
    }

    pub fn all() -> [TraceEventKind; 12] {
        use TraceEventKind::*;
        [
            TurnStarted,
            ReasoningSummary,
            ToolCall,
            ToolResult,
            PermissionRequested,
            PermissionGranted,
            PermissionDenied,
            Delegation,
            ModelRouted,
            VerificationStep,
            TurnEnded,
            Error,
        ]
    }

    pub fn is_turn_boundary(self) -> bool {
        matches!(
            self,
            TraceEventKind::TurnStarted | TraceEventKind::TurnEnded
        )
    }
}

/// One recorded agent event. `seq` (assigned by [`TraceLog::record`]) is
/// monotonic for the log's life, so gaps honestly show dropped history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEvent {
    pub seq: u64,
    pub unix_ms: u64,
    pub agent_id: String,
    pub kind: TraceEventKind,
    pub summary: String,
    /// Tool name for `ToolCall` / `ToolResult`; `None` otherwise.
    pub tool: Option<String>,
    pub tokens: u64,
    pub cost_cents: u64,
    pub latency_ms: u64,
}

impl TraceEvent {
    /// One rendered line: `#seq [agent] kind: summary (tool) · stats`.
    /// Zero-valued stats are omitted so quiet events stay quiet.
    pub fn line(&self) -> String {
        let mut out = format!("#{} [{}] {}", self.seq, self.agent_id, self.kind.label());
        if !self.summary.trim().is_empty() {
            out.push_str(": ");
            out.push_str(self.summary.trim());
        }
        if let Some(tool) = &self.tool {
            if !tool.trim().is_empty() {
                out.push_str(&format!(" ({})", tool.trim()));
            }
        }
        let mut stats: Vec<String> = Vec::new();
        if self.tokens > 0 {
            stats.push(format!("{} tok", self.tokens));
        }
        if self.cost_cents > 0 {
            stats.push(format_cents(self.cost_cents));
        }
        if self.latency_ms > 0 {
            stats.push(format!("{}ms", self.latency_ms));
        }
        if !stats.is_empty() {
            out.push_str(" · ");
            out.push_str(&stats.join(" · "));
        }
        out
    }
}

// Turn summaries, totals, tool latency
/// One agent turn, grouped between its `TurnStarted` / `TurnEnded`
/// events (see [`TraceLog::turn_summaries`] for the grouping rules).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub agent_id: String,
    pub started_ms: u64,
    /// `None` while the turn is still open (or was interrupted by a new
    /// turn from the same agent before it ended).
    pub ended_ms: Option<u64>,
    pub tool_calls: u64,
    pub tokens: u64,
    pub cost_cents: u64,
    pub errors: u64,
    /// `TurnEnded` summary when present, else `"completed"`,
    /// `"completed with errors"`, `"in progress"`, or `"interrupted"`.
    pub outcome: String,
}

impl TurnSummary {
    /// Wall-clock span when ended; saturates at 0 on out-of-order times.
    pub fn duration_ms(&self) -> Option<u64> {
        self.ended_ms.map(|end| end.saturating_sub(self.started_ms))
    }

    pub fn is_open(&self) -> bool {
        self.ended_ms.is_none()
    }

    pub fn line(&self) -> String {
        let span = self
            .duration_ms()
            .map_or("open".to_string(), |ms| format!("{ms}ms"));
        format!(
            "[{}] {} · {} · {} tool calls · {} tok · {} · {} errors",
            self.agent_id,
            self.outcome,
            span,
            self.tool_calls,
            self.tokens,
            format_cents(self.cost_cents),
            self.errors
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TraceTotals {
    pub events: u64,
    pub tool_calls: u64,
    pub tokens: u64,
    pub cost_cents: u64,
    pub errors: u64,
    pub permission_denials: u64,
    pub delegations: u64,
}

/// Aggregated latency for one tool: `calls` counts `ToolCall` events;
/// latency stats cover events naming it with `latency_ms > 0` (in
/// practice the `ToolResult`), so the mean is per measured execution.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolLatency {
    pub tool: String,
    pub calls: u64,
    pub samples: u64,
    pub total_latency_ms: u64,
    pub mean_latency_ms: f64,
    pub max_latency_ms: u64,
}

impl ToolLatency {
    pub fn line(&self) -> String {
        format!(
            "{} · {} calls · mean {:.1}ms · max {}ms",
            self.tool, self.calls, self.mean_latency_ms, self.max_latency_ms
        )
    }
}

// The log
/// Bounded chronological record of agent activity. Agents interleave in
/// one log; per-agent views filter, grouping is per agent, `seq` is the
/// global order.
#[derive(Debug, Clone)]
pub struct TraceLog {
    capacity: usize,
    events: VecDeque<TraceEvent>,
    next_seq: u64,
    dropped: u64,
}

impl Default for TraceLog {
    fn default() -> Self {
        Self::new()
    }
}

impl TraceLog {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_TRACE_CAPACITY)
    }

    /// A log retaining the most recent `capacity` events; 0 clamps to 1
    /// (a trace that retains nothing is a bug, not a configuration).
    pub fn with_capacity(capacity: usize) -> Self {
        TraceLog {
            capacity: capacity.max(1),
            events: VecDeque::new(),
            next_seq: 1,
            dropped: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Drop every retained event. `seq` keeps increasing afterwards, so
    /// post-clear events never reuse a pre-clear identity.
    pub fn clear(&mut self) {
        self.events.clear();
        self.dropped = 0;
    }

    /// Record one event and return its assigned `seq`. When the ring is
    /// full the oldest event is evicted (counted in [`TraceLog::dropped`]).
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        unix_ms: u64,
        agent_id: &str,
        kind: TraceEventKind,
        summary: &str,
        tool: Option<&str>,
        tokens: u64,
        cost_cents: u64,
        latency_ms: u64,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.events.push_back(TraceEvent {
            seq,
            unix_ms,
            agent_id: agent_id.to_string(),
            kind,
            summary: summary.to_string(),
            tool: tool.map(str::to_string),
            tokens,
            cost_cents,
            latency_ms,
        });
        while self.events.len() > self.capacity {
            self.events.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        seq
    }

    pub fn iter(&self) -> impl Iterator<Item = &TraceEvent> {
        self.events.iter()
    }

    pub fn events_for(&self, agent_id: &str) -> Vec<&TraceEvent> {
        self.events
            .iter()
            .filter(|e| e.agent_id == agent_id)
            .collect()
    }

    pub fn agents(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for event in &self.events {
            if !seen.contains(&event.agent_id) {
                seen.push(event.agent_id.clone());
            }
        }
        seen
    }

    pub fn totals(&self) -> TraceTotals {
        let mut t = TraceTotals::default();
        for event in &self.events {
            t.events = t.events.saturating_add(1);
            t.tokens = t.tokens.saturating_add(event.tokens);
            t.cost_cents = t.cost_cents.saturating_add(event.cost_cents);
            match event.kind {
                TraceEventKind::ToolCall => t.tool_calls = t.tool_calls.saturating_add(1),
                TraceEventKind::Error => t.errors = t.errors.saturating_add(1),
                TraceEventKind::PermissionDenied => {
                    t.permission_denials = t.permission_denials.saturating_add(1)
                }
                TraceEventKind::Delegation => t.delegations = t.delegations.saturating_add(1),
                _ => {}
            }
        }
        t
    }

    /// The `n` slowest tools by mean measured latency (ties: greater
    /// total latency, then tool name ascending — fully deterministic).
    pub fn slowest_tools(&self, n: usize) -> Vec<ToolLatency> {
        let mut by_tool: Vec<ToolLatency> = Vec::new();
        for event in &self.events {
            let Some(tool) = &event.tool else { continue };
            if tool.trim().is_empty() {
                continue;
            }
            if !by_tool.iter().any(|t| &t.tool == tool) {
                by_tool.push(ToolLatency {
                    tool: tool.clone(),
                    calls: 0,
                    samples: 0,
                    total_latency_ms: 0,
                    mean_latency_ms: 0.0,
                    max_latency_ms: 0,
                });
            }
            let Some(entry) = by_tool.iter_mut().find(|t| &t.tool == tool) else {
                continue;
            };
            if event.kind == TraceEventKind::ToolCall {
                entry.calls = entry.calls.saturating_add(1);
            }
            if event.latency_ms > 0 {
                entry.samples = entry.samples.saturating_add(1);
                entry.total_latency_ms = entry.total_latency_ms.saturating_add(event.latency_ms);
                entry.max_latency_ms = entry.max_latency_ms.max(event.latency_ms);
            }
        }
        for entry in &mut by_tool {
            if entry.samples > 0 {
                entry.mean_latency_ms = entry.total_latency_ms as f64 / entry.samples as f64;
            }
        }
        by_tool.sort_by(|a, b| {
            b.mean_latency_ms
                .partial_cmp(&a.mean_latency_ms)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.total_latency_ms.cmp(&a.total_latency_ms))
                .then_with(|| a.tool.cmp(&b.tool))
        });
        by_tool.truncate(n);
        by_tool
    }

    /// Group retained events into turns, in begin order, per agent (so
    /// interleaved agents never merge). `TurnStarted` opens, `TurnEnded`
    /// closes; events with no open turn form an implicit turn from their
    /// first event (history may start mid-turn after eviction); a second
    /// `TurnStarted` closes the prior turn as `"interrupted"`; a turn
    /// still open at the end is `"in progress"`.
    pub fn turn_summaries(&self) -> Vec<TurnSummary> {
        self.grouped_turns().into_iter().map(|(s, _)| s).collect()
    }

    /// Rendered trace lines, oldest first, optionally restricted to one
    /// agent. An empty result renders one honest placeholder line.
    pub fn lines(&self, filter_agent: Option<&str>) -> Vec<String> {
        let lines: Vec<String> = self
            .events
            .iter()
            .filter(|e| filter_agent.is_none_or(|agent| e.agent_id == agent))
            .map(TraceEvent::line)
            .collect();
        if !lines.is_empty() {
            lines
        } else if let Some(agent) = filter_agent {
            vec![format!("no trace events for agent {agent}")]
        } else {
            vec!["no trace events yet".to_string()]
        }
    }

    /// Chronological narrative of one turn (index into
    /// [`TraceLog::turn_summaries`]): header, events in `seq` order,
    /// closing accounting — the "replay any turn" surface. Out-of-range
    /// renders one placeholder line.
    pub fn replay_lines(&self, turn_index: usize) -> Vec<String> {
        let turns = self.grouped_turns();
        let Some((summary, events)) = turns.get(turn_index) else {
            return vec![format!(
                "no turn {turn_index} ({} turn(s) recorded)",
                turns.len()
            )];
        };
        let mut lines = vec![format!(
            "turn {} · agent {} · started {}",
            turn_index, summary.agent_id, summary.started_ms
        )];
        lines.extend(events.iter().map(|e| e.line()));
        lines.push(format!(
            "— {} · {} tool calls · {} tok · {} · {} errors",
            summary.outcome,
            summary.tool_calls,
            summary.tokens,
            format_cents(summary.cost_cents),
            summary.errors
        ));
        lines
    }

    fn grouped_turns(&self) -> Vec<(TurnSummary, Vec<&TraceEvent>)> {
        fn fresh(agent_id: &str, started_ms: u64) -> TurnSummary {
            TurnSummary {
                agent_id: agent_id.to_string(),
                started_ms,
                ended_ms: None,
                tool_calls: 0,
                tokens: 0,
                cost_cents: 0,
                errors: 0,
                outcome: "in progress".to_string(),
            }
        }
        // (begin order, summary, events); open turns keyed by agent.
        let mut finished: Vec<(usize, TurnSummary, Vec<&TraceEvent>)> = Vec::new();
        let mut open: Vec<(usize, TurnSummary, Vec<&TraceEvent>)> = Vec::new();
        let mut next_order = 0usize;
        for event in &self.events {
            if event.kind == TraceEventKind::TurnStarted {
                if let Some(pos) = open
                    .iter()
                    .position(|(_, s, _)| s.agent_id == event.agent_id)
                {
                    let (order, mut prior, events) = open.remove(pos);
                    prior.outcome = "interrupted".to_string();
                    finished.push((order, prior, events));
                }
                open.push((
                    next_order,
                    fresh(&event.agent_id, event.unix_ms),
                    Vec::new(),
                ));
                next_order += 1;
            }
            // Attach to the agent's open turn, opening an implicit one
            // when history starts mid-turn.
            let pos = match open
                .iter()
                .position(|(_, s, _)| s.agent_id == event.agent_id)
            {
                Some(pos) => pos,
                None => {
                    open.push((
                        next_order,
                        fresh(&event.agent_id, event.unix_ms),
                        Vec::new(),
                    ));
                    next_order += 1;
                    open.len() - 1
                }
            };
            let (_, summary, events) = &mut open[pos];
            events.push(event);
            summary.tokens = summary.tokens.saturating_add(event.tokens);
            summary.cost_cents = summary.cost_cents.saturating_add(event.cost_cents);
            match event.kind {
                TraceEventKind::ToolCall => {
                    summary.tool_calls = summary.tool_calls.saturating_add(1)
                }
                TraceEventKind::Error => summary.errors = summary.errors.saturating_add(1),
                _ => {}
            }
            if event.kind == TraceEventKind::TurnEnded {
                let (order, mut done, events) = open.remove(pos);
                done.ended_ms = Some(event.unix_ms);
                let stated = event.summary.trim();
                done.outcome = if !stated.is_empty() {
                    stated.to_string()
                } else if done.errors > 0 {
                    "completed with errors".to_string()
                } else {
                    "completed".to_string()
                };
                finished.push((order, done, events));
            }
        }
        finished.extend(open);
        finished.sort_by_key(|(order, _, _)| *order);
        finished.into_iter().map(|(_, s, e)| (s, e)).collect()
    }
}

// Capability routing
/// Where a candidate model/agent runs. Locality is a routing fact, not
/// a label: privacy-required work never leaves the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locality {
    Local,       // on this machine (e.g. local ONNX)
    Cloud,       // hosted provider over the network
    ExternalA2a, // external agent over A2A
}

impl Locality {
    pub fn label(self) -> &'static str {
        match self {
            Locality::Local => "local",
            Locality::Cloud => "cloud",
            Locality::ExternalA2a => "external A2A",
        }
    }
}

/// One routable model/agent with the economics routing decides on.
/// `quality` is 0..=100 (clamped in scoring); `capabilities` match
/// case-insensitively, e.g. `"code"`, `"vision"`, `"long-context"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteCandidate {
    pub agent_id: String,
    pub model: String,
    pub locality: Locality,
    pub cost_per_1k_cents: u64,
    pub typical_latency_ms: u64,
    pub quality: u8,
    pub capabilities: Vec<String>,
    /// Whether this candidate may see private workspace data at all.
    /// Combined with [`Locality::Local`] for privacy-required routes.
    pub private_ok: bool,
}

impl RouteCandidate {
    pub fn has_capability(&self, capability: &str) -> bool {
        let wanted = capability.trim();
        wanted.is_empty()
            || self
                .capabilities
                .iter()
                .any(|c| c.trim().eq_ignore_ascii_case(wanted))
    }

    fn quality_clamped(&self) -> u8 {
        self.quality.min(100)
    }
}

/// What a subtask needs. `max_cost_cents` caps the candidate's
/// per-1k-token price (the unit candidates are priced in);
/// `quality_floor` is 0..=100.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRequest {
    pub capability: String,
    pub privacy_required: bool,
    pub max_cost_cents: Option<u64>,
    pub max_latency_ms: Option<u64>,
    pub quality_floor: u8,
}

impl RouteRequest {
    pub fn new(capability: &str) -> Self {
        RouteRequest {
            capability: capability.to_string(),
            privacy_required: false,
            max_cost_cents: None,
            max_latency_ms: None,
            quality_floor: 0,
        }
    }
}

/// How eligible candidates are ranked. Scoring is always higher-is-
/// better on 0..=100; the policy only changes the weights
/// (cost / latency / quality), never the eligibility rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoutePolicy {
    Cheapest,
    Fastest,
    BestQuality,
    Balanced,
}

impl RoutePolicy {
    pub fn label(self) -> &'static str {
        match self {
            RoutePolicy::Cheapest => "cheapest",
            RoutePolicy::Fastest => "fastest",
            RoutePolicy::BestQuality => "best quality",
            RoutePolicy::Balanced => "balanced",
        }
    }

    pub fn weights(self) -> (f64, f64, f64) {
        match self {
            RoutePolicy::Cheapest => (0.70, 0.10, 0.20),
            RoutePolicy::Fastest => (0.10, 0.70, 0.20),
            RoutePolicy::BestQuality => (0.15, 0.15, 0.70),
            RoutePolicy::Balanced => (0.35, 0.30, 0.35),
        }
    }
}

/// The winning candidate plus the audit trail: why it won, and why
/// every rejected candidate was rejected.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteDecision {
    /// Index into the candidate slice passed to [`route`].
    pub candidate_index: usize,
    pub agent_id: String,
    pub model: String,
    /// Policy score, 0..=100, higher is better.
    pub score: f64,
    pub rationale: Vec<String>,
    /// `(agent_id, reason)` for every ineligible candidate, input order.
    pub rejected: Vec<(String, String)>,
}

/// Full routing outcome, including the rejection audit trail when no
/// candidate is eligible (where [`route`] can only return `None`).
#[derive(Debug, Clone, PartialEq)]
pub struct RouteReport {
    pub decision: Option<RouteDecision>,
    pub rejected: Vec<(String, String)>,
}

/// Every reason `candidate` cannot serve `request`; empty means
/// eligible. Reasons are explicit and stable — shown to the user and
/// recorded in the trace, never paraphrased downstream.
fn rejection_reasons(candidate: &RouteCandidate, request: &RouteRequest) -> Vec<String> {
    let mut reasons = Vec::new();
    if !candidate.has_capability(&request.capability) {
        reasons.push(format!(
            "missing capability '{}'",
            request.capability.trim()
        ));
    }
    if request.privacy_required {
        if candidate.locality != Locality::Local {
            reasons.push(format!(
                "privacy required but candidate is {}",
                candidate.locality.label()
            ));
        }
        if !candidate.private_ok {
            reasons.push("not cleared for private data".to_string());
        }
    }
    if let Some(max) = request.max_cost_cents {
        if candidate.cost_per_1k_cents > max {
            reasons.push(format!(
                "cost {}/1k exceeds budget {}/1k",
                format_cents(candidate.cost_per_1k_cents),
                format_cents(max)
            ));
        }
    }
    if let Some(max) = request.max_latency_ms {
        if candidate.typical_latency_ms > max {
            reasons.push(format!(
                "typical latency {}ms exceeds limit {}ms",
                candidate.typical_latency_ms, max
            ));
        }
    }
    if candidate.quality_clamped() < request.quality_floor.min(100) {
        reasons.push(format!(
            "quality {} below floor {}",
            candidate.quality_clamped(),
            request.quality_floor.min(100)
        ));
    }
    reasons
}

/// Route one request to the best eligible candidate under `policy`.
/// Eligibility is a hard gate (capability, privacy, budget, latency,
/// quality floor). Eligible candidates score deterministically: cost /
/// latency normalize against the priciest / slowest *eligible* candidate,
/// quality is `quality / 100`, policy weights blend into 0..=100. Ties:
/// quality desc, cost asc, latency asc, agent id, model, input index.
pub fn route(
    candidates: &[RouteCandidate],
    request: &RouteRequest,
    policy: RoutePolicy,
) -> Option<RouteDecision> {
    route_report(candidates, request, policy).decision
}

/// [`route`] with the rejection audit trail preserved even when no
/// candidate is eligible.
pub fn route_report(
    candidates: &[RouteCandidate],
    request: &RouteRequest,
    policy: RoutePolicy,
) -> RouteReport {
    let mut rejected: Vec<(String, String)> = Vec::new();
    let mut eligible: Vec<usize> = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let reasons = rejection_reasons(candidate, request);
        if reasons.is_empty() {
            eligible.push(index);
        } else {
            rejected.push((candidate.agent_id.clone(), reasons.join("; ")));
        }
    }
    if eligible.is_empty() {
        return RouteReport {
            decision: None,
            rejected,
        };
    }
    let max_cost = eligible
        .iter()
        .map(|&i| candidates[i].cost_per_1k_cents)
        .max()
        .unwrap_or(0);
    let max_latency = eligible
        .iter()
        .map(|&i| candidates[i].typical_latency_ms)
        .max()
        .unwrap_or(0);
    let (w_cost, w_latency, w_quality) = policy.weights();
    // (score, cost part, latency part, quality part), parts in 0..=1.
    let score_of = |c: &RouteCandidate| -> (f64, f64, f64, f64) {
        let cost_part = if max_cost == 0 {
            1.0
        } else {
            1.0 - c.cost_per_1k_cents as f64 / max_cost as f64
        };
        let latency_part = if max_latency == 0 {
            1.0
        } else {
            1.0 - c.typical_latency_ms as f64 / max_latency as f64
        };
        let quality_part = c.quality_clamped() as f64 / 100.0;
        let score =
            100.0 * (w_cost * cost_part + w_latency * latency_part + w_quality * quality_part);
        (score, cost_part, latency_part, quality_part)
    };
    let mut ranked: Vec<(usize, f64)> = eligible
        .iter()
        .map(|&i| (i, score_of(&candidates[i]).0))
        .collect();
    ranked.sort_by(|&(ia, sa), &(ib, sb)| {
        let (a, b) = (&candidates[ia], &candidates[ib]);
        sb.partial_cmp(&sa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.quality_clamped().cmp(&a.quality_clamped()))
            .then_with(|| a.cost_per_1k_cents.cmp(&b.cost_per_1k_cents))
            .then_with(|| a.typical_latency_ms.cmp(&b.typical_latency_ms))
            .then_with(|| a.agent_id.cmp(&b.agent_id))
            .then_with(|| a.model.cmp(&b.model))
            .then_with(|| ia.cmp(&ib))
    });
    let (winner_index, winner_score) = ranked[0];
    let winner = &candidates[winner_index];
    let (_, cost_part, latency_part, quality_part) = score_of(winner);
    let mut rationale = vec![
        format!(
            "{} policy: {} ({}) scores {:.1}/100",
            policy.label(),
            winner.agent_id,
            winner.model,
            winner_score
        ),
        format!(
            "score parts: cost {:.2} × {:.2} + latency {:.2} × {:.2} + quality {:.2} × {:.2}",
            cost_part, w_cost, latency_part, w_latency, quality_part, w_quality
        ),
        format!(
            "{} · {}/1k tok · ~{}ms · quality {}",
            winner.locality.label(),
            format_cents(winner.cost_per_1k_cents),
            winner.typical_latency_ms,
            winner.quality_clamped()
        ),
    ];
    if !request.capability.trim().is_empty() {
        rationale.push(format!(
            "capability '{}' matched",
            request.capability.trim()
        ));
    }
    if request.privacy_required {
        rationale.push("privacy required: local + cleared for private data".to_string());
    }
    if let Some(&(runner, runner_score)) = ranked.get(1) {
        rationale.push(format!(
            "runner-up {} ({}) at {:.1}/100",
            candidates[runner].agent_id, candidates[runner].model, runner_score
        ));
    }
    RouteReport {
        decision: Some(RouteDecision {
            candidate_index: winner_index,
            agent_id: winner.agent_id.clone(),
            model: winner.model.clone(),
            score: winner_score,
            rationale,
            rejected: rejected.clone(),
        }),
        rejected,
    }
}

// Model comparison (same task, several models: who actually won?)
/// Rank model runs of the same task: verdict first (passing always beats
/// failing, however cheap), then cost, latency, tokens, name, index.
/// Rows: `(model, tokens, cost_cents, latency_ms, verdict_passed)`.
pub fn ranked_model_indices<S: AsRef<str>>(rows: &[(S, u64, u64, u64, bool)]) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..rows.len()).collect();
    indices.sort_by(|&ia, &ib| {
        let (a, b) = (&rows[ia], &rows[ib]);
        b.4.cmp(&a.4)
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.0.as_ref().cmp(b.0.as_ref()))
            .then_with(|| ia.cmp(&ib))
    });
    indices
}

/// Ranked comparison lines, best first:
/// `1. model — PASS · 1200 tok · $0.42 · 900ms`.
pub fn compare_models<S: AsRef<str>>(rows: &[(S, u64, u64, u64, bool)]) -> Vec<String> {
    ranked_model_indices(rows)
        .iter()
        .enumerate()
        .map(|(rank, &i)| {
            let (model, tokens, cost_cents, latency_ms, passed) = &rows[i];
            format!(
                "{}. {} — {} · {} tok · {} · {}ms",
                rank + 1,
                model.as_ref(),
                if *passed { "PASS" } else { "FAIL" },
                tokens,
                format_cents(*cost_cents),
                latency_ms
            )
        })
        .collect()
}

/// The winning model: top-ranked run, but only when it actually passed
/// verification. `None` for no rows or when every run failed — a
/// failed field has no winner to crown.
pub fn winner<S: AsRef<str>>(rows: &[(S, u64, u64, u64, bool)]) -> Option<String> {
    let &best = ranked_model_indices(rows).first()?;
    rows[best].4.then(|| rows[best].0.as_ref().to_string())
}

// Tests (written, not run — Michael's cadence)
#[cfg(test)]
mod tests {
    use super::*;
    use TraceEventKind::*;

    /// Record a bare event (no summary/tool/stats).
    fn rec(log: &mut TraceLog, ms: u64, agent: &str, kind: TraceEventKind) -> u64 {
        log.record(ms, agent, kind, "", None, 0, 0, 0)
    }

    fn candidate(
        agent_id: &str,
        model: &str,
        locality: Locality,
        cost: u64,
        latency: u64,
        quality: u8,
        capabilities: &[&str],
        private_ok: bool,
    ) -> RouteCandidate {
        RouteCandidate {
            agent_id: agent_id.to_string(),
            model: model.to_string(),
            locality,
            cost_per_1k_cents: cost,
            typical_latency_ms: latency,
            quality,
            capabilities: capabilities.iter().map(|c| c.to_string()).collect(),
            private_ok,
        }
    }

    fn roster() -> Vec<RouteCandidate> {
        vec![
            candidate(
                "local",
                "qwen-local",
                Locality::Local,
                0,
                1500,
                65,
                &["code"],
                true,
            ),
            candidate(
                "cloud-fast",
                "cloud-mini",
                Locality::Cloud,
                50,
                500,
                65,
                &["code", "vision"],
                false,
            ),
            candidate(
                "cloud-best",
                "cloud-max",
                Locality::Cloud,
                400,
                1200,
                98,
                &["code", "vision", "long-context"],
                false,
            ),
            candidate(
                "peer",
                "a2a-specialist",
                Locality::ExternalA2a,
                100,
                1000,
                85,
                &["vision"],
                false,
            ),
        ]
    }

    #[test]
    fn record_assigns_monotonic_seq_and_ring_evicts_oldest() {
        let mut log = TraceLog::with_capacity(3);
        for i in 0..5u64 {
            assert_eq!(rec(&mut log, 1000 + i, "root", ReasoningSummary), i + 1);
        }
        assert_eq!((log.len(), log.dropped()), (3, 2));
        assert_eq!(log.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![3, 4, 5]);
        log.clear();
        assert!(log.is_empty());
        // Seq identity is never reused, even after clear.
        assert_eq!(rec(&mut log, 2000, "root", TurnStarted), 6);
        assert_eq!(TraceLog::new().capacity(), DEFAULT_TRACE_CAPACITY);
        assert_eq!(DEFAULT_TRACE_CAPACITY, 4096);
        let mut tiny = TraceLog::with_capacity(0); // clamps to 1
        rec(&mut tiny, 1, "a", Error);
        rec(&mut tiny, 2, "a", Error);
        assert_eq!((tiny.capacity(), tiny.len(), tiny.dropped()), (1, 1, 1));
    }

    #[test]
    fn events_for_agents_and_lines_filter() {
        let mut labels: Vec<&str> = TraceEventKind::all().iter().map(|k| k.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), 12);
        assert!(TurnStarted.is_turn_boundary() && !ToolCall.is_turn_boundary());
        let mut log = TraceLog::new();
        rec(&mut log, 1, "root", TurnStarted);
        rec(&mut log, 2, "child", TurnStarted);
        log.record(3, "root", ToolCall, "read file", Some("read"), 10, 1, 0);
        assert_eq!(log.events_for("root").len(), 2);
        assert!(log.events_for("ghost").is_empty());
        assert_eq!(log.agents(), vec!["root".to_string(), "child".to_string()]);
        assert_eq!(log.lines(None).len(), 3);
        let root = log.lines(Some("root"));
        assert!(
            root[1].contains("(read)") && root[1].contains("10 tok"),
            "{root:?}"
        );
        assert_eq!(
            log.lines(Some("ghost")),
            vec!["no trace events for agent ghost"]
        );
        assert_eq!(TraceLog::new().lines(None), vec!["no trace events yet"]);
    }

    #[test]
    fn totals_saturate_and_count_kinds() {
        let mut log = TraceLog::new();
        log.record(1, "root", ToolCall, "", Some("read"), u64::MAX, 5, 0);
        log.record(2, "root", Error, "boom", None, 10, 7, 0);
        rec(&mut log, 3, "root", PermissionDenied);
        rec(&mut log, 4, "root", Delegation);
        let t = log.totals();
        assert_eq!((t.events, t.tool_calls, t.errors), (4, 1, 1));
        assert_eq!(t.tokens, u64::MAX);
        assert_eq!(
            (t.cost_cents, t.permission_denials, t.delegations),
            (12, 1, 1)
        );
        assert_eq!(
            (format_cents(0), format_cents(5), format_cents(1234)),
            ("$0.00", "$0.05", "$12.34")
        );
    }

    #[test]
    fn turn_summaries_group_per_agent_when_interleaved() {
        let mut log = TraceLog::new();
        rec(&mut log, 100, "root", TurnStarted);
        rec(&mut log, 110, "child", TurnStarted);
        log.record(120, "root", ToolCall, "", Some("read"), 50, 2, 0);
        log.record(130, "child", Error, "bad", None, 5, 1, 0);
        log.record(200, "child", TurnEnded, "child done", None, 0, 0, 0);
        rec(&mut log, 300, "root", TurnEnded);
        let turns = log.turn_summaries();
        assert_eq!(turns.len(), 2);
        // Begin order, not finish order.
        assert_eq!(turns[0].agent_id, "root");
        assert_eq!((turns[0].started_ms, turns[0].ended_ms), (100, Some(300)));
        assert_eq!(turns[0].duration_ms(), Some(200));
        assert_eq!((turns[0].tool_calls, turns[0].tokens), (1, 50));
        assert_eq!(turns[0].outcome, "completed");
        assert!(!turns[0].is_open());
        assert_eq!((turns[1].agent_id.as_str(), turns[1].errors), ("child", 1));
        assert_eq!(turns[1].outcome, "child done");
    }

    #[test]
    fn turn_summaries_implicit_interrupted_and_open() {
        let mut log = TraceLog::new();
        rec(&mut log, 10, "root", ReasoningSummary); // history starts mid-turn
        rec(&mut log, 20, "root", TurnEnded);
        rec(&mut log, 30, "root", TurnStarted);
        rec(&mut log, 40, "root", TurnStarted); // restart interrupts prior
        let turns = log.turn_summaries();
        assert_eq!(turns.len(), 3);
        assert_eq!(
            (turns[0].started_ms, turns[0].outcome.as_str()),
            (10, "completed")
        );
        assert_eq!(
            (turns[1].outcome.as_str(), turns[1].ended_ms),
            ("interrupted", None)
        );
        assert_eq!(turns[2].outcome, "in progress");
        assert!(turns[2].is_open() && turns[2].duration_ms().is_none());
        // Unstated outcome with errors derives honestly.
        let mut log = TraceLog::new();
        rec(&mut log, 1, "root", TurnStarted);
        rec(&mut log, 2, "root", Error);
        log.record(3, "root", TurnEnded, "  ", None, 0, 0, 0);
        let turn = &log.turn_summaries()[0];
        assert_eq!(turn.outcome, "completed with errors");
        assert!(turn.line().contains("completed with errors"));
    }

    #[test]
    fn slowest_tools_aggregates_mean_latency() {
        let mut log = TraceLog::new();
        for (tool, latency) in [("read", 100), ("read", 300), ("search", 50)] {
            log.record(1, "root", ToolCall, "", Some(tool), 0, 0, 0);
            log.record(2, "root", ToolResult, "", Some(tool), 0, 0, latency);
        }
        let slowest = log.slowest_tools(2);
        assert_eq!(slowest.len(), 2);
        assert_eq!(slowest[0].tool, "read");
        assert_eq!((slowest[0].calls, slowest[0].samples), (2, 2));
        assert_eq!(slowest[0].mean_latency_ms, 200.0);
        assert_eq!(slowest[0].max_latency_ms, 300);
        assert_eq!(slowest[1].tool, "search");
        assert!(log.slowest_tools(0).is_empty());
        assert!(slowest[0].line().contains("mean 200.0ms"));
    }

    #[test]
    fn replay_lines_narrate_one_turn_and_guard_index() {
        let mut log = TraceLog::new();
        log.record(100, "root", TurnStarted, "fix it", None, 0, 0, 0);
        log.record(110, "root", ToolCall, "grep", Some("search"), 20, 1, 0);
        log.record(200, "root", TurnEnded, "fixed", None, 0, 0, 0);
        let replay = log.replay_lines(0);
        assert_eq!(replay.len(), 5);
        assert!(replay[0].contains("turn 0"), "{replay:?}");
        assert!(replay[2].contains("tool call"), "{replay:?}");
        assert!(replay[4].contains("fixed"), "{replay:?}");
        assert_eq!(log.replay_lines(9), vec!["no turn 9 (1 turn(s) recorded)"]);
    }

    #[test]
    fn route_policies_pick_different_winners() {
        let (candidates, request) = (roster(), RouteRequest::new("code"));
        let cheapest = route(&candidates, &request, RoutePolicy::Cheapest).unwrap();
        assert_eq!(
            (cheapest.agent_id.as_str(), cheapest.candidate_index),
            ("local", 0)
        );
        let fastest = route(&candidates, &request, RoutePolicy::Fastest).unwrap();
        assert_eq!(fastest.agent_id, "cloud-fast");
        let best = route(&candidates, &request, RoutePolicy::BestQuality).unwrap();
        assert_eq!(best.agent_id, "cloud-best");
        // Vision-only A2A peer rejected for code, reason in audit trail.
        assert_eq!(cheapest.rejected.len(), 1);
        assert_eq!(cheapest.rejected[0].0, "peer");
        assert!(cheapest.rejected[0].1.contains("missing capability"));
        assert!(!cheapest.rationale.is_empty());
        assert!((0.0..=100.0).contains(&cheapest.score));
    }

    #[test]
    fn route_privacy_forces_local_cleared_candidate() {
        let candidates = roster();
        let mut request = RouteRequest::new("CODE"); // case-insensitive
        request.privacy_required = true;
        let decision = route(&candidates, &request, RoutePolicy::BestQuality).unwrap();
        assert_eq!(decision.agent_id, "local");
        let reasons: Vec<&str> = decision.rejected.iter().map(|(_, r)| r.as_str()).collect();
        assert!(reasons.iter().any(|r| r.contains("privacy required")));
        assert!(reasons.iter().any(|r| r.contains("not cleared")));
    }

    #[test]
    fn route_hard_gates_each_reject_with_reason() {
        let candidates = roster();
        let mut request = RouteRequest::new("vision");
        request.max_cost_cents = Some(60);
        request.max_latency_ms = Some(600);
        request.quality_floor = 60;
        let report = route_report(&candidates, &request, RoutePolicy::Balanced);
        assert_eq!(report.decision.unwrap().agent_id, "cloud-fast");
        let joined = report
            .rejected
            .iter()
            .map(|(agent, reason)| format!("{agent}: {reason}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("missing capability"), "{joined}");
        assert!(joined.contains("exceeds budget"), "{joined}");
        assert!(joined.contains("exceeds limit"), "{joined}");
    }

    #[test]
    fn route_no_eligible_preserves_rejections() {
        let candidates = roster();
        let mut request = RouteRequest::new("code");
        request.quality_floor = 99;
        assert!(route(&candidates, &request, RoutePolicy::Balanced).is_none());
        let report = route_report(&candidates, &request, RoutePolicy::Balanced);
        assert!(report.decision.is_none());
        assert_eq!(report.rejected.len(), candidates.len());
        assert!(
            report
                .rejected
                .iter()
                .any(|(_, r)| r.contains("below floor"))
        );
        let empty = route_report(&[], &request, RoutePolicy::Cheapest);
        assert!(empty.decision.is_none() && empty.rejected.is_empty());
    }

    #[test]
    fn route_ties_break_deterministically() {
        let a = candidate(
            "b-agent",
            "m",
            Locality::Cloud,
            10,
            100,
            80,
            &["code"],
            false,
        );
        let b = candidate(
            "a-agent",
            "m",
            Locality::Cloud,
            10,
            100,
            80,
            &["code"],
            false,
        );
        let request = RouteRequest::new("code");
        let forward = route(&[a.clone(), b.clone()], &request, RoutePolicy::Balanced).unwrap();
        let reversed = route(&[b, a], &request, RoutePolicy::Balanced).unwrap();
        assert_eq!(
            (forward.agent_id.as_str(), reversed.agent_id.as_str()),
            ("a-agent", "a-agent")
        );
        assert_eq!(forward.score, reversed.score);
    }

    #[test]
    fn route_empty_capability_matches_any_and_weights_sum_to_one() {
        let decision = route(&roster(), &RouteRequest::new(""), RoutePolicy::Balanced).unwrap();
        assert!(decision.rejected.is_empty());
        for policy in [
            RoutePolicy::Cheapest,
            RoutePolicy::Fastest,
            RoutePolicy::BestQuality,
            RoutePolicy::Balanced,
        ] {
            let (c, l, q) = policy.weights();
            assert!((c + l + q - 1.0).abs() < 1e-9, "{}", policy.label());
        }
        assert_eq!(Locality::ExternalA2a.label(), "external A2A");
    }

    #[test]
    fn compare_models_pass_beats_cheap_and_winner_needs_pass() {
        let rows = [
            ("cheap-fail", 100, 1, 100, false),
            ("pricey-pass", 900, 500, 3000, true),
            ("lean-pass", 800, 200, 2000, true),
        ];
        let lines = compare_models(&rows);
        assert!(lines[0].starts_with("1. lean-pass — PASS"), "{lines:?}");
        assert!(lines[1].starts_with("2. pricey-pass — PASS"), "{lines:?}");
        assert!(lines[2].starts_with("3. cheap-fail — FAIL"), "{lines:?}");
        assert!(lines[0].contains("$2.00"), "{lines:?}");
        assert_eq!(winner(&rows), Some("lean-pass".to_string()));
        assert_eq!(
            winner(&[("m".to_string(), 1, 1, 1, true)]),
            Some("m".to_string())
        );
    }

    #[test]
    fn compare_models_no_pass_no_winner_and_empty_is_safe() {
        let rows = [("a", 1, 1, 1, false), ("b", 1, 2, 1, false)];
        assert_eq!(winner(&rows), None);
        assert_eq!(compare_models(&rows).len(), 2);
        let empty: [(&str, u64, u64, u64, bool); 0] = [];
        assert!(compare_models(&empty).is_empty());
        assert_eq!(winner(&empty), None);
        assert!(ranked_model_indices(&empty).is_empty());
    }
}
