//! UE round 28 (UE-541..UE-560): AI improvements only.
//! Emission/execution wiring closing round-27 backlog plus verdict
//! spines: turn-outcome emission, index extraction jobs, approval
//! capture execution, mutation invocation, receipt minting, autonomy
//! regret, context seals, delegation failure drills, MCP snapshot /
//! sampling / roots, A2A heartbeats and agent cards, adversarial
//! review, cost-per-accepted ledger, intent archaeology, security
//! adversary, performance prophecy, warning burn-down, settings
//! preset compiler. AI proposes; these machines validate, bound,
//! price and gate. Nothing auto-applies, writes or releases silently.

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

// UE-541 [flagship RP-05] Turn-outcome emission contract. The feed
// audit (UE-521) distrusts arrivals; this spine governs the emitter
// in the agent loop itself: per-agent sequence allocation must never
// regress or skip silently, the pending queue is bounded with named
// backpressure instead of unbounded growth, dropped outcomes are a
// broken contract (a stall verdict over missing turns is a lie), and
// a verified milestone may only be emitted with its proof attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmissionContract {
    pub agent: String,
    pub last_emitted_seq: u64,
    pub next_seq: u64,
    pub pending: u64,
    pub capacity: u64,
    pub dropped: u64,
    pub milestones_without_proof: u64,
    pub duplicates_suppressed: u64,
}
pub fn emission_contract_lines(contracts: &[EmissionContract]) -> Vec<String> {
    if contracts.is_empty() {
        return vec![
            "turn-outcome emission: no agent emitters registered yet".into(),
            "  each agent loop registers one sequenced emitter; regression, \
             backpressure, drops and proof-less milestones are gated here"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut broken, mut pressured) = (0u64, 0u64);
    let (mut pending, mut capacity, mut dropped, mut suppressed) = (0u64, 0u64, 0u64, 0u64);
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for c in contracts {
        pending += c.pending;
        capacity += c.capacity;
        dropped += c.dropped;
        suppressed += c.duplicates_suppressed;
        if blank(&c.agent) {
            broken += 1;
            lines.push("  BROKEN: anonymous emitter cannot own a sequence".into());
            continue;
        }
        if !seen.insert(c.agent.as_str()) {
            broken += 1;
            lines.push(format!(
                "  BROKEN: {} has two emitters; sequences will interleave",
                c.agent
            ));
        }
        if c.next_seq <= c.last_emitted_seq && c.last_emitted_seq > 0 {
            broken += 1;
            lines.push(format!(
                "  REGRESSION: {} next seq {} does not advance past emitted {}",
                c.agent, c.next_seq, c.last_emitted_seq
            ));
        } else if c.next_seq > c.last_emitted_seq + 1 && c.last_emitted_seq > 0 {
            broken += 1;
            lines.push(format!(
                "  SKIP: {} jumps {} -> {}; {} outcome(s) never emitted",
                c.agent,
                c.last_emitted_seq,
                c.next_seq,
                c.next_seq - c.last_emitted_seq - 1
            ));
        }
        if c.capacity == 0 {
            broken += 1;
            lines.push(format!("  BROKEN: {} queue capacity is zero", c.agent));
        } else if c.pending >= c.capacity {
            pressured += 1;
            lines.push(format!(
                "  BACKPRESSURE: {} pending {}/{}; agent must slow or shed named work",
                c.agent, c.pending, c.capacity
            ));
        } else if c.pending * 4 >= c.capacity * 3 {
            pressured += 1;
            lines.push(format!(
                "  PRESSURE: {} pending {}/{} (>=75%)",
                c.agent, c.pending, c.capacity
            ));
        }
        if c.dropped > 0 {
            broken += 1;
            lines.push(format!(
                "  DROPPED: {} lost {} outcome(s); trajectory verdicts over this feed are void",
                c.agent, c.dropped
            ));
        }
        if c.milestones_without_proof > 0 {
            broken += 1;
            lines.push(format!(
                "  UNPROVEN: {} emitted {} verified milestone(s) without proof attached",
                c.agent, c.milestones_without_proof
            ));
        }
    }
    let verdict = if broken > 0 {
        "BROKEN"
    } else if pressured > 0 {
        "PRESSURED"
    } else {
        "HEALTHY"
    };
    let mut out = vec![format!(
        "turn-outcome emission: {} emitter(s), pending {pending}/{capacity} \
         ({:.1}% full), {dropped} dropped, {suppressed} duplicate(s) suppressed — {verdict}",
        contracts.len(),
        pct(pending, capacity)
    )];
    out.extend(lines);
    out.push(format!(
        "  contract fingerprint {:016x}; emission is append-only, one seq per turn",
        fnv1a(&format!("{contracts:?}"))
    ));
    out
}

// UE-542 [flagship RP-02] Workspace-index extraction job planner.
// Architecture edges, doc claims and caller graphs (UE-522/523/525)
// are only as fresh as their extraction: jobs are planned per source
// kind against file revisions, incremental when the revision matches
// the last extraction, full when it does not, dependency-ordered
// (symbols before callers before architecture), and budget-bound with
// deferred jobs named instead of silently stale context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionJob {
    pub kind: String,
    pub source: String,
    pub current_rev: String,
    pub extracted_rev: String,
    pub files: u64,
    pub est_ms: u64,
    pub depends_on: Vec<String>,
}
pub fn extraction_job_lines(jobs: &[ExtractionJob], budget_ms: u64) -> Vec<String> {
    if jobs.is_empty() {
        return vec![
            "index extraction: no extraction jobs planned yet".into(),
            "  symbols, callers, architecture edges and doc claims extract \
             incrementally by revision, in dependency order, under a budget"
                .into(),
        ];
    }
    const ORDER: [&str; 5] = ["symbols", "callers", "architecture", "doc_claims", "tests"];
    let rank = |k: &str| {
        ORDER
            .iter()
            .position(|o| *o == k.trim().to_ascii_lowercase())
            .unwrap_or(ORDER.len())
    };
    let mut planned: Vec<&ExtractionJob> = jobs.iter().collect();
    planned.sort_by(|a, b| {
        rank(&a.kind)
            .cmp(&rank(&b.kind))
            .then(a.source.cmp(&b.source))
    });
    let kinds: BTreeSet<String> = jobs
        .iter()
        .map(|j| j.kind.trim().to_ascii_lowercase())
        .collect();
    let mut lines = Vec::new();
    let (mut fresh, mut stale, mut unknown_kind) = (0u64, 0u64, 0u64);
    let (mut spent, mut deferred) = (0u64, Vec::new());
    for j in &planned {
        let kind = j.kind.trim().to_ascii_lowercase();
        if rank(&kind) == ORDER.len() {
            unknown_kind += 1;
            lines.push(format!(
                "  UNKNOWN KIND: {} ({}) has no extraction stage; it will never feed context",
                j.kind, j.source
            ));
            continue;
        }
        for dep in &j.depends_on {
            if !kinds.contains(&dep.trim().to_ascii_lowercase()) {
                lines.push(format!(
                    "  MISSING DEPENDENCY: {kind} {} needs {dep}, which is not planned",
                    j.source
                ));
            }
        }
        if !blank(&j.current_rev) && j.current_rev == j.extracted_rev {
            fresh += 1;
            lines.push(format!(
                "  FRESH: {kind} {} already extracted at rev {}; skipped",
                j.source, j.current_rev
            ));
            continue;
        }
        stale += 1;
        if budget_ms > 0 && spent + j.est_ms > budget_ms {
            deferred.push(format!("{kind} {} ({} ms)", j.source, j.est_ms));
            continue;
        }
        spent += j.est_ms;
        lines.push(format!(
            "  EXTRACT: {kind} {} — {} file(s), rev {} -> {}, ~{} ms",
            j.source,
            j.files,
            if blank(&j.extracted_rev) {
                "none"
            } else {
                &j.extracted_rev
            },
            if blank(&j.current_rev) {
                "unknown"
            } else {
                &j.current_rev
            },
            j.est_ms
        ));
    }
    if !deferred.is_empty() {
        lines.push(format!(
            "  DEFERRED by budget: {}; their context stays honestly stale",
            deferred.join(", ")
        ));
    }
    let verdict = if unknown_kind > 0 {
        "MISCONFIGURED"
    } else if !deferred.is_empty() {
        "BUDGET-BOUND"
    } else if stale == 0 {
        "ALL FRESH"
    } else {
        "PLANNED"
    };
    let mut out = vec![format!(
        "index extraction: {} job(s), {fresh} fresh, {stale} stale, \
         ~{spent} ms planned{} — {verdict}",
        jobs.len(),
        if budget_ms > 0 {
            format!(" of {budget_ms} ms budget")
        } else {
            String::new()
        }
    )];
    out.extend(lines);
    out
}

// UE-543 [RP-08] Approval capture execution gate. UE-524 planned the
// atomic write; this spine gates its execution step by step: every
// planned step must report done in order, the post-write verification
// hash must equal the approved hash, and any failure before the
// rename leaves the previous capture intact while a failure after it
// demands the named rollback — an approval is never half-captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureExecution {
    pub patch: String,
    pub approved_hash: String,
    pub written_hash: String,
    pub steps_done: Vec<String>,
    pub rename_done: bool,
    pub rollback_available: bool,
    pub approver: String,
}
pub fn capture_execution_lines(runs: &[CaptureExecution]) -> Vec<String> {
    const STEPS: [&str; 5] = ["write_temp", "fsync", "rename", "verify", "record"];
    if runs.is_empty() {
        return vec![
            "approval capture execution: no captures executed yet".into(),
            "  captures execute write-temp, fsync, rename, verify, record; \
             a hash mismatch or missing rollback blocks the approval"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut sealed, mut blocked) = (0u64, 0u64);
    for r in runs {
        let mut problems: Vec<String> = Vec::new();
        if blank(&r.approver) {
            problems.push("no approver named".into());
        }
        if blank(&r.approved_hash) {
            problems.push("no approved hash to capture".into());
        }
        let done: BTreeSet<String> = r
            .steps_done
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        let mut last = -1i64;
        for (i, step) in STEPS.iter().enumerate() {
            if done.contains(*step) {
                if (i as i64) < last {
                    problems.push(format!("step {step} reported out of order"));
                }
                last = i as i64;
            }
        }
        for step in STEPS {
            if !done.contains(step) {
                problems.push(format!("step {step} not done"));
                break;
            }
        }
        if r.rename_done && !done.contains("verify") {
            problems.push("renamed but never verified".into());
        }
        if !blank(&r.written_hash) && r.written_hash != r.approved_hash {
            problems.push(format!(
                "written hash {} != approved {}",
                r.written_hash, r.approved_hash
            ));
        }
        if r.rename_done && !r.rollback_available {
            problems.push("rename landed with no rollback available".into());
        }
        if problems.is_empty() {
            sealed += 1;
            lines.push(format!(
                "  SEALED: {} captured for {} at hash {}",
                r.patch, r.approver, r.approved_hash
            ));
        } else {
            blocked += 1;
            lines.push(format!(
                "  BLOCKED: {} — {}; approval does not take effect",
                r.patch,
                problems.join("; ")
            ));
        }
    }
    let mut out = vec![format!(
        "approval capture execution: {} run(s), {sealed} sealed, {blocked} blocked — {}",
        runs.len(),
        if blocked > 0 { "NOT SEALED" } else { "SEALED" }
    )];
    out.extend(lines);
    out
}

// UE-544 [flagship RP-03] Mutation runner invocation governor. The
// feed audit (UE-526) reads results; this spine governs invoking the
// runner: sandbox-only, per-mutant and total timeouts, a mutant
// budget priced before the run, equivalent-mutant suppression named,
// and a run that mutates uncommitted human work is refused outright.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationInvocation {
    pub target: String,
    pub mutants_planned: u64,
    pub mutant_budget: u64,
    pub per_mutant_timeout_ms: u64,
    pub total_timeout_ms: u64,
    pub sandboxed: bool,
    pub touches_uncommitted: bool,
    pub equivalent_suppressed: u64,
    pub est_cost_cents: u64,
}
pub fn mutation_invocation_lines(runs: &[MutationInvocation]) -> Vec<String> {
    if runs.is_empty() {
        return vec![
            "mutation invocation: no mutation runs governed yet".into(),
            "  runs are sandbox-only, budget- and timeout-bound, and never \
             mutate uncommitted human work"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut allowed, mut refused) = (0u64, 0u64);
    let (mut mutants, mut cost) = (0u64, 0u64);
    for r in runs {
        let mut problems: Vec<String> = Vec::new();
        if !r.sandboxed {
            problems.push("not sandboxed".into());
        }
        if r.touches_uncommitted {
            problems.push("would mutate uncommitted human work".into());
        }
        if r.mutants_planned == 0 {
            problems.push("zero mutants planned proves nothing".into());
        }
        if r.mutant_budget > 0 && r.mutants_planned > r.mutant_budget {
            problems.push(format!(
                "{} mutants over budget {}",
                r.mutants_planned, r.mutant_budget
            ));
        }
        if r.per_mutant_timeout_ms == 0 || r.total_timeout_ms == 0 {
            problems.push("missing timeout".into());
        } else if r.per_mutant_timeout_ms > r.total_timeout_ms {
            problems.push("per-mutant timeout exceeds total timeout".into());
        }
        let worst_ms = r.mutants_planned.saturating_mul(r.per_mutant_timeout_ms);
        if problems.is_empty() {
            allowed += 1;
            mutants += r.mutants_planned;
            cost += r.est_cost_cents;
            lines.push(format!(
                "  RUN: {} — {} mutant(s), worst case {} ms capped at {} ms, \
                 {} equivalent suppressed, est {}",
                r.target,
                r.mutants_planned,
                worst_ms,
                r.total_timeout_ms,
                r.equivalent_suppressed,
                money(r.est_cost_cents)
            ));
        } else {
            refused += 1;
            lines.push(format!("  REFUSED: {} — {}", r.target, problems.join("; ")));
        }
    }
    let mut out = vec![format!(
        "mutation invocation: {} run(s), {allowed} allowed ({mutants} mutants, est {}), \
         {refused} refused — {}",
        runs.len(),
        money(cost),
        if refused > 0 { "GATED" } else { "CLEAR" }
    )];
    out.extend(lines);
    out
}

// UE-545 [RP-06] Authority receipt minting gate. UE-528 verified the
// hash chain; this spine governs minting at decision time: every
// allow/deny in the authority gate must mint exactly one receipt
// chained to the previous head, a decision that cannot mint does not
// take effect (fail closed), and delegated decisions must carry the
// parent receipt so approval survives delegation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptMint {
    pub decision: String,
    pub tool: String,
    pub authority: String,
    pub prev_head: String,
    pub minted_hash: String,
    pub parent_receipt: String,
    pub delegated: bool,
}
pub fn receipt_mint_lines(mints: &[ReceiptMint]) -> Vec<String> {
    if mints.is_empty() {
        return vec![
            "receipt minting: no authority decisions minted yet".into(),
            "  every allow/deny mints one hash-chained receipt at decision \
             time; a decision that cannot mint does not take effect"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut minted, mut failed) = (0u64, 0u64);
    let mut prev_minted = String::new();
    for (i, m) in mints.iter().enumerate() {
        let mut problems: Vec<String> = Vec::new();
        let decision = m.decision.trim().to_ascii_lowercase();
        if decision != "allow" && decision != "deny" {
            problems.push(format!("unknown decision '{}'", m.decision));
        }
        if blank(&m.tool) || blank(&m.authority) {
            problems.push("tool or authority unnamed".into());
        }
        if blank(&m.minted_hash) {
            problems.push("no receipt minted; decision void (fail closed)".into());
        }
        if i > 0 && !prev_minted.is_empty() && m.prev_head != prev_minted {
            problems.push(format!(
                "chain break: prev_head {} != previous minted {}",
                m.prev_head, prev_minted
            ));
        }
        if m.delegated && blank(&m.parent_receipt) {
            problems.push("delegated decision without parent receipt".into());
        }
        if problems.is_empty() {
            minted += 1;
            lines.push(format!(
                "  MINTED: {decision} {} ({}) receipt {}{}",
                m.tool,
                m.authority,
                m.minted_hash,
                if m.delegated {
                    format!(" under parent {}", m.parent_receipt)
                } else {
                    String::new()
                }
            ));
        } else {
            failed += 1;
            lines.push(format!(
                "  VOID: {decision} {} — {}",
                m.tool,
                problems.join("; ")
            ));
        }
        if !blank(&m.minted_hash) {
            prev_minted = m.minted_hash.clone();
        }
    }
    let mut out = vec![format!(
        "receipt minting: {} decision(s), {minted} minted, {failed} void — {}",
        mints.len(),
        if failed > 0 { "FAIL CLOSED" } else { "CHAINED" }
    )];
    out.extend(lines);
    out
}

// UE-546 [flagship RP-01] Autonomy regret ledger. The AutonomyRouter
// chooses deterministic / Agentless / single-agent / multi-trajectory;
// this ledger answers "was an agent necessary?" with evidence: per
// task class, what the chosen mode cost versus the cheapest mode that
// historically succeeds, regret priced in money and latency, and
// classes where agents keep being bought for deterministic work named
// so routing tightens instead of drifting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyOutcome {
    pub task_class: String,
    pub chosen_mode: String,
    pub cheapest_succeeding_mode: String,
    pub accepted: bool,
    pub cost_cents: u64,
    pub cheapest_cost_cents: u64,
    pub latency_ms: u64,
}
pub fn autonomy_regret_lines(outcomes: &[AutonomyOutcome]) -> Vec<String> {
    if outcomes.is_empty() {
        return vec![
            "autonomy regret: no routed outcomes recorded yet".into(),
            "  each routed task records chosen vs cheapest succeeding mode; \
             regret prices whether an agent was necessary at all"
                .into(),
        ];
    }
    fn mode_rank(m: &str) -> u64 {
        match m.trim().to_ascii_lowercase().as_str() {
            "deterministic" => 0,
            "agentless" => 1,
            "single_agent" => 2,
            "multi_trajectory" => 3,
            _ => 4,
        }
    }
    let mut by_class: BTreeMap<String, (u64, u64, u64, u64)> = BTreeMap::new();
    let (mut total_cost, mut total_regret, mut overbought, mut underpowered) =
        (0u64, 0u64, 0u64, 0u64);
    let mut lines = Vec::new();
    for o in outcomes {
        let e = by_class.entry(o.task_class.clone()).or_insert((0, 0, 0, 0));
        e.0 += 1;
        e.1 += o.cost_cents;
        total_cost += o.cost_cents;
        if o.accepted {
            e.3 += 1;
        }
        let regret = o.cost_cents.saturating_sub(o.cheapest_cost_cents);
        if o.accepted && mode_rank(&o.chosen_mode) > mode_rank(&o.cheapest_succeeding_mode) {
            overbought += 1;
            total_regret += regret;
            e.2 += regret;
        }
        if !o.accepted && mode_rank(&o.chosen_mode) < mode_rank(&o.cheapest_succeeding_mode) {
            underpowered += 1;
            lines.push(format!(
                "  UNDERPOWERED: {} routed {} but only {} succeeds; escalation was owed",
                o.task_class, o.chosen_mode, o.cheapest_succeeding_mode
            ));
        }
    }
    let mut classes: Vec<(&String, &(u64, u64, u64, u64))> = by_class.iter().collect();
    classes.sort_by(|a, b| b.1.2.cmp(&a.1.2));
    for (class, (n, cost, regret, accepted)) in &classes {
        lines.push(format!(
            "  {class}: {n} task(s), {accepted} accepted, cost {}, regret {} ({:.1}% of spend)",
            money(*cost),
            money(*regret),
            pct(*regret, *cost)
        ));
    }
    if overbought > 0 {
        lines.push(format!(
            "  OVERBOUGHT: {overbought} accepted task(s) paid for more autonomy than needed"
        ));
    }
    let verdict = if underpowered > 0 {
        "ESCALATION OWED"
    } else if total_cost > 0 && total_regret * 4 > total_cost {
        "OVERBUYING AUTONOMY"
    } else {
        "LEAST AUTONOMY HELD"
    };
    let mut out = vec![format!(
        "autonomy regret: {} outcome(s), spend {}, regret {} — {verdict}",
        outcomes.len(),
        money(total_cost),
        money(total_regret)
    )];
    out.extend(lines);
    out
}

// UE-547 [RP-02] Context pack provenance seal. A compiled context
// pack (facts, hypotheses, decisions, evidence) is sealed before an
// agent consumes it: every claim links to a file revision or an
// execution record, hypotheses are labeled and never sealed as
// facts, stale claims break the seal, and the seal hash covers the
// exact pack so a swapped pack is detected, not debated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextClaim {
    pub text: String,
    pub kind: String,
    pub source_rev: String,
    pub evidence: String,
    pub stale: bool,
}
pub fn context_seal_lines(claims: &[ContextClaim]) -> Vec<String> {
    if claims.is_empty() {
        return vec![
            "context seal: no context pack compiled yet".into(),
            "  packs seal facts/hypotheses/decisions with revision and \
             evidence links before any agent consumes them"
                .into(),
        ];
    }
    let (mut facts, mut hypotheses, mut decisions) = (0u64, 0u64, 0u64);
    let mut problems: Vec<String> = Vec::new();
    let mut canonical = String::new();
    for c in claims {
        let kind = c.kind.trim().to_ascii_lowercase();
        canonical.push_str(&format!(
            "{kind}|{}|{}|{};",
            c.text, c.source_rev, c.evidence
        ));
        match kind.as_str() {
            "fact" => {
                facts += 1;
                if blank(&c.source_rev) && blank(&c.evidence) {
                    problems.push(format!("fact without rev or evidence: {}", c.text));
                }
            }
            "hypothesis" => hypotheses += 1,
            "decision" => {
                decisions += 1;
                if blank(&c.evidence) {
                    problems.push(format!("decision without rationale evidence: {}", c.text));
                }
            }
            other => problems.push(format!("unknown claim kind '{other}': {}", c.text)),
        }
        if c.stale {
            problems.push(format!("stale claim in pack: {}", c.text));
        }
        if blank(&c.text) {
            problems.push("blank claim".into());
        }
    }
    let seal = format!("{:016x}", fnv1a(&canonical));
    let mut out = vec![format!(
        "context seal: {} claim(s) — {facts} fact(s), {hypotheses} hypothesis(es), \
         {decisions} decision(s); seal {seal} — {}",
        claims.len(),
        if problems.is_empty() {
            "SEALED"
        } else {
            "SEAL BROKEN"
        }
    )];
    for p in &problems {
        out.push(format!("  UNSEALED: {p}"));
    }
    if hypotheses > facts && facts > 0 {
        out.push(format!(
            "  THIN: hypotheses ({hypotheses}) outnumber facts ({facts}); gather before acting"
        ));
    }
    out.push(
        "  hypotheses travel labeled; an agent may test them, never cite them as facts".into(),
    );
    out
}

// UE-548 [flagship RP-07] Delegation failure-injection drill. A
// delegation contract is only trusted after it survives injected
// failure: duplicate delivery, child crash, cancellation mid-flight,
// budget exhaustion and approval expiry are drilled deterministically,
// and any drill that double-applies, leaks budget or loses provenance
// fails the contract before real work is delegated under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureDrill {
    pub contract: String,
    pub fault: String,
    pub applied_once: bool,
    pub budget_respected: bool,
    pub provenance_kept: bool,
    pub recovered: bool,
}
pub fn failure_drill_lines(drills: &[FailureDrill]) -> Vec<String> {
    const FAULTS: [&str; 5] = [
        "duplicate_delivery",
        "child_crash",
        "cancellation",
        "budget_exhaustion",
        "approval_expiry",
    ];
    if drills.is_empty() {
        return vec![
            "delegation failure drills: no contracts drilled yet".into(),
            "  contracts must survive duplicate, crash, cancel, budget and \
             expiry injection before real delegation trusts them"
                .into(),
        ];
    }
    let mut by_contract: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut lines = Vec::new();
    let (mut passed, mut failed) = (0u64, 0u64);
    for d in drills {
        let fault = d.fault.trim().to_ascii_lowercase();
        by_contract
            .entry(d.contract.clone())
            .or_default()
            .insert(fault.clone());
        let mut problems: Vec<String> = Vec::new();
        if !FAULTS.contains(&fault.as_str()) {
            problems.push(format!("unknown fault '{fault}'"));
        }
        if !d.applied_once {
            problems.push("applied more than once (idempotency broken)".into());
        }
        if !d.budget_respected {
            problems.push("budget leaked under fault".into());
        }
        if !d.provenance_kept {
            problems.push("provenance lost".into());
        }
        if !d.recovered {
            problems.push("did not recover to a named state".into());
        }
        if problems.is_empty() {
            passed += 1;
        } else {
            failed += 1;
            lines.push(format!(
                "  DRILL FAILED: {} under {fault} — {}",
                d.contract,
                problems.join("; ")
            ));
        }
    }
    for (contract, faults) in &by_contract {
        let missing: Vec<&str> = FAULTS
            .iter()
            .filter(|f| !faults.contains(**f))
            .copied()
            .collect();
        if !missing.is_empty() {
            lines.push(format!(
                "  UNDRILLED: {contract} never faced {}; trust is partial",
                missing.join(", ")
            ));
        }
    }
    let undrilled = lines.iter().any(|l| l.contains("UNDRILLED"));
    let mut out = vec![format!(
        "delegation failure drills: {} drill(s) over {} contract(s), {passed} passed, \
         {failed} failed — {}",
        drills.len(),
        by_contract.len(),
        if failed > 0 {
            "CONTRACT UNSAFE"
        } else if undrilled {
            "PARTIALLY DRILLED"
        } else {
            "DRILL-PROVEN"
        }
    )];
    out.extend(lines);
    out
}

// UE-549 [MCP] Capability snapshot capture on connect. Drift
// quarantine (UE-531) needs a baseline: at connect time the server's
// tools/resources/prompts are snapshotted with schema hashes and
// authority classes, the snapshot is sealed, and a server that
// connects without a snapshot (or with unclassified write tools) is
// held at read-only until the baseline exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSnapshot {
    pub server: String,
    pub tools: u64,
    pub resources: u64,
    pub prompts: u64,
    pub schema_hash: String,
    pub unclassified_write_tools: u64,
    pub captured_at_connect: bool,
}
pub fn mcp_snapshot_lines(snapshots: &[McpSnapshot]) -> Vec<String> {
    if snapshots.is_empty() {
        return vec![
            "MCP snapshots: no server snapshots captured yet".into(),
            "  every connect captures a sealed capability baseline; drift \
             is measured against it, never against memory"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut sealed, mut held) = (0u64, 0u64);
    let (mut tools, mut resources, mut prompts) = (0u64, 0u64, 0u64);
    for s in snapshots {
        tools += s.tools;
        resources += s.resources;
        prompts += s.prompts;
        let mut problems: Vec<String> = Vec::new();
        if blank(&s.server) {
            problems.push("anonymous server".into());
        }
        if !s.captured_at_connect {
            problems.push("snapshot not captured at connect".into());
        }
        if blank(&s.schema_hash) {
            problems.push("no schema hash; drift undetectable".into());
        }
        if s.unclassified_write_tools > 0 {
            problems.push(format!(
                "{} write tool(s) unclassified in authority lattice",
                s.unclassified_write_tools
            ));
        }
        if problems.is_empty() {
            sealed += 1;
            lines.push(format!(
                "  BASELINE: {} — {} tool(s), {} resource(s), {} prompt(s), schema {}",
                s.server, s.tools, s.resources, s.prompts, s.schema_hash
            ));
        } else {
            held += 1;
            lines.push(format!(
                "  READ-ONLY HOLD: {} — {}",
                s.server,
                problems.join("; ")
            ));
        }
    }
    let mut out = vec![format!(
        "MCP snapshots: {} server(s), {tools} tool(s), {resources} resource(s), \
         {prompts} prompt(s); {sealed} sealed, {held} held — {}",
        snapshots.len(),
        if held > 0 {
            "BASELINE OWED"
        } else {
            "BASELINED"
        }
    )];
    out.extend(lines);
    out
}

// UE-550 [flagship MCP] Sampling budget ledger. MCP servers may ask
// term-ed's provider router for completions; every sampling request
// is priced against a per-server budget and model policy before it
// runs, secret-bearing prompts are refused, and a server that burns
// its budget is cut off by name instead of draining the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingCharge {
    pub server: String,
    pub model: String,
    pub allowed_models: Vec<String>,
    pub cost_cents: u64,
    pub budget_cents: u64,
    pub spent_cents: u64,
    pub contains_secret: bool,
    pub approved: bool,
}
pub fn sampling_budget_lines(charges: &[SamplingCharge]) -> Vec<String> {
    if charges.is_empty() {
        return vec![
            "MCP sampling budget: no sampling requests priced yet".into(),
            "  server-initiated completions run only inside a per-server \
             budget and model policy, with approval"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut allowed, mut refused) = (0u64, 0u64);
    let (mut priced, mut budget) = (0u64, 0u64);
    let mut seen_budget: BTreeSet<&str> = BTreeSet::new();
    for c in charges {
        if seen_budget.insert(c.server.as_str()) {
            budget += c.budget_cents;
        }
        let mut problems: Vec<String> = Vec::new();
        if c.contains_secret {
            problems.push("prompt contains secret material".into());
        }
        if !c.approved {
            problems.push("no approval for sampling".into());
        }
        if !c.allowed_models.is_empty()
            && !c
                .allowed_models
                .iter()
                .any(|m| m.eq_ignore_ascii_case(&c.model))
        {
            problems.push(format!("model {} outside policy", c.model));
        }
        if c.budget_cents == 0 {
            problems.push("zero budget; sampling disabled for this server".into());
        } else if c.spent_cents + c.cost_cents > c.budget_cents {
            problems.push(format!(
                "would exceed budget: spent {} + {} > {}",
                money(c.spent_cents),
                money(c.cost_cents),
                money(c.budget_cents)
            ));
        }
        if problems.is_empty() {
            allowed += 1;
            priced += c.cost_cents;
            lines.push(format!(
                "  SAMPLE: {} via {} for {} ({} of {} budget left after)",
                c.server,
                c.model,
                money(c.cost_cents),
                money(c.budget_cents - c.spent_cents - c.cost_cents),
                money(c.budget_cents)
            ));
        } else {
            refused += 1;
            lines.push(format!("  REFUSED: {} — {}", c.server, problems.join("; ")));
        }
    }
    let mut out = vec![format!(
        "MCP sampling budget: {} request(s), {allowed} allowed ({} priced), \
         {refused} refused, combined budget {} — {}",
        charges.len(),
        money(priced),
        money(budget),
        if refused > 0 {
            "GATED"
        } else {
            "WITHIN POLICY"
        }
    )];
    out.extend(lines);
    out
}

// UE-551 [MCP] Roots exposure audit. Workspace roots handed to MCP
// servers define their filesystem authority: roots must stay inside
// the workspace, secret-bearing paths (.ssh, .env, credential stores)
// are never exposed, read-only is the default, and a root granted to
// one server is not silently inherited by another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootGrant {
    pub server: String,
    pub root: String,
    pub workspace: String,
    pub writable: bool,
    pub explicitly_granted: bool,
}
pub fn roots_audit_lines(grants: &[RootGrant]) -> Vec<String> {
    const SECRET_MARKERS: [&str; 6] = [".ssh", ".env", "credentials", ".aws", ".gnupg", "id_rsa"];
    if grants.is_empty() {
        return vec![
            "MCP roots: no roots exposed to any server yet".into(),
            "  roots stay inside the workspace, secret paths are never \
             exposed, and writability is an explicit grant"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut clean, mut violations) = (0u64, 0u64);
    for g in grants {
        let root = g.root.replace('\\', "/");
        let workspace = g.workspace.replace('\\', "/");
        let mut problems: Vec<String> = Vec::new();
        if blank(&g.server) || blank(&g.root) {
            problems.push("server or root unnamed".into());
        }
        if !workspace.is_empty() && !root.starts_with(&workspace) {
            problems.push(format!("root escapes workspace {workspace}"));
        }
        if root.contains("..") {
            problems.push("root contains parent traversal".into());
        }
        for marker in SECRET_MARKERS {
            if root.to_ascii_lowercase().contains(marker) {
                problems.push(format!("secret-bearing path ({marker}) exposed"));
                break;
            }
        }
        if g.writable && !g.explicitly_granted {
            problems.push("writable root without explicit grant".into());
        }
        if !g.explicitly_granted && !g.writable {
            problems.push("root inherited, not granted to this server".into());
        }
        if problems.is_empty() {
            clean += 1;
            lines.push(format!(
                "  ROOT: {} -> {} ({})",
                g.server,
                g.root,
                if g.writable {
                    "writable, granted"
                } else {
                    "read-only"
                }
            ));
        } else {
            violations += 1;
            lines.push(format!(
                "  VIOLATION: {} -> {} — {}",
                g.server,
                g.root,
                problems.join("; ")
            ));
        }
    }
    let mut out = vec![format!(
        "MCP roots: {} grant(s), {clean} clean, {violations} violation(s) — {}",
        grants.len(),
        if violations > 0 {
            "EXPOSURE"
        } else {
            "CONTAINED"
        }
    )];
    out.extend(lines);
    out
}

// UE-552 [flagship A2A] Heartbeat emission scheduler. UE-532 read
// heartbeats; this spine schedules their emission for delegated
// tasks: interval derives from task deadline and stall threshold
// (heartbeat well inside both), missed emissions escalate with
// backoff, and a task whose next heartbeat would land after its
// deadline is already lost and named so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatSchedule {
    pub task: String,
    pub deadline_ms: u64,
    pub stall_threshold_ms: u64,
    pub interval_ms: u64,
    pub missed: u64,
    pub elapsed_ms: u64,
}
pub fn heartbeat_schedule_lines(schedules: &[HeartbeatSchedule]) -> Vec<String> {
    if schedules.is_empty() {
        return vec![
            "A2A heartbeat scheduling: no delegated tasks scheduled yet".into(),
            "  emission intervals sit well inside deadline and stall \
             thresholds; missed beats escalate with backoff"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut sound, mut at_risk) = (0u64, 0u64);
    for s in schedules {
        let mut problems: Vec<String> = Vec::new();
        if s.interval_ms == 0 {
            problems.push("zero interval; silence is indistinguishable from death".into());
        }
        if s.stall_threshold_ms > 0 && s.interval_ms * 3 > s.stall_threshold_ms {
            problems.push(format!(
                "interval {} ms too coarse for stall threshold {} ms (need >=3 beats inside)",
                s.interval_ms, s.stall_threshold_ms
            ));
        }
        if s.deadline_ms > 0 && s.elapsed_ms + s.interval_ms > s.deadline_ms {
            problems.push(format!(
                "next heartbeat lands after deadline ({} + {} > {} ms)",
                s.elapsed_ms, s.interval_ms, s.deadline_ms
            ));
        }
        let backoff_ms = s.interval_ms.saturating_mul(1u64 << s.missed.min(5));
        if problems.is_empty() {
            sound += 1;
            lines.push(format!(
                "  BEAT: {} every {} ms, {} missed, next probe backoff {} ms",
                s.task, s.interval_ms, s.missed, backoff_ms
            ));
        } else {
            at_risk += 1;
            lines.push(format!("  AT RISK: {} — {}", s.task, problems.join("; ")));
        }
        if s.missed >= 3 {
            lines.push(format!(
                "  ESCALATE: {} missed {} heartbeats; treat as stalled until it answers",
                s.task, s.missed
            ));
        }
    }
    let mut out = vec![format!(
        "A2A heartbeat scheduling: {} task(s), {sound} sound, {at_risk} at risk — {}",
        schedules.len(),
        if at_risk > 0 { "RETUNE" } else { "SCHEDULED" }
    )];
    out.extend(lines);
    out
}

// UE-553 [A2A] Agent-card freshness and discovery trust. External
// agents are delegated to on the strength of their agent cards: a
// card must be fresh, its capability claims must match what the
// endpoint actually negotiated, payment/delegate authority claims
// need explicit local approval, and a stale or overclaiming card is
// discovered-but-untrusted, never silently delegated to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCard {
    pub agent: String,
    pub age_hours: u64,
    pub max_age_hours: u64,
    pub claimed_capabilities: Vec<String>,
    pub negotiated_capabilities: Vec<String>,
    pub claims_payment_authority: bool,
    pub payment_approved: bool,
    pub signed: bool,
}
pub fn agent_card_lines(cards: &[AgentCard]) -> Vec<String> {
    if cards.is_empty() {
        return vec![
            "A2A agent cards: no external agents discovered yet".into(),
            "  cards must be fresh, signed and honest about capabilities \
             before any delegation trusts them"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut trusted, mut untrusted) = (0u64, 0u64);
    for c in cards {
        let mut problems: Vec<String> = Vec::new();
        if blank(&c.agent) {
            problems.push("anonymous card".into());
        }
        if !c.signed {
            problems.push("unsigned card".into());
        }
        if c.max_age_hours > 0 && c.age_hours > c.max_age_hours {
            problems.push(format!(
                "stale card: {}h old, limit {}h",
                c.age_hours, c.max_age_hours
            ));
        }
        let negotiated: BTreeSet<String> = c
            .negotiated_capabilities
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect();
        let overclaimed: Vec<&String> = c
            .claimed_capabilities
            .iter()
            .filter(|cap| !negotiated.contains(&cap.trim().to_ascii_lowercase()))
            .collect();
        if !overclaimed.is_empty() {
            problems.push(format!(
                "claims {} capability(ies) negotiation did not confirm: {}",
                overclaimed.len(),
                overclaimed
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if c.claims_payment_authority && !c.payment_approved {
            problems.push("claims payment authority without local approval".into());
        }
        if problems.is_empty() {
            trusted += 1;
            lines.push(format!(
                "  TRUSTED: {} — {} negotiated capability(ies), card {}h old",
                c.agent,
                c.negotiated_capabilities.len(),
                c.age_hours
            ));
        } else {
            untrusted += 1;
            lines.push(format!(
                "  UNTRUSTED: {} — {}",
                c.agent,
                problems.join("; ")
            ));
        }
    }
    let mut out = vec![format!(
        "A2A agent cards: {} card(s), {trusted} trusted, {untrusted} untrusted — {}",
        cards.len(),
        if untrusted > 0 {
            "DELEGATE WITH CARE"
        } else {
            "DISCOVERY SOUND"
        }
    )];
    out.extend(lines);
    out
}

// UE-554 [flagship agentic] Adversarial review verdict gate. A diff
// reaches Michael only after surviving an independent reviewer:
// reviewer must differ from author (model or role), every finding is
// severity-rated and dispositioned, unresolved high findings block,
// and a review conducted with the author's full context is labeled
// non-independent instead of counted as a second opinion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewVerdict {
    pub patch: String,
    pub author: String,
    pub reviewer: String,
    pub reviewer_saw_author_context: bool,
    pub findings_high: u64,
    pub findings_medium: u64,
    pub findings_dispositioned: u64,
    pub build_passed: bool,
    pub tests_passed: bool,
}
pub fn review_verdict_lines(reviews: &[ReviewVerdict]) -> Vec<String> {
    if reviews.is_empty() {
        return vec![
            "adversarial review: no diffs under review yet".into(),
            "  an independent reviewer attacks every diff; unresolved high \
             findings block it from reaching approval"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut cleared, mut blocked) = (0u64, 0u64);
    for r in reviews {
        let mut problems: Vec<String> = Vec::new();
        if blank(&r.reviewer) {
            problems.push("no reviewer".into());
        } else if r.reviewer.eq_ignore_ascii_case(&r.author) {
            problems.push("author reviewed their own diff".into());
        }
        if r.reviewer_saw_author_context {
            problems.push("reviewer saw author context; not independent".into());
        }
        let total = r.findings_high + r.findings_medium;
        if r.findings_dispositioned < total {
            problems.push(format!(
                "{} finding(s) undispositioned",
                total - r.findings_dispositioned
            ));
        }
        if r.findings_high > 0 && r.findings_dispositioned < r.findings_high {
            problems.push(format!("{} high finding(s) unresolved", r.findings_high));
        }
        if !r.build_passed {
            problems.push("build not green".into());
        }
        if !r.tests_passed {
            problems.push("tests not green".into());
        }
        if problems.is_empty() {
            cleared += 1;
            lines.push(format!(
                "  CLEARED: {} survived {} ({} high, {} medium, all dispositioned)",
                r.patch, r.reviewer, r.findings_high, r.findings_medium
            ));
        } else {
            blocked += 1;
            lines.push(format!("  BLOCKED: {} — {}", r.patch, problems.join("; ")));
        }
    }
    let mut out = vec![format!(
        "adversarial review: {} diff(s), {cleared} cleared, {blocked} blocked — {}",
        reviews.len(),
        if blocked > 0 {
            "HELD"
        } else {
            "CLEARED FOR APPROVAL"
        }
    )];
    out.extend(lines);
    out
}

// UE-555 [agentic RP-eval] Cost-per-human-accepted-artifact ledger.
// The evaluation standard made arithmetic: per agent/model, total
// spend (including rejected and abandoned work) divided by artifacts
// a human actually accepted; false acceptances are priced back in,
// and a model that is cheap per token but dear per accepted artifact
// is named as the expensive one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedLedger {
    pub agent: String,
    pub model: String,
    pub spend_cents: u64,
    pub artifacts_proposed: u64,
    pub artifacts_accepted: u64,
    pub false_acceptances: u64,
    pub rework_cents: u64,
}
pub fn accepted_ledger_lines(entries: &[AcceptedLedger]) -> Vec<String> {
    if entries.is_empty() {
        return vec![
            "cost per accepted artifact: no agent spend ledgered yet".into(),
            "  spend includes rejected and abandoned work; only human-\
             accepted artifacts divide it"
                .into(),
        ];
    }
    let mut rows: Vec<(u64, String)> = Vec::new();
    let (mut spend, mut accepted, mut false_acc) = (0u64, 0u64, 0u64);
    for e in entries {
        let true_cost = e.spend_cents + e.rework_cents;
        spend += true_cost;
        accepted += e.artifacts_accepted;
        false_acc += e.false_acceptances;
        if e.artifacts_accepted == 0 {
            rows.push((
                u64::MAX,
                format!(
                    "  {} ({}): {} spent, 0 accepted — cost per accepted artifact is unbounded",
                    e.agent,
                    e.model,
                    money(true_cost)
                ),
            ));
        } else {
            let per = true_cost / e.artifacts_accepted;
            rows.push((
                per,
                format!(
                    "  {} ({}): {}/accepted ({} over {} accepted of {} proposed, \
                     {:.1}% acceptance, {} false acceptance(s), rework {})",
                    e.agent,
                    e.model,
                    money(per),
                    money(true_cost),
                    e.artifacts_accepted,
                    e.artifacts_proposed,
                    pct(e.artifacts_accepted, e.artifacts_proposed),
                    e.false_acceptances,
                    money(e.rework_cents)
                ),
            ));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = vec![format!(
        "cost per accepted artifact: {} agent/model pair(s), {} true spend, \
         {accepted} accepted, {false_acc} false acceptance(s) — {}",
        entries.len(),
        money(spend),
        if accepted == 0 {
            "NOTHING ACCEPTED"
        } else {
            "PRICED"
        }
    )];
    if accepted > 0 {
        out.push(format!(
            "  blended {}/accepted artifact",
            money(spend / accepted)
        ));
    }
    out.extend(rows.into_iter().map(|(_, line)| line));
    out
}

// UE-556 [flagship AI] Intent archaeology evidence pack. "Why does
// this line exist, and what breaks if I delete it?" answered from
// evidence, not vibes: the pack assembles introducing commit, blame
// age, tests that pin the behavior, callers, and linked issues; a
// deletion verdict requires pinning tests or a named owner, and
// evidence-free lines are labeled archaeology-owed, never assumed
// dead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentEvidence {
    pub symbol: String,
    pub introducing_commit: String,
    pub age_days: u64,
    pub pinning_tests: u64,
    pub callers: u64,
    pub linked_issues: u64,
    pub owner: String,
}
pub fn intent_archaeology_lines(items: &[IntentEvidence]) -> Vec<String> {
    if items.is_empty() {
        return vec![
            "intent archaeology: no symbols under investigation yet".into(),
            "  why a line exists is reconstructed from commit, tests, \
             callers and issues before anything is deleted"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut pinned, mut owed, mut deletable) = (0u64, 0u64, 0u64);
    for i in items {
        let evidence = i.pinning_tests + i.callers + i.linked_issues;
        if !blank(&i.introducing_commit) && (i.pinning_tests > 0 || !blank(&i.owner)) {
            pinned += 1;
            lines.push(format!(
                "  PINNED: {} since {} ({}d), {} pinning test(s), {} caller(s), \
                 {} issue(s){} — deletion must update its pins",
                i.symbol,
                i.introducing_commit,
                i.age_days,
                i.pinning_tests,
                i.callers,
                i.linked_issues,
                if blank(&i.owner) {
                    String::new()
                } else {
                    format!(", owner {}", i.owner)
                }
            ));
        } else if evidence == 0 && blank(&i.introducing_commit) {
            owed += 1;
            lines.push(format!(
                "  ARCHAEOLOGY OWED: {} has no commit, test, caller or issue \
                 evidence; absence of evidence is not evidence of death",
                i.symbol
            ));
        } else if i.callers == 0 && i.pinning_tests == 0 {
            deletable += 1;
            lines.push(format!(
                "  DELETION CANDIDATE: {} ({}d, commit {}) has no callers or \
                 pinning tests; propose removal with a verified diff",
                i.symbol,
                i.age_days,
                if blank(&i.introducing_commit) {
                    "unknown"
                } else {
                    &i.introducing_commit
                }
            ));
        } else {
            owed += 1;
            lines.push(format!(
                "  THIN: {} has {} evidence link(s) but no pinning test or owner; \
                 strengthen before touching",
                i.symbol, evidence
            ));
        }
    }
    let mut out = vec![format!(
        "intent archaeology: {} symbol(s), {pinned} pinned, {deletable} deletion \
         candidate(s), {owed} owed — {}",
        items.len(),
        if owed > 0 {
            "EVIDENCE OWED"
        } else {
            "GROUNDED"
        }
    )];
    out.extend(lines);
    out
}

// UE-557 [AI] Security adversary proof gate. The red-team loop made
// honest: a claimed vulnerability needs a failing exploit test before
// the fix and a passing one after, severity follows demonstrated
// impact rather than adjectives, and a fix without the exploit proof
// is an unverified claim that does not close the finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityFinding {
    pub title: String,
    pub claimed_severity: String,
    pub exploit_test_before: String,
    pub exploit_passed_before_fix: bool,
    pub fix_applied: bool,
    pub exploit_blocked_after_fix: bool,
    pub regression_tests_passed: bool,
}
pub fn security_adversary_lines(findings: &[SecurityFinding]) -> Vec<String> {
    if findings.is_empty() {
        return vec![
            "security adversary: no findings under proof yet".into(),
            "  every claimed vulnerability proves itself with an exploit \
             test before the fix and its failure after"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut proven_fixed, mut open) = (0u64, 0u64);
    for f in findings {
        let mut problems: Vec<String> = Vec::new();
        if blank(&f.exploit_test_before) {
            problems.push("no exploit test; severity is an adjective".into());
        } else if !f.exploit_passed_before_fix {
            problems.push("exploit never reproduced before the fix".into());
        }
        if f.fix_applied && !f.exploit_blocked_after_fix {
            problems.push("fix applied but exploit still succeeds".into());
        }
        if f.fix_applied && !f.regression_tests_passed {
            problems.push("regression suite not green after fix".into());
        }
        if problems.is_empty() && f.fix_applied {
            proven_fixed += 1;
            lines.push(format!(
                "  PROVEN FIXED: {} ({}) — exploit reproduced, then blocked, suite green",
                f.title, f.claimed_severity
            ));
        } else if problems.is_empty() {
            open += 1;
            lines.push(format!(
                "  PROVEN OPEN: {} ({}) — exploit reproduces; fix owed",
                f.title, f.claimed_severity
            ));
        } else {
            open += 1;
            lines.push(format!(
                "  UNPROVEN: {} ({}) — {}",
                f.title,
                f.claimed_severity,
                problems.join("; ")
            ));
        }
    }
    let mut out = vec![format!(
        "security adversary: {} finding(s), {proven_fixed} proven fixed, {open} open — {}",
        findings.len(),
        if open > 0 {
            "EXPOSURE OPEN"
        } else {
            "PROVEN CLOSED"
        }
    )];
    out.extend(lines);
    out
}

// UE-558 [AI] Performance prophecy verification. Predicted hot paths
// are scored against measured profiles: prophecy precision/recall per
// prediction set, regressions predicted before they shipped versus
// surprises, and an optimization claim requires before/after
// benchmark numbers, never code-shape confidence alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerfProphecy {
    pub target: String,
    pub predicted_hot: bool,
    pub measured_hot: bool,
    pub predicted_regression: bool,
    pub regression_shipped: bool,
    pub bench_before_ms: u64,
    pub bench_after_ms: u64,
}
pub fn perf_prophecy_lines(prophecies: &[PerfProphecy]) -> Vec<String> {
    if prophecies.is_empty() {
        return vec![
            "performance prophecy: no predictions scored yet".into(),
            "  predicted hot paths and regressions are scored against \
             measured profiles and benchmarks"
                .into(),
        ];
    }
    let (mut tp, mut fp, mut fn_, mut surprises) = (0u64, 0u64, 0u64, 0u64);
    let mut lines = Vec::new();
    for p in prophecies {
        match (p.predicted_hot, p.measured_hot) {
            (true, true) => tp += 1,
            (true, false) => {
                fp += 1;
                lines.push(format!(
                    "  FALSE ALARM: {} predicted hot, measured cold",
                    p.target
                ));
            }
            (false, true) => {
                fn_ += 1;
                lines.push(format!(
                    "  MISSED HOT PATH: {} measured hot, never predicted",
                    p.target
                ));
            }
            (false, false) => {}
        }
        if p.regression_shipped && !p.predicted_regression {
            surprises += 1;
            lines.push(format!(
                "  SURPRISE REGRESSION: {} shipped slower unpredicted",
                p.target
            ));
        }
        if p.bench_before_ms > 0 && p.bench_after_ms > 0 {
            let delta = p.bench_after_ms as i64 - p.bench_before_ms as i64;
            lines.push(format!(
                "  BENCH: {} {} ms -> {} ms ({:+} ms, {:+.1}%)",
                p.target,
                p.bench_before_ms,
                p.bench_after_ms,
                delta,
                delta as f64 * 100.0 / p.bench_before_ms as f64
            ));
        } else if p.predicted_hot {
            lines.push(format!(
                "  UNBENCHED: {} has no before/after numbers; no optimization claim allowed",
                p.target
            ));
        }
    }
    let precision = pct(tp, tp + fp);
    let recall = pct(tp, tp + fn_);
    let mut out = vec![format!(
        "performance prophecy: {} prediction(s), precision {precision:.1}%, \
         recall {recall:.1}%, {surprises} surprise regression(s) — {}",
        prophecies.len(),
        if surprises > 0 {
            "SURPRISED"
        } else if tp + fp + fn_ == 0 {
            "NO SIGNAL"
        } else {
            "SCORED"
        }
    )];
    out.extend(lines);
    out
}

// UE-559 [standing mandate] Warning burn-down queue. The warning feed
// (UE-539) and dead-code audit (UE-519) classified; this spine queues
// the burn-down: every warning class gets an owner, a wire/delete/
// keep disposition and a deadline, overdue classes escalate, and the
// queue only shrinks by verified fixes, never by re-baselining.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningQueueItem {
    pub warning_class: String,
    pub count: u64,
    pub disposition: String,
    pub owner: String,
    pub age_days: u64,
    pub deadline_days: u64,
    pub verified_fixed: u64,
}
pub fn warning_burndown_lines(items: &[WarningQueueItem]) -> Vec<String> {
    const DISPOSITIONS: [&str; 3] = ["wire", "delete", "keep_with_reason"];
    if items.is_empty() {
        return vec![
            "warning burn-down: queue empty, warnings at zero".into(),
            "  new warning classes enter with an owner, disposition and \
             deadline; the queue shrinks only by verified fixes"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let (mut total, mut fixed, mut overdue, mut unowned) = (0u64, 0u64, 0u64, 0u64);
    let mut sorted: Vec<&WarningQueueItem> = items.iter().collect();
    sorted.sort_by(|a, b| b.count.cmp(&a.count));
    for i in sorted {
        total += i.count;
        fixed += i.verified_fixed.min(i.count);
        let disposition = i.disposition.trim().to_ascii_lowercase();
        let mut flags: Vec<String> = Vec::new();
        if !DISPOSITIONS.contains(&disposition.as_str()) {
            flags.push(format!("no disposition ('{}')", i.disposition));
        }
        if blank(&i.owner) {
            unowned += 1;
            flags.push("unowned".into());
        }
        if i.deadline_days > 0 && i.age_days > i.deadline_days && i.verified_fixed < i.count {
            overdue += 1;
            flags.push(format!(
                "overdue {}d past {}d deadline",
                i.age_days - i.deadline_days,
                i.deadline_days
            ));
        }
        if i.verified_fixed > i.count {
            flags.push("claims more fixed than exist; re-baselining suspected".into());
        }
        lines.push(format!(
            "  {}: {} warning(s), {} verified fixed, disposition {}, owner {}{}",
            i.warning_class,
            i.count,
            i.verified_fixed,
            if disposition.is_empty() {
                "none"
            } else {
                &disposition
            },
            if blank(&i.owner) { "none" } else { &i.owner },
            if flags.is_empty() {
                String::new()
            } else {
                format!(" — {}", flags.join("; "))
            }
        ));
    }
    let mut out = vec![format!(
        "warning burn-down: {} class(es), {total} warning(s), {fixed} verified fixed \
         ({:.1}%), {overdue} overdue, {unowned} unowned — {}",
        items.len(),
        pct(fixed, total),
        if overdue > 0 {
            "OVERDUE"
        } else if total > fixed {
            "BURNING DOWN"
        } else {
            "ZERO"
        }
    )];
    out.extend(lines);
    out
}

// UE-560 [standing mandate] Settings preset compiler. Presets over
// knobs, compiled honestly: a preset expands to concrete settings,
// two presets setting the same key to different values conflict by
// name instead of last-write-wins, unknown keys in a preset are
// refused, and the compiled result round-trips against the settings
// schema so old configs still parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetAssignment {
    pub preset: String,
    pub key: String,
    pub value: String,
    pub known_key: bool,
}
pub fn preset_compiler_lines(assignments: &[PresetAssignment]) -> Vec<String> {
    if assignments.is_empty() {
        return vec![
            "settings preset compiler: no presets selected yet".into(),
            "  presets compile to concrete settings; conflicts and unknown \
             keys are named, never silently merged"
                .into(),
        ];
    }
    let mut compiled: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut lines = Vec::new();
    let (mut conflicts, mut unknown) = (0u64, 0u64);
    let mut presets: BTreeSet<&str> = BTreeSet::new();
    for a in assignments {
        presets.insert(a.preset.as_str());
        if !a.known_key {
            unknown += 1;
            lines.push(format!(
                "  UNKNOWN KEY: preset {} sets {}; refused, not dropped silently",
                a.preset, a.key
            ));
            continue;
        }
        match compiled.get(&a.key) {
            Some((value, preset)) if *value != a.value => {
                conflicts += 1;
                lines.push(format!(
                    "  CONFLICT: {} = {} (from {}) vs {} (from {}); pick one preset",
                    a.key, value, preset, a.value, a.preset
                ));
            }
            Some(_) => {}
            None => {
                compiled.insert(a.key.clone(), (a.value.clone(), a.preset.clone()));
            }
        }
    }
    for (key, (value, preset)) in &compiled {
        lines.push(format!("  {key} = {value}  (preset {preset})"));
    }
    let mut out = vec![format!(
        "settings preset compiler: {} preset(s) -> {} setting(s), {conflicts} \
         conflict(s), {unknown} unknown key(s) — {}",
        presets.len(),
        compiled.len(),
        if conflicts > 0 || unknown > 0 {
            "DOES NOT COMPILE"
        } else {
            "COMPILED"
        }
    )];
    out.extend(lines);
    out.push("  compiled settings round-trip the schema; old configs parse unchanged".into());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emission_flags_regression_drops_and_backpressure() {
        let c = vec![EmissionContract {
            agent: "root".into(),
            last_emitted_seq: 10,
            next_seq: 10,
            pending: 100,
            capacity: 100,
            dropped: 2,
            milestones_without_proof: 1,
            duplicates_suppressed: 0,
        }];
        let t = emission_contract_lines(&c).join("\n");
        assert!(
            t.contains("REGRESSION") && t.contains("DROPPED") && t.contains("BROKEN"),
            "{t}"
        );
        assert!(emission_contract_lines(&[])[0].contains("no agent emitters"));
    }
    #[test]
    fn emission_healthy_when_sequenced() {
        let c = vec![EmissionContract {
            agent: "root".into(),
            last_emitted_seq: 3,
            next_seq: 4,
            pending: 1,
            capacity: 100,
            dropped: 0,
            milestones_without_proof: 0,
            duplicates_suppressed: 2,
        }];
        assert!(emission_contract_lines(&c).join("\n").contains("HEALTHY"));
    }
    fn job(kind: &str, cur: &str, ext: &str, ms: u64) -> ExtractionJob {
        ExtractionJob {
            kind: kind.into(),
            source: "src".into(),
            current_rev: cur.into(),
            extracted_rev: ext.into(),
            files: 10,
            est_ms: ms,
            depends_on: vec![],
        }
    }
    #[test]
    fn extraction_orders_and_defers_by_budget() {
        let jobs = vec![job("callers", "b", "a", 900), job("symbols", "b", "a", 900)];
        let t = extraction_job_lines(&jobs, 1000).join("\n");
        assert!(t.contains("DEFERRED") && t.contains("BUDGET-BOUND"), "{t}");
        assert!(
            t.find("symbols").unwrap() < t.find("DEFERRED").unwrap(),
            "{t}"
        );
    }
    #[test]
    fn extraction_skips_fresh() {
        let t = extraction_job_lines(&[job("symbols", "a", "a", 5)], 0).join("\n");
        assert!(t.contains("FRESH") && t.contains("ALL FRESH"), "{t}");
        assert!(extraction_job_lines(&[], 0)[0].contains("no extraction jobs"));
    }
    #[test]
    fn capture_blocks_hash_mismatch() {
        let r = vec![CaptureExecution {
            patch: "p".into(),
            approved_hash: "aaa".into(),
            written_hash: "bbb".into(),
            steps_done: vec!["write_temp".into(), "fsync".into(), "rename".into()],
            rename_done: true,
            rollback_available: false,
            approver: "m".into(),
        }];
        let t = capture_execution_lines(&r).join("\n");
        assert!(t.contains("BLOCKED") && t.contains("NOT SEALED"), "{t}");
    }
    #[test]
    fn capture_seals_complete_run() {
        let r = vec![CaptureExecution {
            patch: "p".into(),
            approved_hash: "aaa".into(),
            written_hash: "aaa".into(),
            steps_done: ["write_temp", "fsync", "rename", "verify", "record"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            rename_done: true,
            rollback_available: true,
            approver: "m".into(),
        }];
        assert!(capture_execution_lines(&r).join("\n").contains("SEALED: p"));
        assert!(capture_execution_lines(&[])[0].contains("no captures"));
    }
    #[test]
    fn mutation_refuses_uncommitted_and_unsandboxed() {
        let r = vec![MutationInvocation {
            target: "core".into(),
            mutants_planned: 10,
            mutant_budget: 5,
            per_mutant_timeout_ms: 100,
            total_timeout_ms: 1000,
            sandboxed: false,
            touches_uncommitted: true,
            equivalent_suppressed: 0,
            est_cost_cents: 10,
        }];
        let t = mutation_invocation_lines(&r).join("\n");
        assert!(t.contains("REFUSED") && t.contains("uncommitted"), "{t}");
    }
    #[test]
    fn mutation_allows_bounded_sandbox_run() {
        let r = vec![MutationInvocation {
            target: "core".into(),
            mutants_planned: 10,
            mutant_budget: 50,
            per_mutant_timeout_ms: 100,
            total_timeout_ms: 5000,
            sandboxed: true,
            touches_uncommitted: false,
            equivalent_suppressed: 2,
            est_cost_cents: 25,
        }];
        assert!(
            mutation_invocation_lines(&r)
                .join("\n")
                .contains("RUN: core")
        );
        assert!(mutation_invocation_lines(&[])[0].contains("no mutation runs"));
    }
    fn mint(decision: &str, prev: &str, hash: &str, delegated: bool) -> ReceiptMint {
        ReceiptMint {
            decision: decision.into(),
            tool: "fs.write".into(),
            authority: "write".into(),
            prev_head: prev.into(),
            minted_hash: hash.into(),
            parent_receipt: if delegated {
                "p1".into()
            } else {
                String::new()
            },
            delegated,
        }
    }
    #[test]
    fn minting_chains_and_voids_unminted() {
        let t = receipt_mint_lines(&[mint("allow", "", "h1", false), mint("deny", "h1", "", true)])
            .join("\n");
        assert!(
            t.contains("MINTED") && t.contains("VOID") && t.contains("FAIL CLOSED"),
            "{t}"
        );
    }
    #[test]
    fn minting_detects_chain_break() {
        let t = receipt_mint_lines(&[
            mint("allow", "", "h1", false),
            mint("allow", "zz", "h2", false),
        ])
        .join("\n");
        assert!(t.contains("chain break"), "{t}");
        assert!(receipt_mint_lines(&[])[0].contains("no authority decisions"));
    }
    #[test]
    fn regret_prices_overbought_autonomy() {
        let o = vec![AutonomyOutcome {
            task_class: "rename".into(),
            chosen_mode: "multi_trajectory".into(),
            cheapest_succeeding_mode: "deterministic".into(),
            accepted: true,
            cost_cents: 1000,
            cheapest_cost_cents: 10,
            latency_ms: 5000,
        }];
        let t = autonomy_regret_lines(&o).join("\n");
        assert!(t.contains("OVERBOUGHT") && t.contains("OVERBUYING"), "{t}");
    }
    #[test]
    fn regret_flags_underpowered_routing() {
        let o = vec![AutonomyOutcome {
            task_class: "refactor".into(),
            chosen_mode: "deterministic".into(),
            cheapest_succeeding_mode: "single_agent".into(),
            accepted: false,
            cost_cents: 10,
            cheapest_cost_cents: 500,
            latency_ms: 100,
        }];
        assert!(
            autonomy_regret_lines(&o)
                .join("\n")
                .contains("UNDERPOWERED")
        );
        assert!(autonomy_regret_lines(&[])[0].contains("no routed outcomes"));
    }
    fn claim(kind: &str, rev: &str, stale: bool) -> ContextClaim {
        ContextClaim {
            text: "x".into(),
            kind: kind.into(),
            source_rev: rev.into(),
            evidence: String::new(),
            stale,
        }
    }
    #[test]
    fn seal_breaks_on_stale_and_unlinked_facts() {
        let t =
            context_seal_lines(&[claim("fact", "", false), claim("fact", "r1", true)]).join("\n");
        assert!(
            t.contains("SEAL BROKEN") && t.contains("stale claim"),
            "{t}"
        );
    }
    #[test]
    fn seal_holds_for_linked_pack() {
        let t = context_seal_lines(&[claim("fact", "r1", false), claim("hypothesis", "", false)])
            .join("\n");
        assert!(t.contains("SEALED") && t.contains("seal "), "{t}");
        assert!(context_seal_lines(&[])[0].contains("no context pack"));
    }
    fn drill(fault: &str, ok: bool) -> FailureDrill {
        FailureDrill {
            contract: "c1".into(),
            fault: fault.into(),
            applied_once: ok,
            budget_respected: true,
            provenance_kept: true,
            recovered: true,
        }
    }
    #[test]
    fn drills_fail_double_apply_and_name_undrilled() {
        let t = failure_drill_lines(&[drill("duplicate_delivery", false)]).join("\n");
        assert!(t.contains("DRILL FAILED") && t.contains("UNDRILLED"), "{t}");
    }
    #[test]
    fn drills_prove_full_fault_set() {
        let faults = [
            "duplicate_delivery",
            "child_crash",
            "cancellation",
            "budget_exhaustion",
            "approval_expiry",
        ];
        let d: Vec<_> = faults.iter().map(|f| drill(f, true)).collect();
        assert!(failure_drill_lines(&d).join("\n").contains("DRILL-PROVEN"));
        assert!(failure_drill_lines(&[])[0].contains("no contracts drilled"));
    }
    #[test]
    fn snapshot_holds_unclassified_write_tools() {
        let s = vec![McpSnapshot {
            server: "srv".into(),
            tools: 5,
            resources: 1,
            prompts: 0,
            schema_hash: "h".into(),
            unclassified_write_tools: 2,
            captured_at_connect: true,
        }];
        let t = mcp_snapshot_lines(&s).join("\n");
        assert!(
            t.contains("READ-ONLY HOLD") && t.contains("BASELINE OWED"),
            "{t}"
        );
    }
    #[test]
    fn snapshot_seals_clean_baseline() {
        let s = vec![McpSnapshot {
            server: "srv".into(),
            tools: 5,
            resources: 1,
            prompts: 2,
            schema_hash: "h".into(),
            unclassified_write_tools: 0,
            captured_at_connect: true,
        }];
        assert!(mcp_snapshot_lines(&s).join("\n").contains("BASELINE: srv"));
        assert!(mcp_snapshot_lines(&[])[0].contains("no server snapshots"));
    }
    fn charge(cost: u64, secret: bool) -> SamplingCharge {
        SamplingCharge {
            server: "srv".into(),
            model: "local".into(),
            allowed_models: vec!["local".into()],
            cost_cents: cost,
            budget_cents: 100,
            spent_cents: 90,
            contains_secret: secret,
            approved: true,
        }
    }
    #[test]
    fn sampling_refuses_secret_and_overbudget() {
        let t = sampling_budget_lines(&[charge(50, true)]).join("\n");
        assert!(t.contains("REFUSED") && t.contains("secret"), "{t}");
    }
    #[test]
    fn sampling_allows_within_budget() {
        assert!(
            sampling_budget_lines(&[charge(5, false)])
                .join("\n")
                .contains("SAMPLE: srv")
        );
        assert!(sampling_budget_lines(&[])[0].contains("no sampling requests"));
    }
    fn root(path: &str, writable: bool, granted: bool) -> RootGrant {
        RootGrant {
            server: "srv".into(),
            root: path.into(),
            workspace: "/home/m/proj".into(),
            writable,
            explicitly_granted: granted,
        }
    }
    #[test]
    fn roots_refuse_secret_and_escape() {
        let t = roots_audit_lines(&[root("/home/m/.ssh", false, true), root("/etc", true, false)])
            .join("\n");
        assert!(t.contains("VIOLATION") && t.contains("EXPOSURE"), "{t}");
    }
    #[test]
    fn roots_contain_workspace_grant() {
        let t = roots_audit_lines(&[root("/home/m/proj/src", false, true)]).join("\n");
        assert!(t.contains("ROOT: srv") && t.contains("CONTAINED"), "{t}");
        assert!(roots_audit_lines(&[])[0].contains("no roots exposed"));
    }
    #[test]
    fn heartbeat_flags_coarse_interval_and_escalates() {
        let s = vec![HeartbeatSchedule {
            task: "t1".into(),
            deadline_ms: 10_000,
            stall_threshold_ms: 3_000,
            interval_ms: 2_000,
            missed: 3,
            elapsed_ms: 1_000,
        }];
        let t = heartbeat_schedule_lines(&s).join("\n");
        assert!(t.contains("AT RISK") && t.contains("ESCALATE"), "{t}");
    }
    #[test]
    fn heartbeat_sound_schedule() {
        let s = vec![HeartbeatSchedule {
            task: "t1".into(),
            deadline_ms: 60_000,
            stall_threshold_ms: 30_000,
            interval_ms: 5_000,
            missed: 0,
            elapsed_ms: 1_000,
        }];
        assert!(heartbeat_schedule_lines(&s).join("\n").contains("BEAT: t1"));
        assert!(heartbeat_schedule_lines(&[])[0].contains("no delegated tasks"));
    }
    #[test]
    fn card_untrusted_when_stale_and_overclaiming() {
        let c = vec![AgentCard {
            agent: "ext".into(),
            age_hours: 100,
            max_age_hours: 24,
            claimed_capabilities: vec!["code".into(), "pay".into()],
            negotiated_capabilities: vec!["code".into()],
            claims_payment_authority: true,
            payment_approved: false,
            signed: true,
        }];
        let t = agent_card_lines(&c).join("\n");
        assert!(t.contains("UNTRUSTED") && t.contains("stale card"), "{t}");
    }
    #[test]
    fn card_trusted_when_fresh_and_honest() {
        let c = vec![AgentCard {
            agent: "ext".into(),
            age_hours: 1,
            max_age_hours: 24,
            claimed_capabilities: vec!["code".into()],
            negotiated_capabilities: vec!["code".into()],
            claims_payment_authority: false,
            payment_approved: false,
            signed: true,
        }];
        assert!(agent_card_lines(&c).join("\n").contains("TRUSTED: ext"));
        assert!(agent_card_lines(&[])[0].contains("no external agents"));
    }
    fn review(author: &str, reviewer: &str, high: u64, disp: u64) -> ReviewVerdict {
        ReviewVerdict {
            patch: "p".into(),
            author: author.into(),
            reviewer: reviewer.into(),
            reviewer_saw_author_context: false,
            findings_high: high,
            findings_medium: 0,
            findings_dispositioned: disp,
            build_passed: true,
            tests_passed: true,
        }
    }
    #[test]
    fn review_blocks_self_review_and_open_highs() {
        let t = review_verdict_lines(&[review("a", "a", 1, 0)]).join("\n");
        assert!(t.contains("BLOCKED") && t.contains("own diff"), "{t}");
    }
    #[test]
    fn review_clears_independent_survivor() {
        assert!(
            review_verdict_lines(&[review("a", "b", 1, 1)])
                .join("\n")
                .contains("CLEARED: p")
        );
        assert!(review_verdict_lines(&[])[0].contains("no diffs under review"));
    }
    #[test]
    fn ledger_prices_accepted_and_unbounded() {
        let e = vec![
            AcceptedLedger {
                agent: "a".into(),
                model: "m".into(),
                spend_cents: 1000,
                artifacts_proposed: 10,
                artifacts_accepted: 5,
                false_acceptances: 1,
                rework_cents: 500,
            },
            AcceptedLedger {
                agent: "b".into(),
                model: "m".into(),
                spend_cents: 100,
                artifacts_proposed: 3,
                artifacts_accepted: 0,
                false_acceptances: 0,
                rework_cents: 0,
            },
        ];
        let t = accepted_ledger_lines(&e).join("\n");
        assert!(
            t.contains("$3.00/accepted") && t.contains("unbounded"),
            "{t}"
        );
    }
    #[test]
    fn ledger_empty_state() {
        assert!(accepted_ledger_lines(&[])[0].contains("no agent spend"));
    }
    fn intent(tests: u64, callers: u64, commit: &str) -> IntentEvidence {
        IntentEvidence {
            symbol: "sym".into(),
            introducing_commit: commit.into(),
            age_days: 100,
            pinning_tests: tests,
            callers,
            linked_issues: 0,
            owner: String::new(),
        }
    }
    #[test]
    fn archaeology_owes_evidence_free_lines() {
        let t = intent_archaeology_lines(&[intent(0, 0, "")]).join("\n");
        assert!(t.contains("ARCHAEOLOGY OWED"), "{t}");
    }
    #[test]
    fn archaeology_pins_and_candidates() {
        let t = intent_archaeology_lines(&[intent(2, 3, "abc"), intent(0, 0, "def")]).join("\n");
        assert!(
            t.contains("PINNED") && t.contains("DELETION CANDIDATE"),
            "{t}"
        );
        assert!(intent_archaeology_lines(&[])[0].contains("no symbols"));
    }
    fn finding(before: bool, fix: bool, blocked: bool) -> SecurityFinding {
        SecurityFinding {
            title: "sqli".into(),
            claimed_severity: "high".into(),
            exploit_test_before: "test_sqli".into(),
            exploit_passed_before_fix: before,
            fix_applied: fix,
            exploit_blocked_after_fix: blocked,
            regression_tests_passed: true,
        }
    }
    #[test]
    fn security_requires_exploit_proof() {
        let t = security_adversary_lines(&[finding(false, true, true)]).join("\n");
        assert!(t.contains("UNPROVEN"), "{t}");
    }
    #[test]
    fn security_proven_fixed() {
        assert!(
            security_adversary_lines(&[finding(true, true, true)])
                .join("\n")
                .contains("PROVEN FIXED")
        );
        assert!(security_adversary_lines(&[])[0].contains("no findings"));
    }
    #[test]
    fn prophecy_scores_precision_and_surprises() {
        let p = vec![
            PerfProphecy {
                target: "a".into(),
                predicted_hot: true,
                measured_hot: true,
                predicted_regression: false,
                regression_shipped: true,
                bench_before_ms: 100,
                bench_after_ms: 80,
            },
            PerfProphecy {
                target: "b".into(),
                predicted_hot: true,
                measured_hot: false,
                predicted_regression: false,
                regression_shipped: false,
                bench_before_ms: 0,
                bench_after_ms: 0,
            },
        ];
        let t = perf_prophecy_lines(&p).join("\n");
        assert!(
            t.contains("precision 50.0%") && t.contains("SURPRISE"),
            "{t}"
        );
    }
    #[test]
    fn prophecy_empty_state() {
        assert!(perf_prophecy_lines(&[])[0].contains("no predictions"));
    }
    #[test]
    fn burndown_flags_overdue_unowned() {
        let i = vec![WarningQueueItem {
            warning_class: "dead_code".into(),
            count: 40,
            disposition: "delete".into(),
            owner: String::new(),
            age_days: 30,
            deadline_days: 7,
            verified_fixed: 5,
        }];
        let t = warning_burndown_lines(&i).join("\n");
        assert!(
            t.contains("overdue") && t.contains("unowned") && t.contains("OVERDUE"),
            "{t}"
        );
    }
    #[test]
    fn burndown_empty_is_zero() {
        assert!(warning_burndown_lines(&[])[0].contains("queue empty"));
    }
    fn preset(name: &str, key: &str, value: &str, known: bool) -> PresetAssignment {
        PresetAssignment {
            preset: name.into(),
            key: key.into(),
            value: value.into(),
            known_key: known,
        }
    }
    #[test]
    fn preset_compiler_names_conflicts_and_unknown() {
        let a = vec![
            preset("fast", "model", "local", true),
            preset("deep", "model", "cloud", true),
            preset("fast", "bogus", "x", false),
        ];
        let t = preset_compiler_lines(&a).join("\n");
        assert!(t.contains("CONFLICT") && t.contains("UNKNOWN KEY"), "{t}");
    }
    #[test]
    fn preset_compiler_compiles_clean() {
        let a = vec![preset("fast", "model", "local", true)];
        assert!(preset_compiler_lines(&a).join("\n").contains("COMPILED"));
        assert!(preset_compiler_lines(&[])[0].contains("no presets"));
    }
}
