//! UE round 24 (UE-461..UE-480): AI improvements only.
//! Deterministic assurance spines closing the loops round 23 opened:
//! false-acceptance auditing of accepted patches (RP-03), context
//! value-per-token accounting (RP-02), regret outcome recording that
//! closes the autonomy loop (RP-01), the verified-milestone clock
//! (RP-05), delegation escrow and settlement (RP-07), toolchain
//! fingerprinting (RP-09), plan revision capture with stale-plan
//! rebase (RP-08), TaskFoundry temporal holdout guarding (RP-04),
//! MCP schema baseline storage / authority-ceiling simulation /
//! sampling cost ledger, A2A canary verdicts / reviewer calibration /
//! landing rollback, the agent-memory decision store, intent
//! archaeology deletion-risk, dependency migration planning, the
//! security adversary planner, and the standing-mandate warning-feed
//! ingest + settings preset diff.
//! AI proposes; these machines verify, bound and record. Nothing here
//! auto-applies an edit, widens authority, or overwrites a record.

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

// UE-461 [flagship RP-03] False-acceptance audit: an accepted patch is
// only as trustworthy as its weakest independence link. Self-review
// (author == reviewer), a reviewer who saw the author's reasoning, and
// evidence that is entirely self-generated each raise the priced
// false-acceptance risk; independent execution evidence lowers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedPatch {
    pub id: String,
    pub author: String,
    pub reviewer: String,
    pub reviewer_isolated: bool,
    pub evidence_independent: usize,
    pub evidence_self: usize,
    pub tests_passed: bool,
}
pub fn false_acceptance_audit_lines(patches: &[AcceptedPatch]) -> Vec<String> {
    if patches.is_empty() {
        return vec![
            "false-acceptance audit: no accepted patches recorded yet".into(),
            "  record author, reviewer, isolation and evidence independence at accept time; \
             self-review-only acceptances will be flagged here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "false-acceptance audit: {} accepted patch(es)",
        patches.len()
    )];
    let mut scored: Vec<(f64, &AcceptedPatch, Vec<&'static str>)> = Vec::new();
    for p in patches {
        let mut risk = 0.0f64;
        let mut flags: Vec<&'static str> = Vec::new();
        if p.reviewer.is_empty() || p.reviewer == p.author {
            risk += 45.0;
            flags.push("SELF-REVIEW-ONLY (no independent reviewer)");
        }
        if !p.reviewer_isolated {
            risk += 20.0;
            flags.push("reviewer saw author reasoning (context not isolated)");
        }
        if p.evidence_independent == 0 {
            risk += 25.0;
            flags.push("no independent evidence (self-generated tests are not an oracle)");
        }
        if !p.tests_passed {
            risk += 30.0;
            flags.push("accepted with failing/absent test evidence");
        }
        let total_evidence = p.evidence_independent + p.evidence_self;
        if total_evidence > 0 {
            risk -= pct(p.evidence_independent, total_evidence) * 0.2;
        }
        scored.push((risk.clamp(0.0, 100.0), p, flags));
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let high = scored.iter().filter(|(r, _, _)| *r >= 50.0).count();
    for (risk, p, flags) in &scored {
        let band = if *risk >= 50.0 {
            "HIGH"
        } else if *risk >= 25.0 {
            "medium"
        } else {
            "low"
        };
        lines.push(format!(
            "  {} risk {:.0}/100 [{band}] author={} reviewer={} evidence indep={} self={}",
            p.id,
            risk,
            p.author,
            if p.reviewer.is_empty() {
                "none"
            } else {
                &p.reviewer
            },
            p.evidence_independent,
            p.evidence_self
        ));
        for f in flags {
            lines.push(format!("    ! {f}"));
        }
    }
    let mean = scored.iter().map(|(r, _, _)| r).sum::<f64>() / scored.len() as f64;
    lines.push(format!(
        "mean false-acceptance risk {mean:.1}/100; {high} patch(es) at HIGH risk"
    ));
    if high > 0 {
        lines.push(
            "verdict: re-review HIGH-risk acceptances with an isolated reviewer and \
             independent execution evidence before building on them"
                .into(),
        );
    } else {
        lines.push("verdict: acceptance discipline holds; no re-review queue".into());
    }
    lines
}

// UE-462 [flagship RP-02] Context value audit: RepoContext claims cost
// tokens whether or not the agent used them. Value-per-token separates
// load-bearing context from ballast; uncited claims are drop
// candidates for the next compilation, cited ones earn their budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextUse {
    pub claim: String,
    pub source: String,
    pub tokens: usize,
    pub used: bool,
    pub citations: usize,
}
pub fn context_value_audit_lines(claims: &[ContextUse]) -> Vec<String> {
    if claims.is_empty() {
        return vec![
            "context value audit: no compiled context claims recorded yet".into(),
            "  compile a RepoContext pack and record which claims the turn cited; \
             wasted tokens will be named here"
                .into(),
        ];
    }
    let total_tokens: usize = claims.iter().map(|c| c.tokens).sum();
    let used_tokens: usize = claims.iter().filter(|c| c.used).map(|c| c.tokens).sum();
    let mut lines = vec![format!(
        "context value audit: {} claim(s), {total_tokens} token(s), {used_tokens} used ({:.0}%)",
        claims.len(),
        pct(used_tokens, total_tokens)
    )];
    let mut ranked: Vec<&ContextUse> = claims.iter().collect();
    ranked.sort_by(|a, b| {
        let va = a.citations as f64 / a.tokens.max(1) as f64;
        let vb = b.citations as f64 / b.tokens.max(1) as f64;
        vb.partial_cmp(&va).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut drop_tokens = 0usize;
    for c in &ranked {
        let value = c.citations as f64 * 1000.0 / c.tokens.max(1) as f64;
        let verdict = if !c.used && c.citations == 0 {
            drop_tokens += c.tokens;
            "DROP candidate (never used)"
        } else if value >= 10.0 {
            "load-bearing"
        } else if c.used {
            "used, low citation density"
        } else {
            "cited without use flag (check instrumentation)"
        };
        lines.push(format!(
            "  {:.1} cites/1k tok  {} tok  {} [{}] — {verdict}",
            value, c.tokens, c.claim, c.source
        ));
    }
    lines.push(format!(
        "dropping unused claims reclaims {drop_tokens} token(s) ({:.0}% of pack) for \
         higher-value context or a cheaper turn",
        pct(drop_tokens, total_tokens)
    ));
    lines
}

// UE-463 [RP-01] Regret outcome recorder: closes the autonomy loop by
// recording what each strategy actually produced — accepted or
// rejected, at what cost — so the router's next choice is priced by
// outcomes, not priors. Escalation is recommended only when the
// cheaper strategy's acceptance rate proves it insufficient.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnOutcome {
    pub strategy: String, // deterministic | agentless | single-agent | multi-trajectory
    pub accepted: bool,
    pub cost_cents: f64,
    pub tokens: usize,
}
pub fn regret_outcome_lines(outcomes: &[TurnOutcome]) -> Vec<String> {
    if outcomes.is_empty() {
        return vec![
            "regret outcome recorder: no turn outcomes recorded yet".into(),
            "  record strategy, accepted/rejected and cost at turn end; the regret \
             ledger prices the next routing decision from these outcomes"
                .into(),
        ];
    }
    let mut by_strategy: BTreeMap<&str, (usize, usize, f64, usize)> = BTreeMap::new();
    for o in outcomes {
        let e = by_strategy.entry(o.strategy.as_str()).or_default();
        e.0 += 1;
        if o.accepted {
            e.1 += 1;
        }
        e.2 += o.cost_cents;
        e.3 += o.tokens;
    }
    let mut lines = vec![format!(
        "regret outcomes: {} turn(s) across {} strateg(ies)",
        outcomes.len(),
        by_strategy.len()
    )];
    // Cheapest sufficient strategy: lowest cost per accepted artifact
    // among strategies accepting at least half their turns.
    let mut best: Option<(&str, f64)> = None;
    for (strategy, (turns, accepted, cents, tokens)) in &by_strategy {
        let rate = pct(*accepted, *turns);
        let per_accepted = if *accepted > 0 {
            cents / *accepted as f64
        } else {
            f64::INFINITY
        };
        lines.push(format!(
            "  {strategy}: {accepted}/{turns} accepted ({rate:.0}%), {cents:.1}c total, \
             {tokens} tok, {} per accepted artifact",
            if per_accepted.is_finite() {
                format!("{per_accepted:.1}c")
            } else {
                "no accepted artifact yet".into()
            }
        ));
        if rate >= 50.0 && best.map_or(true, |(_, b)| per_accepted < b) {
            best = Some((strategy, per_accepted));
        }
    }
    match best {
        Some((strategy, per)) => lines.push(format!(
            "recommendation: route to '{strategy}' first ({per:.1}c/accepted); escalate \
             only on rejection — was an agent necessary stays answerable"
        )),
        None => lines.push(
            "recommendation: no strategy accepts >=50% yet; escalate autonomy one rung \
             and keep recording — do not jump straight to multi-trajectory"
                .into(),
        ),
    }
    lines
}

// UE-464 [RP-05] Verified-milestone clock: trajectory health is time
// and tokens since the last *verified* milestone, not since the last
// message. The intervention ladder escalates compress -> re-localize
// -> switch strategy -> ask human -> stop as the clock burns budget.
pub fn milestone_clock_lines(
    elapsed_secs: u64,
    tokens_since_milestone: usize,
    token_budget: usize,
    milestones: &[String],
) -> Vec<String> {
    let burn = pct(tokens_since_milestone, token_budget.max(1));
    let mut lines = vec![format!(
        "milestone clock: {elapsed_secs}s and {tokens_since_milestone} token(s) since last \
         verified milestone ({burn:.0}% of {token_budget} budget)"
    )];
    if milestones.is_empty() {
        lines.push("  no verified milestone recorded this trajectory yet".into());
    } else {
        for m in milestones.iter().rev().take(5) {
            lines.push(format!("  verified: {m}"));
        }
    }
    let (rung, action) = if burn < 25.0 {
        (
            "continue",
            "healthy; keep going, verify at the next natural gate",
        )
    } else if burn < 50.0 {
        (
            "compress",
            "compress context to verified facts; drop stale hypotheses",
        )
    } else if burn < 75.0 {
        (
            "re-localize",
            "re-localize from the workspace index; the current frame is suspect",
        )
    } else if burn < 100.0 {
        (
            "switch",
            "switch strategy/model; this trajectory is not converging",
        )
    } else {
        (
            "ask/stop",
            "budget exhausted without verification; ask the human or stop — \
             unverified work must not compound",
        )
    };
    lines.push(format!("intervention rung: {rung} — {action}"));
    lines
}

// UE-465 [flagship RP-07] Delegation escrow and settlement: delegated
// budget is escrowed up front and released only against verified
// milestones; failure refunds the unreleased remainder. The settlement
// ledger makes every cent's disposition auditable after the fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowMilestone {
    pub name: String,
    pub amount_cents: u64,
    pub verified: bool,
    pub failed: bool,
}
pub fn delegation_escrow_lines(budget_cents: u64, milestones: &[EscrowMilestone]) -> Vec<String> {
    if milestones.is_empty() {
        return vec![
            format!("delegation escrow: {budget_cents}c budget, no milestones defined"),
            "  split the budget into verified milestones before delegating; unmilestoned \
             budget cannot be escrowed or settled"
                .into(),
        ];
    }
    let allocated: u64 = milestones.iter().map(|m| m.amount_cents).sum();
    let released: u64 = milestones
        .iter()
        .filter(|m| m.verified && !m.failed)
        .map(|m| m.amount_cents)
        .sum();
    let failed: u64 = milestones
        .iter()
        .filter(|m| m.failed)
        .map(|m| m.amount_cents)
        .sum();
    let held = allocated.saturating_sub(released + failed);
    let mut lines = vec![format!(
        "delegation escrow: budget {budget_cents}c, allocated {allocated}c, \
         released {released}c, refunded-on-failure {failed}c, still held {held}c"
    )];
    if allocated > budget_cents {
        lines.push(format!(
            "  ! OVER-ALLOCATED by {}c — escrow refuses settlement until milestones \
             fit the budget",
            allocated - budget_cents
        ));
    }
    for m in milestones {
        let state = if m.failed {
            "FAILED -> refund to delegator"
        } else if m.verified {
            "verified -> released"
        } else {
            "held in escrow"
        };
        lines.push(format!("  {}c  {} — {state}", m.amount_cents, m.name));
    }
    let unallocated = budget_cents.saturating_sub(allocated);
    if unallocated > 0 {
        lines.push(format!(
            "settlement: {unallocated}c never allocated returns to the delegator; \
             no silent budget absorption"
        ));
    }
    lines
}

// UE-466 [RP-09] Toolchain fingerprint: a stable hash over manifest,
// lockfile and pinned-version facts, with a hermeticity score —
// lockfile present, versions pinned, no floating ranges. Drift versus
// the pinned fingerprint separates environment failure from product
// failure before anyone blames the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainEntry {
    pub component: String,
    pub version: String,
    pub pinned: Option<String>,
    pub lockfile: bool,
}
pub fn toolchain_fingerprint_lines(
    entries: &[ToolchainEntry],
    pinned_fingerprint: Option<u64>,
) -> Vec<String> {
    if entries.is_empty() {
        return vec![
            "toolchain fingerprint: no toolchain facts gathered yet".into(),
            "  read manifests and lockfiles (Cargo.toml/Cargo.lock, package.json, \
             pyproject.toml) and pin versions; the fingerprint lands here"
                .into(),
        ];
    }
    let mut sorted: Vec<&ToolchainEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.component.cmp(&b.component));
    let canonical: Vec<String> = sorted
        .iter()
        .map(|e| format!("{}={}", e.component, e.version))
        .collect();
    let fingerprint = fnv1a(&canonical.join(";"));
    let mut lines = vec![format!(
        "toolchain fingerprint: {fingerprint:016x} over {} component(s)",
        entries.len()
    )];
    let mut score = 0.0f64;
    for e in &sorted {
        let mut points = 0.0;
        if e.lockfile {
            points += 50.0;
        }
        match &e.pinned {
            Some(p) if p == &e.version => points += 50.0,
            Some(_) => {}
            None => points += 10.0,
        }
        score += points;
        let drift = match &e.pinned {
            Some(p) if p != &e.version => format!(" DRIFT pinned={p}"),
            Some(_) => " pinned".into(),
            None => " unpinned".into(),
        };
        lines.push(format!(
            "  {} {} lockfile={}{drift}",
            e.component,
            e.version,
            if e.lockfile { "yes" } else { "no" }
        ));
    }
    let hermeticity = score / entries.len() as f64;
    lines.push(format!(
        "hermeticity {hermeticity:.0}/100{}",
        if hermeticity >= 80.0 {
            " — reproducible environment"
        } else if hermeticity >= 50.0 {
            " — partial; pin versions and commit lockfiles"
        } else {
            " — floating environment; failures here are environment failures first"
        }
    ));
    match pinned_fingerprint {
        Some(p) if p == fingerprint => {
            lines.push("drift vs pinned fingerprint: none".into());
        }
        Some(p) => lines.push(format!(
            "drift vs pinned fingerprint {p:016x}: CHANGED — re-verify the recipe \
             before scoring agent outcomes"
        )),
        None => {
            lines.push("no pinned fingerprint stored; pin this one to arm drift detection".into())
        }
    }
    lines
}

// UE-467 [flagship RP-08] Plan revision capture: the plan-time
// revision vector is captured when delegation starts, so apply-time
// can prove whether the world moved under the plan. Stale files get a
// rebase plan (re-read, re-verify, re-approve) instead of a blind
// apply over someone else's edits.
pub fn plan_revision_capture_lines(
    plan: &BTreeMap<String, u64>,
    current: &BTreeMap<String, u64>,
) -> Vec<String> {
    if plan.is_empty() {
        return vec![
            "plan revision capture: no plan-time revision vector captured".into(),
            "  capture file revisions when the plan is approved; apply-time compares \
             against this vector and refuses stale applies"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "plan revision capture: {} file(s) in plan vector",
        plan.len()
    )];
    let mut stale: Vec<String> = Vec::new();
    for (file, rev) in plan {
        match current.get(file) {
            Some(now) if now == rev => lines.push(format!("  {file} rev {rev} current")),
            Some(now) => {
                stale.push(file.clone());
                lines.push(format!(
                    "  {file} STALE plan rev {rev} -> current rev {now}"
                ));
            }
            None => {
                stale.push(file.clone());
                lines.push(format!("  {file} MISSING at apply time (plan rev {rev})"));
            }
        }
    }
    let new_files: Vec<&String> = current.keys().filter(|f| !plan.contains_key(*f)).collect();
    if !new_files.is_empty() {
        lines.push(format!(
            "  {} file(s) changed outside the plan: {}",
            new_files.len(),
            new_files
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if stale.is_empty() {
        lines.push(
            "verdict: plan is fresh; apply may proceed through the normal approval gate".into(),
        );
    } else {
        lines.push(format!(
            "verdict: STALE plan ({} file(s)) — pause, rebase: re-read stale files, \
             regenerate the diff against current revisions, re-verify, re-approve; \
             approval was scoped to the old diff and does not transfer",
            stale.len()
        ));
    }
    lines
}

// UE-468 [RP-04] TaskFoundry holdout guard: temporal split integrity.
// Holdout tasks must postdate the training cutoff, hidden identifiers
// must not leak into visible text, and no task may sit in both
// splits. A contaminated holdout measures memorization, not ability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldoutTask {
    pub id: String,
    pub created_day: i64,
    pub split: &'static str, // train | holdout
    pub visible_text: String,
    pub hidden_ids: Vec<String>,
}
pub fn foundry_holdout_guard_lines(tasks: &[HoldoutTask], cutoff_day: i64) -> Vec<String> {
    if tasks.is_empty() {
        return vec![
            "TaskFoundry holdout guard: no foundry tasks recorded yet".into(),
            "  tasks carry creation day and split; temporal contamination and \
             hidden-id leakage are checked here before any score is trusted"
                .into(),
        ];
    }
    let train: Vec<&HoldoutTask> = tasks.iter().filter(|t| t.split == "train").collect();
    let holdout: Vec<&HoldoutTask> = tasks.iter().filter(|t| t.split == "holdout").collect();
    let mut lines = vec![format!(
        "holdout guard: {} train, {} holdout, cutoff day {cutoff_day}",
        train.len(),
        holdout.len()
    )];
    let mut violations = 0usize;
    let train_ids: BTreeSet<&str> = train.iter().map(|t| t.id.as_str()).collect();
    for t in tasks {
        if t.split == "holdout" && t.created_day <= cutoff_day {
            violations += 1;
            lines.push(format!(
                "  ! {} holdout created day {} <= cutoff — temporal contamination",
                t.id, t.created_day
            ));
        }
        if t.split == "train" && t.created_day > cutoff_day {
            violations += 1;
            lines.push(format!(
                "  ! {} train created day {} > cutoff — future data in training split",
                t.id, t.created_day
            ));
        }
        for hid in &t.hidden_ids {
            if !hid.is_empty() && t.visible_text.contains(hid.as_str()) {
                violations += 1;
                lines.push(format!(
                    "  ! {} hidden identifier leaked into visible text",
                    t.id
                ));
            }
        }
    }
    for t in &holdout {
        if train_ids.contains(t.id.as_str()) {
            violations += 1;
            lines.push(format!("  ! {} present in BOTH splits", t.id));
        }
    }
    if holdout.is_empty() {
        lines.push("verdict: no holdout split — scores are training-set scores".into());
    } else if violations == 0 {
        lines.push(
            "verdict: holdout integrity holds; scores measure generalization, \
             environment validity still scored separately"
                .into(),
        );
    } else {
        lines.push(format!(
            "verdict: {violations} violation(s) — holdout is contaminated; fix splits \
             before trusting any score from this foundry run"
        ));
    }
    lines
}

// UE-469 [flagship MCP] Schema baseline store: the on-disk half of
// round 23's snapshot. Baselines encode stably, decode strictly, and
// a corrupt baseline is refused by name — never silently overwritten,
// because overwriting destroys the drift evidence it exists to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineTool {
    pub server: String,
    pub tool: String,
    pub params: Vec<String>,
}
pub fn encode_baseline(tools: &[BaselineTool]) -> String {
    let mut sorted: Vec<&BaselineTool> = tools.iter().collect();
    sorted.sort_by(|a, b| (&a.server, &a.tool).cmp(&(&b.server, &b.tool)));
    let mut out = String::from("term-ed-mcp-baseline v1\n");
    for t in sorted {
        let mut params = t.params.clone();
        params.sort();
        out.push_str(&format!("{}\t{}\t{}\n", t.server, t.tool, params.join(",")));
    }
    out.push_str(&format!("checksum {:016x}\n", fnv1a(&out)));
    out
}
pub fn decode_baseline(text: &str) -> Result<Vec<BaselineTool>, String> {
    let mut lines = text.lines();
    match lines.next() {
        Some("term-ed-mcp-baseline v1") => {}
        _ => return Err("missing baseline header".into()),
    }
    let body: Vec<&str> = lines.collect();
    let (checksum_line, rows) = body
        .split_last()
        .ok_or_else(|| "empty baseline".to_string())?;
    let expected = checksum_line
        .strip_prefix("checksum ")
        .ok_or_else(|| "missing checksum line".to_string())?;
    let mut prefix = String::from("term-ed-mcp-baseline v1\n");
    for row in rows {
        prefix.push_str(row);
        prefix.push('\n');
    }
    if format!("{:016x}", fnv1a(&prefix)) != expected {
        return Err("checksum mismatch (corrupt or hand-edited baseline)".into());
    }
    let mut tools = Vec::new();
    for row in rows {
        let mut parts = row.split('\t');
        let server = parts.next().unwrap_or_default();
        let tool = parts.next().unwrap_or_default();
        let params = parts.next().unwrap_or_default();
        if server.is_empty() || tool.is_empty() {
            return Err(format!("malformed baseline row: {row}"));
        }
        tools.push(BaselineTool {
            server: server.into(),
            tool: tool.into(),
            params: if params.is_empty() {
                Vec::new()
            } else {
                params.split(',').map(str::to_string).collect()
            },
        });
    }
    Ok(tools)
}
pub fn schema_baseline_store_lines(
    current: &[BaselineTool],
    existing_baseline_text: &str,
    workspace: &str,
) -> Vec<String> {
    let path = format!("{workspace}/.term-ed/mcp-schema-baseline.txt");
    let mut lines = vec![
        format!("schema baseline store: {} live tool(s)", current.len()),
        format!("  baseline path: {path}"),
        "  rotation: keep .1/.2/.3 generations; write via temp file + rename so a \
         crash never leaves a torn baseline"
            .into(),
    ];
    if existing_baseline_text.trim().is_empty() {
        lines.push(
            "  no baseline on disk yet — first write arms cross-session drift detection".into(),
        );
        lines.push(format!(
            "  encoded baseline ready ({} bytes, checksum {:016x})",
            encode_baseline(current).len(),
            fnv1a(&encode_baseline(current))
        ));
        return lines;
    }
    match decode_baseline(existing_baseline_text) {
        Err(e) => {
            lines.push(format!(
                "  ! existing baseline REFUSED: {e} — not overwritten; repair or \
                 explicitly retire it so drift evidence is not destroyed"
            ));
        }
        Ok(baseline) => {
            let base_keys: BTreeSet<String> = baseline
                .iter()
                .map(|t| format!("{}__{}", t.server, t.tool))
                .collect();
            let cur_keys: BTreeSet<String> = current
                .iter()
                .map(|t| format!("{}__{}", t.server, t.tool))
                .collect();
            for added in cur_keys.difference(&base_keys) {
                lines.push(format!("  + new tool since baseline: {added}"));
            }
            for removed in base_keys.difference(&cur_keys) {
                lines.push(format!(
                    "  - tool vanished since baseline: {removed} (breaking; fresh \
                     authority required before re-baselining)"
                ));
            }
            if base_keys == cur_keys {
                lines.push("  baseline matches live inventory; no drift".into());
            }
        }
    }
    lines
}

// UE-470 [MCP] Authority ceiling simulator: test a proposed ceiling
// against the live tool inventory before adopting it. Every tool the
// ceiling would newly allow is a widening and is named; tools above
// the ceiling stay policy-gated, never silently reachable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CeilingTool {
    pub server: String,
    pub tool: String,
    pub authority: &'static str, // read | write | execute | delegate | payment
}
pub fn authority_rank(authority: &str) -> u8 {
    match authority {
        "read" => 1,
        "write" => 2,
        "execute" => 3,
        "delegate" => 4,
        "payment" => 5,
        _ => 3,
    }
}
pub fn authority_ceiling_sim_lines(tools: &[CeilingTool], proposed_ceiling: &str) -> Vec<String> {
    if tools.is_empty() {
        return vec![
            "authority ceiling simulator: no MCP tools discovered yet".into(),
            "  discover servers first; the simulator names every widening a proposed \
             ceiling would grant before it is adopted"
                .into(),
        ];
    }
    let ceiling = authority_rank(proposed_ceiling);
    let mut lines = vec![format!(
        "authority ceiling sim: proposed ceiling '{proposed_ceiling}' over {} tool(s)",
        tools.len()
    )];
    let mut allowed = 0usize;
    let mut gated: Vec<String> = Vec::new();
    for t in tools {
        if authority_rank(t.authority) <= ceiling {
            allowed += 1;
            if authority_rank(t.authority) > authority_rank("read") {
                lines.push(format!(
                    "  widening: {}__{} ({}) becomes reachable without per-action approval",
                    t.server, t.tool, t.authority
                ));
            }
        } else {
            gated.push(format!("{}__{} ({})", t.server, t.tool, t.authority));
        }
    }
    lines.push(format!(
        "{allowed} tool(s) under ceiling, {} remain policy-gated",
        gated.len()
    ));
    for g in &gated {
        lines.push(format!(
            "  gated: {g} — deterministic policy approval required"
        ));
    }
    if ceiling >= authority_rank("delegate") {
        lines.push(
            "! ceiling at delegate/payment: approval must survive delegation; a ceiling \
             this high needs explicit human sign-off, not a settings toggle"
                .into(),
        );
    }
    lines
}

// UE-471 [MCP] Sampling cost ledger: what each server's sampling
// actually spent, burn rate against its budget, and the forecast
// date the budget dies — with downgrade triggers armed before the
// budget, not after it, is exhausted.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplingSpend {
    pub server: String,
    pub requests: usize,
    pub tokens: usize,
    pub cents: f64,
    pub budget_cents: f64,
    pub days_elapsed: f64,
}
pub fn sampling_cost_ledger_lines(entries: &[SamplingSpend]) -> Vec<String> {
    if entries.is_empty() {
        return vec![
            "sampling cost ledger: no sampling spend recorded yet".into(),
            "  servers sampling through term-ed's provider router are metered here \
             per server against per-server budgets"
                .into(),
        ];
    }
    let total: f64 = entries.iter().map(|e| e.cents).sum();
    let mut lines = vec![format!(
        "sampling cost ledger: {} server(s), {total:.1}c total spend",
        entries.len()
    )];
    for e in entries {
        let burn_pct = if e.budget_cents > 0.0 {
            e.cents * 100.0 / e.budget_cents
        } else {
            0.0
        };
        let per_day = if e.days_elapsed > 0.0 {
            e.cents / e.days_elapsed
        } else {
            0.0
        };
        let days_left = if per_day > 0.0 {
            (e.budget_cents - e.cents).max(0.0) / per_day
        } else {
            f64::INFINITY
        };
        let trigger = if burn_pct >= 100.0 {
            "BUDGET EXHAUSTED — sampling denied until budget is raised by a human"
        } else if burn_pct >= 80.0 {
            "downgrade trigger: route to local ONNX / cheapest policy model"
        } else if burn_pct >= 50.0 {
            "watch: half the budget burned"
        } else {
            "within budget"
        };
        lines.push(format!(
            "  {}: {} req, {} tok, {:.1}c of {:.1}c ({burn_pct:.0}%), {:.1}c/day, {} — {trigger}",
            e.server,
            e.requests,
            e.tokens,
            e.cents,
            e.budget_cents,
            per_day,
            if days_left.is_finite() {
                format!("budget dies in ~{days_left:.1} day(s) at this burn")
            } else {
                "no burn yet".into()
            }
        ));
    }
    lines
}

// UE-472 [flagship A2A] Canary verdict ledger: canary results over
// time decide routability. A peer/skill with recent failures is
// quarantined until a fresh passing streak releases it; one lucky
// pass never re-arms a flaky peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryRecord {
    pub peer: String,
    pub skill: String,
    pub passed: bool,
    pub latency_ms: u64,
    pub day: i64,
}
pub fn canary_verdict_ledger_lines(records: &[CanaryRecord]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "canary verdict ledger: no canary results recorded yet".into(),
            "  probe advertised A2A skills on a schedule; verdicts here quarantine \
             flaky peers and release them only on a passing streak"
                .into(),
        ];
    }
    let mut groups: BTreeMap<(String, String), Vec<&CanaryRecord>> = BTreeMap::new();
    for r in records {
        groups
            .entry((r.peer.clone(), r.skill.clone()))
            .or_default()
            .push(r);
    }
    let mut lines = vec![format!(
        "canary verdict ledger: {} record(s), {} peer/skill pair(s)",
        records.len(),
        groups.len()
    )];
    for ((peer, skill), mut recs) in groups {
        recs.sort_by_key(|r| r.day);
        let passes = recs.iter().filter(|r| r.passed).count();
        let rate = pct(passes, recs.len());
        let mut streak = 0usize;
        for r in recs.iter().rev() {
            if r.passed {
                streak += 1;
            } else {
                break;
            }
        }
        let mut fail_streak = 0usize;
        for r in recs.iter().rev() {
            if !r.passed {
                fail_streak += 1;
            } else {
                break;
            }
        }
        let mean_latency =
            recs.iter().map(|r| r.latency_ms).sum::<u64>() / recs.len().max(1) as u64;
        let verdict = if fail_streak >= 2 {
            "QUARANTINED (consecutive failures; not routable)"
        } else if rate < 80.0 && streak < 3 {
            "probation (needs 3 consecutive passes to release)"
        } else if streak >= 3 {
            "routable (passing streak)"
        } else {
            "routable with monitoring"
        };
        lines.push(format!(
            "  {peer}/{skill}: {passes}/{} pass ({rate:.0}%), streak +{streak}/-{fail_streak}, \
             mean {mean_latency}ms — {verdict}",
            recs.len()
        ));
    }
    lines
}

// UE-473 [A2A] Reviewer calibration: adversarial reviewers earn
// weight by being right. Precision/recall from verdict history
// down-weights rubber stamps (never flag) and alarmists (flag
// everything) so tournament quorums mean something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewerVerdict {
    pub reviewer: String,
    pub flagged: bool,
    pub was_defect: bool,
}
pub fn reviewer_calibration_lines(records: &[ReviewerVerdict]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "reviewer calibration: no reviewer verdicts recorded yet".into(),
            "  record flag/no-flag against ground truth at landing; calibrated \
             weights feed tournament quorum math"
                .into(),
        ];
    }
    let mut by: BTreeMap<&str, (usize, usize, usize, usize)> = BTreeMap::new();
    for r in records {
        let e = by.entry(r.reviewer.as_str()).or_default();
        match (r.flagged, r.was_defect) {
            (true, true) => e.0 += 1,
            (true, false) => e.1 += 1,
            (false, true) => e.2 += 1,
            (false, false) => e.3 += 1,
        }
    }
    let mut lines = vec![format!(
        "reviewer calibration: {} verdict(s), {} reviewer(s)",
        records.len(),
        by.len()
    )];
    for (reviewer, (tp, fp, fn_, tn)) in &by {
        let precision = pct(*tp, tp + fp);
        let recall = pct(*tp, tp + fn_);
        let weight = (precision + recall) / 200.0;
        let note = if *tp + *fp == 0 {
            "rubber stamp (never flags) — weight near zero"
        } else if precision < 30.0 {
            "alarmist (mostly false flags) — down-weighted"
        } else if recall < 50.0 {
            "misses defects — pair with a high-recall reviewer"
        } else {
            "calibrated"
        };
        lines.push(format!(
            "  {reviewer}: precision {precision:.0}% recall {recall:.0}% \
             (tp={tp} fp={fp} fn={fn_} tn={tn}) weight {weight:.2} — {note}"
        ));
    }
    lines
}

// UE-474 [flagship A2A] Landing rollback planner: when a landed
// change regresses, rollback is a verified transaction, not a panic
// revert — inverse patches in reverse landing order, each gated by
// build/test, and changes without a ready inverse named up front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandedChange {
    pub id: String,
    pub files: Vec<String>,
    pub inverse_ready: bool,
    pub order: usize,
}
pub fn landing_rollback_lines(landed: &[LandedChange]) -> Vec<String> {
    if landed.is_empty() {
        return vec![
            "landing rollback planner: no landed changes recorded".into(),
            "  landed agent changes record inverse patches at landing time; a \
             regression then rolls back in verified reverse order"
                .into(),
        ];
    }
    let mut ordered: Vec<&LandedChange> = landed.iter().collect();
    ordered.sort_by_key(|c| std::cmp::Reverse(c.order));
    let mut lines = vec![format!(
        "landing rollback plan: {} change(s), reverse landing order",
        landed.len()
    )];
    let mut blocked = 0usize;
    let mut seen_files: BTreeSet<&str> = BTreeSet::new();
    for (i, c) in ordered.iter().enumerate() {
        let overlaps: Vec<&str> = c
            .files
            .iter()
            .map(|f| f.as_str())
            .filter(|f| seen_files.contains(f))
            .collect();
        for f in &c.files {
            seen_files.insert(f.as_str());
        }
        if !c.inverse_ready {
            blocked += 1;
        }
        lines.push(format!(
            "  step {}: roll back {} ({} file(s)){} — gate: build+test green before next step{}",
            i + 1,
            c.id,
            c.files.len(),
            if c.inverse_ready {
                ""
            } else {
                " [NO INVERSE READY — hand-author before proceeding]"
            },
            if overlaps.is_empty() {
                String::new()
            } else {
                format!("; overlaps later change on {}", overlaps.join(", "))
            }
        ));
    }
    if blocked > 0 {
        lines.push(format!(
            "verdict: {blocked} change(s) lack a ready inverse — rollback is partial \
             until those inverses exist; never force-revert past them"
        ));
    } else {
        lines.push(
            "verdict: full inverse chain ready; execute step-gated, stop on first red gate".into(),
        );
    }
    lines
}

// UE-475 [agentic] Memory decision store: decisions are records with
// provenance and explicit supersession, never overwritten in place.
// Two active decisions on one topic is a contradiction for a human
// ruling; superseded ones stay readable as history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecord {
    pub id: String,
    pub topic: String,
    pub decision: String,
    pub provenance: String,
    pub supersedes: Option<String>,
    pub day: i64,
}
pub fn memory_decision_store_lines(records: &[DecisionRecord]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "memory decision store: no decision records yet".into(),
            "  record architecture/convention decisions with provenance; supersession \
             replaces, contradiction surfaces — nothing is silently overwritten"
                .into(),
        ];
    }
    let superseded: BTreeSet<&str> = records
        .iter()
        .filter_map(|r| r.supersedes.as_deref())
        .collect();
    let mut active_by_topic: BTreeMap<&str, Vec<&DecisionRecord>> = BTreeMap::new();
    for r in records {
        if !superseded.contains(r.id.as_str()) {
            active_by_topic.entry(r.topic.as_str()).or_default().push(r);
        }
    }
    let mut lines = vec![format!(
        "memory decision store: {} record(s), {} superseded, {} topic(s)",
        records.len(),
        superseded.len(),
        active_by_topic.len()
    )];
    let mut contradictions = 0usize;
    for (topic, active) in &active_by_topic {
        if active.len() > 1 {
            contradictions += 1;
            lines.push(format!(
                "  ! CONTRADICTION on '{topic}': {} active decisions",
                active.len()
            ));
        }
        for r in active {
            lines.push(format!(
                "  [{topic}] {} (day {}, from {}): {}",
                r.id, r.day, r.provenance, r.decision
            ));
        }
    }
    for r in records {
        if superseded.contains(r.id.as_str()) {
            lines.push(format!(
                "  history: {} on '{}' superseded, kept readable: {}",
                r.id, r.topic, r.decision
            ));
        }
        if r.provenance.trim().is_empty() {
            lines.push(format!(
                "  ! {} has no provenance — unattributed decisions do not bind agents",
                r.id
            ));
        }
    }
    if contradictions == 0 {
        lines.push("verdict: decision store consistent; agents may cite active records".into());
    } else {
        lines.push(format!(
            "verdict: {contradictions} contradiction(s) need a human ruling; agents must \
             not pick a side silently"
        ));
    }
    lines
}

// UE-476 [flagship AI] Intent archaeology: why code exists, from
// commit/test/caller/documentation signals, priced as deletion risk.
// Young, untested, uncalled code is cheap to delete; old code with
// tests and callers is load-bearing even when it looks ugly. (Slug
// ai.intent-archaeology-audit: the plain slug belongs to the round-18
// AI spine task; this is the deterministic audit surface.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntentSignal {
    pub symbol: String,
    pub file: String,
    pub commits: usize,
    pub test_refs: usize,
    pub callers: usize,
    pub age_days: i64,
    pub doc_mentions: usize,
}
pub fn intent_archaeology_lines(signals: &[IntentSignal]) -> Vec<String> {
    if signals.is_empty() {
        return vec![
            "intent archaeology: no symbols under audit yet".into(),
            "  gather commit history, test references, callers and doc mentions per \
             symbol; deletion risk is priced from evidence, not vibes"
                .into(),
        ];
    }
    let mut scored: Vec<(f64, &IntentSignal)> = signals
        .iter()
        .map(|s| {
            let risk = (s.callers as f64 * 12.0
                + s.test_refs as f64 * 10.0
                + s.commits as f64 * 2.0
                + s.doc_mentions as f64 * 5.0
                + (s.age_days.max(0) as f64 / 30.0).min(20.0))
            .clamp(0.0, 100.0);
            (risk, s)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines = vec![format!(
        "intent archaeology: {} symbol(s), deletion risk highest first",
        signals.len()
    )];
    for (risk, s) in &scored {
        let verdict = if *risk >= 60.0 {
            "LOAD-BEARING — deletion needs a migration, not a delete key"
        } else if *risk >= 30.0 {
            "probably intentional — archaeology before removal"
        } else if s.callers == 0 && s.test_refs == 0 {
            "dead-code candidate — verify reachability, then remove with tests green"
        } else {
            "low risk — removal plausible with verification"
        };
        lines.push(format!(
            "  risk {risk:.0}/100 {} ({}) commits={} tests={} callers={} age={}d docs={} — {verdict}",
            s.symbol, s.file, s.commits, s.test_refs, s.callers, s.age_days, s.doc_mentions
        ));
    }
    lines
}

// UE-477 [AI] Dependency migration planner: a breaking upgrade is a
// per-file verified transaction list, not a version bump and a prayer.
// Breaking API usages order the work; each file migrates behind a
// build/test gate before the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepUsage {
    pub file: String,
    pub api: String,
    pub breaking: bool,
}
pub fn dependency_migration_lines(
    dependency: &str,
    from_version: &str,
    to_version: &str,
    usages: &[DepUsage],
) -> Vec<String> {
    if dependency.trim().is_empty() {
        return vec![
            "dependency migration planner: no dependency selected".into(),
            "  pick a dependency and target version; breaking usages across the \
             workspace become a per-file verified migration plan"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "dependency migration: {dependency} {from_version} -> {to_version}, {} usage(s)",
        usages.len()
    )];
    if usages.is_empty() {
        lines.push(
            "  no usages found — bump is metadata-only; still run the full suite once".into(),
        );
        return lines;
    }
    let mut by_file: BTreeMap<&str, Vec<&DepUsage>> = BTreeMap::new();
    for u in usages {
        by_file.entry(u.file.as_str()).or_default().push(u);
    }
    let breaking_files = by_file
        .values()
        .filter(|us| us.iter().any(|u| u.breaking))
        .count();
    // Breaking files first, most breaking usages first.
    let mut files: Vec<(&str, &Vec<&DepUsage>)> = by_file.iter().map(|(f, us)| (*f, us)).collect();
    files.sort_by_key(|(_, us)| std::cmp::Reverse(us.iter().filter(|u| u.breaking).count()));
    for (i, (file, us)) in files.iter().enumerate() {
        let apis: Vec<String> = us
            .iter()
            .map(|u| {
                if u.breaking {
                    format!("{} [BREAKING]", u.api)
                } else {
                    u.api.clone()
                }
            })
            .collect();
        lines.push(format!(
            "  step {}: {file} — migrate {}; gate: build+tests for this file green",
            i + 1,
            apis.join(", ")
        ));
    }
    lines.push(format!(
        "plan: {breaking_files} file(s) carry breaking changes; pin the old version \
         until step 1 is green, never bump-and-hope across the workspace"
    ));
    lines
}

// UE-478 [AI] Security adversary planner: red-team the change before
// someone else does. Deterministic pattern scan over changed lines
// names the attack surface; each finding gets an exploit-test plan
// and a fix-verification gate — prove the exploit, then prove the fix.
pub fn security_adversary_lines(
    changed: &[String],
    lines_in: &[(String, usize, String)],
) -> Vec<String> {
    const PATTERNS: &[(&str, &str, &str)] = &[
        (
            "Command::new",
            "command execution",
            "inject shell metacharacters via every argument source",
        ),
        (
            "format!(\"SELECT",
            "SQL string interpolation",
            "classic injection probe on each interpolated value",
        ),
        (
            "password",
            "credential handling",
            "check logging, storage and comparison (constant-time?)",
        ),
        (
            "token",
            "token handling",
            "check scope, expiry and leakage into logs/URLs",
        ),
        (
            "unsafe",
            "unsafe block",
            "fuzz the boundary; prove invariants the compiler cannot",
        ),
        (
            "from_str",
            "deserialization of untrusted input",
            "malformed/oversized payload probes",
        ),
        (
            "http://",
            "cleartext transport",
            "MITM downgrade probe; require TLS or loopback-only",
        ),
        (
            "unwrap()",
            "panic path",
            "drive the None/Err case from external input (DoS)",
        ),
    ];
    let mut lines = vec![format!(
        "security adversary: {} changed file(s), {} line(s) scanned",
        changed.len(),
        lines_in.len()
    )];
    let mut findings = 0usize;
    for (file, line_no, text) in lines_in {
        for (needle, surface, probe) in PATTERNS {
            if text.contains(needle) {
                findings += 1;
                lines.push(format!(
                    "  {file}:{line_no} [{surface}] exploit-test: {probe}; \
                     fix gate: exploit test fails after fix, suite green"
                ));
            }
        }
    }
    if findings == 0 {
        lines.push(
            "  no known attack-surface patterns in changed lines — adversary still \
             reviews auth boundaries and input validation by hand"
                .into(),
        );
    } else {
        lines.push(format!(
            "verdict: {findings} finding(s) — each needs a failing exploit test before \
             its fix counts as verified; AI proposes, execution proves"
        ));
    }
    lines
}

// UE-479 [standing mandate] Warning feed ingest: raw compiler warning
// lines parsed into triage classes that feed the warning-budget
// governor. The ratchet verdict is mechanical: over budget means
// wire/delete/fix until under; the budget never rises to meet noise.
pub fn warning_feed_lines(raw: &[String], budget: usize) -> Vec<String> {
    if raw.is_empty() {
        return vec![
            "warning feed ingest: no compiler warning lines fed yet".into(),
            "  pipe build output here; warnings are classified (dead code, unused, \
             deprecated, other) and priced against the ratcheting budget"
                .into(),
        ];
    }
    let mut classes: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut warnings = 0usize;
    for line in raw {
        let lower = line.to_lowercase();
        if !lower.contains("warning") {
            continue;
        }
        warnings += 1;
        let class = if lower.contains("dead_code") || lower.contains("never used") {
            "dead-code (wire or delete)"
        } else if lower.contains("unused") {
            "unused (delete or underscore with intent)"
        } else if lower.contains("deprecated") {
            "deprecated (migrate)"
        } else if lower.contains("clippy") {
            "clippy (fix or allow with reason)"
        } else {
            "other (triage)"
        };
        *classes.entry(class).or_default() += 1;
    }
    let mut lines = vec![format!(
        "warning feed: {warnings} warning(s) parsed from {} line(s), budget {budget}",
        raw.len()
    )];
    for (class, count) in &classes {
        lines.push(format!("  {count:>4}  {class}"));
    }
    if warnings == 0 {
        lines.push("verdict: clean feed — no warnings; budget may ratchet down".into());
    } else if warnings <= budget {
        lines.push(format!(
            "verdict: within budget ({warnings}/{budget}); ratchet budget to {warnings} \
             so it can only improve"
        ));
    } else {
        lines.push(format!(
            "verdict: OVER BUDGET by {} — wire, delete or fix; the budget does not \
             rise to meet the noise",
            warnings - budget
        ));
    }
    lines
}

// UE-480 [standing mandate] Settings preset diff: effective settings
// versus the active preset, every deviation named with its behavioral
// effect. A deviation whose effect is empty or "none" is a no-op
// setting — flagged for deletion, because a knob that changes
// nothing is complexity without benefit.
pub fn settings_preset_diff_lines(
    effective: &BTreeMap<String, String>,
    preset: &BTreeMap<String, String>,
    effects: &BTreeMap<String, String>,
) -> Vec<String> {
    if effective.is_empty() && preset.is_empty() {
        return vec![
            "settings preset diff: no effective settings or preset loaded".into(),
            "  load the active preset and effective values; every deviation is named \
             with its behavioral effect, no-op knobs flagged"
                .into(),
        ];
    }
    let keys: BTreeSet<&String> = effective.keys().chain(preset.keys()).collect();
    let mut lines = vec![format!(
        "settings preset diff: {} setting(s) compared",
        keys.len()
    )];
    let mut deviations = 0usize;
    let mut no_ops = 0usize;
    for key in keys {
        let effect = effects.get(key).map(|s| s.as_str()).unwrap_or("");
        let is_no_op = effect.trim().is_empty() || effect.trim().eq_ignore_ascii_case("none");
        match (effective.get(key), preset.get(key)) {
            (Some(e), Some(p)) if e == p => {
                if is_no_op {
                    no_ops += 1;
                    lines.push(format!(
                        "  {key} = {e} (preset) [NO-OP: no behavioral effect — delete the knob]"
                    ));
                }
            }
            (Some(e), Some(p)) => {
                deviations += 1;
                if is_no_op {
                    no_ops += 1;
                }
                lines.push(format!(
                    "  {key}: preset {p} -> effective {e} — effect: {}{}",
                    if effect.is_empty() {
                        "UNDECLARED"
                    } else {
                        effect
                    },
                    if is_no_op {
                        " [NO-OP deviation: changes nothing, delete the knob]"
                    } else {
                        ""
                    }
                ));
            }
            (Some(e), None) => {
                deviations += 1;
                lines.push(format!(
                    "  {key}: not in preset, effective {e} — effect: {}",
                    if effect.is_empty() {
                        "UNDECLARED"
                    } else {
                        effect
                    }
                ));
            }
            (None, Some(p)) => {
                deviations += 1;
                lines.push(format!(
                    "  {key}: preset {p} but no effective value — preset not applied?"
                ));
            }
            (None, None) => {}
        }
    }
    lines.push(format!(
        "verdict: {deviations} deviation(s), {no_ops} no-op setting(s){}",
        if no_ops > 0 {
            " — delete no-op knobs; presets over knobs, every setting changes real behavior"
        } else {
            ""
        }
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn false_acceptance_flags_self_review() {
        let lines = false_acceptance_audit_lines(&[AcceptedPatch {
            id: "p1".into(),
            author: "agent-a".into(),
            reviewer: "agent-a".into(),
            reviewer_isolated: false,
            evidence_independent: 0,
            evidence_self: 3,
            tests_passed: true,
        }]);
        assert!(lines.iter().any(|l| l.contains("SELF-REVIEW-ONLY")));
        assert!(lines.iter().any(|l| l.contains("HIGH")));
        assert!(false_acceptance_audit_lines(&[])[0].contains("no accepted"));
    }

    #[test]
    fn context_value_names_drop_candidates() {
        let lines = context_value_audit_lines(&[
            ContextUse {
                claim: "used claim".into(),
                source: "a.rs@1".into(),
                tokens: 100,
                used: true,
                citations: 5,
            },
            ContextUse {
                claim: "ballast".into(),
                source: "b.rs@1".into(),
                tokens: 900,
                used: false,
                citations: 0,
            },
        ]);
        assert!(lines.iter().any(|l| l.contains("DROP candidate")));
        assert!(lines.iter().any(|l| l.contains("900 token")));
    }

    #[test]
    fn regret_outcomes_recommend_cheapest_sufficient() {
        let outcomes = vec![
            TurnOutcome {
                strategy: "agentless".into(),
                accepted: true,
                cost_cents: 10.0,
                tokens: 1000,
            },
            TurnOutcome {
                strategy: "agentless".into(),
                accepted: true,
                cost_cents: 10.0,
                tokens: 1000,
            },
            TurnOutcome {
                strategy: "single-agent".into(),
                accepted: true,
                cost_cents: 90.0,
                tokens: 9000,
            },
        ];
        let lines = regret_outcome_lines(&outcomes);
        assert!(lines.iter().any(|l| l.contains("route to 'agentless'")));
    }

    #[test]
    fn milestone_clock_escalates() {
        assert!(
            milestone_clock_lines(10, 100, 10_000, &[])
                .iter()
                .any(|l| l.contains("continue"))
        );
        assert!(
            milestone_clock_lines(10, 20_000, 10_000, &["build green".into()])
                .iter()
                .any(|l| l.contains("ask/stop"))
        );
    }

    #[test]
    fn escrow_releases_only_verified() {
        let lines = delegation_escrow_lines(
            1000,
            &[
                EscrowMilestone {
                    name: "plan".into(),
                    amount_cents: 200,
                    verified: true,
                    failed: false,
                },
                EscrowMilestone {
                    name: "code".into(),
                    amount_cents: 800,
                    verified: false,
                    failed: true,
                },
            ],
        );
        assert!(lines[0].contains("released 200c"));
        assert!(lines[0].contains("refunded-on-failure 800c"));
    }

    #[test]
    fn toolchain_fingerprint_detects_drift() {
        let entries = vec![ToolchainEntry {
            component: "rust".into(),
            version: "1.96".into(),
            pinned: Some("1.95".into()),
            lockfile: true,
        }];
        let lines = toolchain_fingerprint_lines(&entries, Some(42));
        assert!(lines.iter().any(|l| l.contains("DRIFT")));
        assert!(lines.iter().any(|l| l.contains("CHANGED")));
    }

    #[test]
    fn plan_revision_detects_stale() {
        let plan: BTreeMap<String, u64> = [("a.rs".to_string(), 1)].into_iter().collect();
        let current: BTreeMap<String, u64> = [("a.rs".to_string(), 2)].into_iter().collect();
        assert!(
            plan_revision_capture_lines(&plan, &current)
                .iter()
                .any(|l| l.contains("STALE plan"))
        );
        assert!(
            plan_revision_capture_lines(&plan, &plan)
                .iter()
                .any(|l| l.contains("plan is fresh"))
        );
    }

    #[test]
    fn holdout_guard_catches_contamination() {
        let tasks = vec![HoldoutTask {
            id: "t1".into(),
            created_day: 10,
            split: "holdout",
            visible_text: "fix hidden-42 please".into(),
            hidden_ids: vec!["hidden-42".into()],
        }];
        let lines = foundry_holdout_guard_lines(&tasks, 20);
        assert!(lines.iter().any(|l| l.contains("contaminated")));
    }

    #[test]
    fn baseline_roundtrip_and_corrupt_refusal() {
        let tools = vec![BaselineTool {
            server: "fs".into(),
            tool: "read".into(),
            params: vec!["path".into()],
        }];
        let encoded = encode_baseline(&tools);
        assert_eq!(decode_baseline(&encoded).unwrap(), tools);
        let corrupt = encoded.replace("read", "write");
        assert!(decode_baseline(&corrupt).is_err());
        let lines = schema_baseline_store_lines(&tools, &corrupt, "/ws");
        assert!(lines.iter().any(|l| l.contains("REFUSED")));
    }

    #[test]
    fn ceiling_sim_names_widenings_and_gates() {
        let tools = vec![
            CeilingTool {
                server: "fs".into(),
                tool: "read".into(),
                authority: "read",
            },
            CeilingTool {
                server: "fs".into(),
                tool: "write".into(),
                authority: "write",
            },
            CeilingTool {
                server: "pay".into(),
                tool: "charge".into(),
                authority: "payment",
            },
        ];
        let lines = authority_ceiling_sim_lines(&tools, "write");
        assert!(lines.iter().any(|l| l.contains("widening: fs__write")));
        assert!(lines.iter().any(|l| l.contains("gated: pay__charge")));
    }

    #[test]
    fn sampling_ledger_forecasts_and_triggers() {
        let lines = sampling_cost_ledger_lines(&[SamplingSpend {
            server: "srv".into(),
            requests: 10,
            tokens: 5000,
            cents: 90.0,
            budget_cents: 100.0,
            days_elapsed: 1.0,
        }]);
        assert!(lines.iter().any(|l| l.contains("downgrade trigger")));
    }

    #[test]
    fn canary_quarantines_flaky_peer() {
        let rec = |passed: bool, day: i64| CanaryRecord {
            peer: "peer".into(),
            skill: "edit".into(),
            passed,
            latency_ms: 100,
            day,
        };
        let lines = canary_verdict_ledger_lines(&[rec(true, 1), rec(false, 2), rec(false, 3)]);
        assert!(lines.iter().any(|l| l.contains("QUARANTINED")));
    }

    #[test]
    fn reviewer_calibration_weights() {
        let rec = |flagged: bool, was_defect: bool| ReviewerVerdict {
            reviewer: "rev".into(),
            flagged,
            was_defect,
        };
        let lines = reviewer_calibration_lines(&[rec(true, true), rec(false, false)]);
        assert!(lines.iter().any(|l| l.contains("precision 100%")));
        assert!(lines.iter().any(|l| l.contains("weight 1.00")));
    }

    #[test]
    fn rollback_reverse_order_and_blocked_inverse() {
        let lines = landing_rollback_lines(&[
            LandedChange {
                id: "first".into(),
                files: vec!["a.rs".into()],
                inverse_ready: true,
                order: 1,
            },
            LandedChange {
                id: "second".into(),
                files: vec!["a.rs".into()],
                inverse_ready: false,
                order: 2,
            },
        ]);
        assert!(lines[1].contains("roll back second"));
        assert!(lines.iter().any(|l| l.contains("lack a ready inverse")));
    }

    #[test]
    fn decision_store_surfaces_contradiction() {
        let rec = |id: &str, decision: &str, supersedes: Option<&str>| DecisionRecord {
            id: id.into(),
            topic: "storage".into(),
            decision: decision.into(),
            provenance: "michael".into(),
            supersedes: supersedes.map(str::to_string),
            day: 1,
        };
        let lines =
            memory_decision_store_lines(&[rec("d1", "sqlite", None), rec("d2", "files", None)]);
        assert!(lines.iter().any(|l| l.contains("CONTRADICTION")));
        let lines = memory_decision_store_lines(&[
            rec("d1", "sqlite", None),
            rec("d2", "files", Some("d1")),
        ]);
        assert!(lines.iter().any(|l| l.contains("consistent")));
    }

    #[test]
    fn intent_archaeology_prices_deletion_risk() {
        let lines = intent_archaeology_lines(&[
            IntentSignal {
                symbol: "core_fn".into(),
                file: "a.rs".into(),
                commits: 40,
                test_refs: 10,
                callers: 8,
                age_days: 900,
                doc_mentions: 3,
            },
            IntentSignal {
                symbol: "orphan".into(),
                file: "b.rs".into(),
                commits: 1,
                test_refs: 0,
                callers: 0,
                age_days: 5,
                doc_mentions: 0,
            },
        ]);
        assert!(lines[1].contains("LOAD-BEARING"));
        assert!(lines[2].contains("dead-code candidate"));
    }

    #[test]
    fn dependency_migration_orders_breaking_first() {
        let lines = dependency_migration_lines(
            "serde",
            "1.0",
            "2.0",
            &[
                DepUsage {
                    file: "ok.rs".into(),
                    api: "derive".into(),
                    breaking: false,
                },
                DepUsage {
                    file: "bad.rs".into(),
                    api: "old_api".into(),
                    breaking: true,
                },
            ],
        );
        assert!(lines[1].contains("bad.rs"));
        assert!(lines.iter().any(|l| l.contains("BREAKING")));
    }

    #[test]
    fn security_adversary_finds_surface() {
        let lines = security_adversary_lines(
            &["a.rs".into()],
            &[("a.rs".into(), 7, "let c = Command::new(\"sh\");".into())],
        );
        assert!(lines.iter().any(|l| l.contains("command execution")));
    }

    #[test]
    fn warning_feed_classifies_and_ratchets() {
        let raw = vec![
            "warning: function `x` is never used".to_string(),
            "warning: unused variable `y`".to_string(),
            "Compiling term-ed".to_string(),
        ];
        let lines = warning_feed_lines(&raw, 1);
        assert!(lines[0].contains("2 warning(s)"));
        assert!(lines.iter().any(|l| l.contains("OVER BUDGET")));
    }

    #[test]
    fn settings_preset_diff_flags_no_ops() {
        let lines = settings_preset_diff_lines(
            &map(&[("wrap", "on"), ("ludicrous", "on")]),
            &map(&[("wrap", "off"), ("ludicrous", "on")]),
            &map(&[("wrap", "soft-wraps long lines")]),
        );
        assert!(lines.iter().any(|l| l.contains("wrap: preset off")));
        assert!(lines.iter().any(|l| l.contains("NO-OP")));
    }
}
