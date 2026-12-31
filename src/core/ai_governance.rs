//! UE round 25 (UE-481..UE-500): AI improvements only.
//! Deterministic governance spines for the agent-native editor:
//! UE-481 merge-time acceptance capture validation (RP-03),
//! UE-482 context citation tracking (RP-02),
//! UE-483 cost-per-accepted by strategy (RP-01),
//! UE-484 trajectory recovery ladder (RP-05),
//! UE-485 delegation escrow binding (RP-07),
//! UE-486 clean reproduction script plan (RP-09),
//! UE-487 approval bound to exact diff hash (RP-08),
//! UE-488 TaskFoundry temporal split builder (RP-04),
//! UE-489 MCP atomic baseline write + rotation plan,
//! UE-490 MCP sampling spend metering,
//! UE-491 MCP roots trust boundary (RP-06),
//! UE-492 A2A peer trust decay with recency,
//! UE-493 A2A evidence-before-accept gates,
//! UE-494 dual-control merge arbiter (RP-08),
//! UE-495 agent-memory persistence codec with checksum,
//! UE-496 architecture drift oracle,
//! UE-497 whole-program refactor transaction planner,
//! UE-498 living documentation drift,
//! UE-499 build-warning parser + ratchet (standing mandate),
//! UE-500 effective-settings explainer (standing mandate).
//! AI proposes; these machines validate, bound, price and record.
//! Nothing here auto-applies an edit, releases escrow, widens
//! authority, approves a diff, or overwrites a record silently.

use std::collections::{BTreeMap, BTreeSet};

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn pct(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 * 100.0 / whole as f64
    }
}

fn pct_u64(part: u64, whole: u64) -> f64 {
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

// UE-481 [flagship RP-03] Merge-time acceptance capture validation.
// Round 24 priced false-acceptance risk after the fact; this spine
// validates the record AT capture time, before it becomes history:
// completeness (patch/author/reviewer named), independence (reviewer
// is not the author, saw no author reasoning, independent evidence
// exists), green tests, and staleness (a record merged long ago, or
// dated in the future, cannot vouch for today's code). A record that
// fails capture is not a PatchProof, whatever the diff looked like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceRecord {
    pub patch: String,
    pub author: String,
    pub reviewer: String,
    pub isolated: bool,
    pub evidence_independent: usize,
    pub evidence_self: usize,
    pub tests_passed: bool,
    pub merged_at_day: u64,
}
pub fn acceptance_record_lines(records: &[AcceptanceRecord], now_day: u64) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "acceptance capture: no acceptance records captured yet".into(),
            "  capture patch, author, isolated reviewer, evidence independence and \
             merge day at merge time; incomplete captures will be refused here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "acceptance capture: {} record(s) validated at day {now_day}",
        records.len()
    )];
    let mut scored: Vec<(usize, u64, &AcceptanceRecord, Vec<&'static str>)> = Vec::new();
    for r in records {
        let mut issues: Vec<&'static str> = Vec::new();
        if blank(&r.patch) {
            issues.push("INCOMPLETE: patch id missing");
        }
        if blank(&r.author) {
            issues.push("INCOMPLETE: author missing");
        }
        if blank(&r.reviewer) {
            issues.push("INCOMPLETE: reviewer missing");
        } else if r.reviewer == r.author {
            issues.push("NOT INDEPENDENT: reviewer is the author (self-review)");
        }
        if !r.isolated {
            issues.push("NOT INDEPENDENT: reviewer saw author reasoning");
        }
        if r.evidence_independent == 0 {
            issues.push("NOT INDEPENDENT: no independent evidence captured");
        }
        if !r.tests_passed {
            issues.push("tests not green at merge");
        }
        let age = now_day.saturating_sub(r.merged_at_day);
        if r.merged_at_day > now_day {
            issues.push("FUTURE-DATED merge day (clock or capture error)");
        } else if age > 90 {
            issues.push("STALE: merged over 90 days ago; re-verify before citing");
        }
        scored.push((issues.len(), age, r, issues));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let clean = scored.iter().filter(|(n, _, _, _)| *n == 0).count();
    let stale = scored
        .iter()
        .filter(|(_, _, r, _)| r.merged_at_day <= now_day && now_day - r.merged_at_day > 90)
        .count();
    for (n, age, r, issues) in &scored {
        let verdict = if *n == 0 {
            "CAPTURE OK"
        } else {
            "CAPTURE DEFECT"
        };
        lines.push(format!(
            "  [{verdict}] {} author={} reviewer={} isolated={} evidence indep={} \
             self={} tests_passed={} merged day {} ({age}d ago)",
            if blank(&r.patch) {
                "<unnamed>"
            } else {
                &r.patch
            },
            if blank(&r.author) { "?" } else { &r.author },
            if blank(&r.reviewer) { "?" } else { &r.reviewer },
            r.isolated,
            r.evidence_independent,
            r.evidence_self,
            r.tests_passed,
            r.merged_at_day
        ));
        for issue in issues {
            lines.push(format!("    ! {issue}"));
        }
    }
    lines.push(format!(
        "capture summary: {clean}/{} clean ({:.0}%), {stale} stale, {} defective",
        records.len(),
        pct(clean, records.len()),
        records.len() - clean
    ));
    if clean == records.len() {
        lines.push(
            "verdict: every acceptance is complete, independent and fresh; \
             the ledger can be cited as PatchProof evidence"
                .into(),
        );
    } else {
        lines.push(
            "verdict: defective captures must not be cited as proof; re-review \
             them with an isolated reviewer or strike them from the ledger"
                .into(),
        );
    }
    lines
}

// UE-482 [flagship RP-02] Context citation tracking. A compiled
// RepoContext pack pays tokens for every claim; only cited claims
// earned their place in the prompt. Uncited claims are reclaimable
// budget for the next compilation, stale claims are worse than
// ballast (they can mislead), and a claim both cited and stale must
// be refreshed before it is trusted again. Reclaim is computed
// without double-counting a claim that is both uncited and stale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCitation {
    pub claim: String,
    pub source: String,
    pub tokens: usize,
    pub cited: bool,
    pub stale: bool,
}
pub fn context_citation_lines(cites: &[ContextCitation]) -> Vec<String> {
    if cites.is_empty() {
        return vec![
            "context citations: no compiled claims tracked yet".into(),
            "  record which RepoContext claims each turn cited; uncited and \
             stale token spend will be named here for reclaim"
                .into(),
        ];
    }
    let total: usize = cites.iter().map(|c| c.tokens).sum();
    let cited_tokens: usize = cites.iter().filter(|c| c.cited).map(|c| c.tokens).sum();
    let reclaim: usize = cites
        .iter()
        .filter(|c| !c.cited || c.stale)
        .map(|c| c.tokens)
        .sum();
    let sources: BTreeSet<&str> = cites.iter().map(|c| c.source.as_str()).collect();
    let mut lines = vec![format!(
        "context citations: {} claim(s) from {} source(s), {total} token(s), \
         {cited_tokens} cited ({:.0}%)",
        cites.len(),
        sources.len(),
        pct(cited_tokens, total)
    )];
    let mut ranked: Vec<&ContextCitation> = cites.iter().collect();
    ranked.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.claim.cmp(&b.claim)));
    for c in &ranked {
        let verdict = match (c.cited, c.stale) {
            (true, false) => "KEEP (cited, fresh)",
            (true, true) => "REFRESH before reuse (cited but stale)",
            (false, true) => "DROP (uncited and stale)",
            (false, false) => "DROP candidate (never cited)",
        };
        lines.push(format!(
            "  {} tok  {} [{}] cited={} stale={} — {verdict}",
            c.tokens, c.claim, c.source, c.cited, c.stale
        ));
    }
    lines.push(format!(
        "reclaimable next compile: {reclaim} token(s) ({:.0}% of pack) by dropping \
         uncited claims and refreshing or dropping stale ones",
        pct(reclaim, total)
    ));
    let stale_cited = cites.iter().filter(|c| c.cited && c.stale).count();
    if stale_cited > 0 {
        lines.push(format!(
            "warning: {stale_cited} cited claim(s) were stale when used; decisions \
             resting on them carry provenance risk until re-verified"
        ));
    }
    lines
}

// UE-483 [RP-01] Cost per accepted artifact, by strategy. The
// autonomy router's thesis is least autonomy necessary, priced by
// cost per human-accepted result at equal budgets — not cost per
// turn, which rewards cheap failure. A strategy with zero accepted
// artifacts has infinite cost per accepted however cheap its turns,
// and accepted-but-unverified artifacts are priced separately so a
// strategy cannot win by skipping verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutcome {
    pub strategy: String,
    pub accepted: bool,
    pub tokens: u64,
    pub cost_cents: u64,
    pub verified: bool,
}
pub fn turn_outcome_lines(outcomes: &[TurnOutcome]) -> Vec<String> {
    if outcomes.is_empty() {
        return vec![
            "cost per accepted: no turn outcomes recorded yet".into(),
            "  record strategy, acceptance, verification, tokens and cost per \
             turn; routing will be priced by cost per accepted artifact"
                .into(),
        ];
    }
    // strategy -> (turns, accepted, verified_accepted, tokens, cost_cents)
    let mut by: BTreeMap<&str, (usize, usize, usize, u64, u64)> = BTreeMap::new();
    for o in outcomes {
        let e = by.entry(o.strategy.as_str()).or_default();
        e.0 += 1;
        if o.accepted {
            e.1 += 1;
            if o.verified {
                e.2 += 1;
            }
        }
        e.3 += o.tokens;
        e.4 += o.cost_cents;
    }
    let total_cost: u64 = outcomes.iter().map(|o| o.cost_cents).sum();
    let total_accepted = outcomes.iter().filter(|o| o.accepted).count();
    let mut lines = vec![format!(
        "cost per accepted: {} turn(s), {total_accepted} accepted, total spend {}",
        outcomes.len(),
        money(total_cost)
    )];
    let mut rows: Vec<(&str, (usize, usize, usize, u64, u64))> = by.into_iter().collect();
    rows.sort_by(|a, b| {
        let ca = if a.1.1 == 0 {
            f64::INFINITY
        } else {
            a.1.4 as f64 / a.1.1 as f64
        };
        let cb = if b.1.1 == 0 {
            f64::INFINITY
        } else {
            b.1.4 as f64 / b.1.1 as f64
        };
        ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
    });
    for (strategy, (turns, accepted, verified, tokens, cost)) in &rows {
        let per_accepted = if *accepted == 0 {
            "infinite (nothing accepted)".to_string()
        } else {
            format!("{:.1}c per accepted", *cost as f64 / *accepted as f64)
        };
        lines.push(format!(
            "  {strategy}: {turns} turn(s), {accepted} accepted ({:.0}%), \
             {verified} verified-accepted, {tokens} token(s), {} spent — {per_accepted}",
            pct(*accepted, *turns),
            money(*cost)
        ));
        if *accepted > *verified {
            lines.push(format!(
                "    ! {} accepted artifact(s) were never verified; their cost \
                 advantage may be borrowed from future rework",
                accepted - verified
            ));
        }
        if *accepted == 0 && *cost > 0 {
            lines.push(format!(
                "    ! {} burned with zero accepted artifacts; deprioritize or \
                 escalate this strategy for this task class",
                money(*cost)
            ));
        }
    }
    if let Some((strategy, (_, accepted, _, _, _))) = rows.iter().find(|(_, v)| v.1 > 0) {
        lines.push(format!(
            "verdict: cheapest cost per accepted is '{strategy}' ({accepted} \
             accepted); route comparable tasks there first and escalate on evidence"
        ));
    } else {
        lines.push(
            "verdict: no strategy has produced an accepted artifact yet; \
             cost-per-accepted cannot rank them — fix verification or task fit first"
                .into(),
        );
    }
    lines
}

// UE-484 [RP-05] Trajectory recovery ladder. The online monitor
// watches for repeated observations, patch oscillation, stale
// context and tokens burned since the last verified milestone; this
// spine turns those signals into an ordered recovery ladder —
// continue, compress, re-localize, switch strategy, call a verifier,
// ask/stop — escalating by budget pressure, never by vibes. Each
// signal kind maps to the cheapest intervention that addresses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrajectorySignal {
    pub kind: String,
    pub count: usize,
    pub tokens_since_milestone: u64,
}
pub fn trajectory_recovery_lines(signals: &[TrajectorySignal], budget_tokens: u64) -> Vec<String> {
    if signals.is_empty() {
        return vec![
            "trajectory recovery: no distress signals recorded".into(),
            "  monitor repeated observations, oscillation, stale context and \
             tokens since verified milestone; the ladder will arm here"
                .into(),
        ];
    }
    let worst_tokens = signals
        .iter()
        .map(|s| s.tokens_since_milestone)
        .max()
        .unwrap_or(0);
    let total_count: usize = signals.iter().map(|s| s.count).sum();
    let pressure = pct_u64(worst_tokens, budget_tokens);
    let mut lines = vec![format!(
        "trajectory recovery: {} signal kind(s), {total_count} event(s), \
         {worst_tokens} token(s) since verified milestone (budget {budget_tokens}, \
         {pressure:.0}% consumed)",
        signals.len()
    )];
    if budget_tokens == 0 {
        lines.push(
            "  ! no token budget configured; pressure cannot be priced — set a \
             milestone budget so the ladder can escalate deterministically"
                .into(),
        );
    }
    let mut ranked: Vec<&TrajectorySignal> = signals.iter().collect();
    ranked.sort_by(|a, b| {
        b.tokens_since_milestone
            .cmp(&a.tokens_since_milestone)
            .then_with(|| b.count.cmp(&a.count))
    });
    for s in &ranked {
        let k = s.kind.to_lowercase();
        let action = if k.contains("oscillat") {
            "switch strategy (patch is flip-flopping; freeze one candidate and verify it)"
        } else if k.contains("repeat") || k.contains("loop") {
            "compress + re-localize (same observation repeated; context is not landing)"
        } else if k.contains("stale") {
            "recompile context (claims no longer match the tree)"
        } else if k.contains("verif") || k.contains("milestone") {
            "call verifier (no verified milestone; prove progress or stop)"
        } else if k.contains("scope") || k.contains("drift") {
            "ask human (scope is drifting beyond the contract)"
        } else {
            "compress context and continue one bounded step"
        };
        lines.push(format!(
            "  {} x{} at {} token(s) since milestone — {action}",
            s.kind, s.count, s.tokens_since_milestone
        ));
    }
    let rung = if budget_tokens > 0 && worst_tokens >= budget_tokens {
        "ask/stop: milestone budget exhausted; do not burn more tokens without a \
         verified milestone or a human decision"
    } else if pressure >= 75.0 || total_count >= 12 {
        "call verifier now, then switch strategy if verification fails"
    } else if pressure >= 50.0 || total_count >= 6 {
        "re-localize: recompile context around the failing symbol and retry once"
    } else if pressure >= 25.0 || total_count >= 3 {
        "compress: drop uncited context, summarize trajectory, continue"
    } else {
        "continue: signals are early; keep monitoring against the milestone clock"
    };
    lines.push(format!("ladder verdict: {rung}"));
    lines
}

// UE-485 [flagship RP-07] Delegation escrow binding. Each contract
// milestone escrows a budget that may be released ONLY against a
// verified result with named evidence. Release without verification,
// release without evidence, and over-release past the escrowed
// budget are contract violations, not bookkeeping noise; unreleased
// verified milestones are payable now, everything else stays held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowBinding {
    pub contract: String,
    pub milestone: String,
    pub budget_cents: u64,
    pub released_cents: u64,
    pub verified: bool,
    pub evidence: String,
}
pub fn escrow_binding_lines(bindings: &[EscrowBinding]) -> Vec<String> {
    if bindings.is_empty() {
        return vec![
            "escrow binding: no delegation escrow bound yet".into(),
            "  bind each contract milestone to a budget released only on \
             verified evidence; violations will be flagged here"
                .into(),
        ];
    }
    let budget: u64 = bindings.iter().map(|b| b.budget_cents).sum();
    let released: u64 = bindings.iter().map(|b| b.released_cents).sum();
    let mut lines = vec![format!(
        "escrow binding: {} milestone(s), {} escrowed, {} released ({:.0}%)",
        bindings.len(),
        money(budget),
        money(released),
        pct_u64(released, budget)
    )];
    let mut violations = 0usize;
    let mut payable: u64 = 0;
    let mut held: u64 = 0;
    for b in bindings {
        let mut flags: Vec<&'static str> = Vec::new();
        if b.released_cents > b.budget_cents {
            flags.push("OVER-RELEASED past escrowed budget");
        }
        if b.released_cents > 0 && !b.verified {
            flags.push("released without verification");
        }
        if b.released_cents > 0 && blank(&b.evidence) {
            flags.push("released without named evidence");
        }
        if blank(&b.contract) || blank(&b.milestone) {
            flags.push("unnamed contract/milestone (unbound escrow)");
        }
        violations += flags.len();
        let status = if !flags.is_empty() {
            "VIOLATION"
        } else if b.verified && !blank(&b.evidence) && b.released_cents < b.budget_cents {
            payable += b.budget_cents - b.released_cents;
            "PAYABLE (verified + evidence)"
        } else if b.released_cents == b.budget_cents && b.budget_cents > 0 {
            "SETTLED"
        } else {
            held += b.budget_cents.saturating_sub(b.released_cents);
            "HELD (awaiting verified evidence)"
        };
        lines.push(format!(
            "  [{status}] {}/{} budget {} released {} verified={} evidence={}",
            b.contract,
            b.milestone,
            money(b.budget_cents),
            money(b.released_cents),
            b.verified,
            if blank(&b.evidence) {
                "none"
            } else {
                &b.evidence
            }
        ));
        for f in flags {
            lines.push(format!("    ! {f}"));
        }
    }
    lines.push(format!(
        "escrow summary: {} payable now, {} held, {violations} violation(s)",
        money(payable),
        money(held)
    ));
    if violations > 0 {
        lines.push(
            "verdict: freeze further releases on violating contracts until the \
             release is justified by verified evidence or clawed back"
                .into(),
        );
    } else {
        lines.push(
            "verdict: every release is bound to verified evidence; escrow \
             discipline holds"
                .into(),
        );
    }
    lines
}

// UE-486 [RP-09] Clean reproduction script plan. Environment
// competence means separating "the product is broken" from "this
// machine is not the machine the bug was reported on". The plan is
// an ordered, hermetic-first script: each step names its command and
// expected outcome, non-hermetic steps are marked as environment
// suspects, and a step without an expectation cannot prove anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReproStep {
    pub command: String,
    pub expected: String,
    pub hermetic: bool,
}
pub fn clean_reproduction_lines(workspace: &str, steps: &[ReproStep]) -> Vec<String> {
    let ws = if blank(workspace) {
        "<workspace>"
    } else {
        workspace
    };
    if steps.is_empty() {
        return vec![
            format!("clean reproduction: no repro steps defined for {ws}"),
            "  define ordered command + expected-outcome steps; a hermetic \
             script separating environment failure from product failure \
             will be planned here"
                .into(),
        ];
    }
    let hermetic = steps.iter().filter(|s| s.hermetic).count();
    let mut lines = vec![
        format!(
            "clean reproduction plan for {ws}: {} step(s), {hermetic} hermetic ({:.0}%)",
            steps.len(),
            pct(hermetic, steps.len())
        ),
        format!("  0. start from a clean checkout of {ws} at the reported revision"),
        "  0. record toolchain versions before running anything (environment fingerprint)".into(),
    ];
    let mut env_suspects = 0usize;
    let mut unprovable = 0usize;
    for (i, s) in steps.iter().enumerate() {
        let cmd = s.command.to_lowercase();
        let env_hint = cmd.contains("install")
            || cmd.contains("curl")
            || cmd.contains("wget")
            || cmd.contains("env")
            || cmd.contains("export ")
            || cmd.contains("sudo");
        let class = if !s.hermetic || env_hint {
            env_suspects += 1;
            "ENVIRONMENT suspect (failure here indicts the machine first)"
        } else {
            "product step (failure here indicts the code)"
        };
        if blank(&s.command) || blank(&s.expected) {
            unprovable += 1;
        }
        lines.push(format!(
            "  {}. $ {}",
            i + 1,
            if blank(&s.command) {
                "<missing command>"
            } else {
                &s.command
            }
        ));
        lines.push(format!(
            "     expect: {}",
            if blank(&s.expected) {
                "<missing expectation — step proves nothing>"
            } else {
                &s.expected
            }
        ));
        lines.push(format!("     hermetic={} — {class}", s.hermetic));
    }
    lines.push(format!(
        "repro summary: {env_suspects} environment-suspect step(s), \
         {unprovable} step(s) missing command/expectation"
    ));
    if unprovable > 0 {
        lines.push(
            "verdict: NOT a reproduction yet — every step needs a command and an \
             expected outcome before its result means anything"
                .into(),
        );
    } else if env_suspects == steps.len() {
        lines.push(
            "verdict: every step is environment-suspect; pin the toolchain and \
             hermeticize before blaming the product"
                .into(),
        );
    } else {
        lines.push(
            "verdict: script is executable as written; run top-to-bottom on a \
             clean tree and stop at the first expectation mismatch"
                .into(),
        );
    }
    lines
}

// UE-487 [flagship RP-08] Approval bound to the exact diff hash.
// Dual-control approval is scoped to a diff, not to a file, a branch
// or a good intention: if the current hash differs from the approved
// hash by one byte, the approval is void and the change needs fresh
// eyes. Missing hashes or an unnamed approver are incomplete
// approvals, which are not approvals at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalScope {
    pub file: String,
    pub approved_hash: String,
    pub current_hash: String,
    pub approved_by: String,
}
pub fn approval_scope_lines(scopes: &[ApprovalScope]) -> Vec<String> {
    if scopes.is_empty() {
        return vec![
            "approval scope: no diff approvals recorded yet".into(),
            "  bind each approval to the exact diff hash it approved; any \
             drift after approval voids it and will be named here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "approval scope: {} approval(s) checked against current diff hashes",
        scopes.len()
    )];
    let mut ranked: Vec<&ApprovalScope> = scopes.iter().collect();
    let rank = |s: &ApprovalScope| -> u8 {
        if blank(&s.approved_hash) || blank(&s.current_hash) || blank(&s.approved_by) {
            1
        } else if s.approved_hash != s.current_hash {
            0
        } else {
            2
        }
    };
    ranked.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.file.cmp(&b.file)));
    let (mut valid, mut void, mut incomplete) = (0usize, 0usize, 0usize);
    for s in &ranked {
        let verdict = if blank(&s.approved_hash) {
            incomplete += 1;
            "INCOMPLETE (no approved hash recorded)"
        } else if blank(&s.current_hash) {
            incomplete += 1;
            "INCOMPLETE (current diff not hashed)"
        } else if blank(&s.approved_by) {
            incomplete += 1;
            "INCOMPLETE (approver unnamed)"
        } else if s.approved_hash != s.current_hash {
            void += 1;
            "VOID (diff drifted after approval — re-approval required)"
        } else {
            valid += 1;
            "VALID (exact diff approved)"
        };
        lines.push(format!(
            "  [{verdict}] {} approved={} current={} by={}",
            s.file,
            if blank(&s.approved_hash) {
                "none"
            } else {
                &s.approved_hash
            },
            if blank(&s.current_hash) {
                "none"
            } else {
                &s.current_hash
            },
            if blank(&s.approved_by) {
                "?"
            } else {
                &s.approved_by
            }
        ));
    }
    lines.push(format!(
        "approval summary: {valid} valid, {void} void by drift, {incomplete} incomplete"
    ));
    if void > 0 || incomplete > 0 {
        lines.push(
            "verdict: do not merge on void or incomplete approvals; re-present \
             the exact current diff for approval"
                .into(),
        );
    } else {
        lines.push("verdict: every approval still binds its exact diff; merge may proceed".into());
    }
    lines
}

// UE-488 [RP-04] TaskFoundry temporal split builder. Honest
// evaluation splits by time, not by shuffle: tasks created on or
// before the cutoff may be visible training material, tasks after
// it are the temporal holdout, and any leaked task is excluded from
// both sides forever. A holdout task that was somehow visible is
// contamination, not data; it is excluded and named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundryTask {
    pub id: String,
    pub created_day: u64,
    pub visible: bool,
    pub leaked: bool,
}
pub fn foundry_split_lines(tasks: &[FoundryTask], cutoff_day: u64) -> Vec<String> {
    if tasks.is_empty() {
        return vec![
            format!("foundry split: no tasks to split at cutoff day {cutoff_day}"),
            "  mint executable tasks with creation days; the temporal \
             visible/holdout split and leak exclusions will be built here"
                .into(),
        ];
    }
    let mut visible_ids: Vec<&str> = Vec::new();
    let mut holdout_ids: Vec<&str> = Vec::new();
    let mut leaked_ids: Vec<&str> = Vec::new();
    let mut contaminated_ids: Vec<&str> = Vec::new();
    for t in tasks {
        if t.leaked {
            leaked_ids.push(&t.id);
        } else if t.created_day <= cutoff_day {
            visible_ids.push(&t.id);
        } else if t.visible {
            contaminated_ids.push(&t.id);
        } else {
            holdout_ids.push(&t.id);
        }
    }
    let usable = visible_ids.len() + holdout_ids.len();
    let mut lines = vec![format!(
        "foundry split at cutoff day {cutoff_day}: {} task(s), {usable} usable",
        tasks.len()
    )];
    lines.push(format!(
        "  visible (created <= {cutoff_day}): {} task(s) ({:.0}% of usable) [{}]",
        visible_ids.len(),
        pct(visible_ids.len(), usable),
        visible_ids.join(", ")
    ));
    lines.push(format!(
        "  holdout (created > {cutoff_day}, never visible): {} task(s) \
         ({:.0}% of usable) [{}]",
        holdout_ids.len(),
        pct(holdout_ids.len(), usable),
        holdout_ids.join(", ")
    ));
    if !leaked_ids.is_empty() {
        lines.push(format!(
            "  EXCLUDED leaked: {} task(s) [{}] — leaked tasks never re-enter either side",
            leaked_ids.len(),
            leaked_ids.join(", ")
        ));
    }
    if !contaminated_ids.is_empty() {
        lines.push(format!(
            "  EXCLUDED contaminated: {} holdout-era task(s) were visible [{}]",
            contaminated_ids.len(),
            contaminated_ids.join(", ")
        ));
    }
    if holdout_ids.is_empty() {
        lines.push(
            "verdict: NO holdout — scores on visible tasks alone cannot detect \
             overfitting or contamination; mint post-cutoff tasks before evaluating"
                .into(),
        );
    } else if pct(holdout_ids.len(), usable) < 20.0 {
        lines.push(
            "verdict: holdout under 20% of usable tasks; treat score deltas as \
             noisy and grow the post-cutoff pool"
                .into(),
        );
    } else {
        lines.push(
            "verdict: temporal split is sound; report visible and holdout scores \
             separately at equal budgets"
                .into(),
        );
    }
    lines
}

// UE-489 [flagship MCP] Atomic baseline write + rotation plan. The
// MCP schema baseline is the record authority decisions are checked
// against, so writing it must be atomic (temp file, verify, rename)
// and a corrupt baseline must NEVER be silently overwritten — that
// would destroy the evidence that something changed. Rotation keeps
// a bounded number of backups so a bad write is always reversible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineRotation {
    pub path: String,
    pub exists: bool,
    pub size_bytes: u64,
    pub checksum_ok: bool,
    pub backups: usize,
}
pub fn baseline_rotation_lines(state: &BaselineRotation, keep: usize) -> Vec<String> {
    let path = if blank(&state.path) {
        "<unnamed baseline>"
    } else {
        &state.path
    };
    let mut lines = vec![format!(
        "baseline rotation: {path} exists={} size={}B checksum_ok={} backups={} keep={keep}",
        state.exists, state.size_bytes, state.checksum_ok, state.backups
    )];
    if blank(&state.path) {
        lines.push("  ! baseline path is unnamed; refuse to write anywhere".into());
        lines.push("verdict: BLOCKED until the baseline path is named".into());
        return lines;
    }
    if state.exists && !state.checksum_ok {
        lines.push(format!("  ! CORRUPT baseline at {path}: checksum mismatch"));
        lines.push(
            "  plan: REFUSED silent overwrite — quarantine the corrupt file \
             (rename with a .corrupt suffix, keep it as evidence), restore the \
             newest checksum-valid backup, and re-baseline only with explicit \
             approval after reviewing what changed"
                .into(),
        );
        if state.backups == 0 {
            lines.push(
                "  ! no backups exist to restore from; the corrupt baseline is \
                 the only record — preserve it before any re-baseline"
                    .into(),
            );
        }
        lines.push(
            "verdict: BLOCKED on corruption; authority checks against this \
             baseline are suspended until it is restored or re-approved"
                .into(),
        );
        return lines;
    }
    if !state.exists {
        lines.push(format!(
            "  plan: no baseline yet — write {path}.tmp, verify its checksum, \
             then rename atomically to {path} (first baseline, nothing to rotate)"
        ));
    } else {
        if state.size_bytes == 0 {
            lines.push(
                "  ! baseline exists but is 0 bytes; treat as suspect and verify \
                 before trusting authority checks against it"
                    .into(),
            );
        }
        lines.push(format!(
            "  plan: rotate {path} to backup .1 (shifting older backups), write \
             {path}.tmp, verify checksum, rename atomically over {path}"
        ));
    }
    if keep == 0 {
        lines.push(
            "  ! keep=0 retains no backups; a bad baseline write would be \
             irreversible — retain at least 1 backup"
                .into(),
        );
    } else if state.backups > keep {
        lines.push(format!(
            "  rotation: prune {} oldest backup(s) to retain {keep}",
            state.backups - keep
        ));
    } else {
        lines.push(format!(
            "  rotation: {} backup(s) within keep={keep}; nothing to prune",
            state.backups
        ));
    }
    lines.push(
        "verdict: atomic write plan is safe; a crash mid-write leaves either \
         the old baseline or a complete new one, never a torn file"
            .into(),
    );
    lines
}

// UE-490 [MCP] Sampling spend metering. When an MCP server requests
// LLM completions through term-ed, every token is Michael's money:
// spend is metered per server and model against a ceiling, and any
// sampling that ran without approval is a policy violation however
// cheap it was. A zero ceiling means no ceiling was configured,
// which is itself flagged rather than treated as unlimited consent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingMeterEvent {
    pub server: String,
    pub model: String,
    pub tokens: u64,
    pub cost_cents: u64,
    pub approved: bool,
}
pub fn sampling_meter_lines(events: &[SamplingMeterEvent], ceiling_cents: u64) -> Vec<String> {
    if events.is_empty() {
        return vec![
            "sampling meter: no MCP sampling spend recorded yet".into(),
            "  meter every server-requested completion by server, model and \
             approval; spend against the ceiling will be tracked here"
                .into(),
        ];
    }
    let total_cost: u64 = events.iter().map(|e| e.cost_cents).sum();
    let total_tokens: u64 = events.iter().map(|e| e.tokens).sum();
    let unapproved: Vec<&SamplingMeterEvent> = events.iter().filter(|e| !e.approved).collect();
    let unapproved_cost: u64 = unapproved.iter().map(|e| e.cost_cents).sum();
    let mut lines = vec![format!(
        "sampling meter: {} event(s), {total_tokens} token(s), {} spent",
        events.len(),
        money(total_cost)
    )];
    // (server, model) -> (events, tokens, cost, unapproved)
    let mut by: BTreeMap<(&str, &str), (usize, u64, u64, usize)> = BTreeMap::new();
    for e in events {
        let v = by.entry((e.server.as_str(), e.model.as_str())).or_default();
        v.0 += 1;
        v.1 += e.tokens;
        v.2 += e.cost_cents;
        if !e.approved {
            v.3 += 1;
        }
    }
    let mut rows: Vec<((&str, &str), (usize, u64, u64, usize))> = by.into_iter().collect();
    rows.sort_by(|a, b| b.1.2.cmp(&a.1.2));
    for ((server, model), (n, tokens, cost, bad)) in &rows {
        lines.push(format!(
            "  {server} via {model}: {n} event(s), {tokens} token(s), {}{}",
            money(*cost),
            if *bad > 0 {
                format!(" — {bad} UNAPPROVED")
            } else {
                String::new()
            }
        ));
    }
    if ceiling_cents == 0 {
        lines.push(
            "  ! no sampling ceiling configured; spend is unbounded until a \
             ceiling is set — absence of a limit is not consent"
                .into(),
        );
    } else if total_cost > ceiling_cents {
        lines.push(format!(
            "  ! OVER CEILING: {} spent against a {} ceiling ({} over)",
            money(total_cost),
            money(ceiling_cents),
            money(total_cost - ceiling_cents)
        ));
    } else {
        lines.push(format!(
            "  ceiling: {} of {} used ({:.0}%), {} remaining",
            money(total_cost),
            money(ceiling_cents),
            pct_u64(total_cost, ceiling_cents),
            money(ceiling_cents - total_cost)
        ));
    }
    if !unapproved.is_empty() {
        lines.push(format!(
            "verdict: {} unapproved sampling event(s) costing {} — suspend \
             sampling for the offending server(s) until approval policy is enforced",
            unapproved.len(),
            money(unapproved_cost)
        ));
    } else if ceiling_cents > 0 && total_cost > ceiling_cents {
        lines.push(
            "verdict: ceiling breached with approval; lower per-server budgets \
             or raise the ceiling explicitly — do not let it drift"
                .into(),
        );
    } else {
        lines.push("verdict: all sampling was approved and within bounds; metering holds".into());
    }
    lines
}

// UE-491 [MCP / RP-06] Roots trust boundary. Exposing a workspace
// root to an MCP server or agent is an authority decision: a
// writable root containing secrets, shared with a named party, is
// the widest possible blast radius. This spine prices each root by
// writability, secret content and sharing, and recommends narrowing
// before any tool call is allowed to cross the boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootTrust {
    pub root: String,
    pub writable: bool,
    pub contains_secrets: bool,
    pub shared_with: String,
}
pub fn roots_trust_lines(roots: &[RootTrust]) -> Vec<String> {
    if roots.is_empty() {
        return vec![
            "roots trust: no workspace roots exposed yet".into(),
            "  declare each root's writability, secret content and sharing \
             before exposing it; trust boundaries will be priced here"
                .into(),
        ];
    }
    let shared = |r: &RootTrust| -> bool {
        let s = r.shared_with.trim();
        !s.is_empty() && s != "-" && !s.eq_ignore_ascii_case("none")
    };
    let mut lines = vec![format!(
        "roots trust: {} root(s) exposed across the MCP/agent boundary",
        roots.len()
    )];
    let mut scored: Vec<(u32, &RootTrust, Vec<&'static str>)> = Vec::new();
    for r in roots {
        let mut risk = 0u32;
        let mut flags: Vec<&'static str> = Vec::new();
        if r.contains_secrets {
            risk += 40;
            flags.push("contains secrets (keys/tokens/credentials)");
        }
        if r.writable {
            risk += 25;
            flags.push("writable by the agent/server");
        }
        if shared(r) {
            risk += 25;
            flags.push("shared beyond Michael");
        }
        if r.contains_secrets && shared(r) {
            risk += 10;
            flags.push("CRITICAL: secrets reachable by a shared party");
        }
        if r.writable && r.contains_secrets {
            flags.push("writable secret store: exfiltration and tampering both possible");
        }
        scored.push((risk.min(100), r, flags));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let critical = scored.iter().filter(|(r, _, _)| *r >= 75).count();
    for (risk, r, flags) in &scored {
        let band = if *risk >= 75 {
            "CRITICAL"
        } else if *risk >= 40 {
            "elevated"
        } else if *risk > 0 {
            "guarded"
        } else {
            "safe"
        };
        lines.push(format!(
            "  [{band} risk {risk}/100] {} writable={} secrets={} shared_with={}",
            r.root,
            r.writable,
            r.contains_secrets,
            if shared(r) { &r.shared_with } else { "nobody" }
        ));
        for f in flags {
            lines.push(format!("    ! {f}"));
        }
    }
    if critical > 0 {
        lines.push(format!(
            "verdict: {critical} CRITICAL root(s) — narrow the root to exclude \
             secret paths, drop to read-only, or unshare before any delegation"
        ));
    } else {
        lines.push(
            "verdict: no critical root exposure; keep secret paths outside every \
             exposed root as the tree grows"
                .into(),
        );
    }
    lines
}

// UE-492 [flagship A2A] Peer trust decay with recency. An A2A peer's
// track record decays: successes from months ago say little about
// the agent answering today, which may be a different model behind
// the same card. Trust is the Laplace-smoothed success rate decayed
// with a 30-day half-life; quarantined peers score zero regardless
// of history, and unknown peers start on probation, not on trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTrust {
    pub peer: String,
    pub successes: usize,
    pub failures: usize,
    pub last_seen_days_ago: u64,
    pub quarantined: bool,
}
pub fn peer_trust_decay_lines(peers: &[PeerTrust]) -> Vec<String> {
    if peers.is_empty() {
        return vec![
            "peer trust: no A2A peers tracked yet".into(),
            "  record delegation successes, failures and last-seen recency \
             per peer; decayed trust will gate delegation here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "peer trust: {} peer(s) scored with 30-day recency half-life",
        peers.len()
    )];
    let mut scored: Vec<(f64, &PeerTrust)> = Vec::new();
    for p in peers {
        let trust = if p.quarantined {
            0.0
        } else {
            let rate = (p.successes as f64 + 1.0) / (p.successes + p.failures + 2) as f64;
            let decay = 0.5f64.powf(p.last_seen_days_ago as f64 / 30.0);
            // Decay pulls toward the 0.5 unknown prior, not toward zero:
            // a stale good peer becomes unknown, not guilty.
            0.5 + (rate - 0.5) * decay
        };
        scored.push((trust, p));
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (trust, p) in &scored {
        let band = if p.quarantined {
            "QUARANTINED (no delegation)"
        } else if p.successes + p.failures == 0 {
            "unknown (probation: canary tasks only)"
        } else if *trust >= 0.75 {
            "trusted (delegate within contract)"
        } else if *trust >= 0.5 {
            "probation (small scoped tasks, verify everything)"
        } else {
            "distrusted (do not delegate)"
        };
        lines.push(format!(
            "  trust {trust:.2}  {} ok={} fail={} last seen {}d ago — {band}",
            p.peer, p.successes, p.failures, p.last_seen_days_ago
        ));
        if !p.quarantined && p.last_seen_days_ago > 90 && p.successes + p.failures > 0 {
            lines.push(
                "    ! stale record: re-canary before trusting this peer with \
                 real work; the agent behind the card may have changed"
                    .into(),
            );
        }
    }
    let trusted = scored
        .iter()
        .filter(|(t, p)| !p.quarantined && *t >= 0.75)
        .count();
    lines.push(format!(
        "trust summary: {trusted}/{} peer(s) currently trusted for delegation",
        peers.len()
    ));
    lines
}

// UE-493 [A2A] Evidence-before-accept gates. A delegation contract
// is accepted requirement by requirement, and a requirement counts
// only when named, independent evidence passed. Self-attested
// passes (the delegate grading its own work), unnamed evidence and
// outright failures all block acceptance; a contract with no gates
// at all cannot be accepted on faith.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceGate {
    pub contract: String,
    pub requirement: String,
    pub evidence: String,
    pub independent: bool,
    pub passed: bool,
}
pub fn evidence_gate_lines(gates: &[EvidenceGate]) -> Vec<String> {
    if gates.is_empty() {
        return vec![
            "evidence gates: no contract requirements gated yet".into(),
            "  attach named independent evidence to every contract \
             requirement; acceptance will be decided gate by gate here"
                .into(),
        ];
    }
    let mut by_contract: BTreeMap<&str, Vec<&EvidenceGate>> = BTreeMap::new();
    for g in gates {
        by_contract.entry(g.contract.as_str()).or_default().push(g);
    }
    let mut lines = vec![format!(
        "evidence gates: {} requirement(s) across {} contract(s)",
        gates.len(),
        by_contract.len()
    )];
    let mut ready_contracts = 0usize;
    for (contract, reqs) in &by_contract {
        let mut blockers: Vec<String> = Vec::new();
        for g in reqs {
            let state = if !g.passed {
                blockers.push(format!("{}: evidence FAILED", g.requirement));
                "FAILED"
            } else if blank(&g.evidence) {
                blockers.push(format!("{}: no evidence named", g.requirement));
                "UNPROVEN (no evidence)"
            } else if !g.independent {
                blockers.push(format!(
                    "{}: self-attested only (not independent)",
                    g.requirement
                ));
                "SELF-ATTESTED"
            } else {
                "SATISFIED"
            };
            lines.push(format!(
                "  [{state}] {contract} :: {} evidence={} independent={}",
                g.requirement,
                if blank(&g.evidence) {
                    "none"
                } else {
                    &g.evidence
                },
                g.independent
            ));
        }
        if blockers.is_empty() {
            ready_contracts += 1;
            lines.push(format!(
                "  contract {contract}: ACCEPT-READY (every requirement proven \
                 by independent evidence)"
            ));
        } else {
            lines.push(format!(
                "  contract {contract}: BLOCKED — {}",
                blockers.join("; ")
            ));
        }
    }
    lines.push(format!(
        "gate summary: {ready_contracts}/{} contract(s) accept-ready",
        by_contract.len()
    ));
    if ready_contracts == by_contract.len() {
        lines.push(
            "verdict: evidence precedes acceptance everywhere; settle escrow \
             against these gates"
                .into(),
        );
    } else {
        lines.push(
            "verdict: blocked contracts stay unaccepted and unpaid until each \
             requirement carries independent passing evidence"
                .into(),
        );
    }
    lines
}

// UE-494 [flagship RP-08] Dual-control merge arbiter. When Michael
// and an agent edit the same file concurrently, the merge verdict
// depends on overlap, not on who edited more: disjoint regions
// auto-merge, small overlaps under test cover may be agent-proposed
// for review, and large or untested overlaps belong to the human.
// The agent never silently wins a contested region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    pub file: String,
    pub human_lines: usize,
    pub agent_lines: usize,
    pub overlap: usize,
    pub tests_cover: bool,
}
pub fn merge_arbiter_lines(conflicts: &[MergeConflict]) -> Vec<String> {
    if conflicts.is_empty() {
        return vec![
            "merge arbiter: no human/agent edit conflicts recorded".into(),
            "  concurrent edits to the same file will be arbitrated here: \
             disjoint auto-merges, contested regions go to the human"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "merge arbiter: {} contested file(s) under dual control",
        conflicts.len()
    )];
    let mut ranked: Vec<&MergeConflict> = conflicts.iter().collect();
    ranked.sort_by(|a, b| b.overlap.cmp(&a.overlap).then_with(|| a.file.cmp(&b.file)));
    let (mut auto, mut agent, mut human) = (0usize, 0usize, 0usize);
    for c in &ranked {
        let smaller_side = c.human_lines.min(c.agent_lines);
        let verdict = if c.overlap == 0 {
            auto += 1;
            "AUTO-MERGE (disjoint regions)"
        } else if c.human_lines == 0 || c.agent_lines == 0 {
            auto += 1;
            "AUTO-MERGE (only one side actually changed lines)"
        } else if c.tests_cover && c.overlap * 4 <= smaller_side.max(1) {
            agent += 1;
            "AGENT-PROPOSE (small overlap under test cover; human reviews the merge)"
        } else if !c.tests_cover {
            human += 1;
            "HUMAN DECIDES (overlap without test cover)"
        } else {
            human += 1;
            "HUMAN DECIDES (overlap too large to delegate)"
        };
        lines.push(format!(
            "  [{verdict}] {} human={} agent={} overlap={} tests_cover={}",
            c.file, c.human_lines, c.agent_lines, c.overlap, c.tests_cover
        ));
    }
    lines.push(format!(
        "arbiter summary: {auto} auto-merge, {agent} agent-propose, {human} human-decides"
    ));
    if human > 0 {
        lines.push(
            "verdict: pause the agent on human-decides files, present both sides \
             with intent, and rebase the agent plan on Michael's resolution"
                .into(),
        );
    } else {
        lines.push(
            "verdict: no contested region needs a human ruling; merges may \
             proceed through the normal diff review"
                .into(),
        );
    }
    lines
}

// UE-495 [agent memory] Persistence lines + checksum codec.
// Per-workspace agent memory (decisions, conventions, rejected
// approaches) must survive sessions without silently corrupting:
// records encode as escaped tab-separated lines under a header with
// an FNV-1a checksum trailer, and decode REFUSES corrupt text rather
// than overwriting good memory with a partial parse. The panel lines
// surface active contradictions — two live values for one key — and
// records gone stale relative to the newest memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecord {
    pub key: String,
    pub value: String,
    pub source: String,
    pub day: u64,
    pub superseded: bool,
}
pub fn memory_persistence_lines(records: &[MemoryRecord]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "agent memory: no persistent records stored yet".into(),
            "  decisions, conventions and rejected approaches recorded here \
             persist across sessions with checksum protection"
                .into(),
        ];
    }
    let active: Vec<&MemoryRecord> = records.iter().filter(|r| !r.superseded).collect();
    let newest = records.iter().map(|r| r.day).max().unwrap_or(0);
    let sources: BTreeSet<&str> = records.iter().map(|r| r.source.as_str()).collect();
    let mut lines = vec![format!(
        "agent memory: {} record(s), {} active, {} superseded, {} source(s), \
         newest day {newest}",
        records.len(),
        active.len(),
        records.len() - active.len(),
        sources.len()
    )];
    let mut active_by_key: BTreeMap<&str, Vec<&MemoryRecord>> = BTreeMap::new();
    for r in &active {
        active_by_key.entry(r.key.as_str()).or_default().push(r);
    }
    let mut contradictions = 0usize;
    for (key, recs) in &active_by_key {
        let values: BTreeSet<&str> = recs.iter().map(|r| r.value.as_str()).collect();
        if values.len() > 1 {
            contradictions += 1;
            lines.push(format!(
                "  ! CONTRADICTION on '{key}': {} active values [{}] — supersede \
                 all but one before agents act on it",
                values.len(),
                values.into_iter().collect::<Vec<_>>().join(" | ")
            ));
        }
    }
    let mut ranked: Vec<&MemoryRecord> = records.iter().collect();
    ranked.sort_by(|a, b| b.day.cmp(&a.day).then_with(|| a.key.cmp(&b.key)));
    for r in &ranked {
        let age = newest.saturating_sub(r.day);
        let state = if r.superseded {
            "superseded (history)"
        } else if age > 180 {
            "active but STALE (>180d behind newest memory; re-confirm)"
        } else {
            "active"
        };
        lines.push(format!(
            "  {} = {} [{} day {}] — {state}",
            r.key, r.value, r.source, r.day
        ));
    }
    if contradictions > 0 {
        lines.push(format!(
            "verdict: {contradictions} contradicted key(s) must be resolved; \
             agents reading this memory would otherwise pick a value at random"
        ));
    } else {
        lines.push(
            "verdict: memory is internally consistent; codec checksum guards \
             it against silent corruption on disk"
                .into(),
        );
    }
    lines
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_field(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => return Err(format!("invalid escape \\{other} in memory record")),
            None => return Err("trailing backslash in memory record".into()),
        }
    }
    Ok(out)
}

pub fn encode_memory_records(records: &[MemoryRecord]) -> String {
    let mut body = String::from("term-ed-memory-v1\n");
    for r in records {
        body.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\n",
            escape_field(&r.key),
            escape_field(&r.value),
            escape_field(&r.source),
            r.day,
            if r.superseded { 1 } else { 0 }
        ));
    }
    format!("{body}checksum\t{:016x}\n", fnv1a(&body))
}

pub fn decode_memory_records(text: &str) -> Result<Vec<MemoryRecord>, String> {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 2 {
        return Err("memory store too short: header and checksum required".into());
    }
    let (checksum_line, body_lines) = lines.split_last().unwrap();
    let claimed = checksum_line
        .strip_prefix("checksum\t")
        .ok_or_else(|| "memory store missing checksum trailer; refusing to load".to_string())?;
    let body = format!("{}\n", body_lines.join("\n"));
    let actual = format!("{:016x}", fnv1a(&body));
    if claimed != actual {
        return Err(format!(
            "memory checksum mismatch (stored {claimed}, computed {actual}); \
             corrupt store refused, existing memory left untouched"
        ));
    }
    if body_lines[0] != "term-ed-memory-v1" {
        return Err(format!(
            "unknown memory store header '{}'; refusing to load",
            body_lines[0]
        ));
    }
    let mut records = Vec::new();
    for (i, line) in body_lines[1..].iter().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 5 {
            return Err(format!(
                "memory record {} has {} field(s), expected 5",
                i + 1,
                fields.len()
            ));
        }
        let day: u64 = fields[3]
            .parse()
            .map_err(|_| format!("memory record {} has non-numeric day", i + 1))?;
        let superseded = match fields[4] {
            "0" => false,
            "1" => true,
            other => {
                return Err(format!(
                    "memory record {} has invalid superseded flag '{other}'",
                    i + 1
                ));
            }
        };
        records.push(MemoryRecord {
            key: unescape_field(fields[0])?,
            value: unescape_field(fields[1])?,
            source: unescape_field(fields[2])?,
            day,
            superseded,
        });
    }
    Ok(records)
}

// UE-496 [flagship architecture oracle] Architecture drift. The
// codebase implies an architecture — module boundaries that allowed
// edges encode — and drift is measured where reality crosses it:
// forbidden edges with real call volume, reciprocal pairs forming
// cycles, self-loops, and allowed edges nobody uses (stale
// permissions). Drift is priced by call volume, not edge count, so
// one hot violation outweighs ten cold ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchEdge {
    pub from: String,
    pub to: String,
    pub allowed: bool,
    pub calls: usize,
}
pub fn architecture_drift_lines(edges: &[ArchEdge]) -> Vec<String> {
    if edges.is_empty() {
        return vec![
            "architecture drift: no module edges mapped yet".into(),
            "  map module dependencies against the allowed-boundary model; \
             forbidden crossings and cycles will be priced here"
                .into(),
        ];
    }
    let total_calls: usize = edges.iter().map(|e| e.calls).sum();
    let violation_calls: usize = edges.iter().filter(|e| !e.allowed).map(|e| e.calls).sum();
    let mut lines = vec![format!(
        "architecture drift: {} edge(s), {total_calls} call(s), {violation_calls} \
         crossing forbidden boundaries ({:.0}%)",
        edges.len(),
        pct(violation_calls, total_calls)
    )];
    let mut violations: Vec<&ArchEdge> =
        edges.iter().filter(|e| !e.allowed && e.calls > 0).collect();
    violations.sort_by(|a, b| b.calls.cmp(&a.calls));
    for e in &violations {
        lines.push(format!(
            "  ! DRIFT {} -> {} : {} call(s) across a forbidden boundary",
            e.from, e.to, e.calls
        ));
    }
    let live: BTreeSet<(&str, &str)> = edges
        .iter()
        .filter(|e| e.calls > 0 && e.from != e.to)
        .map(|e| (e.from.as_str(), e.to.as_str()))
        .collect();
    let mut cycles: BTreeSet<(&str, &str)> = BTreeSet::new();
    for (a, b) in &live {
        let (a, b) = (*a, *b);
        if live.contains(&(b, a)) {
            cycles.insert(if a < b { (a, b) } else { (b, a) });
        }
    }
    for (a, b) in &cycles {
        lines.push(format!(
            "  ! CYCLE {a} <-> {b}: reciprocal dependencies; extract the shared \
             contract into a third module"
        ));
    }
    for e in edges.iter().filter(|e| e.from == e.to && e.calls > 0) {
        lines.push(format!(
            "  ! SELF-LOOP {} calls itself {} time(s) across its own boundary",
            e.from, e.calls
        ));
    }
    let stale_allowed: Vec<&ArchEdge> =
        edges.iter().filter(|e| e.allowed && e.calls == 0).collect();
    for e in &stale_allowed {
        lines.push(format!(
            "  stale allowance {} -> {} : allowed but unused; revoke or document why",
            e.from, e.to
        ));
    }
    let clean_allowed = edges.iter().filter(|e| e.allowed && e.calls > 0).count();
    lines.push(format!(
        "drift summary: {} violating edge(s), {} cycle(s), {} stale allowance(s), \
         {clean_allowed} healthy edge(s)",
        violations.len(),
        cycles.len(),
        stale_allowed.len()
    ));
    if violations.is_empty() && cycles.is_empty() {
        lines.push(
            "verdict: the code still obeys the architecture it implies; keep \
             the boundary model updated as modules are born"
                .into(),
        );
    } else {
        lines.push(
            "verdict: fix the hottest forbidden crossing first (route through \
             the allowed boundary or amend the model with intent), then cycles"
                .into(),
        );
    }
    lines
}

// UE-497 [whole-program refactor] Refactor transaction planner. A
// rename/restructure across the whole program is one verified
// transaction, ordered safest-first: steps whose symbols have test
// cover move before untested high-caller symbols, which are blockers
// until characterization tests exist. Every file in the transaction
// gets a rollback checkpoint before the first edit lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefactorStep {
    pub file: String,
    pub symbol: String,
    pub action: String,
    pub callers: usize,
    pub tests: usize,
}
pub fn refactor_transaction_lines(steps: &[RefactorStep]) -> Vec<String> {
    if steps.is_empty() {
        return vec![
            "refactor transaction: no steps planned yet".into(),
            "  plan whole-program rename/restructure steps with caller and \
             test counts; ordering, blockers and checkpoints land here"
                .into(),
        ];
    }
    let files: BTreeSet<&str> = steps.iter().map(|s| s.file.as_str()).collect();
    let total_callers: usize = steps.iter().map(|s| s.callers).sum();
    let mut lines = vec![format!(
        "refactor transaction: {} step(s) across {} file(s), {total_callers} \
         caller site(s) in blast radius",
        steps.len(),
        files.len()
    )];
    let risk = |s: &RefactorStep| -> f64 { s.callers as f64 / (s.tests + 1) as f64 };
    let mut ordered: Vec<&RefactorStep> = steps.iter().collect();
    ordered.sort_by(|a, b| {
        risk(a)
            .partial_cmp(&risk(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut blockers = 0usize;
    for (i, s) in ordered.iter().enumerate() {
        let band = if s.tests == 0 && s.callers >= 5 {
            blockers += 1;
            "BLOCKER (untested, many callers — characterization tests first)"
        } else if s.tests == 0 {
            "risky (no test cover)"
        } else if risk(s) >= 5.0 {
            "guarded (thin test cover per caller)"
        } else {
            "safe (test-covered)"
        };
        lines.push(format!(
            "  {}. {} {} in {} — callers={} tests={} [{band}]",
            i + 1,
            s.action,
            s.symbol,
            s.file,
            s.callers,
            s.tests
        ));
    }
    lines.push(format!(
        "  checkpoints: snapshot {} file(s) before step 1; verify build+tests \
         after each step; any red step rolls the whole transaction back",
        files.len()
    ));
    if blockers > 0 {
        lines.push(format!(
            "verdict: {blockers} blocker step(s) — write characterization tests \
             for those symbols before the transaction may start"
        ));
    } else {
        lines.push(
            "verdict: transaction may proceed safest-first under preview/approval; \
             no step auto-applies"
                .into(),
        );
    }
    lines
}

// UE-498 [living documentation] Documentation drift. Docs that
// describe symbols the code no longer has are worse than no docs:
// they teach the agent (and Michael) a program that does not exist.
// Each claim is checked for symbol presence and verification age;
// broken claims outrank merely stale ones, grouped by document so a
// rotten page is regenerated whole rather than patched claim by claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocClaim {
    pub doc: String,
    pub claim: String,
    pub code_symbol: String,
    pub present_in_code: bool,
    pub last_verified_day: u64,
}
pub fn docs_drift_lines(claims: &[DocClaim], now_day: u64) -> Vec<String> {
    if claims.is_empty() {
        return vec![
            "docs drift: no documentation claims tracked yet".into(),
            "  bind doc claims to the code symbols they describe; broken and \
             stale claims will fail here before they mislead"
                .into(),
        ];
    }
    let docs: BTreeSet<&str> = claims.iter().map(|c| c.doc.as_str()).collect();
    let broken = claims.iter().filter(|c| !c.present_in_code).count();
    let mut lines = vec![format!(
        "docs drift: {} claim(s) across {} document(s) at day {now_day}, \
         {broken} broken",
        claims.len(),
        docs.len()
    )];
    let mut ranked: Vec<&DocClaim> = claims.iter().collect();
    ranked.sort_by(|a, b| {
        a.present_in_code.cmp(&b.present_in_code).then_with(|| {
            now_day
                .saturating_sub(b.last_verified_day)
                .cmp(&now_day.saturating_sub(a.last_verified_day))
        })
    });
    let mut stale = 0usize;
    for c in &ranked {
        let age = now_day.saturating_sub(c.last_verified_day);
        let verdict = if !c.present_in_code {
            "BROKEN (symbol absent from code — regenerate or delete the claim)"
        } else if c.last_verified_day > now_day {
            "FUTURE-DATED verification (clock or record error)"
        } else if age > 90 {
            stale += 1;
            "STALE (unverified for over 90 days)"
        } else {
            "current"
        };
        lines.push(format!(
            "  [{verdict}] {} :: \"{}\" -> {} verified day {} ({age}d ago)",
            c.doc, c.claim, c.code_symbol, c.last_verified_day
        ));
    }
    lines.push(format!(
        "drift summary: {broken} broken, {stale} stale, {} current of {} claim(s)",
        claims.len() - broken - stale,
        claims.len()
    ));
    if broken > 0 {
        lines.push(
            "verdict: broken claims fail the docs gate; regenerate those \
             documents from behavior before agents cite them as context"
                .into(),
        );
    } else if stale > 0 {
        lines.push(
            "verdict: no broken claims, but stale ones need re-verification \
             against the current tree"
                .into(),
        );
    } else {
        lines.push("verdict: documentation still describes the program that exists".into());
    }
    lines
}

// UE-499 [standing mandate] Build-warning parser + ratchet. Warnings
// are debt with a compiler's signature: parse rustc-style output
// ("warning: msg" followed by "  --> file:line:col", the inline
// "warning: msg --> file:line:col" form, and "warning[code]: msg"),
// then ratchet — the count may only move down toward the budget,
// never silently up. Summary lines ("warning: 3 warnings emitted")
// are not warnings and are not counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildWarning {
    pub file: String,
    pub line: usize,
    pub code: String,
    pub message: String,
}

fn parse_location(loc: &str) -> Option<(String, usize)> {
    let loc = loc.trim();
    let parts: Vec<&str> = loc.rsplitn(3, ':').collect();
    // parts[0] is column or line, parts[1] is line or file tail.
    if parts.len() >= 3 {
        if let (Ok(_col), Ok(line)) = (parts[0].parse::<usize>(), parts[1].parse::<usize>()) {
            let file = loc[..loc.len() - parts[0].len() - parts[1].len() - 2].to_string();
            if !file.is_empty() {
                return Some((file, line));
            }
        }
    }
    if parts.len() >= 2 {
        if let Ok(line) = parts[0].parse::<usize>() {
            let file = loc[..loc.len() - parts[0].len() - 1].to_string();
            if !file.is_empty() {
                return Some((file, line));
            }
        }
    }
    None
}

pub fn parse_build_warnings(text: &str) -> Vec<BuildWarning> {
    let mut warnings: Vec<BuildWarning> = Vec::new();
    let mut pending: Option<(String, String)> = None;
    let flush = |pending: &mut Option<(String, String)>, warnings: &mut Vec<BuildWarning>| {
        if let Some((code, message)) = pending.take() {
            warnings.push(BuildWarning {
                file: String::new(),
                line: 0,
                code,
                message,
            });
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(loc) = line.strip_prefix("-->") {
            if let Some((code, message)) = pending.take() {
                let (file, lno) = parse_location(loc).unwrap_or_default();
                warnings.push(BuildWarning {
                    file,
                    line: lno,
                    code,
                    message,
                });
            }
            continue;
        }
        let parsed: Option<(String, &str)> = if let Some(rest) = line.strip_prefix("warning[") {
            rest.split_once("]:")
                .map(|(code, msg)| (code.to_string(), msg))
        } else if let Some(rest) = line.strip_prefix("warning:") {
            Some((String::new(), rest))
        } else {
            None
        };
        if let Some((code, msg)) = parsed {
            let msg = msg.trim();
            // rustc summary trailer, e.g. "3 warnings emitted".
            let is_summary = msg
                .split_whitespace()
                .next()
                .map(|w| w.chars().all(|c| c.is_ascii_digit()) && !w.is_empty())
                .unwrap_or(false)
                && (msg.contains("warning") || msg.contains("emitted"));
            if is_summary {
                continue;
            }
            flush(&mut pending, &mut warnings);
            if let Some((message, loc)) = msg.split_once("-->") {
                let (file, lno) = parse_location(loc).unwrap_or_default();
                warnings.push(BuildWarning {
                    file,
                    line: lno,
                    code,
                    message: message.trim().to_string(),
                });
            } else {
                pending = Some((code, msg.to_string()));
            }
        }
    }
    flush(&mut pending, &mut warnings);
    warnings
}

pub fn warning_ratchet_lines(warnings: &[BuildWarning], budget: usize) -> Vec<String> {
    if warnings.is_empty() {
        return vec![
            format!("warning ratchet: 0 warning(s) against budget {budget} — clean"),
            "  the ratchet holds at zero; any new warning is a regression, \
             not background noise"
                .into(),
        ];
    }
    let mut by_file: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_code: BTreeMap<&str, usize> = BTreeMap::new();
    for w in warnings {
        *by_file
            .entry(if w.file.is_empty() {
                "<unlocated>"
            } else {
                &w.file
            })
            .or_default() += 1;
        *by_code
            .entry(if w.code.is_empty() {
                "(uncoded)"
            } else {
                &w.code
            })
            .or_default() += 1;
    }
    let mut lines = vec![format!(
        "warning ratchet: {} warning(s) against budget {budget}",
        warnings.len()
    )];
    let mut files: Vec<(&str, usize)> = by_file.into_iter().collect();
    files.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (file, n) in &files {
        lines.push(format!("  {file}: {n} warning(s)"));
    }
    let codes: Vec<String> = by_code
        .iter()
        .map(|(code, n)| format!("{code} x{n}"))
        .collect();
    lines.push(format!("  by code: {}", codes.join(", ")));
    if let Some(first) = warnings.first() {
        lines.push(format!(
            "  first: {}:{} {}{}",
            if first.file.is_empty() {
                "<unlocated>"
            } else {
                &first.file
            },
            first.line,
            if first.code.is_empty() {
                String::new()
            } else {
                format!("[{}] ", first.code)
            },
            first.message
        ));
    }
    if warnings.len() > budget {
        lines.push(format!(
            "verdict: OVER BUDGET by {} — the ratchet only moves down; fix or \
             wire-or-delete the newest warnings before adding code",
            warnings.len() - budget
        ));
    } else if warnings.len() == budget {
        lines.push(
            "verdict: AT BUDGET — the next warning breaks the ratchet; fix one \
             before introducing any"
                .into(),
        );
    } else {
        lines.push(format!(
            "verdict: within budget with {} slot(s) to spare; tighten the \
             budget to the current count so it cannot creep back",
            budget - warnings.len()
        ));
    }
    lines
}

// UE-500 [standing mandate] Effective-settings explainer. Settings
// streamline only when every knob's effective value, provenance and
// behavioral reality are visible: preset value vs effective value,
// where the override came from, and whether the setting changes any
// behavior at all. No-op settings are flagged for deletion however
// official their names sound; old configs keep parsing because the
// explainer reports, never rewrites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveSetting {
    pub name: String,
    pub preset_value: String,
    pub effective_value: String,
    pub source: String,
    pub changes_behavior: bool,
}
pub fn settings_effective_lines(settings: &[EffectiveSetting]) -> Vec<String> {
    if settings.is_empty() {
        return vec![
            "effective settings: no settings registered yet".into(),
            "  register preset value, effective value, provenance and \
             behavioral effect per setting; no-ops will be flagged here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "effective settings: {} setting(s) explained",
        settings.len()
    )];
    let rank = |s: &EffectiveSetting| -> u8 {
        if !s.changes_behavior {
            0
        } else if s.effective_value != s.preset_value {
            1
        } else {
            2
        }
    };
    let mut ranked: Vec<&EffectiveSetting> = settings.iter().collect();
    ranked.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name)));
    let (mut noops, mut overrides, mut unknown_source) = (0usize, 0usize, 0usize);
    for s in &ranked {
        let verdict = if !s.changes_behavior {
            noops += 1;
            "NO-OP (changes no behavior — delete it or wire it)"
        } else if s.effective_value != s.preset_value {
            overrides += 1;
            "OVERRIDE in force"
        } else {
            "preset in force"
        };
        if blank(&s.source) {
            unknown_source += 1;
        }
        lines.push(format!(
            "  [{verdict}] {} preset={} effective={} source={}",
            if blank(&s.name) { "<unnamed>" } else { &s.name },
            s.preset_value,
            s.effective_value,
            if blank(&s.source) {
                "unknown provenance"
            } else {
                &s.source
            }
        ));
    }
    lines.push(format!(
        "settings summary: {noops} no-op(s), {overrides} override(s), \
         {unknown_source} unknown provenance, {} behavior-changing",
        settings.iter().filter(|s| s.changes_behavior).count()
    ));
    if noops > 0 {
        lines.push(format!(
            "verdict: delete or wire the {noops} NO-OP setting(s); a knob that \
             does nothing is a lie the config tells every session"
        ));
    } else {
        lines.push(
            "verdict: every setting changes real behavior and its effective \
             value is explainable; settings surface is honest"
                .into(),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acceptance_capture_validates_independence_and_staleness() {
        let rec = |patch: &str, reviewer: &str, day: u64| AcceptanceRecord {
            patch: patch.into(),
            author: "agent-a".into(),
            reviewer: reviewer.into(),
            isolated: true,
            evidence_independent: 2,
            evidence_self: 1,
            tests_passed: true,
            merged_at_day: day,
        };
        let lines = acceptance_record_lines(&[rec("p1", "agent-a", 100), rec("p2", "rev", 1)], 100);
        assert!(lines.iter().any(|l| l.contains("reviewer is the author")));
        assert!(lines.iter().any(|l| l.contains("STALE")));
        assert!(
            acceptance_record_lines(&[rec("p3", "rev", 99)], 100)
                .iter()
                .any(|l| l.contains("CAPTURE OK"))
        );
        assert!(acceptance_record_lines(&[], 1)[0].contains("no acceptance records"));
    }

    #[test]
    fn context_citations_reclaim_uncited_and_stale() {
        let cite = |claim: &str, tokens: usize, cited: bool, stale: bool| ContextCitation {
            claim: claim.into(),
            source: "a.rs@1".into(),
            tokens,
            cited,
            stale,
        };
        let lines = context_citation_lines(&[
            cite("kept", 100, true, false),
            cite("ballast", 900, false, false),
            cite("old", 50, true, true),
        ]);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("reclaimable next compile: 950"))
        );
        assert!(lines.iter().any(|l| l.contains("REFRESH before reuse")));
        assert!(context_citation_lines(&[])[0].contains("no compiled claims"));
    }

    #[test]
    fn turn_outcomes_price_cost_per_accepted() {
        let out = |strategy: &str, accepted: bool, cost: u64| TurnOutcome {
            strategy: strategy.into(),
            accepted,
            tokens: 1000,
            cost_cents: cost,
            verified: accepted,
        };
        let lines = turn_outcome_lines(&[
            out("agentless", true, 10),
            out("agentless", true, 10),
            out("multi", false, 500),
        ]);
        assert!(lines.iter().any(|l| l.contains("10.0c per accepted")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("infinite (nothing accepted)"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("cheapest cost per accepted is 'agentless'"))
        );
        assert!(turn_outcome_lines(&[])[0].contains("no turn outcomes"));
    }

    #[test]
    fn trajectory_ladder_escalates_to_ask_stop() {
        let sig = |kind: &str, count: usize, tokens: u64| TrajectorySignal {
            kind: kind.into(),
            count,
            tokens_since_milestone: tokens,
        };
        let lines = trajectory_recovery_lines(&[sig("patch oscillation", 4, 10_000)], 10_000);
        assert!(lines.iter().any(|l| l.contains("switch strategy")));
        assert!(lines.iter().any(|l| l.contains("ask/stop")));
        assert!(
            trajectory_recovery_lines(&[sig("repeated observation", 1, 10)], 10_000)
                .iter()
                .any(|l| l.contains("ladder verdict: continue"))
        );
        assert!(trajectory_recovery_lines(&[], 1)[0].contains("no distress signals"));
    }

    #[test]
    fn escrow_releases_only_verified_with_evidence() {
        let bind = |milestone: &str, released: u64, verified: bool, ev: &str| EscrowBinding {
            contract: "c1".into(),
            milestone: milestone.into(),
            budget_cents: 1000,
            released_cents: released,
            verified,
            evidence: ev.into(),
        };
        let lines = escrow_binding_lines(&[
            bind("plan", 0, true, "tests green"),
            bind("code", 1500, false, ""),
        ]);
        assert!(lines.iter().any(|l| l.contains("PAYABLE")));
        assert!(lines.iter().any(|l| l.contains("OVER-RELEASED")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("released without verification"))
        );
        assert!(escrow_binding_lines(&[])[0].contains("no delegation escrow"));
    }

    #[test]
    fn clean_reproduction_separates_environment_from_product() {
        let step = |command: &str, expected: &str, hermetic: bool| ReproStep {
            command: command.into(),
            expected: expected.into(),
            hermetic,
        };
        let lines = clean_reproduction_lines(
            "/ws",
            &[
                step("cargo test", "all green", true),
                step("curl example.com", "200", false),
            ],
        );
        assert!(lines.iter().any(|l| l.contains("ENVIRONMENT suspect")));
        assert!(lines.iter().any(|l| l.contains("product step")));
        assert!(
            clean_reproduction_lines("/ws", &[step("run it", "", true)])
                .iter()
                .any(|l| l.contains("NOT a reproduction yet"))
        );
        assert!(clean_reproduction_lines("/ws", &[])[0].contains("no repro steps"));
    }

    #[test]
    fn approval_scope_voids_on_drift() {
        let scope = |file: &str, approved: &str, current: &str| ApprovalScope {
            file: file.into(),
            approved_hash: approved.into(),
            current_hash: current.into(),
            approved_by: "michael".into(),
        };
        let lines =
            approval_scope_lines(&[scope("a.rs", "aaa", "bbb"), scope("b.rs", "ccc", "ccc")]);
        assert!(lines.iter().any(|l| l.contains("VOID (diff drifted")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("VALID (exact diff approved)"))
        );
        assert!(approval_scope_lines(&[])[0].contains("no diff approvals"));
    }

    #[test]
    fn foundry_split_excludes_leaked_and_contaminated() {
        let task = |id: &str, day: u64, visible: bool, leaked: bool| FoundryTask {
            id: id.into(),
            created_day: day,
            visible,
            leaked,
        };
        let lines = foundry_split_lines(
            &[
                task("old", 5, true, false),
                task("new", 50, false, false),
                task("leak", 60, false, true),
                task("seen", 70, true, false),
            ],
            10,
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("holdout") && l.contains("new"))
        );
        assert!(lines.iter().any(|l| l.contains("EXCLUDED leaked")));
        assert!(lines.iter().any(|l| l.contains("EXCLUDED contaminated")));
        assert!(foundry_split_lines(&[], 1)[0].contains("no tasks to split"));
    }

    #[test]
    fn baseline_rotation_refuses_corrupt_overwrite() {
        let corrupt = BaselineRotation {
            path: "/ws/baseline.json".into(),
            exists: true,
            size_bytes: 512,
            checksum_ok: false,
            backups: 2,
        };
        let lines = baseline_rotation_lines(&corrupt, 3);
        assert!(lines.iter().any(|l| l.contains("REFUSED silent overwrite")));
        let healthy = BaselineRotation {
            checksum_ok: true,
            backups: 5,
            ..corrupt
        };
        assert!(
            baseline_rotation_lines(&healthy, 3)
                .iter()
                .any(|l| l.contains("prune 2 oldest"))
        );
    }

    #[test]
    fn sampling_meter_flags_unapproved_and_ceiling() {
        let ev = |server: &str, cost: u64, approved: bool| SamplingMeterEvent {
            server: server.into(),
            model: "local".into(),
            tokens: 100,
            cost_cents: cost,
            approved,
        };
        let lines = sampling_meter_lines(&[ev("fs", 80, true), ev("pay", 50, false)], 100);
        assert!(lines.iter().any(|l| l.contains("UNAPPROVED")));
        assert!(lines.iter().any(|l| l.contains("OVER CEILING")));
        assert!(sampling_meter_lines(&[], 100)[0].contains("no MCP sampling spend"));
    }

    #[test]
    fn roots_trust_prices_secret_sharing_critical() {
        let root = |path: &str, writable: bool, secrets: bool, shared: &str| RootTrust {
            root: path.into(),
            writable,
            contains_secrets: secrets,
            shared_with: shared.into(),
        };
        let lines = roots_trust_lines(&[
            root("/home", true, true, "peer-agent"),
            root("/ws/docs", false, false, ""),
        ]);
        assert!(lines.iter().any(|l| l.contains("CRITICAL")));
        assert!(lines.iter().any(|l| l.contains("[safe risk 0/100]")));
        assert!(roots_trust_lines(&[])[0].contains("no workspace roots"));
    }

    #[test]
    fn peer_trust_decays_and_quarantine_zeroes() {
        let peer = |name: &str, ok: usize, fail: usize, ago: u64, q: bool| PeerTrust {
            peer: name.into(),
            successes: ok,
            failures: fail,
            last_seen_days_ago: ago,
            quarantined: q,
        };
        let lines = peer_trust_decay_lines(&[
            peer("fresh-good", 20, 0, 0, false),
            peer("stale-good", 20, 0, 180, false),
            peer("bad", 20, 0, 0, true),
        ]);
        assert!(lines[1].contains("fresh-good") && lines[1].contains("trusted"));
        assert!(lines.iter().any(|l| l.contains("QUARANTINED")));
        assert!(lines.iter().any(|l| l.contains("stale record")));
        assert!(peer_trust_decay_lines(&[])[0].contains("no A2A peers"));
    }

    #[test]
    fn evidence_gates_block_self_attested_acceptance() {
        let gate = |req: &str, independent: bool, passed: bool| EvidenceGate {
            contract: "c1".into(),
            requirement: req.into(),
            evidence: "test run 42".into(),
            independent,
            passed,
        };
        let lines = evidence_gate_lines(&[gate("tests", true, true), gate("review", false, true)]);
        assert!(lines.iter().any(|l| l.contains("SELF-ATTESTED")));
        assert!(lines.iter().any(|l| l.contains("BLOCKED")));
        assert!(
            evidence_gate_lines(&[gate("tests", true, true)])
                .iter()
                .any(|l| l.contains("ACCEPT-READY"))
        );
        assert!(evidence_gate_lines(&[])[0].contains("no contract requirements"));
    }

    #[test]
    fn merge_arbiter_verdicts_by_overlap_and_cover() {
        let conflict = |file: &str, overlap: usize, cover: bool| MergeConflict {
            file: file.into(),
            human_lines: 100,
            agent_lines: 100,
            overlap,
            tests_cover: cover,
        };
        let lines = merge_arbiter_lines(&[
            conflict("disjoint.rs", 0, false),
            conflict("small.rs", 10, true),
            conflict("hot.rs", 60, false),
        ]);
        assert!(lines.iter().any(|l| l.contains("AUTO-MERGE")));
        assert!(lines.iter().any(|l| l.contains("AGENT-PROPOSE")));
        assert!(lines.iter().any(|l| l.contains("HUMAN DECIDES")));
        assert!(merge_arbiter_lines(&[])[0].contains("no human/agent edit conflicts"));
    }

    #[test]
    fn memory_codec_roundtrips_escapes_and_refuses_corrupt() {
        let records = vec![
            MemoryRecord {
                key: "style\tguide".into(),
                value: "line one\nline two \\ end".into(),
                source: "michael".into(),
                day: 10,
                superseded: false,
            },
            MemoryRecord {
                key: "style\tguide".into(),
                value: "older".into(),
                source: "agent".into(),
                day: 5,
                superseded: true,
            },
        ];
        let encoded = encode_memory_records(&records);
        assert_eq!(decode_memory_records(&encoded).unwrap(), records);
        assert!(decode_memory_records(&encoded.replace("older", "newer")).is_err());
        assert!(decode_memory_records("term-ed-memory-v1\n").is_err());
        assert_eq!(
            decode_memory_records(&encode_memory_records(&[]))
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn memory_lines_surface_contradictions() {
        let rec = |value: &str, superseded: bool| MemoryRecord {
            key: "storage".into(),
            value: value.into(),
            source: "michael".into(),
            day: 10,
            superseded,
        };
        let lines = memory_persistence_lines(&[rec("sqlite", false), rec("files", false)]);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("CONTRADICTION on 'storage'"))
        );
        assert!(
            memory_persistence_lines(&[rec("sqlite", false), rec("files", true)])
                .iter()
                .any(|l| l.contains("internally consistent"))
        );
        assert!(memory_persistence_lines(&[])[0].contains("no persistent records"));
    }

    #[test]
    fn architecture_drift_prices_forbidden_crossings() {
        let edge = |from: &str, to: &str, allowed: bool, calls: usize| ArchEdge {
            from: from.into(),
            to: to.into(),
            allowed,
            calls,
        };
        let lines = architecture_drift_lines(&[
            edge("ui", "db", false, 40),
            edge("ui", "core", true, 100),
            edge("core", "ui", true, 5),
            edge("core", "net", true, 0),
        ]);
        assert!(lines.iter().any(|l| l.contains("DRIFT ui -> db")));
        assert!(lines.iter().any(|l| l.contains("CYCLE core <-> ui")));
        assert!(lines.iter().any(|l| l.contains("stale allowance")));
        assert!(architecture_drift_lines(&[])[0].contains("no module edges"));
    }

    #[test]
    fn refactor_transaction_orders_safest_first_and_blocks() {
        let step = |symbol: &str, callers: usize, tests: usize| RefactorStep {
            file: "a.rs".into(),
            symbol: symbol.into(),
            action: "rename".into(),
            callers,
            tests,
        };
        let lines = refactor_transaction_lines(&[step("hot", 50, 0), step("calm", 2, 10)]);
        assert!(lines[1].contains("calm"));
        assert!(lines.iter().any(|l| l.contains("BLOCKER")));
        assert!(lines.iter().any(|l| l.contains("characterization tests")));
        assert!(refactor_transaction_lines(&[])[0].contains("no steps planned"));
    }

    #[test]
    fn docs_drift_flags_broken_and_stale_claims() {
        let claim = |symbol: &str, present: bool, day: u64| DocClaim {
            doc: "README".into(),
            claim: "does the thing".into(),
            code_symbol: symbol.into(),
            present_in_code: present,
            last_verified_day: day,
        };
        let lines = docs_drift_lines(
            &[claim("gone_fn", false, 99), claim("old_fn", true, 1)],
            100,
        );
        assert!(lines.iter().any(|l| l.contains("BROKEN")));
        assert!(lines.iter().any(|l| l.contains("STALE")));
        assert!(
            docs_drift_lines(&[claim("live_fn", true, 99)], 100)
                .iter()
                .any(|l| l.contains("still describes the program"))
        );
        assert!(docs_drift_lines(&[], 1)[0].contains("no documentation claims"));
    }

    #[test]
    fn warning_parser_handles_rustc_forms_and_ratchet() {
        let text = "warning: unused variable `y`\n  --> src/main.rs:10:5\n\
                    warning[dead_code]: function `x` is never used --> src/lib.rs:3:1\n\
                    warning: 2 warnings emitted\n";
        let warnings = parse_build_warnings(text);
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].file, "src/main.rs");
        assert_eq!(warnings[0].line, 10);
        assert_eq!(warnings[1].code, "dead_code");
        assert_eq!(warnings[1].file, "src/lib.rs");
        assert!(
            warning_ratchet_lines(&warnings, 1)
                .iter()
                .any(|l| l.contains("OVER BUDGET by 1"))
        );
        assert!(warning_ratchet_lines(&[], 0)[0].contains("clean"));
    }

    #[test]
    fn settings_effective_flags_no_ops_and_overrides() {
        let setting = |name: &str, preset: &str, effective: &str, real: bool| EffectiveSetting {
            name: name.into(),
            preset_value: preset.into(),
            effective_value: effective.into(),
            source: "preset:balanced".into(),
            changes_behavior: real,
        };
        let lines = settings_effective_lines(&[
            setting("ludicrous", "on", "on", false),
            setting("wrap", "off", "on", true),
            setting("theme", "dark", "dark", true),
        ]);
        assert!(lines.iter().any(|l| l.contains("NO-OP")));
        assert!(lines.iter().any(|l| l.contains("OVERRIDE in force")));
        assert!(lines.iter().any(|l| l.contains("preset in force")));
        assert!(settings_effective_lines(&[])[0].contains("no settings registered"));
    }
}
