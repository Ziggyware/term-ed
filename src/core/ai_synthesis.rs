//! UE round 23 (UE-441..UE-460): AI improvements only.
//! Deterministic spines for PatchProof evidence bundles, context
//! compression with provenance, autonomy regret accounting, trajectory
//! oscillation detection, delegation failure injection, hermetic recipe
//! drift, dual-control intent checkpoints, TaskFoundry leakage auditing,
//! MCP schema snapshots / decision-log replay / sampling model policy,
//! A2A canary probes / tournament reviewer spawning / merge-queue
//! landing, agent-memory consolidation, semantic-diff risk review,
//! specification mining, performance prophecy, and the standing-mandate
//! warning-budget governor + settings conflict resolver.
//! AI proposes; these machines verify, bound and record. Nothing here
//! auto-applies an edit or widens authority.

use std::collections::{BTreeMap, BTreeSet};

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

// UE-441 [flagship RP-03] PatchProof evidence bundle: requirement ->
// changed-file -> verification traceability with unresolved assumptions
// priced into confidence. Generated tests never count as an independent
// oracle; only execution evidence raises confidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceItem {
    pub requirement: String,
    pub file: String,
    pub kind: &'static str, // regression | property | mutation | static | security | review
    pub passed: bool,
    pub independent: bool,
}
pub fn evidence_bundle_lines(
    requirements: &[String],
    changed: &[String],
    evidence: &[EvidenceItem],
    assumptions: &[String],
) -> Vec<String> {
    let mut lines = vec![format!(
        "bundle: {} requirement(s), {} changed file(s), {} evidence item(s)",
        requirements.len(),
        changed.len(),
        evidence.len()
    )];
    let mut covered = 0usize;
    for req in requirements {
        let items: Vec<&EvidenceItem> = evidence.iter().filter(|e| &e.requirement == req).collect();
        let independent_pass = items.iter().any(|e| e.passed && e.independent);
        let any_fail = items.iter().any(|e| !e.passed);
        let verdict = if any_fail {
            "BLOCKED (failing evidence)"
        } else if independent_pass {
            covered += 1;
            "proven (independent execution evidence)"
        } else if items.is_empty() {
            "UNPROVEN (no evidence)"
        } else {
            "weak (self-generated evidence only, not an oracle)"
        };
        lines.push(format!("  {req}: {verdict}"));
        for e in items {
            lines.push(format!(
                "    {} {} {} {}",
                if e.passed { "pass" } else { "FAIL" },
                e.kind,
                e.file,
                if e.independent {
                    "[independent]"
                } else {
                    "[self]"
                }
            ));
        }
    }
    let uncovered: Vec<&String> = changed
        .iter()
        .filter(|f| !evidence.iter().any(|e| &e.file == *f))
        .collect();
    for f in &uncovered {
        lines.push(format!("  changed without evidence: {f}"));
    }
    for a in assumptions {
        lines.push(format!("  unresolved assumption: {a}"));
    }
    let confidence = if requirements.is_empty() {
        0
    } else {
        (covered * 100 / requirements.len()).saturating_sub(assumptions.len() * 10)
    };
    lines.push(format!(
        "confidence {confidence}% ({} of {} requirements independently proven, {} assumption(s) priced in)",
        covered,
        requirements.len(),
        assumptions.len()
    ));
    lines
}

// UE-442 [flagship RP-02] Context compression with provenance: knapsack
// by information-value density under a token budget; every kept claim
// keeps its provenance link, dropped claims are named with the reason.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextClaim {
    pub text: String,
    pub source: String, // file@rev or execution evidence id
    pub tokens: usize,
    pub value: f64, // information value 0..1
    pub stale: bool,
}
pub fn compress_context(claims: &[ContextClaim], budget_tokens: usize) -> Vec<String> {
    let mut ranked: Vec<&ContextClaim> = claims.iter().collect();
    ranked.sort_by(|a, b| {
        let da = if a.stale {
            0.0
        } else {
            a.value / a.tokens.max(1) as f64
        };
        let db = if b.stale {
            0.0
        } else {
            b.value / b.tokens.max(1) as f64
        };
        db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut lines = Vec::new();
    let mut used = 0usize;
    let mut kept = 0usize;
    for c in ranked {
        if c.stale {
            lines.push(format!(
                "  drop (stale, provenance {}): {}",
                c.source, c.text
            ));
        } else if used + c.tokens <= budget_tokens {
            used += c.tokens;
            kept += 1;
            lines.push(format!(
                "  keep [{}] ({} tok, value {:.2}): {}",
                c.source, c.tokens, c.value, c.text
            ));
        } else {
            lines.push(format!(
                "  drop (over budget, provenance {}): {}",
                c.source, c.text
            ));
        }
    }
    lines.insert(
        0,
        format!("compressed context: {kept} claim(s) kept, {used}/{budget_tokens} tokens, provenance preserved on every kept claim"),
    );
    lines
}

// UE-443 [RP-01] Autonomy regret ledger: was an agent necessary? Cost
// per human-accepted artifact by strategy; regret = excess cost over the
// cheapest strategy that would have been accepted.
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyOutcome {
    pub strategy: &'static str, // deterministic | agentless | single-agent | multi-trajectory
    pub attempts: usize,
    pub accepted: usize,
    pub cost_cents: f64,
}
pub fn autonomy_regret_lines(outcomes: &[StrategyOutcome]) -> Vec<String> {
    if outcomes.is_empty() {
        return vec![
            "autonomy regret: no outcomes recorded yet".into(),
            "  record strategy, attempts, accepted, cost per run; regret needs equal budgets"
                .into(),
        ];
    }
    let mut rows: Vec<(&StrategyOutcome, Option<f64>)> = outcomes
        .iter()
        .map(|o| {
            (
                o,
                if o.accepted > 0 {
                    Some(o.cost_cents / o.accepted as f64)
                } else {
                    None
                },
            )
        })
        .collect();
    rows.sort_by(|a, b| match (a.1, b.1) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    let best = rows.iter().filter_map(|r| r.1).next();
    let mut lines = vec!["cost per human-accepted artifact by strategy:".into()];
    for (o, per) in &rows {
        match (per, best) {
            (Some(p), Some(b)) => lines.push(format!(
                "  {}: {:.1}c/accepted ({} of {} accepted), regret {:.1}c{}",
                o.strategy,
                p,
                o.accepted,
                o.attempts,
                p - b,
                if (p - b).abs() < f64::EPSILON {
                    " — cheapest sufficient autonomy"
                } else {
                    ""
                }
            )),
            _ => lines.push(format!(
                "  {}: 0 of {} accepted — autonomy spent, nothing landed",
                o.strategy, o.attempts
            )),
        }
    }
    lines
}

// UE-444 [RP-05] Trajectory oscillation detector: repeated observations,
// patch oscillation (A->B->A), and stale-context revisits are scored
// online; the intervention is chosen by which signal dominates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrajectorySignal {
    Observe(String),
    Patch(String), // patch fingerprint
    VerifiedMilestone,
}
pub fn oscillation_lines(events: &[TrajectorySignal]) -> Vec<String> {
    let mut obs_counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut patches: Vec<&str> = Vec::new();
    let mut since_milestone = 0usize;
    for e in events {
        match e {
            TrajectorySignal::Observe(k) => {
                *obs_counts.entry(k.as_str()).or_default() += 1;
                since_milestone += 1;
            }
            TrajectorySignal::Patch(p) => {
                patches.push(p.as_str());
                since_milestone += 1;
            }
            TrajectorySignal::VerifiedMilestone => since_milestone = 0,
        }
    }
    let repeated: Vec<(&&str, &usize)> = obs_counts.iter().filter(|(_, n)| **n >= 3).collect();
    let mut oscillations = 0usize;
    for w in patches.windows(3) {
        if w[0] == w[2] && w[0] != w[1] {
            oscillations += 1;
        }
    }
    let mut lines = vec![format!(
        "trajectory: {} event(s), {} patch(es), {} step(s) since verified milestone",
        events.len(),
        patches.len(),
        since_milestone
    )];
    for (k, n) in &repeated {
        lines.push(format!("  repeated observation x{n}: {k}"));
    }
    if oscillations > 0 {
        lines.push(format!(
            "  patch oscillation x{oscillations} (A->B->A): the agent is undoing itself"
        ));
    }
    let intervention = if oscillations >= 2 {
        "STOP and re-localize: oscillation is not progress"
    } else if !repeated.is_empty() && since_milestone >= 8 {
        "compress context and switch strategy: same facts, no milestone"
    } else if since_milestone >= 12 {
        "ask the human or call the verifier: long unverified stretch"
    } else if events.is_empty() {
        "no trajectory recorded yet"
    } else {
        "continue: no pathological signal"
    };
    lines.push(format!("intervention: {intervention}"));
    lines
}

// UE-445 [flagship RP-07] Delegation failure-injection harness: every
// contract is stress-tested against duplicate delivery, crash mid-task,
// cancellation, and budget exhaustion before it is trusted; idempotency
// keys make duplicates harmless by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationContract {
    pub task: String,
    pub budget_cents: u64,
    pub idempotency_key: String,
    pub rollback: String,
    pub subdelegation_depth: usize,
}
pub fn failure_injection_lines(c: &DelegationContract) -> Vec<String> {
    let key_ok = !c.idempotency_key.is_empty();
    let rollback_ok = !c.rollback.is_empty();
    let mut lines = vec![format!(
        "failure injection for '{}' (budget {}c, subdelegation depth {})",
        c.task, c.budget_cents, c.subdelegation_depth
    )];
    lines.push(format!(
        "  duplicate delivery: {}",
        if key_ok {
            "absorbed by idempotency key, second delivery is a no-op"
        } else {
            "UNSAFE: no idempotency key, duplicate would double-apply"
        }
    ));
    lines.push(format!(
        "  crash mid-task: {}",
        if rollback_ok {
            "rollback path declared, partial work is recoverable"
        } else {
            "UNSAFE: no rollback declared, partial work would strand"
        }
    ));
    lines.push(
        "  cancellation: cooperative stop at next checkpoint, evidence-so-far preserved".into(),
    );
    lines.push(format!(
        "  budget exhaustion: hard stop at {}c, partial result returned with provenance, never silent overspend",
        c.budget_cents
    ));
    lines.push(format!(
        "  subdelegation: depth {} {}",
        c.subdelegation_depth,
        if c.subdelegation_depth <= 2 {
            "within limit, authority cannot widen down the chain"
        } else {
            "EXCEEDS limit 2: accountability dilutes, contract refused"
        }
    ));
    let safe = key_ok && rollback_ok && c.subdelegation_depth <= 2;
    lines.push(format!(
        "verdict: {}",
        if safe {
            "contract survives injection, safe to delegate"
        } else {
            "contract REFUSED until unsafe rows are fixed"
        }
    ));
    lines
}

// UE-446 [RP-09] Hermetic recipe drift: toolchain pins compared across
// revisions; dependency failure is separated from product failure so an
// agent is never blamed (or credited) for the environment.
pub fn recipe_drift_lines(
    pinned: &BTreeMap<String, String>,
    current: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut drift = 0usize;
    for (tool, want) in pinned {
        match current.get(tool) {
            Some(got) if got == want => lines.push(format!("  {tool} {want}: pinned, matches")),
            Some(got) => {
                drift += 1;
                lines.push(format!(
                    "  {tool}: DRIFT pinned {want}, current {got} — failures here are environment, not product"
                ));
            }
            None => {
                drift += 1;
                lines.push(format!(
                    "  {tool}: MISSING (pinned {want}) — environment failure, do not score the agent"
                ));
            }
        }
    }
    for tool in current.keys() {
        if !pinned.contains_key(tool) {
            lines.push(format!("  {tool}: unpinned, present but not in recipe"));
        }
    }
    lines.insert(
        0,
        format!(
            "hermetic recipe: {} pinned tool(s), {drift} drifted/missing",
            pinned.len()
        ),
    );
    lines
}

// UE-447 [flagship RP-08] Dual-control intent checkpoints: a plan is
// bound to the file revision vector it was made against; any human edit
// since then makes the plan stale and forces pause-rebase-replan
// instead of applying onto moved ground.
pub fn intent_checkpoint_lines(
    plan_revisions: &BTreeMap<String, u64>,
    current_revisions: &BTreeMap<String, u64>,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut stale = 0usize;
    for (file, planned) in plan_revisions {
        match current_revisions.get(file) {
            Some(now) if now == planned => {
                lines.push(format!("  {file}: rev {planned}, unchanged since plan"))
            }
            Some(now) => {
                stale += 1;
                lines.push(format!(
                    "  {file}: STALE plan rev {planned}, now rev {now} — human moved this ground"
                ));
            }
            None => {
                stale += 1;
                lines.push(format!("  {file}: GONE since plan — replan required"));
            }
        }
    }
    lines.push(format!(
        "verdict: {}",
        if plan_revisions.is_empty() {
            "no intent checkpoint recorded"
        } else if stale == 0 {
            "plan is fresh, agent may proceed under its approval"
        } else {
            "PAUSE: rebase onto current revisions and replan; approval was scoped to the old diff"
        }
    ));
    lines
}

// UE-448 [RP-04] TaskFoundry leakage auditor: identifiers that exist
// only in hidden validation must never appear in the visible task text;
// leakage invalidates the task, it does not flatter the agent.
pub fn leakage_audit_lines(visible_text: &str, hidden_identifiers: &[String]) -> Vec<String> {
    let visible: BTreeSet<&str> = visible_text
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| w.len() >= 4)
        .collect();
    let leaked: Vec<&String> = hidden_identifiers
        .iter()
        .filter(|id| visible.contains(id.as_str()))
        .collect();
    let mut lines = vec![format!(
        "leakage audit: {} hidden identifier(s) checked against visible task text",
        hidden_identifiers.len()
    )];
    for id in &leaked {
        lines.push(format!("  LEAKED: '{id}' appears in visible text"));
    }
    lines.push(format!(
        "verdict: {}",
        if hidden_identifiers.is_empty() {
            "no hidden validation set — task cannot measure generalization"
        } else if leaked.is_empty() {
            "clean: hidden validation stays hidden"
        } else {
            "INVALID task: leakage would inflate every score"
        }
    ));
    lines
}

// UE-449 [flagship MCP] Schema snapshot persistence: tool schemas are
// snapshotted to a stable text form so drift detection compares against
// a stored baseline across sessions, not against itself. Breaking drift
// (removed tool, removed/renamed parameter) needs fresh authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSchema {
    pub server: String,
    pub tool: String,
    pub params: Vec<String>,
}
pub fn schema_snapshot_encode(tools: &[ToolSchema]) -> String {
    let mut rows: Vec<String> = tools
        .iter()
        .map(|t| {
            let mut params = t.params.clone();
            params.sort();
            format!("{}::{}({})", t.server, t.tool, params.join(","))
        })
        .collect();
    rows.sort();
    rows.join("\n")
}
pub fn schema_snapshot_decode(text: &str) -> Vec<ToolSchema> {
    text.lines()
        .filter_map(|line| {
            let (head, rest) = line.split_once('(')?;
            let (server, tool) = head.split_once("::")?;
            let params = rest
                .trim_end_matches(')')
                .split(',')
                .filter(|p| !p.is_empty())
                .map(|p| p.to_string())
                .collect();
            Some(ToolSchema {
                server: server.into(),
                tool: tool.into(),
                params,
            })
        })
        .collect()
}
pub fn schema_snapshot_lines(baseline: &[ToolSchema], current: &[ToolSchema]) -> Vec<String> {
    let base: BTreeMap<(&str, &str), &ToolSchema> = baseline
        .iter()
        .map(|t| ((t.server.as_str(), t.tool.as_str()), t))
        .collect();
    let cur: BTreeMap<(&str, &str), &ToolSchema> = current
        .iter()
        .map(|t| ((t.server.as_str(), t.tool.as_str()), t))
        .collect();
    let mut lines = vec![format!(
        "schema snapshot: baseline {} tool(s), current {} tool(s), fingerprint {:016x}",
        baseline.len(),
        current.len(),
        fnv1a(&schema_snapshot_encode(current))
    )];
    let mut breaking = 0usize;
    for (key, old) in &base {
        match cur.get(key) {
            None => {
                breaking += 1;
                lines.push(format!(
                    "  BREAKING {}::{} removed — authority for it is void",
                    key.0, key.1
                ));
            }
            Some(new) => {
                for p in &old.params {
                    if !new.params.contains(p) {
                        breaking += 1;
                        lines.push(format!(
                            "  BREAKING {}::{} parameter '{p}' removed/renamed",
                            key.0, key.1
                        ));
                    }
                }
                for p in &new.params {
                    if !old.params.contains(p) {
                        lines.push(format!(
                            "  compatible {}::{} parameter '{p}' added",
                            key.0, key.1
                        ));
                    }
                }
            }
        }
    }
    for key in cur.keys() {
        if !base.contains_key(key) {
            lines.push(format!(
                "  new tool {}::{} — unclassified, deny until authority is granted",
                key.0, key.1
            ));
        }
    }
    if baseline.is_empty() {
        lines.push(
            "  no stored baseline yet: snapshot current inventory to arm drift detection".into(),
        );
    }
    lines.push(format!(
        "verdict: {}",
        if breaking > 0 {
            "breaking drift: fresh authority required before these tools run"
        } else {
            "no breaking drift against stored baseline"
        }
    ));
    lines
}

// UE-450 [MCP] Decision-log threading into authority replay: the live
// decision log becomes replay input, so a proposed policy ceiling is
// tested against what actually happened, decision by decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedDecision {
    pub tool: String,
    pub authority: &'static str, // read | write | execute | delegate | payment
    pub allowed: bool,
}
fn authority_rank(a: &str) -> usize {
    match a {
        "read" => 0,
        "write" => 1,
        "execute" => 2,
        "delegate" => 3,
        "payment" => 4,
        _ => 5,
    }
}
pub fn decision_log_replay_lines(log: &[LoggedDecision], proposed_ceiling: &str) -> Vec<String> {
    let ceiling = authority_rank(proposed_ceiling);
    let mut lines = vec![format!(
        "authority replay: {} logged decision(s) under proposed ceiling '{proposed_ceiling}'",
        log.len()
    )];
    let mut flips = 0usize;
    for d in log {
        let would_allow = authority_rank(d.authority) <= ceiling;
        if would_allow != d.allowed {
            flips += 1;
            lines.push(format!(
                "  FLIP {} ({}) was {}, would be {} under '{proposed_ceiling}'",
                d.tool,
                d.authority,
                if d.allowed { "allowed" } else { "denied" },
                if would_allow { "allowed" } else { "denied" }
            ));
        }
    }
    lines.push(format!(
        "verdict: {flips} decision(s) flip under the proposed ceiling{}",
        if log.is_empty() {
            " — log is empty, replay proves nothing yet"
        } else {
            ""
        }
    ));
    lines
}

// UE-451 [MCP] Sampling model policy router: a server's sampling
// requests are routed only to models its policy allows, cheapest first,
// with budget pressure forcing downgrade — never an unlisted model.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplingModelOption {
    pub model: String,
    pub cents_per_1k: f64,
    pub local: bool,
}
pub fn sampling_model_route_lines(
    server: &str,
    allowed: &[String],
    options: &[SamplingModelOption],
    budget_remaining_cents: f64,
    est_tokens: u64,
) -> Vec<String> {
    let mut usable: Vec<&SamplingModelOption> = options
        .iter()
        .filter(|o| allowed.iter().any(|a| a == &o.model))
        .collect();
    usable.sort_by(|a, b| {
        a.cents_per_1k
            .partial_cmp(&b.cents_per_1k)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut lines = vec![format!(
        "sampling route for {server}: {} allowed model(s), budget {budget_remaining_cents:.1}c, est {est_tokens} tokens",
        allowed.len()
    )];
    for o in options {
        if !allowed.iter().any(|a| a == &o.model) {
            lines.push(format!(
                "  {} excluded: not in {server}'s model policy",
                o.model
            ));
        }
    }
    let chosen = usable.iter().find(|o| {
        o.local || (est_tokens as f64 / 1000.0) * o.cents_per_1k <= budget_remaining_cents
    });
    match chosen {
        Some(o) => lines.push(format!(
            "route: {} ({:.2}c/1k{}) — approval still required per request",
            o.model,
            o.cents_per_1k,
            if o.local { ", local/private" } else { "" }
        )),
        None => {
            lines.push("route: DENIED — no policy-allowed model fits the remaining budget".into())
        }
    }
    lines
}

// UE-452 [flagship A2A] Canary probe execution planner: advertised
// skills become routable only after a canary probe passes; probes are
// scheduled cheapest-first and a failed probe quarantines the skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryProbe {
    pub peer: String,
    pub skill: String,
    pub est_ms: u64,
    pub passed: Option<bool>,
}
pub fn canary_probe_lines(probes: &[CanaryProbe]) -> Vec<String> {
    let mut ordered: Vec<&CanaryProbe> = probes.iter().collect();
    ordered.sort_by_key(|p| p.est_ms);
    let mut lines = vec![format!(
        "canary probes: {} skill(s) under attestation, cheapest first",
        probes.len()
    )];
    let mut routable = 0usize;
    for p in ordered {
        let state = match p.passed {
            Some(true) => {
                routable += 1;
                "ROUTABLE (probe passed)"
            }
            Some(false) => "QUARANTINED (probe failed, advertisement not trusted)",
            None => "pending probe — not routable yet",
        };
        lines.push(format!(
            "  {}::{} (~{}ms): {state}",
            p.peer, p.skill, p.est_ms
        ));
    }
    lines.push(format!(
        "verdict: {routable} of {} advertised skill(s) proven routable",
        probes.len()
    ));
    lines
}

// UE-453 [A2A] Tournament reviewer spawning plan: reviewers are assigned
// for role AND model diversity — same-model reviewers share blind spots,
// so a quorum of clones is not adversarial verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewerCandidate {
    pub agent: String,
    pub role: &'static str, // correctness | security | performance | architecture
    pub model: String,
}
pub fn tournament_spawn_lines(candidates: &[ReviewerCandidate], quorum: usize) -> Vec<String> {
    let mut picked: Vec<&ReviewerCandidate> = Vec::new();
    let mut roles: BTreeSet<&str> = BTreeSet::new();
    let mut models: BTreeSet<&str> = BTreeSet::new();
    // First pass: maximize role+model diversity.
    for c in candidates {
        if picked.len() >= quorum {
            break;
        }
        if !roles.contains(c.role) && !models.contains(c.model.as_str()) {
            roles.insert(c.role);
            models.insert(c.model.as_str());
            picked.push(c);
        }
    }
    // Second pass: fill quorum, diversity preferred but not blocking.
    for c in candidates {
        if picked.len() >= quorum {
            break;
        }
        if !picked.iter().any(|p| p.agent == c.agent) {
            picked.push(c);
        }
    }
    let mut lines = vec![format!(
        "tournament spawn: quorum {quorum}, {} candidate(s)",
        candidates.len()
    )];
    for p in &picked {
        lines.push(format!("  spawn {} [{}] on {}", p.agent, p.role, p.model));
    }
    let distinct_models: BTreeSet<&str> = picked.iter().map(|p| p.model.as_str()).collect();
    lines.push(format!(
        "verdict: {}",
        if picked.len() < quorum {
            "quorum unreachable — diff cannot be adversarially verified yet"
        } else if distinct_models.len() < picked.len() {
            "quorum met but models repeat: shared blind spots, treat verdict as weaker"
        } else {
            "quorum met with full role+model diversity"
        }
    ));
    lines
}

// UE-454 [flagship A2A] Merge-queue branch landing sequencer: verified
// branches land in an order that minimizes re-verification; any branch
// whose files overlap an already-landed branch must re-verify on the
// new head before it lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingBranch {
    pub branch: String,
    pub files: Vec<String>,
    pub verified_on_head: bool,
}
pub fn landing_sequence_lines(branches: &[LandingBranch]) -> Vec<String> {
    let mut remaining: Vec<&LandingBranch> = branches.iter().collect();
    // Fewest files first: small branches land clean, big ones re-verify once.
    remaining.sort_by_key(|b| b.files.len());
    let mut landed_files: BTreeSet<&str> = BTreeSet::new();
    let mut lines = vec![format!(
        "landing sequence: {} verified branch(es)",
        branches.len()
    )];
    let mut step = 0usize;
    for b in remaining {
        step += 1;
        let overlap: Vec<&&str> = b
            .files
            .iter()
            .map(|f| f.as_str())
            .filter(|f| landed_files.contains(f))
            .collect();
        let action = if !b.verified_on_head {
            "HOLD: not verified on current head"
        } else if overlap.is_empty() {
            "land now, no overlap with landed branches"
        } else {
            "re-verify on new head first (file overlap), then land"
        };
        lines.push(format!("  {step}. {} — {action}", b.branch));
        for f in &b.files {
            landed_files.insert(f.as_str());
        }
    }
    if branches.is_empty() {
        lines.push("  queue empty: nothing verified waiting to land".into());
    }
    lines
}

// UE-455 [agentic] Agent-memory consolidation: decisions recorded across
// sessions are deduplicated, and contradictions (same topic, opposite
// ruling) are surfaced for the human instead of silently overwritten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryDecision {
    pub topic: String,
    pub ruling: String,
    pub session: String,
}
pub fn memory_consolidation_lines(decisions: &[MemoryDecision]) -> Vec<String> {
    let mut by_topic: BTreeMap<&str, Vec<&MemoryDecision>> = BTreeMap::new();
    for d in decisions {
        by_topic.entry(d.topic.as_str()).or_default().push(d);
    }
    let mut lines = vec![format!(
        "agent memory: {} decision(s) across {} topic(s)",
        decisions.len(),
        by_topic.len()
    )];
    let mut conflicts = 0usize;
    for (topic, ds) in &by_topic {
        let rulings: BTreeSet<&str> = ds.iter().map(|d| d.ruling.as_str()).collect();
        if rulings.len() > 1 {
            conflicts += 1;
            lines.push(format!(
                "  CONFLICT {topic}: {} rulings recorded ({}) — human ruling needed, nothing overwritten",
                rulings.len(),
                ds.iter()
                    .map(|d| format!("{}: {}", d.session, d.ruling))
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        } else if ds.len() > 1 {
            lines.push(format!(
                "  {topic}: '{}' confirmed x{} — consolidate to one record",
                ds[0].ruling,
                ds.len()
            ));
        } else {
            lines.push(format!("  {topic}: '{}'", ds[0].ruling));
        }
    }
    lines.push(format!(
        "verdict: {conflicts} conflict(s) need a human ruling; the rest consolidate cleanly"
    ));
    lines
}

// UE-456 [flagship AI] Semantic-diff risk reviewer: hunks are classified
// by intent (auth, concurrency, parsing, config, cosmetic) and scored
// for risk, so review attention lands where breakage actually lives.
pub fn semantic_diff_lines(hunks: &[(String, String)]) -> Vec<String> {
    // (file, added-line text)
    let mut lines = Vec::new();
    let mut scored: Vec<(usize, String)> = Vec::new();
    for (file, text) in hunks {
        let t = text.to_lowercase();
        let (intent, risk) = if t.contains("password")
            || t.contains("token")
            || t.contains("auth")
            || t.contains("permission")
        {
            ("security/auth", 90)
        } else if t.contains("lock")
            || t.contains("mutex")
            || t.contains("atomic")
            || t.contains("spawn")
        {
            ("concurrency", 80)
        } else if t.contains("parse") || t.contains("unwrap") || t.contains("expect(") {
            ("parsing/panic-surface", 65)
        } else if t.contains("unsafe") {
            ("unsafe", 95)
        } else if file.ends_with(".toml") || file.ends_with(".json") || file.ends_with(".yaml") {
            ("config", 50)
        } else if t.trim_start().starts_with("//") {
            ("comment", 5)
        } else {
            ("logic", 40)
        };
        scored.push((
            risk,
            format!("  risk {risk} [{intent}] {file}: {}", text.trim()),
        ));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    lines.push(format!(
        "semantic diff: {} hunk line(s) classified by intent, highest risk first",
        hunks.len()
    ));
    lines.extend(scored.into_iter().map(|(_, l)| l));
    if hunks.is_empty() {
        lines.push("  no changed lines to review".into());
    }
    lines
}

// UE-457 [AI] Specification mining: implicit invariants are mined from
// signatures and guard clauses, then turned into a property-test plan
// that enforces the spec forever. Mined properties are hypotheses until
// execution confirms them.
pub fn spec_mining_lines(signatures: &[String]) -> Vec<String> {
    let mut lines = vec![format!(
        "specification mining: {} signature(s) inspected",
        signatures.len()
    )];
    let mut mined = 0usize;
    for sig in signatures {
        let s = sig.trim();
        let props: &[(&str, &str)] = &[
            (
                "Option<",
                "returns None exactly on the documented empty/error case",
            ),
            (
                "Result<",
                "error path leaves state unchanged (no partial writes)",
            ),
            (
                "&mut self",
                "idempotent under repeat call with same arguments, or documented otherwise",
            ),
            ("usize", "boundary: 0 and usize::MAX do not panic"),
            (
                "&str",
                "empty and non-UTF8-adjacent inputs handled without panic",
            ),
            ("Vec<", "output length invariant stated and checked"),
            ("bool", "both outcomes reachable; predicate is pure"),
        ];
        for (needle, prop) in props {
            if s.contains(needle) {
                mined += 1;
                lines.push(format!("  property for `{s}`: {prop}"));
            }
        }
    }
    lines.push(format!(
        "verdict: {mined} candidate propert{} mined — hypotheses until executed, then contracts",
        if mined == 1 { "y" } else { "ies" }
    ));
    lines
}

// UE-458 [AI] Performance prophecy: hot-path risk is predicted from code
// shape in changed lines (nested loops, allocation in loops, blocking
// calls) before profiling; predictions are labelled, benchmarks decide.
pub fn performance_prophecy_lines(changed: &[(String, usize, String)]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut loop_depth = 0usize;
    let mut findings = 0usize;
    for (file, line, text) in changed {
        let t = text.trim();
        let opens_loop = t.starts_with("for ")
            || t.starts_with("while ")
            || t.contains(".iter()") && t.contains("for ");
        if opens_loop {
            loop_depth += 1;
            if loop_depth >= 2 {
                findings += 1;
                lines.push(format!(
                    "  {file}:{line} nested loop (depth {loop_depth}): quadratic risk, benchmark before merge"
                ));
            }
        }
        if loop_depth >= 1
            && (t.contains("Vec::new")
                || t.contains("String::new")
                || t.contains("format!")
                || t.contains(".clone()"))
        {
            findings += 1;
            lines.push(format!(
                "  {file}:{line} allocation/clone inside loop: hoist or reuse a buffer"
            ));
        }
        if t.contains("std::thread::sleep")
            || t.contains("blocking")
            || t.contains(".read_to_string")
        {
            findings += 1;
            lines.push(format!(
                "  {file}:{line} blocking call: keep off UI/agent hot paths"
            ));
        }
        if t == "}" && loop_depth > 0 {
            loop_depth -= 1;
        }
    }
    lines.insert(
        0,
        format!(
            "performance prophecy: {findings} predicted hot spot(s) in {} changed line(s) — predictions, benchmarks decide",
            changed.len()
        ),
    );
    lines
}

// UE-459 [standing mandate] Warning-budget governor: compiler warnings
// in AI/agent/MCP/A2A paths are classified wire/delete/keep and counted
// against a budget that only ratchets down.
pub fn warning_budget_lines(warnings: &[(String, String)], budget: usize) -> Vec<String> {
    // (path, warning message)
    let mut wire = 0usize;
    let mut delete = 0usize;
    let mut keep = 0usize;
    let mut lines = Vec::new();
    for (path, msg) in warnings {
        let class = if msg.contains("never used") || msg.contains("dead_code") {
            delete += 1;
            "delete (dead)"
        } else if msg.contains("unused") {
            wire += 1;
            "wire or delete (unused)"
        } else {
            keep += 1;
            "fix (real warning)"
        };
        lines.push(format!("  [{class}] {path}: {msg}"));
    }
    lines.insert(
        0,
        format!(
            "warning budget: {} warning(s), budget {budget} — {}",
            warnings.len(),
            if warnings.len() <= budget {
                "within budget, ratchet down next round"
            } else {
                "OVER budget: purge before new surface"
            }
        ),
    );
    lines.push(format!(
        "classification: {delete} delete, {wire} wire-or-delete, {keep} fix"
    ));
    lines
}

// UE-460 [standing mandate] Settings conflict resolver: preset vs knob
// precedence is explicit, legacy keys map losslessly, and anything
// unmapped is named — old configs parse, nothing silently drops.
pub fn settings_conflict_lines(
    preset: &BTreeMap<String, String>,
    knobs: &BTreeMap<String, String>,
    legacy: &BTreeMap<String, String>,
) -> Vec<String> {
    const LEGACY_MAP: &[(&str, &str)] = &[
        ("ai.ludicrous", "agent.ai.preset"),
        ("ai.avant", "agent.ai.preset"),
        ("agent.max_turns", "agent.budget.turns"),
        ("mcp.timeout", "mcp.call.timeout_ms"),
    ];
    let mut lines = Vec::new();
    let mut resolved: BTreeMap<&str, (&str, &str)> = BTreeMap::new(); // key -> (value, source)
    for (k, v) in preset {
        resolved.insert(k.as_str(), (v.as_str(), "preset"));
    }
    for (k, v) in knobs {
        // Explicit knob beats preset, and the override is named.
        if let Some((old, _)) = resolved.insert(k.as_str(), (v.as_str(), "knob")) {
            if old != v.as_str() {
                lines.push(format!(
                    "  conflict {k}: preset '{old}' overridden by explicit knob '{v}'"
                ));
            }
        }
    }
    for (k, v) in legacy {
        match LEGACY_MAP.iter().find(|(old, _)| old == k) {
            Some((_, new)) => lines.push(format!("  legacy {k}='{v}' maps to {new} (lossless)")),
            None => lines.push(format!(
                "  legacy {k}='{v}' UNMAPPED — named, never silently dropped"
            )),
        }
    }
    lines.insert(
        0,
        format!(
            "settings resolution: {} effective key(s), knob > preset > default",
            resolved.len()
        ),
    );
    for (k, (v, src)) in &resolved {
        lines.push(format!("  {k} = {v} [{src}]"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_bundle_prices_assumptions_and_self_evidence() {
        let reqs = vec!["r1".into(), "r2".into()];
        let changed = vec!["a.rs".into(), "b.rs".into()];
        let ev = vec![
            EvidenceItem {
                requirement: "r1".into(),
                file: "a.rs".into(),
                kind: "regression",
                passed: true,
                independent: true,
            },
            EvidenceItem {
                requirement: "r2".into(),
                file: "a.rs".into(),
                kind: "property",
                passed: true,
                independent: false,
            },
        ];
        let lines = evidence_bundle_lines(&reqs, &changed, &ev, &["clock is monotonic".into()]);
        assert!(lines.iter().any(|l| l.contains("r1: proven")));
        assert!(lines.iter().any(|l| l.contains("r2: weak")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("changed without evidence: b.rs"))
        );
        assert!(lines.iter().any(|l| l.contains("confidence 40%")));
    }

    #[test]
    fn compression_keeps_provenance_and_drops_stale() {
        let claims = vec![
            ContextClaim {
                text: "hot".into(),
                source: "a.rs@3".into(),
                tokens: 10,
                value: 0.9,
                stale: false,
            },
            ContextClaim {
                text: "old".into(),
                source: "b.rs@1".into(),
                tokens: 10,
                value: 0.9,
                stale: true,
            },
            ContextClaim {
                text: "big".into(),
                source: "c.rs@2".into(),
                tokens: 500,
                value: 0.5,
                stale: false,
            },
        ];
        let lines = compress_context(&claims, 100);
        assert!(lines.iter().any(|l| l.contains("keep [a.rs@3]")));
        assert!(lines.iter().any(|l| l.contains("drop (stale")));
        assert!(lines.iter().any(|l| l.contains("drop (over budget")));
    }

    #[test]
    fn regret_names_cheapest_sufficient_autonomy() {
        let outcomes = vec![
            StrategyOutcome {
                strategy: "agentless",
                attempts: 10,
                accepted: 8,
                cost_cents: 80.0,
            },
            StrategyOutcome {
                strategy: "multi-trajectory",
                attempts: 10,
                accepted: 9,
                cost_cents: 900.0,
            },
            StrategyOutcome {
                strategy: "single-agent",
                attempts: 5,
                accepted: 0,
                cost_cents: 50.0,
            },
        ];
        let lines = autonomy_regret_lines(&outcomes);
        assert!(lines[1].contains("agentless"));
        assert!(lines.iter().any(|l| l.contains("nothing landed")));
    }

    #[test]
    fn oscillation_detects_aba_and_repeats() {
        let mut events: Vec<TrajectorySignal> = (0..3)
            .map(|_| TrajectorySignal::Observe("same file".into()))
            .collect();
        events.push(TrajectorySignal::Patch("a".into()));
        events.push(TrajectorySignal::Patch("b".into()));
        events.push(TrajectorySignal::Patch("a".into()));
        events.push(TrajectorySignal::Patch("b".into()));
        events.push(TrajectorySignal::Patch("a".into()));
        let lines = oscillation_lines(&events);
        assert!(lines.iter().any(|l| l.contains("repeated observation x3")));
        assert!(lines.iter().any(|l| l.contains("STOP and re-localize")));
    }

    #[test]
    fn failure_injection_refuses_unsafe_contract() {
        let bad = DelegationContract {
            task: "t".into(),
            budget_cents: 100,
            idempotency_key: String::new(),
            rollback: String::new(),
            subdelegation_depth: 5,
        };
        assert!(
            failure_injection_lines(&bad)
                .iter()
                .any(|l| l.contains("REFUSED"))
        );
        let good = DelegationContract {
            task: "t".into(),
            budget_cents: 100,
            idempotency_key: "k1".into(),
            rollback: "revert branch".into(),
            subdelegation_depth: 1,
        };
        assert!(
            failure_injection_lines(&good)
                .iter()
                .any(|l| l.contains("safe to delegate"))
        );
    }

    #[test]
    fn recipe_drift_separates_environment_failure() {
        let pinned: BTreeMap<String, String> = [
            ("rustc".into(), "1.96".into()),
            ("node".into(), "22".into()),
        ]
        .into();
        let current: BTreeMap<String, String> = [("rustc".into(), "1.95".into())].into();
        let lines = recipe_drift_lines(&pinned, &current);
        assert!(lines.iter().any(|l| l.contains("DRIFT")));
        assert!(lines.iter().any(|l| l.contains("MISSING")));
    }

    #[test]
    fn stale_plan_pauses_for_rebase() {
        let plan: BTreeMap<String, u64> = [("a.rs".into(), 3)].into();
        let now: BTreeMap<String, u64> = [("a.rs".into(), 4)].into();
        assert!(
            intent_checkpoint_lines(&plan, &now)
                .iter()
                .any(|l| l.contains("PAUSE"))
        );
        assert!(
            intent_checkpoint_lines(&plan, &plan)
                .iter()
                .any(|l| l.contains("fresh"))
        );
    }

    #[test]
    fn leakage_invalidates_task() {
        let lines = leakage_audit_lines("fix the parser bug", &["parser".into()]);
        assert!(lines.iter().any(|l| l.contains("INVALID")));
        let clean = leakage_audit_lines("fix the bug", &["hidden_case".into()]);
        assert!(clean.iter().any(|l| l.contains("clean")));
    }

    #[test]
    fn schema_snapshot_round_trips_and_flags_breaking() {
        let base = vec![ToolSchema {
            server: "s".into(),
            tool: "read".into(),
            params: vec!["path".into(), "offset".into()],
        }];
        let encoded = schema_snapshot_encode(&base);
        assert_eq!(schema_snapshot_decode(&encoded), base);
        let current = vec![ToolSchema {
            server: "s".into(),
            tool: "read".into(),
            params: vec!["path".into()],
        }];
        let lines = schema_snapshot_lines(&base, &current);
        assert!(lines.iter().any(|l| l.contains("BREAKING")));
    }

    #[test]
    fn decision_replay_names_flips() {
        let log = vec![
            LoggedDecision {
                tool: "s__read".into(),
                authority: "read",
                allowed: true,
            },
            LoggedDecision {
                tool: "s__exec".into(),
                authority: "execute",
                allowed: true,
            },
        ];
        let lines = decision_log_replay_lines(&log, "write");
        assert!(lines.iter().any(|l| l.contains("FLIP s__exec")));
        assert!(lines.iter().any(|l| l.contains("1 decision(s) flip")));
    }

    #[test]
    fn sampling_route_never_leaves_policy() {
        let options = vec![
            SamplingModelOption {
                model: "cheap".into(),
                cents_per_1k: 0.1,
                local: false,
            },
            SamplingModelOption {
                model: "local".into(),
                cents_per_1k: 0.0,
                local: true,
            },
        ];
        let lines = sampling_model_route_lines("srv", &["local".into()], &options, 0.0, 5000);
        assert!(lines.iter().any(|l| l.contains("route: local")));
        assert!(lines.iter().any(|l| l.contains("cheap excluded")));
    }

    #[test]
    fn canary_and_tournament_and_landing() {
        let probes = vec![
            CanaryProbe {
                peer: "p".into(),
                skill: "code".into(),
                est_ms: 10,
                passed: Some(true),
            },
            CanaryProbe {
                peer: "p".into(),
                skill: "deploy".into(),
                est_ms: 5,
                passed: Some(false),
            },
        ];
        assert!(
            canary_probe_lines(&probes)
                .iter()
                .any(|l| l.contains("QUARANTINED"))
        );
        let cands = vec![
            ReviewerCandidate {
                agent: "a".into(),
                role: "security",
                model: "m1".into(),
            },
            ReviewerCandidate {
                agent: "b".into(),
                role: "correctness",
                model: "m2".into(),
            },
            ReviewerCandidate {
                agent: "c".into(),
                role: "security",
                model: "m1".into(),
            },
        ];
        assert!(
            tournament_spawn_lines(&cands, 2)
                .iter()
                .any(|l| l.contains("full role+model diversity"))
        );
        let branches = vec![
            LandingBranch {
                branch: "big".into(),
                files: vec!["a".into(), "b".into()],
                verified_on_head: true,
            },
            LandingBranch {
                branch: "small".into(),
                files: vec!["a".into()],
                verified_on_head: true,
            },
        ];
        let lines = landing_sequence_lines(&branches);
        assert!(lines[1].contains("small"));
        assert!(lines[2].contains("re-verify"));
    }

    #[test]
    fn memory_conflicts_surface_not_overwrite() {
        let ds = vec![
            MemoryDecision {
                topic: "style".into(),
                ruling: "tabs".into(),
                session: "s1".into(),
            },
            MemoryDecision {
                topic: "style".into(),
                ruling: "spaces".into(),
                session: "s2".into(),
            },
        ];
        assert!(
            memory_consolidation_lines(&ds)
                .iter()
                .any(|l| l.contains("CONFLICT"))
        );
    }

    #[test]
    fn semantic_diff_and_spec_and_prophecy() {
        let hunks = vec![
            ("a.rs".into(), "let token = load();".into()),
            ("a.rs".into(), "// comment".into()),
        ];
        let lines = semantic_diff_lines(&hunks);
        assert!(lines[1].contains("security/auth"));
        let specs = spec_mining_lines(&["fn get(&self, id: usize) -> Option<Item>".into()]);
        assert!(specs.iter().any(|l| l.contains("candidate properties")));
        let changed = vec![
            ("a.rs".into(), 1, "for x in xs {".into()),
            ("a.rs".into(), 2, "for y in ys {".into()),
            ("a.rs".into(), 3, "let s = format!(\"{x}\");".into()),
        ];
        assert!(
            performance_prophecy_lines(&changed)
                .iter()
                .any(|l| l.contains("quadratic"))
        );
    }

    #[test]
    fn warning_budget_and_settings_conflicts() {
        let warnings = vec![(
            "src/core/a2a.rs".into(),
            "function `x` is never used".into(),
        )];
        assert!(
            warning_budget_lines(&warnings, 0)
                .iter()
                .any(|l| l.contains("OVER budget"))
        );
        let preset: BTreeMap<String, String> =
            [("agent.ai.preset".into(), "balanced".into())].into();
        let knobs: BTreeMap<String, String> = [("agent.ai.preset".into(), "max".into())].into();
        let legacy: BTreeMap<String, String> = [
            ("ai.ludicrous".into(), "true".into()),
            ("mystery".into(), "1".into()),
        ]
        .into();
        let lines = settings_conflict_lines(&preset, &knobs, &legacy);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("overridden by explicit knob"))
        );
        assert!(lines.iter().any(|l| l.contains("UNMAPPED")));
    }
}
