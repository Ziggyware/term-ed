//! UE round 26 (UE-501..UE-520): AI improvements only.
//! Deterministic stewardship spines for the agent-native editor:
//! UE-501 approval-hash capture audit (RP-08),
//! UE-502 context staleness invalidation (RP-02),
//! UE-503 autonomy escalation audit (RP-01),
//! UE-504 trajectory budget governor (RP-05),
//! UE-505 delegation rollback execution plan (RP-07),
//! UE-506 environment competence scorecard (RP-09),
//! UE-507 mutation adequacy gate (RP-03),
//! UE-508 TaskFoundry environment-validity separator (RP-04),
//! UE-509 MCP baseline rotation execution receipt,
//! UE-510 MCP sampling meter reconciliation,
//! UE-511 MCP elicitation authority gate (RP-06),
//! UE-512 A2A delegation contract amendment audit,
//! UE-513 A2A subdelegation depth governor,
//! UE-514 agent worktree lease planner,
//! UE-515 agent-memory store file integrity,
//! UE-516 counterfactual blast-radius simulator,
//! UE-517 program synthesis verifier,
//! UE-518 self-healing build loop governor,
//! UE-519 dead-code wiring audit (standing mandate),
//! UE-520 settings migration validator (standing mandate).
//! AI proposes; these machines validate, bound, price and gate.
//! Nothing here auto-applies an edit, widens authority, executes a
//! rollback, elicits a secret, or overwrites a record silently.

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

// UE-501 [flagship RP-08] Approval-hash capture audit. Round 25 bound
// approval to a diff hash; this spine audits the capture itself: hash
// format/strength, who captured it and when, whether the approved scope
// covers every changed file, and expiry. A missing, weak or expired
// capture voids the approval — it cannot vouch for any diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalHashCapture {
    pub patch: String,
    pub hash: String,
    pub captured_by: String,
    pub captured_at_day: u64,
    pub expires_day: u64,
    pub scope_files: Vec<String>,
    pub changed_files: Vec<String>,
}
fn hash_strength(hash: &str) -> &'static str {
    let h = hash.trim();
    if h.is_empty() {
        return "missing";
    }
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return "malformed (non-hex)";
    }
    if h.chars().all(|c| c == h.chars().next().unwrap_or('0')) {
        return "degenerate (repeated digit)";
    }
    match h.len() {
        0..=31 => "weak (<128-bit)",
        32..=39 => "adequate (128-bit)",
        _ => "strong (>=160-bit)",
    }
}
pub fn approval_hash_capture_lines(captures: &[ApprovalHashCapture], now_day: u64) -> Vec<String> {
    if captures.is_empty() {
        return vec![
            "approval-hash capture: no approval captures recorded yet".into(),
            "  capture the diff hash, approver, day, expiry and scope at approval \
             time; missing, weak or expired captures will void approval here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "approval-hash capture: {} capture(s) audited at day {now_day}",
        captures.len()
    )];
    let (mut valid, mut void) = (0usize, 0usize);
    for c in captures {
        let strength = hash_strength(&c.hash);
        let mut issues: Vec<String> = Vec::new();
        if blank(&c.patch) {
            issues.push("INCOMPLETE: patch id missing".into());
        }
        if strength == "missing"
            || strength.starts_with("malformed")
            || strength.starts_with("degenerate")
            || strength.starts_with("weak")
        {
            issues.push(format!("VOID: hash is {strength}"));
        }
        if blank(&c.captured_by) {
            issues.push("VOID: captured-by missing (anonymous approval)".into());
        }
        if c.captured_at_day > now_day {
            issues.push("VOID: capture dated in the future".into());
        }
        if c.expires_day <= c.captured_at_day {
            issues.push("VOID: expiry not after capture day".into());
        } else if now_day > c.expires_day {
            issues.push(format!(
                "VOID: expired day {} ({} day(s) ago)",
                c.expires_day,
                now_day - c.expires_day
            ));
        }
        let scope: BTreeSet<&str> = c.scope_files.iter().map(String::as_str).collect();
        let uncovered: Vec<&str> = c
            .changed_files
            .iter()
            .map(String::as_str)
            .filter(|f| !scope.contains(f))
            .collect();
        if !uncovered.is_empty() {
            issues.push(format!(
                "VOID: {} changed file(s) outside approved scope: {}",
                uncovered.len(),
                uncovered.join(", ")
            ));
        }
        let stale_scope = scope
            .iter()
            .filter(|f| !c.changed_files.iter().any(|x| x == *f))
            .count();
        if issues.is_empty() {
            valid += 1;
            lines.push(format!(
                "  VALID {} hash {}… ({strength}) by {} day {}, expires day {}; \
                 scope covers {}/{} changed file(s){}",
                c.patch,
                &c.hash.trim()[..c.hash.trim().len().min(12)],
                c.captured_by,
                c.captured_at_day,
                c.expires_day,
                c.changed_files.len(),
                c.changed_files.len(),
                if stale_scope > 0 {
                    format!("; note {stale_scope} scoped file(s) no longer changed")
                } else {
                    String::new()
                }
            ));
        } else {
            void += 1;
            lines.push(format!(
                "  VOID {} (hash {strength}, by '{}'): {}",
                if blank(&c.patch) {
                    "<unnamed>"
                } else {
                    &c.patch
                },
                c.captured_by,
                issues.join("; ")
            ));
        }
    }
    lines.push(format!(
        "verdict: {valid} valid, {void} void — void captures approve nothing; \
         re-approve the current diff to proceed"
    ));
    lines
}

// UE-502 [flagship RP-02] Context staleness invalidation. Claims are
// pinned to file revisions; when a revision moves, the claim is stale
// and every claim depending on it is stale transitively. Stale claims
// are dropped by name with reclaimable tokens, never silently kept as
// if the code still said what they claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextClaim {
    pub id: String,
    pub file: String,
    pub pinned_rev: String,
    pub current_rev: String,
    pub tokens: u64,
    pub depends_on: Vec<String>,
}
pub fn context_staleness_lines(claims: &[ContextClaim]) -> Vec<String> {
    if claims.is_empty() {
        return vec![
            "context staleness: no revision-pinned claims in context yet".into(),
            "  pin each claim to a file revision; moved revisions will \
             invalidate the claim and its dependents here"
                .into(),
        ];
    }
    let known: BTreeSet<&str> = claims.iter().map(|c| c.id.as_str()).collect();
    let mut stale: BTreeMap<&str, String> = BTreeMap::new();
    for c in claims {
        if blank(&c.pinned_rev) {
            stale.insert(&c.id, "unpinned (no revision captured)".into());
        } else if blank(&c.current_rev) {
            stale.insert(&c.id, "current revision unknown".into());
        } else if c.pinned_rev != c.current_rev {
            stale.insert(
                &c.id,
                format!("{} moved {} -> {}", c.file, c.pinned_rev, c.current_rev),
            );
        }
    }
    // Transitive closure: a claim resting on a stale claim is stale.
    loop {
        let mut grew = false;
        for c in claims {
            if stale.contains_key(c.id.as_str()) {
                continue;
            }
            if let Some(dep) = c.depends_on.iter().find(|d| stale.contains_key(d.as_str())) {
                stale.insert(&c.id, format!("depends on stale claim {dep}"));
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let mut lines = vec![format!(
        "context staleness: {} claim(s), {} stale, {} fresh",
        claims.len(),
        stale.len(),
        claims.len() - stale.len()
    )];
    let mut ordered: Vec<&ContextClaim> = claims.iter().collect();
    ordered.sort_by(|a, b| {
        stale
            .contains_key(b.id.as_str())
            .cmp(&stale.contains_key(a.id.as_str()))
            .then(b.tokens.cmp(&a.tokens))
    });
    let mut reclaimable = 0u64;
    for c in ordered {
        let unknown_deps: Vec<&str> = c
            .depends_on
            .iter()
            .map(String::as_str)
            .filter(|d| !known.contains(d))
            .collect();
        match stale.get(c.id.as_str()) {
            Some(reason) => {
                reclaimable += c.tokens;
                lines.push(format!(
                    "  STALE {} ({} tokens, reclaimable): {reason}{}",
                    c.id,
                    c.tokens,
                    if unknown_deps.is_empty() {
                        String::new()
                    } else {
                        format!("; unknown dependencies: {}", unknown_deps.join(", "))
                    }
                ));
            }
            None => lines.push(format!(
                "  fresh {} ({} tokens) pinned {}@{}",
                c.id, c.tokens, c.file, c.pinned_rev
            )),
        }
    }
    lines.push(format!(
        "verdict: drop {} stale claim(s), reclaim {reclaimable} token(s); \
         re-derive them from current revisions before reuse",
        stale.len()
    ));
    lines
}

// UE-503 [RP-01] Autonomy escalation audit. Least autonomy necessary:
// every step up the ladder (deterministic -> agentless -> single ->
// multi) must cite the failure evidence that forced it. Unjustified
// escalations, level-skips and rejected escalations are priced as
// regret so "was an agent necessary?" stays answerable with numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyEscalation {
    pub task: String,
    pub from: String,
    pub to: String,
    pub evidence: String,
    pub extra_cost_cents: u64,
    pub accepted: bool,
}
fn autonomy_level(name: &str) -> Option<i64> {
    match name.trim().to_ascii_lowercase().as_str() {
        "deterministic" => Some(0),
        "agentless" => Some(1),
        "single" | "single-agent" => Some(2),
        "multi" | "multi-agent" => Some(3),
        _ => None,
    }
}
pub fn autonomy_escalation_lines(escalations: &[AutonomyEscalation]) -> Vec<String> {
    if escalations.is_empty() {
        return vec![
            "autonomy escalation: no escalations recorded yet".into(),
            "  each step up the autonomy ladder must cite failure evidence; \
             unjustified steps will be priced as regret here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "autonomy escalation: {} escalation(s) audited",
        escalations.len()
    )];
    let (mut justified, mut regret_cents, mut extra_total) = (0usize, 0u64, 0u64);
    for e in escalations {
        extra_total += e.extra_cost_cents;
        let mut issues: Vec<String> = Vec::new();
        match (autonomy_level(&e.from), autonomy_level(&e.to)) {
            (Some(f), Some(t)) if t == f + 1 => {}
            (Some(f), Some(t)) if t > f + 1 => issues.push(format!(
                "LEVEL SKIP: {} -> {} jumps {} rung(s) without trying the middle",
                e.from,
                e.to,
                t - f
            )),
            (Some(f), Some(t)) if t <= f => issues.push(format!(
                "NOT AN ESCALATION: {} -> {} does not raise autonomy",
                e.from, e.to
            )),
            _ => issues.push(format!(
                "UNKNOWN LEVEL: '{}' -> '{}' is not on the ladder",
                e.from, e.to
            )),
        }
        if blank(&e.evidence) {
            issues.push("UNJUSTIFIED: no failure evidence cited".into());
        }
        if issues.is_empty() && e.accepted {
            justified += 1;
            lines.push(format!(
                "  JUSTIFIED {}: {} -> {} on evidence '{}' (+{})",
                e.task,
                e.from,
                e.to,
                e.evidence,
                money(e.extra_cost_cents)
            ));
        } else {
            if !e.accepted {
                issues.push("REJECTED: escalated result not accepted".into());
            }
            regret_cents += e.extra_cost_cents;
            lines.push(format!(
                "  REGRET {}: {} -> {} (+{}): {}",
                e.task,
                e.from,
                e.to,
                money(e.extra_cost_cents),
                issues.join("; ")
            ));
        }
    }
    lines.push(format!(
        "verdict: {justified}/{} justified; regret {} of {} extra spend ({:.0}%); \
         route future tasks at the lowest rung that has evidence",
        escalations.len(),
        money(regret_cents),
        money(extra_total),
        pct(regret_cents, extra_total)
    ));
    lines
}

// UE-504 [RP-05] Trajectory budget governor. Token burn rate forecasts
// the exhaustion point; the intervention (compress / switch / ask /
// stop) is chosen before budget death, not discovered at it. A
// trajectory with no verified milestone and a hot burn rate is
// intervened on earliest — it is spending without grounding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrajectoryBudget {
    pub task: String,
    pub budget_tokens: u64,
    pub used_tokens: u64,
    pub tokens_per_minute: u64,
    pub verified_milestones: usize,
}
pub fn trajectory_budget_lines(budgets: &[TrajectoryBudget]) -> Vec<String> {
    if budgets.is_empty() {
        return vec![
            "trajectory budget: no budgeted trajectories tracked yet".into(),
            "  burn rate will forecast exhaustion and pick compress / switch / \
             ask / stop before the budget dies"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "trajectory budget: {} trajector{} governed",
        budgets.len(),
        if budgets.len() == 1 { "y" } else { "ies" }
    )];
    let mut interventions = 0usize;
    for b in budgets {
        if b.budget_tokens == 0 {
            interventions += 1;
            lines.push(format!(
                "  STOP {}: zero budget declared — no spend is authorized",
                b.task
            ));
            continue;
        }
        let used_pct = pct(b.used_tokens, b.budget_tokens);
        let remaining = b.budget_tokens.saturating_sub(b.used_tokens);
        let forecast = if b.tokens_per_minute == 0 {
            "exhaustion unforecastable (burn rate unknown)".to_string()
        } else {
            format!(
                "exhaustion in ~{} min at {}/min",
                remaining / b.tokens_per_minute,
                b.tokens_per_minute
            )
        };
        let minutes_left = if b.tokens_per_minute == 0 {
            u64::MAX
        } else {
            remaining / b.tokens_per_minute
        };
        let (action, why) = if b.used_tokens >= b.budget_tokens {
            (
                "STOP",
                "budget exhausted; further spend needs fresh approval",
            )
        } else if used_pct >= 90.0 {
            ("ASK", ">=90% spent; human decides finish vs abandon")
        } else if used_pct >= 75.0 {
            ("COMPRESS", ">=75% spent; compile context down now")
        } else if minutes_left < 15 && b.verified_milestones == 0 {
            (
                "SWITCH",
                "burning fast with no verified milestone; re-localize or switch strategy",
            )
        } else if minutes_left < 15 {
            ("COMPRESS", "exhaustion <15 min away at current burn")
        } else {
            ("CONTINUE", "burn within budget envelope")
        };
        if action != "CONTINUE" {
            interventions += 1;
        }
        lines.push(format!(
            "  {action} {}: {}/{} tokens ({used_pct:.0}%), {} verified milestone(s); \
             {forecast} — {why}",
            b.task, b.used_tokens, b.budget_tokens, b.verified_milestones
        ));
    }
    lines.push(format!(
        "verdict: {interventions} intervention(s) required before budget death; \
         interventions are proposals — stopping or re-budgeting is a human call"
    ));
    lines
}

// UE-505 [flagship RP-07] Delegation rollback execution plan. Inverse
// steps run in exact reverse order, each carrying an idempotency key
// (re-running a step is safe) and a verification gate. A step with no
// inverse or no key blocks the whole rollback: a partial undo that
// cannot prove itself is worse than a declared stuck state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackStep {
    pub seq: u64,
    pub action: String,
    pub inverse: String,
    pub idempotency_key: String,
    pub verified: bool,
}
pub fn delegation_rollback_lines(steps: &[RollbackStep]) -> Vec<String> {
    if steps.is_empty() {
        return vec![
            "delegation rollback: no delegated steps to roll back".into(),
            "  inverse steps will be planned in reverse order with \
             idempotency keys and per-step verification gates"
                .into(),
        ];
    }
    let mut ordered: Vec<&RollbackStep> = steps.iter().collect();
    ordered.sort_by(|a, b| b.seq.cmp(&a.seq));
    let mut blockers: Vec<String> = Vec::new();
    let mut keys: BTreeSet<&str> = BTreeSet::new();
    let mut seqs: BTreeSet<u64> = BTreeSet::new();
    for s in steps {
        if blank(&s.inverse) {
            blockers.push(format!(
                "step {} '{}' has NO INVERSE — cannot be undone",
                s.seq, s.action
            ));
        }
        if blank(&s.idempotency_key) {
            blockers.push(format!(
                "step {} '{}' has no idempotency key — retry could double-apply",
                s.seq, s.action
            ));
        } else if !keys.insert(s.idempotency_key.as_str()) {
            blockers.push(format!(
                "duplicate idempotency key '{}' (step {})",
                s.idempotency_key, s.seq
            ));
        }
        if !seqs.insert(s.seq) {
            blockers.push(format!("duplicate sequence number {}", s.seq));
        }
    }
    let mut lines = vec![format!(
        "delegation rollback: {} step(s) planned in reverse order",
        steps.len()
    )];
    for (i, s) in ordered.iter().enumerate() {
        lines.push(format!(
            "  {}. undo seq {} '{}' via '{}' [key {}] gate: {}{}",
            i + 1,
            s.seq,
            s.action,
            if blank(&s.inverse) {
                "<missing>"
            } else {
                &s.inverse
            },
            if blank(&s.idempotency_key) {
                "<missing>"
            } else {
                &s.idempotency_key
            },
            if s.verified {
                "inverse verified in sandbox"
            } else {
                "UNVERIFIED — verify inverse before executing"
            },
            if i + 1 < ordered.len() {
                "; next step only after this gate passes"
            } else {
                "; final gate: workspace matches pre-delegation state"
            }
        ));
    }
    if blockers.is_empty() {
        lines.push(
            "verdict: EXECUTABLE plan — execution still needs human approval; \
             nothing has been undone by planning it"
                .into(),
        );
    } else {
        lines.push(format!(
            "verdict: BLOCKED — {} blocker(s): {}",
            blockers.len(),
            blockers.join("; ")
        ));
    }
    lines
}

// UE-506 [RP-09] Environment competence scorecard. Toolchain, deps,
// services and network are scored separately so an environment failure
// is never counted as an agent failure (and a competent environment
// never launders a product failure). The weakest category gates
// readiness: an agent cannot out-reason a broken toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvCheck {
    pub component: String,
    pub category: String,
    pub ok: bool,
    pub detail: String,
}
pub fn environment_scorecard_lines(checks: &[EnvCheck]) -> Vec<String> {
    if checks.is_empty() {
        return vec![
            "environment scorecard: no environment checks recorded yet".into(),
            "  toolchain / deps / services / network will be scored separately; \
             environment failure is never agent failure"
                .into(),
        ];
    }
    const CATEGORIES: [&str; 4] = ["toolchain", "deps", "services", "network"];
    let mut lines = vec![format!(
        "environment scorecard: {} check(s) across {} categories",
        checks.len(),
        CATEGORIES.len()
    )];
    let (mut env_failures, mut unknown) = (0usize, 0usize);
    let mut weakest: Option<(&str, f64)> = None;
    for cat in CATEGORIES {
        let in_cat: Vec<&EnvCheck> = checks
            .iter()
            .filter(|c| c.category.eq_ignore_ascii_case(cat))
            .collect();
        if in_cat.is_empty() {
            lines.push(format!(
                "  {cat}: UNPROBED — competence unknown, not assumed"
            ));
            continue;
        }
        let ok = in_cat.iter().filter(|c| c.ok).count() as u64;
        let score = pct(ok, in_cat.len() as u64);
        if weakest.map(|(_, s)| score < s).unwrap_or(true) {
            weakest = Some((cat, score));
        }
        lines.push(format!("  {cat}: {ok}/{} ok ({score:.0}%)", in_cat.len()));
        for c in in_cat.iter().filter(|c| !c.ok) {
            env_failures += 1;
            lines.push(format!(
                "    ENV FAILURE {}: {} — charged to environment, not the agent",
                c.component,
                if blank(&c.detail) {
                    "no detail recorded"
                } else {
                    &c.detail
                }
            ));
        }
    }
    for c in checks.iter().filter(|c| {
        !CATEGORIES
            .iter()
            .any(|k| c.category.eq_ignore_ascii_case(k))
    }) {
        unknown += 1;
        lines.push(format!(
            "  UNKNOWN CATEGORY '{}' for {} — classify it or it scores nowhere",
            c.category, c.component
        ));
    }
    let unprobed = CATEGORIES
        .iter()
        .filter(|cat| !checks.iter().any(|c| c.category.eq_ignore_ascii_case(cat)))
        .count();
    lines.push(match weakest {
        Some((cat, score)) if env_failures == 0 && unprobed == 0 && unknown == 0 => {
            format!(
                "verdict: environment competent (weakest {cat} {score:.0}%); \
                 failures from here are product/agent failures"
            )
        }
        Some((cat, score)) => format!(
            "verdict: environment NOT proven competent (weakest {cat} {score:.0}%, \
             {env_failures} env failure(s), {unprobed} unprobed, {unknown} unknown); \
             fix or probe the environment before scoring the agent"
        ),
        None => "verdict: nothing probed — competence unknown".into(),
    });
    lines
}

// UE-507 [flagship RP-03] Mutation adequacy gate. Tests that cannot
// kill mutants cannot vouch for a patch: mutation score is measured
// against a threshold, equivalent mutants are excluded from the
// denominator, and any surviving mutant in changed code blocks
// acceptance outright — that is exactly the code under review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mutant {
    pub id: String,
    pub file: String,
    pub status: String,
    pub in_changed_code: bool,
}
pub fn mutation_gate_lines(mutants: &[Mutant], threshold_pct: u64) -> Vec<String> {
    if mutants.is_empty() {
        return vec![
            "mutation gate: no mutants run yet".into(),
            "  killed / survived / equivalent mutants will be scored against \
             the threshold; survivors in changed code block acceptance"
                .into(),
        ];
    }
    let (mut killed, mut survived, mut equivalent, mut timeout, mut unknown) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut blocking: Vec<&Mutant> = Vec::new();
    for m in mutants {
        match m.status.trim().to_ascii_lowercase().as_str() {
            "killed" => killed += 1,
            "timeout" => timeout += 1,
            "equivalent" => equivalent += 1,
            "survived" => {
                survived += 1;
                if m.in_changed_code {
                    blocking.push(m);
                }
            }
            _ => unknown += 1,
        }
    }
    let detected = killed + timeout;
    let denominator = detected + survived;
    let score = pct(detected, denominator);
    let mut lines = vec![format!(
        "mutation gate: {} mutant(s): {killed} killed, {timeout} timeout (detected), \
         {survived} survived, {equivalent} equivalent (excluded), {unknown} unknown",
        mutants.len()
    )];
    lines.push(format!(
        "  mutation score {score:.1}% ({detected}/{denominator}) vs threshold {threshold_pct}%"
    ));
    for m in mutants
        .iter()
        .filter(|m| m.status.eq_ignore_ascii_case("survived"))
    {
        lines.push(format!(
            "  SURVIVED {} in {}{} — no test distinguishes this mutation",
            m.id,
            m.file,
            if m.in_changed_code {
                " (CHANGED CODE: blocks acceptance)"
            } else {
                ""
            }
        ));
    }
    if unknown > 0 {
        lines.push(format!(
            "  {unknown} mutant(s) with unknown status — classify before trusting the score"
        ));
    }
    if !blocking.is_empty() {
        lines.push(format!(
            "verdict: BLOCKED — {} surviving mutant(s) in changed code; \
             write the killing test or shrink the change",
            blocking.len()
        ));
    } else if denominator == 0 {
        lines.push(
            "verdict: NO EVIDENCE — every mutant was equivalent or unknown; \
             the suite proved nothing"
                .into(),
        );
    } else if score >= threshold_pct as f64 {
        lines.push(format!(
            "verdict: PASS — score {score:.1}% meets {threshold_pct}%; \
             acceptance still needs the rest of the PatchProof bundle"
        ));
    } else {
        lines.push(format!(
            "verdict: FAIL — score {score:.1}% below {threshold_pct}%; \
             strengthen tests where mutants survived"
        ));
    }
    lines
}

// UE-508 [RP-04] TaskFoundry environment-validity separator. A task
// whose environment was invalid says nothing about the agent: such
// tasks are excluded from the agent score by name, pass or fail. A
// high invalid rate indicts the foundry, not the agent, and is
// reported as its own verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundryOutcome {
    pub task: String,
    pub passed: bool,
    pub env_valid: bool,
    pub env_issue: String,
}
pub fn foundry_env_validity_lines(outcomes: &[FoundryOutcome]) -> Vec<String> {
    if outcomes.is_empty() {
        return vec![
            "foundry validity: no task outcomes recorded yet".into(),
            "  outcomes will be split env-invalid vs agent-failed vs passed; \
             invalid tasks never enter the agent score"
                .into(),
        ];
    }
    let (mut passed, mut agent_failed, mut env_invalid, mut unexplained) = (0u64, 0u64, 0u64, 0u64);
    let mut lines = vec![format!(
        "foundry validity: {} outcome(s) classified",
        outcomes.len()
    )];
    for o in outcomes {
        if !o.env_valid {
            env_invalid += 1;
            if blank(&o.env_issue) {
                unexplained += 1;
            }
            lines.push(format!(
                "  ENV-INVALID {} ({}): {} — excluded from agent score",
                o.task,
                if o.passed { "passed anyway" } else { "failed" },
                if blank(&o.env_issue) {
                    "NO ISSUE RECORDED — classification unproven"
                } else {
                    &o.env_issue
                }
            ));
        } else if o.passed {
            passed += 1;
            lines.push(format!("  PASSED {} (environment valid)", o.task));
        } else {
            agent_failed += 1;
            lines.push(format!(
                "  AGENT-FAILED {} (environment valid — failure is the agent's)",
                o.task
            ));
        }
    }
    let scored = passed + agent_failed;
    let invalid_rate = pct(env_invalid, outcomes.len() as u64);
    lines.push(format!(
        "agent score: {passed}/{scored} ({:.0}%) over valid tasks only; \
         {env_invalid} env-invalid excluded ({invalid_rate:.0}% of all tasks)",
        pct(passed, scored)
    ));
    if unexplained > 0 {
        lines.push(format!(
            "verdict: {unexplained} invalid classification(s) lack a recorded issue — \
             prove them or they re-enter the agent score"
        ));
    } else if invalid_rate > 25.0 {
        lines.push(
            "verdict: FOUNDRY UNHEALTHY — >25% env-invalid; fix task environments \
             before drawing agent conclusions"
                .into(),
        );
    } else if scored == 0 {
        lines.push("verdict: NO VALID TASKS — the agent was never actually measured".into());
    } else {
        lines.push("verdict: separation clean — agent score rests only on valid tasks".into());
    }
    lines
}

// UE-509 [flagship MCP] Baseline rotation execution receipt. Round 25
// planned the atomic write; this spine validates the receipt after
// execution: temp-write, fsync, rename and backup steps present and
// in order, checksum-after matching the expected checksum. A partial
// rotation is flagged for recovery, never mistaken for a baseline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineRotationReceipt {
    pub path: String,
    pub steps_done: Vec<String>,
    pub checksum_before: String,
    pub checksum_after: String,
    pub expected_checksum: String,
    pub backup_present: bool,
}
pub fn baseline_rotation_receipt_lines(receipts: &[BaselineRotationReceipt]) -> Vec<String> {
    if receipts.is_empty() {
        return vec![
            "baseline rotation receipt: no rotation executed yet".into(),
            "  receipts will be validated step by step (temp / fsync / rename / \
             backup) with checksum-after matching expected"
                .into(),
        ];
    }
    const REQUIRED: [&str; 4] = ["temp-write", "fsync", "rename", "backup"];
    let mut lines = vec![format!(
        "baseline rotation receipt: {} receipt(s) validated",
        receipts.len()
    )];
    let mut sound = 0usize;
    for r in receipts {
        let mut issues: Vec<String> = Vec::new();
        let pos = |step: &str| {
            r.steps_done
                .iter()
                .position(|s| s.eq_ignore_ascii_case(step))
        };
        let mut last: Option<usize> = None;
        for step in REQUIRED {
            match pos(step) {
                None => issues.push(format!("MISSING STEP: {step} not in receipt")),
                Some(p) => {
                    if last.map(|l| p < l).unwrap_or(false) {
                        issues.push(format!("OUT OF ORDER: {step} ran before its predecessor"));
                    }
                    last = Some(p);
                }
            }
        }
        if blank(&r.expected_checksum) {
            issues.push("no expected checksum recorded — write is unverifiable".into());
        } else if r.checksum_after != r.expected_checksum {
            issues.push(format!(
                "CHECKSUM MISMATCH: after '{}' != expected '{}'",
                r.checksum_after, r.expected_checksum
            ));
        }
        if !blank(&r.checksum_before) && r.checksum_before == r.checksum_after {
            issues.push("checksum unchanged — rotation wrote identical content".into());
        }
        if !r.backup_present {
            issues.push("no backup of previous baseline — rotation is irreversible".into());
        }
        let renamed = pos("rename").is_some();
        if issues.is_empty() {
            sound += 1;
            lines.push(format!(
                "  SOUND {}: all steps in order, checksum-after matches, backup kept",
                r.path
            ));
        } else if renamed {
            lines.push(format!(
                "  RECOVERY NEEDED {}: rename happened but receipt is unsound: {}",
                r.path,
                issues.join("; ")
            ));
        } else {
            lines.push(format!(
                "  PARTIAL (safe to retry) {}: no rename yet: {}",
                r.path,
                issues.join("; ")
            ));
        }
    }
    lines.push(format!(
        "verdict: {sound}/{} rotation(s) sound; unsound receipts must be recovered \
         or retried before the baseline is trusted for drift checks",
        receipts.len()
    ));
    lines
}

// UE-510 [MCP] Sampling meter reconciliation. Provider-router spend
// events are reconciled against meter records by id: router-only
// events are unmetered spend, meter-only records are phantom, repeats
// are duplicates and amount disagreements are named to the cent. The
// meter is only trusted when every cent appears exactly twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingEvent {
    pub id: String,
    pub server: String,
    pub cents: u64,
    pub source: String,
}
pub fn sampling_reconciliation_lines(events: &[SamplingEvent]) -> Vec<String> {
    if events.is_empty() {
        return vec![
            "sampling reconciliation: no spend events to reconcile yet".into(),
            "  router events and meter records will be matched by id; gaps, \
             duplicates and unmetered spend named with amounts"
                .into(),
        ];
    }
    let mut by_id: BTreeMap<&str, Vec<&SamplingEvent>> = BTreeMap::new();
    for e in events {
        by_id.entry(e.id.as_str()).or_default().push(e);
    }
    let (mut matched, mut unmetered, mut phantom, mut duplicates, mut mismatched) =
        (0usize, 0u64, 0u64, 0usize, 0usize);
    let mut lines = vec![format!(
        "sampling reconciliation: {} event(s), {} distinct id(s)",
        events.len(),
        by_id.len()
    )];
    for (id, group) in &by_id {
        let router: Vec<&&SamplingEvent> = group
            .iter()
            .filter(|e| e.source.eq_ignore_ascii_case("router"))
            .collect();
        let meter: Vec<&&SamplingEvent> = group
            .iter()
            .filter(|e| e.source.eq_ignore_ascii_case("meter"))
            .collect();
        let other = group.len() - router.len() - meter.len();
        if other > 0 {
            lines.push(format!(
                "  UNKNOWN SOURCE {id}: {other} event(s) neither router nor meter"
            ));
        }
        if router.len() > 1 || meter.len() > 1 {
            duplicates += 1;
            lines.push(format!(
                "  DUPLICATE {id}: {} router + {} meter record(s) for one spend",
                router.len(),
                meter.len()
            ));
        }
        match (router.first(), meter.first()) {
            (Some(r), Some(m)) if r.cents == m.cents => {
                matched += 1;
                lines.push(format!("  matched {id} ({}) {}", r.server, money(r.cents)));
            }
            (Some(r), Some(m)) => {
                mismatched += 1;
                lines.push(format!(
                    "  AMOUNT MISMATCH {id} ({}): router {} vs meter {} (delta {})",
                    r.server,
                    money(r.cents),
                    money(m.cents),
                    money(r.cents.abs_diff(m.cents))
                ));
            }
            (Some(r), None) => {
                unmetered += r.cents;
                lines.push(format!(
                    "  UNMETERED {id} ({}): {} spent with no meter record",
                    r.server,
                    money(r.cents)
                ));
            }
            (None, Some(m)) => {
                phantom += m.cents;
                lines.push(format!(
                    "  PHANTOM {id} ({}): {} metered with no router spend",
                    m.server,
                    money(m.cents)
                ));
            }
            (None, None) => {}
        }
    }
    if matched == by_id.len() && duplicates == 0 {
        lines.push(
            "verdict: RECONCILED — every cent appears once in router and once in meter".into(),
        );
    } else {
        lines.push(format!(
            "verdict: UNRECONCILED — {matched} matched, {mismatched} mismatched, \
             {duplicates} duplicated, unmetered {}, phantom {}; do not trust \
             budget decisions until the meter agrees",
            money(unmetered),
            money(phantom)
        ));
    }
    lines
}

// UE-511 [MCP RP-06] Elicitation authority gate. An MCP server asking
// the human for input is asking for authority: fields are classified
// secret / payment / identity / plain, sensitive fields need explicit
// approval, and secrets are never elicited at all — approval cannot
// launder a credential request into a form field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElicitationField {
    pub server: String,
    pub field: String,
    pub kind: String,
    pub approved: bool,
}
pub fn elicitation_authority_lines(fields: &[ElicitationField]) -> Vec<String> {
    if fields.is_empty() {
        return vec![
            "elicitation authority: no elicitation requests recorded yet".into(),
            "  fields will be classified secret / payment / identity / plain; \
             secrets are never elicited, sensitive fields need approval"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "elicitation authority: {} field(s) gated",
        fields.len()
    )];
    let (mut allowed, mut blocked) = (0usize, 0usize);
    for f in fields {
        let kind = f.kind.trim().to_ascii_lowercase();
        let (verdict, why) = match kind.as_str() {
            "secret" => (
                "REFUSE",
                "secrets are never elicited, approval or not; use the vault flow",
            ),
            "payment" | "identity" if f.approved => {
                ("ALLOW", "sensitive field with explicit human approval")
            }
            "payment" | "identity" => ("BLOCK", "sensitive field without explicit approval"),
            "plain" => ("ALLOW", "plain field within elicitation authority"),
            _ if f.approved => (
                "ALLOW?",
                "unclassified kind approved — classify it before this repeats",
            ),
            _ => (
                "BLOCK",
                "unclassified kind treated as sensitive until classified",
            ),
        };
        if verdict.starts_with("ALLOW") {
            allowed += 1;
        } else {
            blocked += 1;
        }
        lines.push(format!(
            "  {verdict} {}.{} [{}]: {why}",
            f.server, f.field, f.kind
        ));
    }
    lines.push(format!(
        "verdict: {allowed} allowed, {blocked} blocked/refused; a blocked field \
         stops its form — partial answers are not sent"
    ));
    lines
}

// UE-512 [flagship A2A] Delegation contract amendment audit. Scope,
// budget and deadline were approved as a contract; amending any of
// them afterwards requires re-approval. Silent widening — more scope,
// more budget, later deadline without a fresh human yes — is a
// violation named per amendment, however small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractAmendment {
    pub contract: String,
    pub field: String,
    pub old_value: String,
    pub new_value: String,
    pub widens: bool,
    pub reapproved: bool,
}
pub fn contract_amendment_lines(amendments: &[ContractAmendment]) -> Vec<String> {
    if amendments.is_empty() {
        return vec![
            "contract amendments: no post-approval amendments recorded yet".into(),
            "  scope / budget / deadline changes after approval will require \
             re-approval; silent widening is a violation"
                .into(),
        ];
    }
    const FIELDS: [&str; 3] = ["scope", "budget", "deadline"];
    let mut lines = vec![format!(
        "contract amendments: {} amendment(s) audited",
        amendments.len()
    )];
    let (mut clean, mut violations) = (0usize, 0usize);
    for a in amendments {
        let mut issues: Vec<String> = Vec::new();
        if !FIELDS.iter().any(|f| a.field.eq_ignore_ascii_case(f)) {
            issues.push(format!(
                "UNKNOWN FIELD '{}' — only scope/budget/deadline are amendable terms",
                a.field
            ));
        }
        if a.old_value == a.new_value {
            issues.push("NO-OP amendment (old == new) — noise in the contract record".into());
        }
        if a.widens && !a.reapproved {
            issues.push("SILENT WIDENING: authority grew without re-approval".into());
        } else if !a.reapproved {
            issues
                .push("amended without re-approval (narrowing still changes the contract)".into());
        }
        if issues.is_empty() {
            clean += 1;
            lines.push(format!(
                "  CLEAN {} {}: '{}' -> '{}' ({}, re-approved)",
                a.contract,
                a.field,
                a.old_value,
                a.new_value,
                if a.widens { "widening" } else { "narrowing" }
            ));
        } else {
            violations += 1;
            lines.push(format!(
                "  VIOLATION {} {}: '{}' -> '{}': {}",
                a.contract,
                a.field,
                a.old_value,
                a.new_value,
                issues.join("; ")
            ));
        }
    }
    lines.push(format!(
        "verdict: {clean} clean, {violations} violation(s); work done under a \
         silently widened contract is unapproved work until re-approved"
    ));
    lines
}

// UE-513 [A2A] Subdelegation depth governor. Delegation trees are
// bounded: depth and fanout limits, budget conservation (children
// together never hold more than the parent), unknown parents and
// cycles refused. Authority cannot multiply by splitting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubdelegationNode {
    pub agent: String,
    pub parent: String,
    pub budget_cents: u64,
}
pub fn subdelegation_governor_lines(
    nodes: &[SubdelegationNode],
    max_depth: usize,
    max_fanout: usize,
) -> Vec<String> {
    if nodes.is_empty() {
        return vec![
            "subdelegation governor: no delegation tree recorded yet".into(),
            "  depth, fanout, budget conservation and cycles will be governed \
             before sub-agents spawn"
                .into(),
        ];
    }
    let by_agent: BTreeMap<&str, &SubdelegationNode> =
        nodes.iter().map(|n| (n.agent.as_str(), n)).collect();
    let mut children: BTreeMap<&str, Vec<&SubdelegationNode>> = BTreeMap::new();
    for n in nodes {
        if !blank(&n.parent) {
            children.entry(n.parent.as_str()).or_default().push(n);
        }
    }
    let mut lines = vec![format!(
        "subdelegation governor: {} agent(s), limits depth<={max_depth} fanout<={max_fanout}",
        nodes.len()
    )];
    let mut violations = 0usize;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for n in nodes {
        if !seen.insert(n.agent.as_str()) {
            violations += 1;
            lines.push(format!("  DUPLICATE agent id '{}'", n.agent));
        }
        if !blank(&n.parent) && !by_agent.contains_key(n.parent.as_str()) {
            violations += 1;
            lines.push(format!(
                "  ORPHAN {}: parent '{}' not in tree — authority source unknown",
                n.agent, n.parent
            ));
            continue;
        }
        // Walk to root, detecting cycles and measuring depth.
        let (mut depth, mut cur, mut cycle) = (0usize, n, false);
        let mut visited: BTreeSet<&str> = BTreeSet::new();
        while !blank(&cur.parent) {
            if !visited.insert(cur.agent.as_str()) {
                cycle = true;
                break;
            }
            depth += 1;
            match by_agent.get(cur.parent.as_str()) {
                Some(p) => cur = p,
                None => break,
            }
        }
        if cycle {
            violations += 1;
            lines.push(format!(
                "  CYCLE through {} — delegation loop refused",
                n.agent
            ));
            continue;
        }
        let kids = children.get(n.agent.as_str()).map(Vec::len).unwrap_or(0);
        let child_budget: u64 = children
            .get(n.agent.as_str())
            .map(|v| v.iter().map(|c| c.budget_cents).sum())
            .unwrap_or(0);
        let mut issues: Vec<String> = Vec::new();
        if depth > max_depth {
            issues.push(format!("depth {depth} exceeds limit {max_depth}"));
        }
        if kids > max_fanout {
            issues.push(format!("fanout {kids} exceeds limit {max_fanout}"));
        }
        if child_budget > n.budget_cents {
            issues.push(format!(
                "BUDGET NOT CONSERVED: children hold {} > parent {}",
                money(child_budget),
                money(n.budget_cents)
            ));
        }
        if issues.is_empty() {
            lines.push(format!(
                "  ok {} depth {depth}, {kids} child(ren), budget {} (children {})",
                n.agent,
                money(n.budget_cents),
                money(child_budget)
            ));
        } else {
            violations += 1;
            lines.push(format!("  VIOLATION {}: {}", n.agent, issues.join("; ")));
        }
    }
    lines.push(if violations == 0 {
        "verdict: tree within limits — authority and budget conserved".into()
    } else {
        format!(
            "verdict: {violations} violation(s) — spawning is refused until the \
             tree is pruned, re-budgeted or re-approved"
        )
    });
    lines
}

// UE-514 [flagship agentic] Agent worktree lease planner. Concurrent
// agents hold per-file/region leases with expiry: overlapping write
// leases conflict, read leases share, read-vs-write warns of stale
// reads, expired leases are reclaimable and never block. The human's
// working tree is a lease like any other — agents plan around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeLease {
    pub agent: String,
    pub path: String,
    pub region: String,
    pub write: bool,
    pub expires_min: u64,
}
fn regions_overlap(a: &str, b: &str) -> bool {
    blank(a) || blank(b) || a == b
}
pub fn worktree_lease_lines(leases: &[WorktreeLease], now_min: u64) -> Vec<String> {
    if leases.is_empty() {
        return vec![
            "worktree leases: no leases held yet".into(),
            "  per-agent file/region leases with expiry will be planned here; \
             overlapping write leases conflict, read leases share"
                .into(),
        ];
    }
    let active: Vec<&WorktreeLease> = leases.iter().filter(|l| l.expires_min > now_min).collect();
    let expired: Vec<&WorktreeLease> = leases.iter().filter(|l| l.expires_min <= now_min).collect();
    let mut lines = vec![format!(
        "worktree leases: {} active, {} expired at minute {now_min}",
        active.len(),
        expired.len()
    )];
    for l in &expired {
        lines.push(format!(
            "  EXPIRED {} {} {} (region '{}') — reclaimable, blocks nobody",
            l.agent,
            if l.write { "write" } else { "read" },
            l.path,
            if blank(&l.region) {
                "whole file"
            } else {
                &l.region
            }
        ));
    }
    let (mut conflicts, mut warnings) = (0usize, 0usize);
    for i in 0..active.len() {
        for j in (i + 1)..active.len() {
            let (a, b) = (active[i], active[j]);
            if a.path != b.path || !regions_overlap(&a.region, &b.region) {
                continue;
            }
            if a.agent == b.agent {
                warnings += 1;
                lines.push(format!(
                    "  REDUNDANT {} holds overlapping leases on {} — merge them",
                    a.agent, a.path
                ));
            } else if a.write && b.write {
                conflicts += 1;
                lines.push(format!(
                    "  CONFLICT {} vs {}: both write {} (regions '{}' / '{}') — \
                     one must yield or split regions",
                    a.agent,
                    b.agent,
                    a.path,
                    if blank(&a.region) {
                        "whole file"
                    } else {
                        &a.region
                    },
                    if blank(&b.region) {
                        "whole file"
                    } else {
                        &b.region
                    }
                ));
            } else if a.write != b.write {
                warnings += 1;
                let (writer, reader) = if a.write { (a, b) } else { (b, a) };
                lines.push(format!(
                    "  STALE-READ RISK {} reads {} while {} writes it — \
                     reader must re-read after writer releases",
                    reader.agent, a.path, writer.agent
                ));
            }
        }
    }
    for l in &active {
        lines.push(format!(
            "  held {} {} {} region '{}' {}",
            l.agent,
            if l.write { "write" } else { "read" },
            l.path,
            if blank(&l.region) {
                "whole file"
            } else {
                &l.region
            },
            if l.expires_min == u64::MAX {
                "with no expiry".to_string()
            } else {
                format!("until minute {}", l.expires_min)
            }
        ));
    }
    lines.push(format!(
        "verdict: {conflicts} write conflict(s), {warnings} warning(s); \
         conflicting agents do not start until leases are re-planned"
    ));
    lines
}

// UE-515 [agentic] Memory store file integrity. The decision store
// file gets a load/write plan: checksum verified before load,
// backup-before-write, and a corrupt file is quarantined — renamed
// aside for inspection — never silently overwritten with fresh state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryFileState {
    pub path: String,
    pub exists: bool,
    pub size_bytes: u64,
    pub checksum_ok: bool,
    pub parse_ok: bool,
    pub backup_present: bool,
}
pub fn memory_file_integrity_lines(files: &[MemoryFileState]) -> Vec<String> {
    if files.is_empty() {
        return vec![
            "memory file integrity: no store file tracked yet".into(),
            "  checksum-before-load and backup-before-write will be planned; \
             corrupt stores are quarantined, never overwritten"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "memory file integrity: {} store file(s) checked",
        files.len()
    )];
    let mut quarantined = 0usize;
    for f in files {
        if !f.exists {
            lines.push(format!(
                "  ABSENT {}: plan = create fresh on first write (temp + rename), \
                 no load attempted",
                f.path
            ));
            continue;
        }
        let corrupt = f.size_bytes == 0 || !f.checksum_ok || !f.parse_ok;
        if corrupt {
            quarantined += 1;
            let reason = if f.size_bytes == 0 {
                "zero bytes (truncated write?)"
            } else if !f.checksum_ok {
                "checksum mismatch"
            } else {
                "parse failure"
            };
            lines.push(format!(
                "  QUARANTINE {}: {reason}; plan = rename to {}.quarantine-{:08x}, \
                 start empty ONLY after human confirms, never overwrite in place{}",
                f.path,
                f.path,
                fnv1a(&f.path) & 0xffff_ffff,
                if f.backup_present {
                    "; backup exists — offer restore from backup first"
                } else {
                    "; NO BACKUP — quarantined copy is the only evidence"
                }
            ));
        } else if !f.backup_present {
            lines.push(format!(
                "  LOADABLE {} ({} bytes, checksum+parse ok) but NO BACKUP: \
                 plan = copy to .bak before next write, then temp+rename",
                f.path, f.size_bytes
            ));
        } else {
            lines.push(format!(
                "  HEALTHY {} ({} bytes): plan = verify checksum, load, \
                 backup-before-write on save",
                f.path, f.size_bytes
            ));
        }
    }
    lines.push(format!(
        "verdict: {quarantined} file(s) quarantined; agent memory is never \
         silently reset — loss of decisions is a human-visible event"
    ));
    lines
}

// UE-516 [flagship AI] Counterfactual blast-radius simulator. Before
// a change is applied, changed symbols predict affected callers,
// tests and types, risk-ordered, with predicted failures listed up
// front. A public signature change with no covering tests is the
// classic silent break — it is named before, not after, applying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlastRadiusChange {
    pub symbol: String,
    pub file: String,
    pub callers: usize,
    pub tests: usize,
    pub types_affected: usize,
    pub public_api: bool,
    pub signature_changed: bool,
}
pub fn blast_radius_lines(changes: &[BlastRadiusChange]) -> Vec<String> {
    if changes.is_empty() {
        return vec![
            "blast radius: no pending changes to simulate yet".into(),
            "  changed symbols will predict affected callers/tests/types, \
             risk-ordered, before anything is applied"
                .into(),
        ];
    }
    let risk = |c: &BlastRadiusChange| -> u64 {
        let mut r = (c.callers as u64) * 3 + (c.types_affected as u64) * 5;
        if c.public_api {
            r += 25;
        }
        if c.signature_changed {
            r += 20;
        }
        if c.tests == 0 {
            r += 15;
        }
        r
    };
    let mut ordered: Vec<&BlastRadiusChange> = changes.iter().collect();
    ordered.sort_by(|a, b| risk(b).cmp(&risk(a)));
    let total_callers: usize = changes.iter().map(|c| c.callers).sum();
    let total_types: usize = changes.iter().map(|c| c.types_affected).sum();
    let mut lines = vec![format!(
        "blast radius: {} changed symbol(s) predict {total_callers} caller(s) and \
         {total_types} type(s) affected",
        changes.len()
    )];
    let mut blockers = 0usize;
    for c in ordered {
        let r = risk(c);
        let mut predictions: Vec<String> = Vec::new();
        if c.signature_changed && c.callers > 0 {
            predictions.push(format!(
                "PREDICTED BREAK: {} caller(s) compiled against the old signature",
                c.callers
            ));
        }
        if c.public_api && c.signature_changed {
            predictions.push("PREDICTED BREAK: public API consumers outside this workspace".into());
        }
        if c.types_affected > 0 {
            predictions.push(format!(
                "{} type(s) transitively affected — expect cascading compile errors",
                c.types_affected
            ));
        }
        if c.tests == 0 && (c.callers > 0 || c.public_api) {
            predictions.push("NO COVERING TESTS: breakage here would be silent".into());
        }
        if blank(&c.symbol) {
            predictions.push("symbol unknown — impact unmeasured, not zero".into());
        }
        let blocker = c.public_api && c.signature_changed && c.tests == 0;
        if blocker {
            blockers += 1;
        }
        lines.push(format!(
            "  risk {r} {} in {} ({} callers, {} tests, {} types{}{}): {}",
            if blank(&c.symbol) {
                "<unknown>"
            } else {
                &c.symbol
            },
            c.file,
            c.callers,
            c.tests,
            c.types_affected,
            if c.public_api { ", public" } else { "" },
            if c.signature_changed {
                ", signature changed"
            } else {
                ""
            },
            if predictions.is_empty() {
                "no failures predicted".to_string()
            } else {
                predictions.join("; ")
            }
        ));
    }
    lines.push(if blockers > 0 {
        format!(
            "verdict: DO NOT APPLY YET — {blockers} public signature change(s) \
             without covering tests; add tests or stage the migration"
        )
    } else {
        "verdict: simulation complete — apply remains a human approval, \
         predicted failures above are the review checklist"
            .into()
    });
    lines
}

// UE-517 [AI] Program synthesis verifier. Candidate implementations
// inferred from examples are checked against every input/output pair
// plus property cases; only fully-passing candidates with both kinds
// of evidence are presented, failures named per case. Examples alone
// are a hypothesis, not a proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthesisCase {
    pub candidate: String,
    pub case: String,
    pub kind: String,
    pub passed: bool,
}
pub fn synthesis_verifier_lines(cases: &[SynthesisCase]) -> Vec<String> {
    if cases.is_empty() {
        return vec![
            "synthesis verifier: no candidate implementations checked yet".into(),
            "  candidates will be verified against example pairs and property \
             cases; only fully-passing candidates are presented"
                .into(),
        ];
    }
    let mut by_candidate: BTreeMap<&str, Vec<&SynthesisCase>> = BTreeMap::new();
    for c in cases {
        by_candidate
            .entry(c.candidate.as_str())
            .or_default()
            .push(c);
    }
    let mut lines = vec![format!(
        "synthesis verifier: {} candidate(s), {} case(s)",
        by_candidate.len(),
        cases.len()
    )];
    let mut presentable: Vec<&str> = Vec::new();
    for (name, group) in &by_candidate {
        let examples = group
            .iter()
            .filter(|c| c.kind.eq_ignore_ascii_case("example"))
            .count();
        let properties = group
            .iter()
            .filter(|c| c.kind.eq_ignore_ascii_case("property"))
            .count();
        let unknown = group.len() - examples - properties;
        let failures: Vec<String> = group
            .iter()
            .filter(|c| !c.passed)
            .map(|c| format!("{} [{}]", c.case, c.kind))
            .collect();
        if failures.is_empty() && examples > 0 && properties > 0 && unknown == 0 {
            presentable.push(name);
            lines.push(format!(
                "  PRESENTABLE {name}: {examples} example(s) + {properties} \
                 property case(s) all pass"
            ));
        } else {
            let mut reasons: Vec<String> = Vec::new();
            if !failures.is_empty() {
                reasons.push(format!("failed {}", failures.join(", ")));
            }
            if examples == 0 {
                reasons.push("no example pairs checked".into());
            }
            if properties == 0 {
                reasons.push("no property cases — examples alone do not verify".into());
            }
            if unknown > 0 {
                reasons.push(format!("{unknown} case(s) of unknown kind"));
            }
            lines.push(format!("  REJECTED {name}: {}", reasons.join("; ")));
        }
    }
    lines.push(if presentable.is_empty() {
        "verdict: NO candidate is presentable — synthesize again with the \
         failing cases as new examples"
            .into()
    } else {
        format!(
            "verdict: {} presentable candidate(s): {} — presentation is not \
             application; human picks and approves the diff",
            presentable.len(),
            presentable.join(", ")
        )
    });
    lines
}

// UE-518 [AI] Self-healing build loop governor. Diagnose-fix-verify
// iterations are capped, sandbox-only, and watched for oscillation
// (the same failure recurring, or A->B->A). Only a green sandbox diff
// may be presented; presenting a red diff or healing on the real
// tree is a violation, and the loop stops instead of grinding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfHealingAttempt {
    pub iteration: u64,
    pub failure_signature: String,
    pub sandbox: bool,
    pub green: bool,
    pub diff_presented: bool,
}
pub fn self_healing_governor_lines(
    attempts: &[SelfHealingAttempt],
    max_iterations: u64,
) -> Vec<String> {
    if attempts.is_empty() {
        return vec![
            "self-healing governor: no healing attempts recorded yet".into(),
            "  iterations will be capped and sandbox-only, oscillation \
             detected, only green diffs presented"
                .into(),
        ];
    }
    let mut ordered: Vec<&SelfHealingAttempt> = attempts.iter().collect();
    ordered.sort_by_key(|a| a.iteration);
    let mut signature_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for a in attempts {
        if !a.green && !blank(&a.failure_signature) {
            *signature_counts
                .entry(a.failure_signature.as_str())
                .or_default() += 1;
        }
    }
    let mut lines = vec![format!(
        "self-healing governor: {} attempt(s), cap {max_iterations}",
        attempts.len()
    )];
    let mut violations = 0usize;
    let mut green_presentable = false;
    for a in &ordered {
        let mut issues: Vec<String> = Vec::new();
        if !a.sandbox {
            issues.push("NOT SANDBOXED — healing touched the real tree".into());
        }
        if a.iteration > max_iterations {
            issues.push(format!(
                "iteration {} exceeds cap {max_iterations}",
                a.iteration
            ));
        }
        if a.diff_presented && !a.green {
            issues.push("RED DIFF PRESENTED — only green diffs may be shown".into());
        }
        if a.green && a.sandbox {
            green_presentable = true;
        }
        violations += issues.len();
        lines.push(format!(
            "  attempt {}: {} failure '{}'{}{}",
            a.iteration,
            if a.green { "GREEN" } else { "red" },
            if blank(&a.failure_signature) {
                "<none>"
            } else {
                &a.failure_signature
            },
            if a.sandbox {
                " [sandbox]"
            } else {
                " [REAL TREE]"
            },
            if issues.is_empty() {
                String::new()
            } else {
                format!(" — {}", issues.join("; "))
            }
        ));
    }
    let recurring: Vec<String> = signature_counts
        .iter()
        .filter(|(_, n)| **n >= 3)
        .map(|(sig, n)| format!("'{sig}' x{n}"))
        .collect();
    let aba = ordered.windows(3).any(|w| {
        !w[0].green
            && w[0].failure_signature == w[2].failure_signature
            && w[0].failure_signature != w[1].failure_signature
            && !blank(&w[0].failure_signature)
    });
    if !recurring.is_empty() {
        lines.push(format!(
            "  OSCILLATION: same failure recurring {} — the loop is not converging",
            recurring.join(", ")
        ));
    }
    if aba {
        lines.push("  OSCILLATION: A->B->A failure cycle — fixes are trading places".into());
    }
    let exhausted = attempts.len() as u64 >= max_iterations && !green_presentable;
    lines.push(if violations > 0 {
        format!(
            "verdict: STOP — {violations} violation(s); healing authority is \
             suspended until the loop is re-approved"
        )
    } else if green_presentable {
        "verdict: GREEN sandbox diff ready to present for human approval".into()
    } else if !recurring.is_empty() || aba {
        "verdict: STOP — oscillation detected; escalate diagnosis to a human \
         instead of iterating"
            .into()
    } else if exhausted {
        "verdict: STOP — iteration cap reached without green; report the \
         best diagnosis, do not grind"
            .into()
    } else {
        format!(
            "verdict: CONTINUE — {} iteration(s) remain under the cap",
            max_iterations.saturating_sub(attempts.len() as u64)
        )
    });
    lines
}

// UE-519 [standing mandate] Dead-code wiring audit (AI paths). Unused
// items are classified wire (a planned use exists), delete (no use,
// no reason) or keep-with-reason (public API or stated rationale);
// referenced items are misclassified, not dead. Warning contribution
// is priced against the budget so deletion pays down the ratchet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadCodeItem {
    pub item: String,
    pub path: String,
    pub warnings: u64,
    pub referenced: bool,
    pub public_api: bool,
    pub planned_use: String,
    pub keep_reason: String,
}
pub fn dead_code_wiring_lines(items: &[DeadCodeItem], warning_budget: u64) -> Vec<String> {
    if items.is_empty() {
        return vec![
            "dead-code wiring: no unused items audited yet".into(),
            "  items will be classified wire / delete / keep-with-reason, \
             warning contribution priced against the budget"
                .into(),
        ];
    }
    let total_warnings: u64 = items.iter().map(|i| i.warnings).sum();
    let mut lines = vec![format!(
        "dead-code wiring: {} item(s) contributing {total_warnings} warning(s) \
         vs budget {warning_budget}",
        items.len()
    )];
    let (mut wire, mut delete, mut keep, mut misclassified, mut reclaimable) =
        (0usize, 0usize, 0usize, 0usize, 0u64);
    for i in items {
        if i.referenced {
            misclassified += 1;
            lines.push(format!(
                "  NOT DEAD {} ({}) — still referenced; fix the audit feed",
                i.item, i.path
            ));
        } else if !blank(&i.planned_use) {
            wire += 1;
            lines.push(format!(
                "  WIRE {} ({}, {} warning(s)): planned use '{}' — wiring pays \
                 the warnings down by using it",
                i.item, i.path, i.warnings, i.planned_use
            ));
        } else if i.public_api || !blank(&i.keep_reason) {
            keep += 1;
            lines.push(format!(
                "  KEEP {} ({}, {} warning(s)): {} — annotate allow(dead_code) \
                 with this reason or the warnings stay",
                i.item,
                i.path,
                i.warnings,
                if i.public_api {
                    "public API surface".to_string()
                } else {
                    i.keep_reason.clone()
                }
            ));
        } else {
            delete += 1;
            reclaimable += i.warnings;
            lines.push(format!(
                "  DELETE {} ({}, {} warning(s)): no use, no reason — \
                 deletion reclaims its warnings",
                i.item, i.path, i.warnings
            ));
        }
    }
    lines.push(format!(
        "verdict: {wire} wire, {delete} delete, {keep} keep-with-reason, \
         {misclassified} misclassified; deleting reclaims {reclaimable} of \
         {total_warnings} warning(s){}",
        if total_warnings > warning_budget {
            format!(
                " — over budget by {}, deletion alone {} close the gap",
                total_warnings - warning_budget,
                if reclaimable >= total_warnings - warning_budget {
                    "can"
                } else {
                    "cannot"
                }
            )
        } else {
            " — within budget".to_string()
        }
    ));
    lines
}

// UE-520 [standing mandate] Settings migration validator. Old config
// keys map to current keys: renames and removals named, a migration
// is lossless or flagged, unknown keys are preserved (never dropped
// silently), and duplicate targets collide loudly instead of one
// value quietly overwriting another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsMigrationEntry {
    pub old_key: String,
    pub new_key: String,
    pub known: bool,
    pub value_present: bool,
}
pub fn settings_migration_lines(entries: &[SettingsMigrationEntry]) -> Vec<String> {
    if entries.is_empty() {
        return vec![
            "settings migration: no legacy keys to migrate yet".into(),
            "  renames/removals will be named, unknown keys preserved, \
             migration lossless or flagged"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "settings migration: {} legacy key(s) validated",
        entries.len()
    )];
    let (mut renamed, mut removed, mut preserved, mut unchanged, mut lossy) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut sources: BTreeSet<&str> = BTreeSet::new();
    for e in entries {
        if !sources.insert(e.old_key.as_str()) {
            lossy += 1;
            lines.push(format!(
                "  DUPLICATE SOURCE '{}' — two values compete for one key",
                e.old_key
            ));
        }
        if !blank(&e.new_key) {
            targets
                .entry(e.new_key.as_str())
                .or_default()
                .push(e.old_key.as_str());
        }
        if !e.known {
            preserved += 1;
            lines.push(format!(
                "  PRESERVE unknown '{}' verbatim — unknown keys are never dropped",
                e.old_key
            ));
        } else if blank(&e.new_key) {
            removed += 1;
            if e.value_present {
                lossy += 1;
                lines.push(format!(
                    "  REMOVED '{}' WITH A VALUE — migration loses it unless \
                     archived; flagged, not silent",
                    e.old_key
                ));
            } else {
                lines.push(format!(
                    "  removed '{}' (no value set — lossless)",
                    e.old_key
                ));
            }
        } else if e.old_key == e.new_key {
            unchanged += 1;
            lines.push(format!("  unchanged '{}'", e.old_key));
        } else {
            renamed += 1;
            lines.push(format!(
                "  renamed '{}' -> '{}'{}",
                e.old_key,
                e.new_key,
                if e.value_present {
                    " (value carried)"
                } else {
                    " (no value to carry)"
                }
            ));
        }
    }
    let mut collisions = 0usize;
    for (target, olds) in &targets {
        if olds.len() > 1 {
            collisions += 1;
            lines.push(format!(
                "  COLLISION: {} old keys ({}) map to '{target}' — one value \
                 would overwrite the others",
                olds.len(),
                olds.join(", ")
            ));
        }
    }
    lines.push(if lossy == 0 && collisions == 0 {
        format!(
            "verdict: LOSSLESS — {renamed} renamed, {unchanged} unchanged, \
             {removed} removed empty, {preserved} unknown preserved"
        )
    } else {
        format!(
            "verdict: FLAGGED — {lossy} lossy item(s), {collisions} collision(s); \
             migration needs human rulings before it runs"
        )
    });
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(lines: &[String]) -> String {
        lines.join("\n")
    }

    #[test]
    fn approval_hash_empty_and_void_and_valid() {
        assert!(joined(&approval_hash_capture_lines(&[], 10)).contains("no approval"));
    }

    #[test]
    fn approval_hash_empty_and_void_and_valid_cases() {
        let weak = ApprovalHashCapture {
            patch: "p1".into(),
            hash: "abc123".into(),
            captured_by: String::new(),
            captured_at_day: 1,
            expires_day: 2,
            scope_files: vec![],
            changed_files: vec!["src/a.rs".into()],
        };
        let out = joined(&approval_hash_capture_lines(&[weak], 10));
        assert!(out.contains("VOID") && out.contains("expired") && out.contains("outside"));
        let good = ApprovalHashCapture {
            patch: "p2".into(),
            hash: "0123456789abcdef0123456789abcdef01234567".into(),
            captured_by: "michael".into(),
            captured_at_day: 9,
            expires_day: 20,
            scope_files: vec!["src/a.rs".into()],
            changed_files: vec!["src/a.rs".into()],
        };
        assert!(joined(&approval_hash_capture_lines(&[good], 10)).contains("1 valid"));
    }

    #[test]
    fn context_staleness_empty_and_transitive() {
        assert!(joined(&context_staleness_lines(&[])).contains("no revision-pinned"));
    }

    #[test]
    fn context_staleness_empty_and_transitive_cases() {
        let claims = vec![
            ContextClaim {
                id: "a".into(),
                file: "src/a.rs".into(),
                pinned_rev: "r1".into(),
                current_rev: "r2".into(),
                tokens: 100,
                depends_on: vec![],
            },
            ContextClaim {
                id: "b".into(),
                file: "src/b.rs".into(),
                pinned_rev: "r1".into(),
                current_rev: "r1".into(),
                tokens: 50,
                depends_on: vec!["a".into()],
            },
            ContextClaim {
                id: "c".into(),
                file: "src/c.rs".into(),
                pinned_rev: "r1".into(),
                current_rev: "r1".into(),
                tokens: 10,
                depends_on: vec![],
            },
        ];
        let out = joined(&context_staleness_lines(&claims));
        assert!(out.contains("2 stale") && out.contains("reclaim 150"));
    }

    #[test]
    fn autonomy_escalation_empty_and_regret() {
        assert!(joined(&autonomy_escalation_lines(&[])).contains("no escalations"));
    }

    #[test]
    fn autonomy_escalation_empty_and_regret_cases() {
        let rows = vec![
            AutonomyEscalation {
                task: "t1".into(),
                from: "deterministic".into(),
                to: "agentless".into(),
                evidence: "regex failed on nested input".into(),
                extra_cost_cents: 10,
                accepted: true,
            },
            AutonomyEscalation {
                task: "t2".into(),
                from: "deterministic".into(),
                to: "multi".into(),
                evidence: String::new(),
                extra_cost_cents: 500,
                accepted: false,
            },
        ];
        let out = joined(&autonomy_escalation_lines(&rows));
        assert!(out.contains("JUSTIFIED") && out.contains("LEVEL SKIP"));
        assert!(out.contains("regret $5.00"));
    }

    #[test]
    fn trajectory_budget_empty_and_interventions() {
        assert!(joined(&trajectory_budget_lines(&[])).contains("no budgeted"));
    }

    #[test]
    fn trajectory_budget_empty_and_interventions_cases() {
        let rows = vec![
            TrajectoryBudget {
                task: "hot".into(),
                budget_tokens: 1000,
                used_tokens: 950,
                tokens_per_minute: 100,
                verified_milestones: 0,
            },
            TrajectoryBudget {
                task: "calm".into(),
                budget_tokens: 100_000,
                used_tokens: 100,
                tokens_per_minute: 10,
                verified_milestones: 2,
            },
        ];
        let out = joined(&trajectory_budget_lines(&rows));
        assert!(out.contains("ASK hot") && out.contains("CONTINUE calm"));
    }

    #[test]
    fn rollback_empty_blocked_and_executable() {
        assert!(joined(&delegation_rollback_lines(&[])).contains("no delegated"));
    }

    #[test]
    fn rollback_empty_blocked_and_executable_cases() {
        let blocked = vec![RollbackStep {
            seq: 1,
            action: "write file".into(),
            inverse: String::new(),
            idempotency_key: String::new(),
            verified: false,
        }];
        assert!(joined(&delegation_rollback_lines(&blocked)).contains("BLOCKED"));
        let ok = vec![
            RollbackStep {
                seq: 1,
                action: "create".into(),
                inverse: "delete".into(),
                idempotency_key: "k1".into(),
                verified: true,
            },
            RollbackStep {
                seq: 2,
                action: "edit".into(),
                inverse: "revert".into(),
                idempotency_key: "k2".into(),
                verified: true,
            },
        ];
        let out = joined(&delegation_rollback_lines(&ok));
        assert!(out.contains("EXECUTABLE") && out.find("undo seq 2") < out.find("undo seq 1"));
    }

    #[test]
    fn environment_empty_and_separation() {
        assert!(joined(&environment_scorecard_lines(&[])).contains("no environment"));
    }

    #[test]
    fn environment_empty_and_separation_cases() {
        let checks = vec![
            EnvCheck {
                component: "rustc".into(),
                category: "toolchain".into(),
                ok: false,
                detail: "not on PATH".into(),
            },
            EnvCheck {
                component: "crates".into(),
                category: "deps".into(),
                ok: true,
                detail: String::new(),
            },
        ];
        let out = joined(&environment_scorecard_lines(&checks));
        assert!(out.contains("ENV FAILURE rustc") && out.contains("UNPROBED"));
        assert!(out.contains("NOT proven competent"));
    }

    #[test]
    fn mutation_empty_pass_and_blocked() {
        assert!(joined(&mutation_gate_lines(&[], 80)).contains("no mutants"));
    }

    #[test]
    fn mutation_empty_pass_and_blocked_cases() {
        let pass = vec![
            Mutant {
                id: "m1".into(),
                file: "a.rs".into(),
                status: "killed".into(),
                in_changed_code: true,
            },
            Mutant {
                id: "m2".into(),
                file: "a.rs".into(),
                status: "equivalent".into(),
                in_changed_code: true,
            },
        ];
        assert!(joined(&mutation_gate_lines(&pass, 80)).contains("PASS"));
        let blocked = vec![Mutant {
            id: "m3".into(),
            file: "b.rs".into(),
            status: "survived".into(),
            in_changed_code: true,
        }];
        assert!(joined(&mutation_gate_lines(&blocked, 80)).contains("BLOCKED"));
    }

    #[test]
    fn foundry_validity_empty_and_score() {
        assert!(joined(&foundry_env_validity_lines(&[])).contains("no task outcomes"));
    }

    #[test]
    fn foundry_validity_empty_and_score_cases() {
        let rows = vec![
            FoundryOutcome {
                task: "t1".into(),
                passed: true,
                env_valid: true,
                env_issue: String::new(),
            },
            FoundryOutcome {
                task: "t2".into(),
                passed: false,
                env_valid: false,
                env_issue: "missing fixture".into(),
            },
            FoundryOutcome {
                task: "t3".into(),
                passed: false,
                env_valid: true,
                env_issue: String::new(),
            },
        ];
        let out = joined(&foundry_env_validity_lines(&rows));
        assert!(out.contains("agent score: 1/2") && out.contains("ENV-INVALID t2"));
    }

    #[test]
    fn baseline_receipt_empty_sound_and_partial() {
        assert!(joined(&baseline_rotation_receipt_lines(&[])).contains("no rotation"));
    }

    #[test]
    fn baseline_receipt_empty_sound_and_partial_cases() {
        let sound = BaselineRotationReceipt {
            path: "base.txt".into(),
            steps_done: vec![
                "temp-write".into(),
                "fsync".into(),
                "rename".into(),
                "backup".into(),
            ],
            checksum_before: "aaa".into(),
            checksum_after: "bbb".into(),
            expected_checksum: "bbb".into(),
            backup_present: true,
        };
        assert!(joined(&baseline_rotation_receipt_lines(&[sound])).contains("SOUND"));
        let partial = BaselineRotationReceipt {
            path: "base.txt".into(),
            steps_done: vec!["temp-write".into()],
            checksum_before: "aaa".into(),
            checksum_after: "aaa".into(),
            expected_checksum: "bbb".into(),
            backup_present: false,
        };
        let out = joined(&baseline_rotation_receipt_lines(&[partial]));
        assert!(out.contains("PARTIAL") && out.contains("MISSING STEP"));
    }

    #[test]
    fn sampling_reconciliation_empty_and_gaps() {
        assert!(joined(&sampling_reconciliation_lines(&[])).contains("no spend"));
    }

    #[test]
    fn sampling_reconciliation_empty_and_gaps_cases() {
        let ev = |id: &str, cents: u64, source: &str| SamplingEvent {
            id: id.into(),
            server: "srv".into(),
            cents,
            source: source.into(),
        };
        let ok = vec![ev("a", 25, "router"), ev("a", 25, "meter")];
        assert!(joined(&sampling_reconciliation_lines(&ok)).contains("RECONCILED"));
        let bad = vec![
            ev("b", 40, "router"),
            ev("c", 10, "meter"),
            ev("d", 5, "router"),
            ev("d", 7, "meter"),
        ];
        let out = joined(&sampling_reconciliation_lines(&bad));
        assert!(out.contains("UNMETERED") && out.contains("PHANTOM"));
        assert!(out.contains("AMOUNT MISMATCH") && out.contains("UNRECONCILED"));
    }

    #[test]
    fn elicitation_empty_secret_refused_plain_allowed() {
        assert!(joined(&elicitation_authority_lines(&[])).contains("no elicitation"));
    }

    #[test]
    fn elicitation_empty_secret_refused_plain_allowed_cases() {
        let fields = vec![
            ElicitationField {
                server: "srv".into(),
                field: "api_key".into(),
                kind: "secret".into(),
                approved: true,
            },
            ElicitationField {
                server: "srv".into(),
                field: "card".into(),
                kind: "payment".into(),
                approved: false,
            },
            ElicitationField {
                server: "srv".into(),
                field: "name".into(),
                kind: "plain".into(),
                approved: false,
            },
        ];
        let out = joined(&elicitation_authority_lines(&fields));
        assert!(out.contains("REFUSE srv.api_key"));
        assert!(out.contains("BLOCK srv.card") && out.contains("ALLOW srv.name"));
    }

    #[test]
    fn contract_amendment_empty_and_silent_widening() {
        assert!(joined(&contract_amendment_lines(&[])).contains("no post-approval"));
    }

    #[test]
    fn contract_amendment_empty_and_silent_widening_cases() {
        let rows = vec![
            ContractAmendment {
                contract: "c1".into(),
                field: "budget".into(),
                old_value: "$10".into(),
                new_value: "$50".into(),
                widens: true,
                reapproved: false,
            },
            ContractAmendment {
                contract: "c1".into(),
                field: "scope".into(),
                old_value: "src/".into(),
                new_value: "src/core/".into(),
                widens: false,
                reapproved: true,
            },
        ];
        let out = joined(&contract_amendment_lines(&rows));
        assert!(out.contains("SILENT WIDENING") && out.contains("1 clean"));
    }

    #[test]
    fn subdelegation_empty_conservation_and_cycle() {
        assert!(joined(&subdelegation_governor_lines(&[], 3, 4)).contains("no delegation"));
    }

    #[test]
    fn subdelegation_empty_conservation_and_cycle_cases() {
        let node = |agent: &str, parent: &str, cents: u64| SubdelegationNode {
            agent: agent.into(),
            parent: parent.into(),
            budget_cents: cents,
        };
        let over = vec![
            node("root", "", 100),
            node("a", "root", 80),
            node("b", "root", 80),
        ];
        assert!(
            joined(&subdelegation_governor_lines(&over, 3, 4)).contains("BUDGET NOT CONSERVED")
        );
        let cycle = vec![node("a", "b", 10), node("b", "a", 10)];
        assert!(joined(&subdelegation_governor_lines(&cycle, 3, 4)).contains("CYCLE"));
        let ok = vec![node("root", "", 100), node("a", "root", 50)];
        assert!(joined(&subdelegation_governor_lines(&ok, 3, 4)).contains("within limits"));
    }

    #[test]
    fn worktree_lease_empty_conflict_and_share() {
        assert!(joined(&worktree_lease_lines(&[], 0)).contains("no leases"));
    }

    #[test]
    fn worktree_lease_empty_conflict_and_share_cases() {
        let lease = |agent: &str, write: bool, exp: u64| WorktreeLease {
            agent: agent.into(),
            path: "src/a.rs".into(),
            region: String::new(),
            write,
            expires_min: exp,
        };
        let conflict = vec![lease("a", true, 60), lease("b", true, 60)];
        assert!(joined(&worktree_lease_lines(&conflict, 0)).contains("1 write conflict"));
        let share = vec![
            lease("a", false, 60),
            lease("b", false, 60),
            lease("c", true, 0),
        ];
        let out = joined(&worktree_lease_lines(&share, 0));
        assert!(out.contains("0 write conflict") && out.contains("EXPIRED c"));
    }

    #[test]
    fn memory_file_empty_quarantine_and_healthy() {
        assert!(joined(&memory_file_integrity_lines(&[])).contains("no store file"));
    }

    #[test]
    fn memory_file_empty_quarantine_and_healthy_cases() {
        let corrupt = MemoryFileState {
            path: "mem.txt".into(),
            exists: true,
            size_bytes: 10,
            checksum_ok: false,
            parse_ok: true,
            backup_present: false,
        };
        let out = joined(&memory_file_integrity_lines(&[corrupt]));
        assert!(out.contains("QUARANTINE") && out.contains("never overwrite"));
        let healthy = MemoryFileState {
            path: "mem.txt".into(),
            exists: true,
            size_bytes: 10,
            checksum_ok: true,
            parse_ok: true,
            backup_present: true,
        };
        assert!(joined(&memory_file_integrity_lines(&[healthy])).contains("HEALTHY"));
    }

    #[test]
    fn blast_radius_empty_and_blocker() {
        assert!(joined(&blast_radius_lines(&[])).contains("no pending changes"));
    }

    #[test]
    fn blast_radius_empty_and_blocker_cases() {
        let rows = vec![BlastRadiusChange {
            symbol: "parse".into(),
            file: "src/a.rs".into(),
            callers: 30,
            tests: 0,
            types_affected: 4,
            public_api: true,
            signature_changed: true,
        }];
        let out = joined(&blast_radius_lines(&rows));
        assert!(out.contains("PREDICTED BREAK") && out.contains("DO NOT APPLY"));
    }

    #[test]
    fn synthesis_empty_presentable_and_rejected() {
        assert!(joined(&synthesis_verifier_lines(&[])).contains("no candidate"));
    }

    #[test]
    fn synthesis_empty_presentable_and_rejected_cases() {
        let case = |cand: &str, name: &str, kind: &str, passed: bool| SynthesisCase {
            candidate: cand.into(),
            case: name.into(),
            kind: kind.into(),
            passed,
        };
        let rows = vec![
            case("good", "ex1", "example", true),
            case("good", "prop1", "property", true),
            case("bad", "ex1", "example", true),
            case("bad", "ex2", "example", false),
        ];
        let out = joined(&synthesis_verifier_lines(&rows));
        assert!(out.contains("PRESENTABLE good") && out.contains("REJECTED bad"));
        assert!(out.contains("failed ex2"));
    }

    #[test]
    fn self_healing_empty_green_and_oscillation() {
        assert!(joined(&self_healing_governor_lines(&[], 5)).contains("no healing"));
    }

    #[test]
    fn self_healing_empty_green_and_oscillation_cases() {
        let attempt = |i: u64, sig: &str, green: bool| SelfHealingAttempt {
            iteration: i,
            failure_signature: sig.into(),
            sandbox: true,
            green,
            diff_presented: false,
        };
        let green = vec![attempt(1, "E0308", false), attempt(2, "", true)];
        assert!(joined(&self_healing_governor_lines(&green, 5)).contains("GREEN"));
        let looped = vec![
            attempt(1, "E0308", false),
            attempt(2, "E0308", false),
            attempt(3, "E0308", false),
        ];
        let out = joined(&self_healing_governor_lines(&looped, 5));
        assert!(out.contains("OSCILLATION") && out.contains("STOP"));
    }

    #[test]
    fn dead_code_empty_and_classification() {
        assert!(joined(&dead_code_wiring_lines(&[], 0)).contains("no unused"));
    }

    #[test]
    fn dead_code_empty_and_classification_cases() {
        let item = |name: &str, warnings: u64| DeadCodeItem {
            item: name.into(),
            path: "src/a.rs".into(),
            warnings,
            referenced: false,
            public_api: false,
            planned_use: String::new(),
            keep_reason: String::new(),
        };
        let mut wire = item("wire_me", 1);
        wire.planned_use = "MCP panel".into();
        let mut keep = item("keep_me", 1);
        keep.keep_reason = "serde compat".into();
        let rows = vec![wire, keep, item("delete_me", 3)];
        let out = joined(&dead_code_wiring_lines(&rows, 2));
        assert!(out.contains("WIRE wire_me") && out.contains("DELETE delete_me"));
        assert!(out.contains("reclaims 3"));
    }

    #[test]
    fn settings_migration_empty_lossless_and_flagged() {
        assert!(joined(&settings_migration_lines(&[])).contains("no legacy"));
    }

    #[test]
    fn settings_migration_empty_lossless_and_flagged_cases() {
        let entry = |old: &str, new: &str, known: bool, value: bool| SettingsMigrationEntry {
            old_key: old.into(),
            new_key: new.into(),
            known,
            value_present: value,
        };
        let ok = vec![
            entry("old_name", "new_name", true, true),
            entry("mystery", "", false, true),
        ];
        let out = joined(&settings_migration_lines(&ok));
        assert!(out.contains("LOSSLESS") && out.contains("PRESERVE unknown"));
        let bad = vec![
            entry("gone", "", true, true),
            entry("a", "target", true, true),
            entry("b", "target", true, true),
        ];
        let out = joined(&settings_migration_lines(&bad));
        assert!(out.contains("FLAGGED") && out.contains("COLLISION"));
    }
}
