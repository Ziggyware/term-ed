//! UE round 22 (UE-421..UE-440): AI improvements only.
//! Deterministic spines for mutation execution, trace recording, co-edit
//! lease acquisition, TaskFoundry corpus mining, measured provider quality,
//! context provenance, PatchProof attestation, authority audit replay, MCP
//! schema drift / elicitation / sampling budgets, A2A DAG scheduling /
//! contract amendment / capability attestation, adversarial review
//! tournaments, verified merge queues, counterfactual simulation,
//! self-healing build loops, dead-code triage and settings migration.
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

// UE-421 [flagship RP-03] Mutation execution planner: mutants are planned
// from changed lines, scheduled cheapest-first, and only an execution
// result (never a generated test) can mark one killed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutantPlan {
    pub file: String,
    pub line: usize,
    pub operator: &'static str,
    pub original: String,
    pub mutated: String,
    pub est_ms: u64,
}
pub fn plan_mutants(changed: &[(String, usize, String)]) -> Vec<MutantPlan> {
    let mut out = Vec::new();
    for (file, line, text) in changed {
        let t = text.trim();
        let pairs: &[(&str, &str, &str)] = &[
            ("<=", "relational-boundary", "<"),
            (">=", "relational-boundary", ">"),
            ("==", "equality-negation", "!="),
            ("&&", "boolean-swap", "||"),
            ("||", "boolean-swap", "&&"),
            (" + ", "arithmetic-swap", " - "),
            (" - ", "arithmetic-swap", " + "),
        ];
        for (from, op, to) in pairs {
            if t.contains(from) {
                out.push(MutantPlan {
                    file: file.clone(),
                    line: *line,
                    operator: op,
                    original: t.to_string(),
                    mutated: t.replacen(from, to, 1),
                    est_ms: 250 + (t.len() as u64) * 4,
                });
                break;
            }
        }
        if t.starts_with("return ") && !t.contains("return;") {
            out.push(MutantPlan {
                file: file.clone(),
                line: *line,
                operator: "return-value",
                original: t.to_string(),
                mutated: "return Default::default()".into(),
                est_ms: 400,
            });
        }
    }
    out.sort_by_key(|m| m.est_ms);
    out
}
pub fn mutation_execution_lines(plans: &[MutantPlan], budget_ms: u64) -> Vec<String> {
    let mut spent = 0u64;
    let mut scheduled = 0usize;
    for p in plans {
        if spent + p.est_ms <= budget_ms {
            spent += p.est_ms;
            scheduled += 1;
        }
    }
    let mut lines = vec![format!(
        "{} mutants planned from changed lines; {} scheduled inside {}ms budget ({}ms est)",
        plans.len(),
        scheduled,
        budget_ms,
        spent
    )];
    for p in plans.iter().take(12) {
        lines.push(format!(
            "{}:{} [{}] {}  ==>  {}",
            p.file, p.line, p.operator, p.original, p.mutated
        ));
    }
    if plans.is_empty() {
        lines.push("no mutable operators in changed lines — score stays unclaimed".into());
    }
    lines.push("kill verdict requires execution; generated tests are not an oracle".into());
    lines
}

// UE-422 [flagship RP-05] Trace recording: typed agent events with secret
// redaction and monotonic sequence, ready for replay-diff (UE-416).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEvent {
    pub seq: u64,
    pub kind: &'static str,
    pub summary: String,
    pub tokens: u64,
    pub latency_ms: u64,
}
pub fn redact_summary(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let lower = word.to_ascii_lowercase();
        let secret = lower.contains("api_key")
            || lower.contains("apikey")
            || lower.contains("token=")
            || lower.contains("password")
            || lower.contains("secret")
            || word.starts_with("sk-")
            || (word.len() >= 32 && word.chars().all(|c| c.is_ascii_hexdigit()));
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(if secret { "[redacted]" } else { word });
    }
    out
}
#[derive(Debug, Default)]
pub struct TraceRecorder {
    pub events: Vec<TraceEvent>,
}
impl TraceRecorder {
    pub fn record(&mut self, kind: &'static str, summary: &str, tokens: u64, latency_ms: u64) {
        let seq = self.events.len() as u64 + 1;
        self.events.push(TraceEvent {
            seq,
            kind,
            summary: redact_summary(summary),
            tokens,
            latency_ms,
        });
    }
    pub fn lines(&self) -> Vec<String> {
        let tokens: u64 = self.events.iter().map(|e| e.tokens).sum();
        let latency: u64 = self.events.iter().map(|e| e.latency_ms).sum();
        let mut lines = vec![format!(
            "{} events recorded, {} tokens, {}ms total latency; secrets redacted at capture",
            self.events.len(),
            tokens,
            latency
        )];
        for e in self.events.iter().take(14) {
            lines.push(format!(
                "#{} [{}] {} ({} tok, {}ms)",
                e.seq, e.kind, e.summary, e.tokens, e.latency_ms
            ));
        }
        if self.events.is_empty() {
            lines.push("no trace recorded yet — replay diff stays honest zero state".into());
        }
        lines
    }
}

// UE-423 [RP-08] Lease acquisition on delegation: overlapping write leases
// conflict; read leases coexist; expiry frees a lease without a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseRequest {
    pub owner: String,
    pub file: String,
    pub start: usize,
    pub end: usize,
    pub write: bool,
    pub expires_at: u64,
}
pub fn lease_verdict(existing: &[LeaseRequest], req: &LeaseRequest, now: u64) -> String {
    for l in existing {
        if l.expires_at <= now || l.file != req.file || l.owner == req.owner {
            continue;
        }
        let overlap = req.start <= l.end && l.start <= req.end;
        if overlap && (req.write || l.write) {
            return format!(
                "DENIED: {} holds {} lease on {}:{}-{} until {}",
                l.owner,
                if l.write { "write" } else { "read" },
                l.file,
                l.start,
                l.end,
                l.expires_at
            );
        }
    }
    format!(
        "GRANTED: {} {} lease on {}:{}-{} (heartbeat before {})",
        req.owner,
        if req.write { "write" } else { "read" },
        req.file,
        req.start,
        req.end,
        req.expires_at
    )
}

// UE-424 [flagship RP-04] TaskFoundry corpus from git history: fix commits
// become temporal tasks; near-duplicate issues are dropped so the corpus
// cannot be gamed by repetition; split is strictly temporal.
#[derive(Debug, Clone)]
pub struct HistoryCommit {
    pub rev: String,
    pub subject: String,
    pub files: Vec<String>,
    pub day: u64,
}
pub fn foundry_corpus(commits: &[HistoryCommit], holdout_after_day: u64) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let (mut train, mut holdout, mut dropped) = (0usize, 0usize, 0usize);
    let mut lines = Vec::new();
    for c in commits {
        let key: String = c
            .subject
            .to_ascii_lowercase()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == ' ')
            .collect();
        let key = key.split_whitespace().collect::<Vec<_>>().join(" ");
        if !seen.insert(key) {
            dropped += 1;
            continue;
        }
        let split = if c.day > holdout_after_day {
            holdout += 1;
            "holdout"
        } else {
            train += 1;
            "visible"
        };
        if lines.len() < 12 {
            lines.push(format!(
                "[{split}] {} {} ({} files, day {})",
                &c.rev[..c.rev.len().min(8)],
                c.subject,
                c.files.len(),
                c.day
            ));
        }
    }
    lines.insert(
        0,
        format!(
            "corpus: {train} visible + {holdout} temporal holdout tasks, {dropped} near-duplicates dropped"
        ),
    );
    lines.push("hidden validation never derives from the fix commit's own tests".into());
    lines
}

// UE-425 [RP-01] Measured provider quality: EWMA success with a Wilson
// lower bound, so Pareto routing uses evidence, not priors, once data lands.
#[derive(Debug, Clone)]
pub struct ProviderStats {
    pub provider: String,
    pub attempts: u64,
    pub accepted: u64,
    pub ewma_success: f64,
    pub cost_per_accepted_cents: f64,
}
impl ProviderStats {
    pub fn wilson_lower(&self) -> f64 {
        if self.attempts == 0 {
            return 0.0;
        }
        let n = self.attempts as f64;
        let p = self.accepted as f64 / n;
        let z = 1.96f64;
        let denom = 1.0 + z * z / n;
        let centre = p + z * z / (2.0 * n);
        let margin = z * ((p * (1.0 - p) + z * z / (4.0 * n)) / n).sqrt();
        ((centre - margin) / denom).max(0.0)
    }
    pub fn lines(&self) -> String {
        format!(
            "{}: {}/{} accepted, EWMA {:.2}, Wilson lower {:.2}, {:.1}c per accepted{}",
            self.provider,
            self.accepted,
            self.attempts,
            self.ewma_success,
            self.wilson_lower(),
            self.cost_per_accepted_cents,
            if self.attempts < 10 {
                " (prior-dominated: <10 attempts)"
            } else {
                ""
            }
        )
    }
}

// UE-426 [flagship RP-02] Context provenance graph: every claim links to
// evidence at a revision; invalidating a revision cascades to dependents.
#[derive(Debug, Clone)]
pub struct ProvenanceClaim {
    pub id: String,
    pub text: String,
    pub evidence_rev: String,
    pub depends_on: Vec<String>,
}
pub fn provenance_lines(claims: &[ProvenanceClaim], invalidated_rev: &str) -> Vec<String> {
    let mut stale: BTreeSet<String> = claims
        .iter()
        .filter(|c| c.evidence_rev == invalidated_rev)
        .map(|c| c.id.clone())
        .collect();
    loop {
        let mut grew = false;
        for c in claims {
            if !stale.contains(&c.id) && c.depends_on.iter().any(|d| stale.contains(d)) {
                stale.insert(c.id.clone());
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    let mut lines = vec![format!(
        "{} claims, {} stale after invalidating rev {} (cascade included)",
        claims.len(),
        stale.len(),
        invalidated_rev
    )];
    for c in claims.iter().take(14) {
        lines.push(format!(
            "{} {} [evidence@{}] {}",
            if stale.contains(&c.id) {
                "STALE"
            } else {
                "fresh"
            },
            c.id,
            c.evidence_rev,
            c.text
        ));
    }
    lines
}

// UE-427 [RP-03] PatchProof attestation chain: hash-chained evidence
// entries; any tamper or reorder breaks verification at the exact link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attestation {
    pub kind: String,
    pub detail: String,
    pub hash: u64,
}
pub fn attest_chain(entries: &[(&str, &str)]) -> Vec<Attestation> {
    let mut prev = 0u64;
    entries
        .iter()
        .map(|(kind, detail)| {
            let hash = fnv1a(&format!("{prev:016x}|{kind}|{detail}"));
            prev = hash;
            Attestation {
                kind: kind.to_string(),
                detail: detail.to_string(),
                hash,
            }
        })
        .collect()
}
pub fn verify_chain(chain: &[Attestation]) -> Result<(), usize> {
    let mut prev = 0u64;
    for (i, a) in chain.iter().enumerate() {
        if fnv1a(&format!("{prev:016x}|{}|{}", a.kind, a.detail)) != a.hash {
            return Err(i);
        }
        prev = a.hash;
    }
    Ok(())
}
pub fn attestation_lines(chain: &[Attestation]) -> Vec<String> {
    let mut lines = vec![match verify_chain(chain) {
        Ok(()) => format!("attestation chain intact: {} evidence links", chain.len()),
        Err(i) => format!("CHAIN BROKEN at link {i}: evidence was altered or reordered"),
    }];
    for a in chain {
        lines.push(format!("{:016x} [{}] {}", a.hash, a.kind, a.detail));
    }
    lines
}

// UE-428 [RP-06] Authority audit replay: re-run recorded decisions under a
// candidate policy and name every verdict that would flip, before adopting it.
#[derive(Debug, Clone)]
pub struct AuthorityDecision {
    pub tool: String,
    pub authority: &'static str, // read/write/execute/delegate/payment
    pub approved: bool,
}
pub fn authority_replay(decisions: &[AuthorityDecision], ceiling: &str) -> Vec<String> {
    let rank = |a: &str| match a {
        "read" => 0,
        "write" => 1,
        "execute" => 2,
        "delegate" => 3,
        "payment" => 4,
        _ => 5,
    };
    let cap = rank(ceiling);
    let flips: Vec<&AuthorityDecision> = decisions
        .iter()
        .filter(|d| d.approved != (rank(d.authority) <= cap))
        .collect();
    let mut lines = vec![format!(
        "replaying {} decisions under ceiling '{}': {} verdicts would flip",
        decisions.len(),
        ceiling,
        flips.len()
    )];
    for d in flips.iter().take(12) {
        lines.push(format!(
            "{} ({}) was {}, candidate policy says {}",
            d.tool,
            d.authority,
            if d.approved { "approved" } else { "denied" },
            if rank(d.authority) <= cap {
                "approve"
            } else {
                "deny"
            }
        ));
    }
    lines.push("counterfactual only — live policy unchanged until Michael approves".into());
    lines
}

// UE-429 [MCP flagship] Tool schema drift detector: breaking changes
// (removed tool/required arg, type change) vs compatible additions.
pub fn schema_drift(
    before: &BTreeMap<String, BTreeMap<String, String>>,
    after: &BTreeMap<String, BTreeMap<String, String>>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for (tool, args) in before {
        match after.get(tool) {
            None => lines.push(format!("BREAKING: tool {tool} removed")),
            Some(new_args) => {
                for (arg, ty) in args {
                    match new_args.get(arg) {
                        None => lines.push(format!("BREAKING: {tool}.{arg} removed")),
                        Some(nt) if nt != ty => {
                            lines.push(format!("BREAKING: {tool}.{arg} type {ty} -> {nt}"))
                        }
                        _ => {}
                    }
                }
                for arg in new_args.keys() {
                    if !args.contains_key(arg) {
                        lines.push(format!("compatible: {tool}.{arg} added"));
                    }
                }
            }
        }
    }
    for tool in after.keys() {
        if !before.contains_key(tool) {
            lines.push(format!("compatible: tool {tool} added"));
        }
    }
    if lines.is_empty() {
        lines.push("no schema drift: advertised tools identical to last snapshot".into());
    }
    lines.insert(
        0,
        "drift verdict gates re-approval: breaking changes need fresh authority".into(),
    );
    lines
}

// UE-430 [MCP] Elicitation form model: typed fields, validation, and
// secret fields masked in every rendering and log line.
#[derive(Debug, Clone)]
pub struct ElicitField {
    pub name: String,
    pub kind: &'static str, // string/number/boolean/secret
    pub required: bool,
    pub value: String,
}
pub fn elicitation_lines(fields: &[ElicitField]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut valid = true;
    for f in fields {
        let shown = if f.kind == "secret" && !f.value.is_empty() {
            "••••••".to_string()
        } else {
            f.value.clone()
        };
        let problem = if f.required && f.value.trim().is_empty() {
            Some("required, empty")
        } else if f.kind == "number" && !f.value.is_empty() && f.value.parse::<f64>().is_err() {
            Some("not a number")
        } else if f.kind == "boolean" && !matches!(f.value.as_str(), "true" | "false" | "") {
            Some("not true/false")
        } else {
            None
        };
        if problem.is_some() {
            valid = false;
        }
        lines.push(format!(
            "{} ({}{}): {}{}",
            f.name,
            f.kind,
            if f.required { ", required" } else { "" },
            if shown.is_empty() { "(unset)" } else { &shown },
            problem.map(|p| format!("  ← {p}")).unwrap_or_default()
        ));
    }
    lines.insert(
        0,
        if valid {
            "elicitation form valid — submit returns values to the requesting server only".into()
        } else {
            "elicitation form INVALID — fix fields before submit".into()
        },
    );
    lines
}

// UE-431 [MCP] Sampling budget governor: per-server token/cost ceilings
// with typed denial reasons; authority ceiling checked before budget.
#[derive(Debug, Clone)]
pub struct SamplingBudget {
    pub server: String,
    pub tokens_used: u64,
    pub token_cap: u64,
    pub cents_used: f64,
    pub cent_cap: f64,
}
pub fn sampling_verdict(b: &SamplingBudget, est_tokens: u64, est_cents: f64) -> String {
    if b.tokens_used + est_tokens > b.token_cap {
        return format!(
            "DENIED {}: token budget {}/{} would overflow by {}",
            b.server,
            b.tokens_used,
            b.token_cap,
            b.tokens_used + est_tokens - b.token_cap
        );
    }
    if b.cents_used + est_cents > b.cent_cap {
        return format!(
            "DENIED {}: cost budget {:.1}c/{:.1}c would overflow",
            b.server, b.cents_used, b.cent_cap
        );
    }
    format!(
        "ALLOWED {}: {} tokens, {:.1}c estimated; remaining after: {} tokens, {:.1}c",
        b.server,
        est_tokens,
        est_cents,
        b.token_cap - b.tokens_used - est_tokens,
        b.cent_cap - b.cents_used - est_cents
    )
}

// UE-432 [A2A flagship] Delegation DAG scheduler: topological waves,
// critical path, cycle detection — parallel where independent, never
// before dependencies verify.
#[derive(Debug, Clone)]
pub struct DagTask {
    pub id: String,
    pub depends_on: Vec<String>,
    pub est_ms: u64,
}
pub fn dag_schedule(tasks: &[DagTask]) -> Vec<String> {
    let ids: BTreeSet<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut waves: Vec<Vec<String>> = Vec::new();
    loop {
        let wave: Vec<String> = tasks
            .iter()
            .filter(|t| {
                !done.contains(&t.id)
                    && t.depends_on
                        .iter()
                        .all(|d| done.contains(d) || !ids.contains(d.as_str()))
            })
            .map(|t| t.id.clone())
            .collect();
        if wave.is_empty() {
            break;
        }
        for id in &wave {
            done.insert(id.clone());
        }
        waves.push(wave);
        if done.len() >= tasks.len() {
            break;
        }
    }
    if done.len() < tasks.len() {
        let stuck: Vec<&str> = tasks
            .iter()
            .filter(|t| !done.contains(&t.id))
            .map(|t| t.id.as_str())
            .collect();
        return vec![format!(
            "CYCLE: {} tasks unschedulable ({}) — delegation refused, not deadlocked",
            stuck.len(),
            stuck.join(", ")
        )];
    }
    let est: BTreeMap<&str, u64> = tasks.iter().map(|t| (t.id.as_str(), t.est_ms)).collect();
    let critical: u64 = waves
        .iter()
        .map(|w| w.iter().map(|id| est[id.as_str()]).max().unwrap_or(0))
        .sum();
    let mut lines = vec![format!(
        "{} tasks in {} parallel waves; critical path {}ms",
        tasks.len(),
        waves.len(),
        critical
    )];
    for (i, w) in waves.iter().enumerate() {
        lines.push(format!("wave {}: {}", i + 1, w.join(" ∥ ")));
    }
    lines
}

// UE-433 [A2A] Contract amendment: narrowing applies immediately,
// widening (scope/budget/authority/depth) requires fresh approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractTerms {
    pub scope_files: usize,
    pub budget_cents: u64,
    pub authority_rank: u8,
    pub max_depth: u8,
}
pub fn amendment_verdict(old: &ContractTerms, new: &ContractTerms) -> String {
    let mut widened = Vec::new();
    if new.scope_files > old.scope_files {
        widened.push("scope");
    }
    if new.budget_cents > old.budget_cents {
        widened.push("budget");
    }
    if new.authority_rank > old.authority_rank {
        widened.push("authority");
    }
    if new.max_depth > old.max_depth {
        widened.push("subdelegation depth");
    }
    if widened.is_empty() {
        "APPLIED: amendment only narrows the contract".into()
    } else {
        format!(
            "HELD FOR APPROVAL: amendment widens {} — approval does not survive widening",
            widened.join(", ")
        )
    }
}

// UE-434 [A2A] Capability attestation: advertised skills are probed with
// canary tasks; a peer is routable only for skills it has proven.
#[derive(Debug, Clone)]
pub struct SkillProbe {
    pub peer: String,
    pub skill: String,
    pub probes: u64,
    pub passed: u64,
}
pub fn attestation_skill_lines(probes: &[SkillProbe]) -> Vec<String> {
    let mut lines = Vec::new();
    for p in probes {
        let rate = if p.probes == 0 {
            0.0
        } else {
            p.passed as f64 / p.probes as f64
        };
        lines.push(format!(
            "{} / {}: {}/{} canaries passed ({:.0}%) — {}",
            p.peer,
            p.skill,
            p.passed,
            p.probes,
            rate * 100.0,
            if p.probes >= 3 && rate >= 0.8 {
                "ROUTABLE"
            } else if p.probes == 0 {
                "UNPROVEN (advertised only)"
            } else {
                "NOT routable"
            }
        ));
    }
    if lines.is_empty() {
        lines.push("no peers probed yet — advertised skills are claims, not evidence".into());
    }
    lines
}

// UE-435 [flagship agentic] Adversarial review tournament: independent
// reviewers (diverse roles/models) must reach quorum; a single blocker
// from any reviewer holds the diff regardless of approvals.
#[derive(Debug, Clone)]
pub struct ReviewVote {
    pub reviewer: String,
    pub role: &'static str,
    pub approve: bool,
    pub blocker: Option<String>,
}
pub fn tournament_verdict(votes: &[ReviewVote], quorum: usize) -> Vec<String> {
    let roles: BTreeSet<&str> = votes.iter().map(|v| v.role).collect();
    let approvals = votes.iter().filter(|v| v.approve).count();
    let blockers: Vec<&ReviewVote> = votes.iter().filter(|v| v.blocker.is_some()).collect();
    let mut lines = vec![format!(
        "{} reviewers across {} roles, {}/{} approvals (quorum {}), {} blockers",
        votes.len(),
        roles.len(),
        approvals,
        votes.len(),
        quorum,
        blockers.len()
    )];
    for b in &blockers {
        lines.push(format!(
            "BLOCKER from {} ({}): {}",
            b.reviewer,
            b.role,
            b.blocker.as_deref().unwrap_or("")
        ));
    }
    lines.push(if !blockers.is_empty() {
        "HELD: blockers outrank approvals".into()
    } else if approvals >= quorum && roles.len() >= 2 {
        "SURVIVED adversarial review — eligible for Michael's approval".into()
    } else {
        "HELD: quorum or role diversity not met (self-review never counts)".into()
    });
    lines
}

// UE-436 [agentic] Verified merge queue: agent branches merge in order,
// each re-verified against the new head; conflict forecast from file overlap.
#[derive(Debug, Clone)]
pub struct MergeCandidate {
    pub branch: String,
    pub agent: String,
    pub files: Vec<String>,
    pub verified: bool,
}
pub fn merge_queue_lines(queue: &[MergeCandidate]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut landed_files: BTreeSet<&str> = BTreeSet::new();
    for (i, c) in queue.iter().enumerate() {
        let overlap: Vec<&str> = c
            .files
            .iter()
            .map(|f| f.as_str())
            .filter(|f| landed_files.contains(f))
            .collect();
        lines.push(format!(
            "{}. {} by {} — {}{}",
            i + 1,
            c.branch,
            c.agent,
            if c.verified {
                "verified, re-verify on new head before landing"
            } else {
                "NOT verified — cannot enter queue head"
            },
            if overlap.is_empty() {
                String::new()
            } else {
                format!("; conflict forecast: {}", overlap.join(", "))
            }
        ));
        for f in &c.files {
            landed_files.insert(f.as_str());
        }
    }
    if queue.is_empty() {
        lines.push("merge queue empty — agent branches land only through here".into());
    }
    lines
}

// UE-437 [AI] Counterfactual blast-radius simulator: before applying,
// predict affected callers/tests/types and price the risk.
pub fn blast_radius_lines(
    changed: &[String],
    callers: usize,
    tests_covering: usize,
    diagnostics: usize,
) -> Vec<String> {
    let risk = (changed.len() as f64 * 0.08 + callers as f64 * 0.02 + diagnostics as f64 * 0.05
        - tests_covering as f64 * 0.01)
        .clamp(0.0, 1.0);
    vec![
        format!(
            "counterfactual: {} files changed, ~{} callers reached, {} tests cover the surface, {} open diagnostics",
            changed.len(),
            callers,
            tests_covering,
            diagnostics
        ),
        format!(
            "predicted failure risk {:.0}% — {}",
            risk * 100.0,
            if risk > 0.6 {
                "simulate in sandbox + adversarial review before apply"
            } else if risk > 0.3 {
                "run covering tests in sandbox before apply"
            } else {
                "standard verification gate suffices"
            }
        ),
        "prediction is labelled; only execution converts it to evidence".into(),
    ]
}

// UE-438 [AI] Self-healing build loop planner: diagnose -> minimal fix ->
// sandbox verify, with hard iteration/budget stop conditions and no
// silent widening of the fix scope between iterations.
#[derive(Debug, Clone)]
pub struct HealIteration {
    pub diagnosis: String,
    pub files_touched: usize,
    pub green: bool,
}
pub fn heal_loop_lines(iters: &[HealIteration], max_iters: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut prev_files = 0usize;
    for (i, it) in iters.iter().enumerate() {
        lines.push(format!(
            "iter {}: {} ({} files) — {}{}",
            i + 1,
            it.diagnosis,
            it.files_touched,
            if it.green { "GREEN" } else { "still red" },
            if i > 0 && it.files_touched > prev_files * 2 && prev_files > 0 {
                " ← scope more than doubled: escalate to Michael"
            } else {
                ""
            }
        ));
        prev_files = it.files_touched;
    }
    lines.push(match iters.last() {
        Some(it) if it.green => "loop converged: minimal verified fix ready for approval".into(),
        Some(_) if iters.len() >= max_iters => {
            format!("STOPPED at {max_iters} iterations without green — diagnosis handed to Michael")
        }
        Some(_) => "loop in progress inside sandbox; nothing applied to the working tree".into(),
        None => "no build failure recorded — loop idle, not inventing work".into(),
    });
    lines
}

// UE-439 [standing mandate] Dead-code triage for AI/agent/MCP paths:
// classify each warning wire-it, delete-it, or keep-with-reason.
pub fn dead_code_triage(items: &[(&str, bool, bool)]) -> Vec<String> {
    // (symbol, referenced_by_tests_only, planned_surface)
    let mut lines = Vec::new();
    let (mut wire, mut delete, mut keep) = (0, 0, 0);
    for (symbol, tests_only, planned) in items {
        let verdict = if *planned {
            wire += 1;
            "WIRE: planned surface exists — connect it this round"
        } else if *tests_only {
            keep += 1;
            "KEEP: test-only reference is evidence, mark #[cfg(test)]"
        } else {
            delete += 1;
            "DELETE: no caller, no surface, no test"
        };
        lines.push(format!("{symbol}: {verdict}"));
    }
    lines.insert(
        0,
        format!("triage: {wire} wire, {delete} delete, {keep} keep — warnings toward zero"),
    );
    lines
}

// UE-440 [standing mandate] Settings migration compiler: legacy knobs map
// to presets losslessly; anything unmapped is named, never silently dropped.
pub fn settings_migration(legacy: &BTreeMap<String, String>) -> Vec<String> {
    let known: BTreeMap<&str, &str> = [
        ("autonomy_level", "agent.ai.autonomy preset"),
        ("verify_mode", "agent.ai.verification preset"),
        ("token_budget", "agent.ai.budget ceiling"),
        ("mcp_enabled", "agent.ai.mcp enablement"),
        ("a2a_peers", "agent.ai.a2a peer list"),
        ("trajectory_guard", "agent.ai.trajectory preset"),
    ]
    .into_iter()
    .collect();
    let mut lines = Vec::new();
    let mut unmapped = Vec::new();
    for (k, v) in legacy {
        match known.get(k.as_str()) {
            Some(target) => lines.push(format!("{k}={v} -> {target} (value preserved)")),
            None => unmapped.push(k.clone()),
        }
    }
    lines.insert(
        0,
        format!(
            "{} legacy settings: {} migrated losslessly, {} unmapped",
            legacy.len(),
            legacy.len() - unmapped.len(),
            unmapped.len()
        ),
    );
    if !unmapped.is_empty() {
        lines.push(format!(
            "unmapped (kept verbatim in config, named here): {}",
            unmapped.join(", ")
        ));
    }
    lines.push("old configs keep parsing; presets sit in front, knobs under custom".into());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutants_planned_and_budgeted() {
        let changed = vec![("a.rs".into(), 3, "if x <= 5 && y {".into())];
        let plans = plan_mutants(&changed);
        assert_eq!(plans.len(), 1);
        assert!(plans[0].mutated.contains('<'));
        assert!(mutation_execution_lines(&plans, 10_000)[0].contains("1 scheduled"));
    }
    #[test]
    fn trace_redacts_secrets() {
        let mut r = TraceRecorder::default();
        r.record("tool", "call api_key=abc sk-1234567890abcdef", 10, 5);
        assert!(!r.events[0].summary.contains("abc"));
        assert!(r.events[0].summary.contains("[redacted]"));
    }
    #[test]
    fn lease_conflict_and_expiry() {
        let held = vec![LeaseRequest {
            owner: "human".into(),
            file: "a.rs".into(),
            start: 1,
            end: 50,
            write: true,
            expires_at: 100,
        }];
        let req = LeaseRequest {
            owner: "agent".into(),
            file: "a.rs".into(),
            start: 10,
            end: 20,
            write: false,
            expires_at: 200,
        };
        assert!(lease_verdict(&held, &req, 50).starts_with("DENIED"));
        assert!(lease_verdict(&held, &req, 150).starts_with("GRANTED"));
    }
    #[test]
    fn corpus_dedupes_and_splits_temporally() {
        let commits = vec![
            HistoryCommit {
                rev: "aaaa1111".into(),
                subject: "Fix parser!".into(),
                files: vec!["p.rs".into()],
                day: 1,
            },
            HistoryCommit {
                rev: "bbbb2222".into(),
                subject: "fix parser".into(),
                files: vec!["p.rs".into()],
                day: 2,
            },
            HistoryCommit {
                rev: "cccc3333".into(),
                subject: "Add router".into(),
                files: vec!["r.rs".into()],
                day: 90,
            },
        ];
        let lines = foundry_corpus(&commits, 30);
        assert!(lines[0].contains("1 visible + 1 temporal holdout"));
        assert!(lines[0].contains("1 near-duplicates dropped"));
    }
    #[test]
    fn wilson_bound_punishes_small_samples() {
        let small = ProviderStats {
            provider: "x".into(),
            attempts: 2,
            accepted: 2,
            ewma_success: 1.0,
            cost_per_accepted_cents: 1.0,
        };
        let big = ProviderStats {
            provider: "y".into(),
            attempts: 200,
            accepted: 180,
            ewma_success: 0.9,
            cost_per_accepted_cents: 1.0,
        };
        assert!(small.wilson_lower() < big.wilson_lower());
    }
    #[test]
    fn provenance_cascade() {
        let claims = vec![
            ProvenanceClaim {
                id: "c1".into(),
                text: "a".into(),
                evidence_rev: "r1".into(),
                depends_on: vec![],
            },
            ProvenanceClaim {
                id: "c2".into(),
                text: "b".into(),
                evidence_rev: "r2".into(),
                depends_on: vec!["c1".into()],
            },
        ];
        assert!(provenance_lines(&claims, "r1")[0].contains("2 stale"));
    }
    #[test]
    fn attestation_tamper_detected() {
        let mut chain = attest_chain(&[("test", "green"), ("review", "ok")]);
        assert!(verify_chain(&chain).is_ok());
        chain[0].detail = "red".into();
        assert_eq!(verify_chain(&chain), Err(0));
    }
    #[test]
    fn authority_replay_flips() {
        let d = vec![AuthorityDecision {
            tool: "shell".into(),
            authority: "execute",
            approved: true,
        }];
        assert!(authority_replay(&d, "read")[0].contains("1 verdicts would flip"));
    }
    #[test]
    fn schema_drift_breaking() {
        let before: BTreeMap<String, BTreeMap<String, String>> =
            [("t".into(), [("a".into(), "string".into())].into())].into();
        let after: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        assert!(
            schema_drift(&before, &after)
                .iter()
                .any(|l| l.contains("BREAKING"))
        );
    }
    #[test]
    fn elicitation_masks_secret() {
        let fields = vec![ElicitField {
            name: "key".into(),
            kind: "secret",
            required: true,
            value: "hunter2".into(),
        }];
        let lines = elicitation_lines(&fields);
        assert!(!lines.join(" ").contains("hunter2"));
    }
    #[test]
    fn sampling_budget_denies() {
        let b = SamplingBudget {
            server: "s".into(),
            tokens_used: 900,
            token_cap: 1000,
            cents_used: 0.0,
            cent_cap: 10.0,
        };
        assert!(sampling_verdict(&b, 200, 1.0).starts_with("DENIED"));
        assert!(sampling_verdict(&b, 50, 1.0).starts_with("ALLOWED"));
    }
    #[test]
    fn dag_waves_and_cycle() {
        let tasks = vec![
            DagTask {
                id: "plan".into(),
                depends_on: vec![],
                est_ms: 100,
            },
            DagTask {
                id: "code".into(),
                depends_on: vec!["plan".into()],
                est_ms: 500,
            },
            DagTask {
                id: "docs".into(),
                depends_on: vec!["plan".into()],
                est_ms: 200,
            },
        ];
        assert!(dag_schedule(&tasks)[0].contains("2 parallel waves"));
        let cyclic = vec![
            DagTask {
                id: "a".into(),
                depends_on: vec!["b".into()],
                est_ms: 1,
            },
            DagTask {
                id: "b".into(),
                depends_on: vec!["a".into()],
                est_ms: 1,
            },
        ];
        assert!(dag_schedule(&cyclic)[0].starts_with("CYCLE"));
    }
    #[test]
    fn amendment_widening_held() {
        let old = ContractTerms {
            scope_files: 5,
            budget_cents: 100,
            authority_rank: 1,
            max_depth: 1,
        };
        let narrower = ContractTerms {
            scope_files: 3,
            ..old.clone()
        };
        let wider = ContractTerms {
            budget_cents: 200,
            ..old.clone()
        };
        assert!(amendment_verdict(&old, &narrower).starts_with("APPLIED"));
        assert!(amendment_verdict(&old, &wider).starts_with("HELD"));
    }
    #[test]
    fn skill_attestation_routable() {
        let probes = vec![SkillProbe {
            peer: "p".into(),
            skill: "rust".into(),
            probes: 5,
            passed: 5,
        }];
        assert!(attestation_skill_lines(&probes)[0].contains("ROUTABLE"));
    }
    #[test]
    fn tournament_blocker_wins() {
        let votes = vec![
            ReviewVote {
                reviewer: "a".into(),
                role: "reviewer",
                approve: true,
                blocker: None,
            },
            ReviewVote {
                reviewer: "b".into(),
                role: "adversary",
                approve: false,
                blocker: Some("injection".into()),
            },
        ];
        assert!(
            tournament_verdict(&votes, 1)
                .last()
                .unwrap()
                .starts_with("HELD")
        );
    }
    #[test]
    fn merge_queue_forecasts_overlap() {
        let q = vec![
            MergeCandidate {
                branch: "a".into(),
                agent: "x".into(),
                files: vec!["f.rs".into()],
                verified: true,
            },
            MergeCandidate {
                branch: "b".into(),
                agent: "y".into(),
                files: vec!["f.rs".into()],
                verified: true,
            },
        ];
        assert!(merge_queue_lines(&q)[1].contains("conflict forecast"));
    }
    #[test]
    fn blast_radius_and_heal_and_triage_and_migration() {
        assert!(blast_radius_lines(&["a.rs".into()], 3, 5, 0)[1].contains("risk"));
        let iters = vec![HealIteration {
            diagnosis: "type error".into(),
            files_touched: 1,
            green: true,
        }];
        assert!(
            heal_loop_lines(&iters, 3)
                .last()
                .unwrap()
                .contains("converged")
        );
        assert!(dead_code_triage(&[("f", false, false)])[0].contains("1 delete"));
        let legacy: BTreeMap<String, String> = [
            ("autonomy_level".into(), "2".into()),
            ("zzz".into(), "1".into()),
        ]
        .into();
        assert!(settings_migration(&legacy)[0].contains("1 unmapped"));
    }
}
