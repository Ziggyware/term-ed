//! UE round 31 (UE-601..UE-620): AI improvements only.
//! Decipher spectrum/boundary analysis computed live from the buffer,
//! plus continuity spines: trajectory stall-clock integrity, context
//! staleness, PatchProof completeness, escalation regret, authority
//! attenuation, contract burn, stale-plan rebase, MCP idempotency /
//! elicitation / server auth, A2A lifecycle and artifact provenance,
//! edit leases, memory governance, counterfactual simulation, spec
//! mining, warning ratchet, preset conflicts.
//! AI proposes; these machines validate, bound, price and gate.
//! Nothing auto-applies, writes or releases silently.

use std::collections::{BTreeMap, BTreeSet};

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

// UE-601 [flagship decipher] Rank-k spectrum with deflation energy.
// The sparse structure tensor's singular spectrum, computed live:
// how much structure each rank carries, where the knee is, and how
// much residual deflation leaves behind. Never densified.
pub fn decipher_spectrum_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![
            "decipher rank-k spectrum: no buffer content to analyze yet".into(),
            "  open a file; the sparse tensor spectrum computes from live content".into(),
        ];
    }
    let spectrum = super::ai_decipher::singular_spectrum(text, 12);
    let total: f64 = spectrum.iter().map(|v| (*v as f64) * (*v as f64)).sum();
    let mut lines = vec![format!(
        "decipher rank-k spectrum: {} rank(s), total energy {total:.4}",
        spectrum.len()
    )];
    let mut cumulative = 0.0f64;
    for (i, v) in spectrum.iter().enumerate() {
        let share = if total > 0.0 {
            (*v as f64) * (*v as f64) / total
        } else {
            0.0
        };
        cumulative += share;
        let bar = "#".repeat((share * 40.0).round() as usize);
        lines.push(format!(
            "  rank {:>2}: sigma {v:.4}  energy {:>5.1}%  cumulative {:>5.1}%  {bar}",
            i + 1,
            share * 100.0,
            cumulative * 100.0
        ));
    }
    let knee = spectrum
        .windows(2)
        .position(|w| w[0] > 0.0 && (w[1] / w[0]) < 0.5)
        .map(|i| i + 1);
    match knee {
        Some(k) => lines.push(format!(
            "  knee at rank {k}: structure is effectively rank-{k}; deflation beyond it chases noise"
        )),
        None => lines.push(
            "  no sharp knee: structure is genuinely high-rank; keep deflating".into(),
        ),
    }
    lines.push(format!(
        "  residual after {} rank(s): {:.1}% of energy unexplained",
        spectrum.len(),
        (1.0 - cumulative) * 100.0
    ));
    lines
}

// UE-602 [decipher] Semantic boundary confidence map.
// Entropy change-points with per-boundary confidence, computed live:
// where meaning actually turns, and how sure the decipher is.
pub fn decipher_boundary_lines(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return vec![
            "decipher semantic boundaries: no buffer content to analyze yet".into(),
            "  open a file; entropy change-points compute from live content".into(),
        ];
    }
    let curve = super::ai_decipher::entropy_curve(text, 20);
    let points = super::ai_decipher::entropy_change_points(text, 20, 0.35);
    let mut lines = vec![format!(
        "decipher semantic boundaries: {} window(s), {} change-point(s)",
        curve.len(),
        points.len()
    )];
    let values: Vec<f64> = curve.iter().map(|(_, e, _)| *e).collect();
    lines.push(format!(
        "  entropy curve: {}",
        super::ai_decipher::sparkline(&values)
    ));
    for p in points.iter().take(24) {
        let conf = curve
            .iter()
            .min_by_key(|(line, _, _)| line.abs_diff(*p))
            .map(|(_, _, c)| *c)
            .unwrap_or(0.0);
        lines.push(format!(
            "  boundary at line {}: |delta-entropy| {conf:.3}{}",
            p + 1,
            if conf >= 0.35 {
                "  (strong turn)"
            } else if conf >= 0.15 {
                "  (probable turn)"
            } else {
                "  (weak signal)"
            }
        ));
    }
    if points.is_empty() {
        lines.push("  no boundary clears the threshold: one continuous meaning region".into());
    }
    lines
}

// UE-603 [flagship RP-05] Trajectory Stall-Clock Integrity (RP-05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StallClock {
    pub agent: String,
    pub heartbeat_resets_stall: bool,
    pub tool_only_stream_counts_progress: bool,
    pub cold_start_false_stall: bool,
    pub stall_threshold_ms: u64,
    pub task_deadline_ms: u64,
    pub paused_for_approval_ms: u64,
    pub approval_pause_excluded: bool,
}
pub fn stall_clock_lines(records: &[StallClock]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "trajectory stall-clock integrity: no records recovered yet".into(),
            "  progress resets the clock; heartbeat never does".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.agent) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.agent) && !seen.insert(r.agent.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.agent
            ));
        }
        if r.heartbeat_resets_stall {
            violations += 1;
            record_violations += 1;
            *classes.entry("HEARTBEAT RESETS STALL").or_insert(0) += 1;
            lines.push(format!("  HEARTBEAT RESETS STALL: {name} — synthetic heartbeat resets the stall clock; a dead agent looks alive forever", r.agent));
        }
        if !r.tool_only_stream_counts_progress {
            violations += 1;
            record_violations += 1;
            *classes.entry("TOOL-ONLY STREAM IGNORED").or_insert(0) += 1;
            lines.push(format!("  TOOL-ONLY STREAM IGNORED: {name} — tool-call-only stream does not count as progress; working agents get killed as stalled", r.agent));
        }
        if r.cold_start_false_stall {
            violations += 1;
            record_violations += 1;
            *classes.entry("COLD-START FALSE STALL").or_insert(0) += 1;
            lines.push(format!("  COLD-START FALSE STALL: {name} — cold start can trip a false stall before first progress", r.agent));
        }
        if r.stall_threshold_ms >= r.task_deadline_ms && r.task_deadline_ms > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALL NOT BEFORE DEADLINE").or_insert(0) += 1;
            lines.push(format!("  STALL NOT BEFORE DEADLINE: {name} — stall threshold {stall_threshold_ms}ms is not below task deadline {task_deadline_ms}ms; stall can never fire first", r.agent, r.stall_threshold_ms, r.task_deadline_ms));
        }
        if r.paused_for_approval_ms > 0 && !r.approval_pause_excluded {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL WAIT CHARGED").or_insert(0) += 1;
            lines.push(format!("  APPROVAL WAIT CHARGED: {name} — {paused_for_approval_ms}ms waiting on Michael counted against the agent", r.agent, r.paused_for_approval_ms));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — progress/heartbeat separated, stall clock honest",
                r.agent
            ));
        }
    }
    let verdict = if violations > 0 {
        "STALL CLOCK LYING"
    } else {
        "STALL CLOCK HONEST"
    };
    let mut out = vec![format!(
        "trajectory stall-clock integrity: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-604 [RP-02] Context-Pack Staleness Invalidation (RP-02).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextStaleness {
    pub pack: String,
    pub claims_linked_to_rev: bool,
    pub edit_invalidates: bool,
    pub stale_claims_in_prompt: u64,
    pub compression_provenance_kept: bool,
    pub branch_context_isolated: bool,
}
pub fn context_staleness_lines(records: &[ContextStaleness]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "context-pack staleness invalidation: no records recovered yet".into(),
            "  edits invalidate claims; stale context never prompts".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.pack) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.pack) && !seen.insert(r.pack.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.pack
            ));
        }
        if !r.claims_linked_to_rev {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNLINKED CLAIMS").or_insert(0) += 1;
            lines.push(format!("  UNLINKED CLAIMS: {name} — claims not linked to file revisions; staleness undetectable", r.pack));
        }
        if !r.edit_invalidates {
            violations += 1;
            record_violations += 1;
            *classes.entry("EDIT DOES NOT INVALIDATE").or_insert(0) += 1;
            lines.push(format!(
                "  EDIT DOES NOT INVALIDATE: {name} — edits do not invalidate dependent claims",
                r.pack
            ));
        }
        if r.stale_claims_in_prompt > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE CLAIMS PROMPTED").or_insert(0) += 1;
            lines.push(format!("  STALE CLAIMS PROMPTED: {name} — {stale_claims_in_prompt} stale claim(s) reached a prompt", r.pack, r.stale_claims_in_prompt));
        }
        if !r.compression_provenance_kept {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROVENANCE DROPPED").or_insert(0) += 1;
            lines.push(format!("  PROVENANCE DROPPED: {name} — compression dropped provenance links; claims unverifiable", r.pack));
        }
        if !r.branch_context_isolated {
            violations += 1;
            record_violations += 1;
            *classes.entry("BRANCH BLEED").or_insert(0) += 1;
            lines.push(format!(
                "  BRANCH BLEED: {name} — branch contexts share claims; one branch poisons another",
                r.pack
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — claims pinned to revisions, invalidation wired",
                r.pack
            ));
        }
    }
    let verdict = if violations > 0 {
        "STALE CONTEXT PROMPTING"
    } else {
        "CONTEXT FRESH"
    };
    let mut out = vec![format!(
        "context-pack staleness invalidation: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-605 [flagship RP-03] PatchProof Bundle Completeness Gate (RP-03).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofBundle {
    pub patch: String,
    pub requirement_trace: bool,
    pub regression_results: bool,
    pub property_tests: bool,
    pub mutation_results: bool,
    pub independent_reviewer: bool,
    pub self_review_only: bool,
    pub unresolved_assumptions: u64,
    pub assumptions_disclosed: bool,
}
pub fn proof_bundle_lines(records: &[ProofBundle]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "PatchProof bundle completeness: no records recovered yet".into(),
            "  no bundle, no merge; generated tests are not an oracle".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.patch) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.patch) && !seen.insert(r.patch.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.patch
            ));
        }
        if !r.requirement_trace {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO REQUIREMENT TRACE").or_insert(0) += 1;
            lines.push(format!(
                "  NO REQUIREMENT TRACE: {name} — no requirement-to-test traceability in bundle",
                r.patch
            ));
        }
        if !r.regression_results {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO REGRESSION RESULTS").or_insert(0) += 1;
            lines.push(format!(
                "  NO REGRESSION RESULTS: {name} — regression results missing from bundle",
                r.patch
            ));
        }
        if !r.property_tests {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO PROPERTY TESTS").or_insert(0) += 1;
            lines.push(format!("  NO PROPERTY TESTS: {name} — no property tests; example tests alone cannot carry proof", r.patch));
        }
        if !r.mutation_results {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO MUTATION RESULTS").or_insert(0) += 1;
            lines.push(format!(
                "  NO MUTATION RESULTS: {name} — mutation results missing; test strength unproven",
                r.patch
            ));
        }
        if r.self_review_only || !r.independent_reviewer {
            violations += 1;
            record_violations += 1;
            *classes.entry("SELF-REVIEW ONLY").or_insert(0) += 1;
            lines.push(format!("  SELF-REVIEW ONLY: {name} — reviewer is not independent; generated tests are not an oracle", r.patch));
        }
        if r.unresolved_assumptions > 0 && !r.assumptions_disclosed {
            violations += 1;
            record_violations += 1;
            *classes.entry("HIDDEN ASSUMPTIONS").or_insert(0) += 1;
            lines.push(format!("  HIDDEN ASSUMPTIONS: {name} — {unresolved_assumptions} unresolved assumption(s) undisclosed", r.patch, r.unresolved_assumptions));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — bundle complete with independent review",
                r.patch
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROOF INCOMPLETE"
    } else {
        "PROOF COMPLETE"
    };
    let mut out = vec![format!(
        "PatchProof bundle completeness: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-606 [RP-01] Autonomy Escalation Regret Calibration (RP-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscalationRegret {
    pub route: String,
    pub agentless_baseline_run: bool,
    pub escalations: u64,
    pub escalations_justified: u64,
    pub cost_per_accepted_cents: u64,
    pub equal_budgets: bool,
    pub regret_logged: bool,
}
pub fn escalation_regret_lines(records: &[EscalationRegret]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "autonomy escalation regret calibration: no records recovered yet".into(),
            "  was an agent necessary? always answerable".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.route) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.route) && !seen.insert(r.route.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.route
            ));
        }
        if !r.agentless_baseline_run {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO AGENTLESS BASELINE").or_insert(0) += 1;
            lines.push(format!("  NO AGENTLESS BASELINE: {name} — no Agentless baseline; agent necessity unanswerable", r.route));
        }
        if r.escalations > r.escalations_justified {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNJUSTIFIED ESCALATION").or_insert(0) += 1;
            lines.push(format!("  UNJUSTIFIED ESCALATION: {name} — {escalations} escalation(s), only {escalations_justified} justified by outcome", r.route, r.escalations, r.escalations_justified));
        }
        if !r.equal_budgets {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNEQUAL BUDGETS").or_insert(0) += 1;
            lines.push(format!(
                "  UNEQUAL BUDGETS: {name} — modes compared at unequal budgets; regret is fiction",
                r.route
            ));
        }
        if !r.regret_logged {
            violations += 1;
            record_violations += 1;
            *classes.entry("REGRET UNLOGGED").or_insert(0) += 1;
            lines.push(format!(
                "  REGRET UNLOGGED: {name} — regret not logged; router cannot learn",
                r.route
            ));
        }
        if r.cost_per_accepted_cents == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("COST UNMEASURED").or_insert(0) += 1;
            lines.push(format!(
                "  COST UNMEASURED: {name} — cost per human-accepted artifact unmeasured",
                r.route
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — escalation calibrated against measured regret",
                r.route
            ));
        }
    }
    let verdict = if violations > 0 {
        "ROUTER UNCALIBRATED"
    } else {
        "ROUTER CALIBRATED"
    };
    let mut out = vec![format!(
        "autonomy escalation regret calibration: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-607 [flagship RP-06] Delegation Authority Attenuation (RP-06).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorityAttenuation {
    pub delegation: String,
    pub child_exceeds_parent: bool,
    pub payment_authority_delegated: bool,
    pub retrieved_text_trusted: bool,
    pub approval_survives_delegation: bool,
    pub decision_log_complete: bool,
    pub scoped_secrets: bool,
}
pub fn authority_attenuation_lines(records: &[AuthorityAttenuation]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "delegation authority attenuation: no records recovered yet".into(),
            "  authority only narrows down the chain, never widens".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.delegation) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.delegation) && !seen.insert(r.delegation.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.delegation
            ));
        }
        if r.child_exceeds_parent {
            violations += 1;
            record_violations += 1;
            *classes.entry("CHILD EXCEEDS PARENT").or_insert(0) += 1;
            lines.push(format!("  CHILD EXCEEDS PARENT: {name} — child authority exceeds parent; delegation minted power", r.delegation));
        }
        if r.payment_authority_delegated {
            violations += 1;
            record_violations += 1;
            *classes.entry("PAYMENT DELEGATED").or_insert(0) += 1;
            lines.push(format!(
                "  PAYMENT DELEGATED: {name} — payment authority delegated without fresh approval",
                r.delegation
            ));
        }
        if r.retrieved_text_trusted {
            violations += 1;
            record_violations += 1;
            *classes.entry("RETRIEVED TEXT TRUSTED").or_insert(0) += 1;
            lines.push(format!("  RETRIEVED TEXT TRUSTED: {name} — retrieved text treated as instruction, not untrusted data; prompt injection has a path", r.delegation));
        }
        if !r.approval_survives_delegation {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL LOST").or_insert(0) += 1;
            lines.push(format!("  APPROVAL LOST: {name} — approval does not survive delegation; scope silently resets", r.delegation));
        }
        if !r.decision_log_complete {
            violations += 1;
            record_violations += 1;
            *classes.entry("DECISIONS UNLOGGED").or_insert(0) += 1;
            lines.push(format!(
                "  DECISIONS UNLOGGED: {name} — authority decisions not fully logged",
                r.delegation
            ));
        }
        if !r.scoped_secrets {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSCOPED SECRETS").or_insert(0) += 1;
            lines.push(format!(
                "  UNSCOPED SECRETS: {name} — secrets not scoped to the delegation",
                r.delegation
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — authority attenuates; injection stays data",
                r.delegation
            ));
        }
    }
    let verdict = if violations > 0 {
        "AUTHORITY WIDENED"
    } else {
        "AUTHORITY ATTENUATED"
    };
    let mut out = vec![format!(
        "delegation authority attenuation: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-608 [RP-07] Delegation Contract Budget Burn (RP-07).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractBurn {
    pub contract: String,
    pub budget_cents: u64,
    pub spent_cents: u64,
    pub scope_files_touched: u64,
    pub scope_files_allowed: u64,
    pub subdelegation_depth: u64,
    pub subdelegation_limit: u64,
    pub rollback_ready: bool,
    pub evidence_before_accept: bool,
}
pub fn contract_burn_lines(records: &[ContractBurn]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "delegation contract budget burn: no records recovered yet".into(),
            "  budget, scope and subdelegation enforced by Overwatch".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.contract) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.contract) && !seen.insert(r.contract.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.contract
            ));
        }
        if r.spent_cents > r.budget_cents && r.budget_cents > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("BUDGET OVERRUN").or_insert(0) += 1;
            lines.push(format!("  BUDGET OVERRUN: {name} — spent {spent_cents}c over budget {budget_cents}c without stopping", r.contract, r.spent_cents, r.budget_cents));
        }
        if r.scope_files_touched > r.scope_files_allowed {
            violations += 1;
            record_violations += 1;
            *classes.entry("SCOPE CREEP").or_insert(0) += 1;
            lines.push(format!("  SCOPE CREEP: {name} — touched {scope_files_touched} file(s), contract allowed {scope_files_allowed}", r.contract, r.scope_files_touched, r.scope_files_allowed));
        }
        if r.subdelegation_depth > r.subdelegation_limit {
            violations += 1;
            record_violations += 1;
            *classes.entry("SUBDELEGATION OVERFLOW").or_insert(0) += 1;
            lines.push(format!("  SUBDELEGATION OVERFLOW: {name} — depth {subdelegation_depth} exceeds limit {subdelegation_limit}", r.contract, r.subdelegation_depth, r.subdelegation_limit));
        }
        if !r.rollback_ready {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO ROLLBACK").or_insert(0) += 1;
            lines.push(format!(
                "  NO ROLLBACK: {name} — no rollback path proven before work started",
                r.contract
            ));
        }
        if !r.evidence_before_accept {
            violations += 1;
            record_violations += 1;
            *classes.entry("ACCEPTED WITHOUT EVIDENCE").or_insert(0) += 1;
            lines.push(format!("  ACCEPTED WITHOUT EVIDENCE: {name} — acceptance possible before evidence bundle exists", r.contract));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — contract enforced; burn visible before exhaustion",
                r.contract
            ));
        }
    }
    let verdict = if violations > 0 {
        "CONTRACT BREACHED"
    } else {
        "CONTRACT HELD"
    };
    let mut out = vec![format!(
        "delegation contract budget burn: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-609 [RP-08] Dual-Control Stale-Plan Rebase (RP-08).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StalePlan {
    pub plan: String,
    pub base_rev_current: bool,
    pub human_edits_since_plan: u64,
    pub replanned: bool,
    pub approval_diff_scoped: bool,
    pub ownership_conflicts: u64,
    pub optimistic_concurrency: bool,
}
pub fn stale_plan_lines(records: &[StalePlan]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "dual-control stale-plan rebase: no records recovered yet".into(),
            "  human edits rebase the plan; approvals bind to one diff".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.plan) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.plan) && !seen.insert(r.plan.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.plan
            ));
        }
        if !r.base_rev_current && !r.replanned {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE BASE").or_insert(0) += 1;
            lines.push(format!(
                "  STALE BASE: {name} — plan base revision moved and no replan happened",
                r.plan
            ));
        }
        if r.human_edits_since_plan > 0 && !r.replanned {
            violations += 1;
            record_violations += 1;
            *classes.entry("HUMAN EDITS IGNORED").or_insert(0) += 1;
            lines.push(format!("  HUMAN EDITS IGNORED: {name} — {human_edits_since_plan} human edit(s) since plan, agent still executing the old intent", r.plan, r.human_edits_since_plan));
        }
        if !r.approval_diff_scoped {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL UNSCOPED").or_insert(0) += 1;
            lines.push(format!(
                "  APPROVAL UNSCOPED: {name} — approval not scoped to the exact diff",
                r.plan
            ));
        }
        if r.ownership_conflicts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("OWNERSHIP CONFLICT").or_insert(0) += 1;
            lines.push(format!("  OWNERSHIP CONFLICT: {name} — {ownership_conflicts} file ownership conflict(s) unresolved", r.plan, r.ownership_conflicts));
        }
        if !r.optimistic_concurrency {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CONCURRENCY CHECK").or_insert(0) += 1;
            lines.push(format!("  NO CONCURRENCY CHECK: {name} — writes lack optimistic-concurrency guard; last writer wins silently", r.plan));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — plan rebases on human edits; approval diff-scoped",
                r.plan
            ));
        }
    }
    let verdict = if violations > 0 {
        "STALE PLAN EXECUTING"
    } else {
        "PLAN CURRENT"
    };
    let mut out = vec![format!(
        "dual-control stale-plan rebase: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-610 [flagship MCP] Tool-Call Idempotency and Cache Safety.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpIdempotency {
    pub tool: String,
    pub idempotency_key_sent: bool,
    pub retries: u64,
    pub duplicate_effects: u64,
    pub cache_key_includes_authority: bool,
    pub write_cached: bool,
    pub cancellation_propagated: bool,
}
pub fn mcp_idempotency_lines(records: &[McpIdempotency]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "MCP tool-call idempotency and cache safety: no records recovered yet".into(),
            "  retries never double-apply; cache keys carry authority".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.tool) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.tool) && !seen.insert(r.tool.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.tool
            ));
        }
        if r.retries > 0 && !r.idempotency_key_sent {
            violations += 1;
            record_violations += 1;
            *classes.entry("RETRY WITHOUT KEY").or_insert(0) += 1;
            lines.push(format!("  RETRY WITHOUT KEY: {name} — {retries} retr(ies) with no idempotency key; effects may double-apply", r.tool, r.retries));
        }
        if r.duplicate_effects > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE EFFECTS").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE EFFECTS: {name} — {duplicate_effects} duplicate effect(s) observed",
                r.tool, r.duplicate_effects
            ));
        }
        if !r.cache_key_includes_authority {
            violations += 1;
            record_violations += 1;
            *classes.entry("CACHE CROSSES AUTHORITY").or_insert(0) += 1;
            lines.push(format!("  CACHE CROSSES AUTHORITY: {name} — cache key ignores authority; one scope reads another's result", r.tool));
        }
        if r.write_cached {
            violations += 1;
            record_violations += 1;
            *classes.entry("WRITE CACHED").or_insert(0) += 1;
            lines.push(format!(
                "  WRITE CACHED: {name} — write tool result cached as if it were a read",
                r.tool
            ));
        }
        if !r.cancellation_propagated {
            violations += 1;
            record_violations += 1;
            *classes.entry("CANCEL NOT PROPAGATED").or_insert(0) += 1;
            lines.push(format!("  CANCEL NOT PROPAGATED: {name} — cancellation does not reach the server; work continues unseen", r.tool));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — idempotent retries, authority-keyed cache",
                r.tool
            ));
        }
    }
    let verdict = if violations > 0 {
        "DOUBLE-APPLY RISK"
    } else {
        "IDEMPOTENT"
    };
    let mut out = vec![format!(
        "MCP tool-call idempotency and cache safety: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-611 [MCP] Elicitation Consent Rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpElicitation {
    pub server: String,
    pub rendered_native: bool,
    pub schema_validated: bool,
    pub secrets_requested: bool,
    pub decline_honored: bool,
    pub timeout_default_safe: bool,
}
pub fn mcp_elicitation_lines(records: &[McpElicitation]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "MCP elicitation consent rendering: no records recovered yet".into(),
            "  server asks, Michael decides; forms render natively both surfaces".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.server) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.server) && !seen.insert(r.server.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.server
            ));
        }
        if !r.rendered_native {
            violations += 1;
            record_violations += 1;
            *classes.entry("NOT NATIVE").or_insert(0) += 1;
            lines.push(format!("  NOT NATIVE: {name} — elicitation not rendered natively; raw payload shown to Michael", r.server));
        }
        if !r.schema_validated {
            violations += 1;
            record_violations += 1;
            *classes.entry("SCHEMA UNVALIDATED").or_insert(0) += 1;
            lines.push(format!(
                "  SCHEMA UNVALIDATED: {name} — elicitation schema unvalidated before rendering",
                r.server
            ));
        }
        if r.secrets_requested {
            violations += 1;
            record_violations += 1;
            *classes.entry("SECRETS SOLICITED").or_insert(0) += 1;
            lines.push(format!(
                "  SECRETS SOLICITED: {name} — server solicited secrets via elicitation",
                r.server
            ));
        }
        if !r.decline_honored {
            violations += 1;
            record_violations += 1;
            *classes.entry("DECLINE IGNORED").or_insert(0) += 1;
            lines.push(format!(
                "  DECLINE IGNORED: {name} — decline not honored; server proceeded anyway",
                r.server
            ));
        }
        if !r.timeout_default_safe {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSAFE TIMEOUT DEFAULT").or_insert(0) += 1;
            lines.push(format!("  UNSAFE TIMEOUT DEFAULT: {name} — elicitation timeout defaults to consent instead of decline", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — elicitation consented, schema-validated, both surfaces",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "ELICITATION UNSAFE"
    } else {
        "ELICITATION SAFE"
    };
    let mut out = vec![format!(
        "MCP elicitation consent rendering: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-612 [MCP] Server-Mode Auth Token Scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerAuth {
    pub endpoint: String,
    pub loopback_only: bool,
    pub token_required: bool,
    pub token_scoped: bool,
    pub write_tools_exposed: bool,
    pub write_requires_approval: bool,
    pub token_logged: bool,
}
pub fn mcp_server_auth_lines(records: &[McpServerAuth]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "MCP server-mode auth token scope: no records recovered yet".into(),
            "  loopback only, scoped token, editor tools never unauthenticated".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.endpoint) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.endpoint) && !seen.insert(r.endpoint.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.endpoint
            ));
        }
        if !r.loopback_only {
            violations += 1;
            record_violations += 1;
            *classes.entry("NOT LOOPBACK").or_insert(0) += 1;
            lines.push(format!(
                "  NOT LOOPBACK: {name} — MCP server reachable beyond loopback",
                r.endpoint
            ));
        }
        if !r.token_required {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO TOKEN").or_insert(0) += 1;
            lines.push(format!(
                "  NO TOKEN: {name} — editor tools callable without a token",
                r.endpoint
            ));
        }
        if !r.token_scoped {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSCOPED TOKEN").or_insert(0) += 1;
            lines.push(format!(
                "  UNSCOPED TOKEN: {name} — token grants every tool, not a scoped subset",
                r.endpoint
            ));
        }
        if r.write_tools_exposed && !r.write_requires_approval {
            violations += 1;
            record_violations += 1;
            *classes.entry("WRITE WITHOUT APPROVAL").or_insert(0) += 1;
            lines.push(format!(
                "  WRITE WITHOUT APPROVAL: {name} — write tools exposed without approval flow",
                r.endpoint
            ));
        }
        if r.token_logged {
            violations += 1;
            record_violations += 1;
            *classes.entry("TOKEN LOGGED").or_insert(0) += 1;
            lines.push(format!(
                "  TOKEN LOGGED: {name} — auth token written to logs",
                r.endpoint
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — server mode scoped and authenticated",
                r.endpoint
            ));
        }
    }
    let verdict = if violations > 0 {
        "SERVER EXPOSED"
    } else {
        "SERVER SCOPED"
    };
    let mut out = vec![format!(
        "MCP server-mode auth token scope: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-613 [flagship A2A] Task Lifecycle State-Machine Legality.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2aLifecycle {
    pub task: String,
    pub illegal_transitions: u64,
    pub terminal_resurrected: bool,
    pub input_required_answered: bool,
    pub cancel_acknowledged: bool,
    pub streaming_updates_ordered: bool,
}
pub fn a2a_lifecycle_lines(records: &[A2aLifecycle]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "A2A task lifecycle legality: no records recovered yet".into(),
            "  submitted, working, input-required, completed: no illegal jumps".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.task) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.task) && !seen.insert(r.task.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.task
            ));
        }
        if r.illegal_transitions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("ILLEGAL TRANSITIONS").or_insert(0) += 1;
            lines.push(format!("  ILLEGAL TRANSITIONS: {name} — {illegal_transitions} illegal state transition(s) accepted", r.task, r.illegal_transitions));
        }
        if r.terminal_resurrected {
            violations += 1;
            record_violations += 1;
            *classes.entry("TERMINAL RESURRECTED").or_insert(0) += 1;
            lines.push(format!("  TERMINAL RESURRECTED: {name} — task left a terminal state; completed work reopened silently", r.task));
        }
        if !r.input_required_answered {
            violations += 1;
            record_violations += 1;
            *classes.entry("INPUT UNANSWERED").or_insert(0) += 1;
            lines.push(format!(
                "  INPUT UNANSWERED: {name} — input-required state never surfaced for an answer",
                r.task
            ));
        }
        if !r.cancel_acknowledged {
            violations += 1;
            record_violations += 1;
            *classes.entry("CANCEL UNACKED").or_insert(0) += 1;
            lines.push(format!(
                "  CANCEL UNACKED: {name} — cancellation never acknowledged by peer",
                r.task
            ));
        }
        if !r.streaming_updates_ordered {
            violations += 1;
            record_violations += 1;
            *classes.entry("UPDATES UNORDERED").or_insert(0) += 1;
            lines.push(format!(
                "  UPDATES UNORDERED: {name} — streaming updates applied out of order",
                r.task
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — lifecycle legal; terminal states terminal",
                r.task
            ));
        }
    }
    let verdict = if violations > 0 {
        "ILLEGAL TRANSITIONS"
    } else {
        "LIFECYCLE LEGAL"
    };
    let mut out = vec![format!(
        "A2A task lifecycle legality: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-614 [A2A] Artifact Provenance Chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A2aArtifact {
    pub artifact: String,
    pub agent_named: bool,
    pub task_linked: bool,
    pub contract_linked: bool,
    pub verification_recorded: bool,
    pub hash_pinned: bool,
    pub merged_without_review: bool,
}
pub fn a2a_artifact_lines(records: &[A2aArtifact]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "A2A artifact provenance chain: no records recovered yet".into(),
            "  every artifact names its agent, task, contract and verification".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.artifact) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.artifact) && !seen.insert(r.artifact.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.artifact
            ));
        }
        if !r.agent_named {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS ARTIFACT").or_insert(0) += 1;
            lines.push(format!(
                "  ANONYMOUS ARTIFACT: {name} — producing agent unnamed",
                r.artifact
            ));
        }
        if !r.task_linked {
            violations += 1;
            record_violations += 1;
            *classes.entry("TASK UNLINKED").or_insert(0) += 1;
            lines.push(format!(
                "  TASK UNLINKED: {name} — artifact not linked to its task",
                r.artifact
            ));
        }
        if !r.contract_linked {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONTRACT UNLINKED").or_insert(0) += 1;
            lines.push(format!(
                "  CONTRACT UNLINKED: {name} — artifact not linked to its delegation contract",
                r.artifact
            ));
        }
        if !r.verification_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("VERIFICATION UNRECORDED").or_insert(0) += 1;
            lines.push(format!("  VERIFICATION UNRECORDED: {name} — no verification record travels with the artifact", r.artifact));
        }
        if !r.hash_pinned {
            violations += 1;
            record_violations += 1;
            *classes.entry("HASH UNPINNED").or_insert(0) += 1;
            lines.push(format!(
                "  HASH UNPINNED: {name} — artifact hash not pinned; content can swap after review",
                r.artifact
            ));
        }
        if r.merged_without_review {
            violations += 1;
            record_violations += 1;
            *classes.entry("MERGED UNREVIEWED").or_insert(0) += 1;
            lines.push(format!(
                "  MERGED UNREVIEWED: {name} — artifact merged without diff review",
                r.artifact
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — provenance complete from agent to artifact",
                r.artifact
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROVENANCE BROKEN"
    } else {
        "PROVENANCE COMPLETE"
    };
    let mut out = vec![format!(
        "A2A artifact provenance chain: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-615 [flagship agentic] Multi-Agent Edit Lease Conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditLease {
    pub region: String,
    pub overlapping_leases: u64,
    pub lease_expired_held: bool,
    pub human_region_leased: bool,
    pub transaction_undoable: bool,
    pub provenance_recorded: bool,
    pub conflict_surfaced: bool,
}
pub fn edit_lease_lines(records: &[EditLease]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "multi-agent edit lease conflicts: no records recovered yet".into(),
            "  concurrent agents, leased regions, merge through review".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.region) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.region) && !seen.insert(r.region.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.region
            ));
        }
        if r.overlapping_leases > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVERLAPPING LEASES").or_insert(0) += 1;
            lines.push(format!("  OVERLAPPING LEASES: {name} — {overlapping_leases} overlapping lease(s); agents editing the same region", r.region, r.overlapping_leases));
        }
        if r.lease_expired_held {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXPIRED LEASE HELD").or_insert(0) += 1;
            lines.push(format!("  EXPIRED LEASE HELD: {name} — expired lease still held; region locked by a dead agent", r.region));
        }
        if r.human_region_leased {
            violations += 1;
            record_violations += 1;
            *classes.entry("HUMAN REGION LEASED").or_insert(0) += 1;
            lines.push(format!(
                "  HUMAN REGION LEASED: {name} — agent leased the region Michael is editing",
                r.region
            ));
        }
        if !r.transaction_undoable {
            violations += 1;
            record_violations += 1;
            *classes.entry("NOT UNDOABLE").or_insert(0) += 1;
            lines.push(format!(
                "  NOT UNDOABLE: {name} — agent edit is not an undoable transaction",
                r.region
            ));
        }
        if !r.provenance_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROVENANCE MISSING").or_insert(0) += 1;
            lines.push(format!("  PROVENANCE MISSING: {name} — edit provenance (agent, why, verification) unrecorded", r.region));
        }
        if !r.conflict_surfaced {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONFLICT HIDDEN").or_insert(0) += 1;
            lines.push(format!(
                "  CONFLICT HIDDEN: {name} — merge conflict auto-resolved without surfacing",
                r.region
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — leases disjoint; every edit an undoable transaction",
                r.region
            ));
        }
    }
    let verdict = if violations > 0 {
        "LEASE CONFLICTS"
    } else {
        "LEASES CLEAN"
    };
    let mut out = vec![format!(
        "multi-agent edit lease conflicts: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-616 [agentic] Agent Memory Write Governance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryGovernance {
    pub memory: String,
    pub writes_reviewable: bool,
    pub secrets_stored: bool,
    pub hypotheses_labeled: bool,
    pub stale_entries: u64,
    pub user_editable: bool,
    pub cross_workspace_bleed: bool,
}
pub fn memory_governance_lines(records: &[MemoryGovernance]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "agent memory write governance: no records recovered yet".into(),
            "  decisions and conventions remembered; secrets and guesses never".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.memory) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.memory) && !seen.insert(r.memory.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.memory
            ));
        }
        if !r.writes_reviewable {
            violations += 1;
            record_violations += 1;
            *classes.entry("WRITES UNREVIEWABLE").or_insert(0) += 1;
            lines.push(format!("  WRITES UNREVIEWABLE: {name} — agent memory writes not inspectable before they steer future work", r.memory));
        }
        if r.secrets_stored {
            violations += 1;
            record_violations += 1;
            *classes.entry("SECRETS IN MEMORY").or_insert(0) += 1;
            lines.push(format!(
                "  SECRETS IN MEMORY: {name} — secret material stored in agent memory",
                r.memory
            ));
        }
        if !r.hypotheses_labeled {
            violations += 1;
            record_violations += 1;
            *classes.entry("GUESSES AS FACTS").or_insert(0) += 1;
            lines.push(format!(
                "  GUESSES AS FACTS: {name} — hypotheses stored unlabeled, later read as facts",
                r.memory
            ));
        }
        if r.stale_entries > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE ENTRIES").or_insert(0) += 1;
            lines.push(format!(
                "  STALE ENTRIES: {name} — {stale_entries} stale entr(ies) still steering agents",
                r.memory, r.stale_entries
            ));
        }
        if !r.user_editable {
            violations += 1;
            record_violations += 1;
            *classes.entry("NOT EDITABLE").or_insert(0) += 1;
            lines.push(format!(
                "  NOT EDITABLE: {name} — Michael cannot edit or delete agent memory",
                r.memory
            ));
        }
        if r.cross_workspace_bleed {
            violations += 1;
            record_violations += 1;
            *classes.entry("WORKSPACE BLEED").or_insert(0) += 1;
            lines.push(format!(
                "  WORKSPACE BLEED: {name} — memory bleeds across workspaces",
                r.memory
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — memory governed, inspectable, editable",
                r.memory
            ));
        }
    }
    let verdict = if violations > 0 {
        "MEMORY UNGOVERNED"
    } else {
        "MEMORY GOVERNED"
    };
    let mut out = vec![format!(
        "agent memory write governance: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-617 [flagship AI] Counterfactual Blast-Radius Simulation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counterfactual {
    pub change: String,
    pub callers_analyzed: bool,
    pub tests_predicted: bool,
    pub predicted_failures: u64,
    pub failures_disclosed: bool,
    pub type_impact_checked: bool,
    pub simulation_before_apply: bool,
}
pub fn counterfactual_lines(records: &[Counterfactual]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "counterfactual blast-radius simulation: no records recovered yet".into(),
            "  predicted failures shown before the change exists".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.change) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.change) && !seen.insert(r.change.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.change
            ));
        }
        if !r.callers_analyzed {
            violations += 1;
            record_violations += 1;
            *classes.entry("CALLERS UNANALYZED").or_insert(0) += 1;
            lines.push(format!(
                "  CALLERS UNANALYZED: {name} — caller graph not analyzed before apply",
                r.change
            ));
        }
        if !r.tests_predicted {
            violations += 1;
            record_violations += 1;
            *classes.entry("TESTS UNPREDICTED").or_insert(0) += 1;
            lines.push(format!(
                "  TESTS UNPREDICTED: {name} — affected tests not predicted",
                r.change
            ));
        }
        if r.predicted_failures > 0 && !r.failures_disclosed {
            violations += 1;
            record_violations += 1;
            *classes.entry("FAILURES HIDDEN").or_insert(0) += 1;
            lines.push(format!("  FAILURES HIDDEN: {name} — {predicted_failures} predicted failure(s) not disclosed", r.change, r.predicted_failures));
        }
        if !r.type_impact_checked {
            violations += 1;
            record_violations += 1;
            *classes.entry("TYPE IMPACT UNCHECKED").or_insert(0) += 1;
            lines.push(format!(
                "  TYPE IMPACT UNCHECKED: {name} — type-level impact unchecked",
                r.change
            ));
        }
        if !r.simulation_before_apply {
            violations += 1;
            record_violations += 1;
            *classes.entry("SIMULATED AFTER APPLY").or_insert(0) += 1;
            lines.push(format!("  SIMULATED AFTER APPLY: {name} — simulation ran after apply; prophecy after the fact", r.change));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — blast radius simulated before apply",
                r.change
            ));
        }
    }
    let verdict = if violations > 0 {
        "UNSIMULATED CHANGE"
    } else {
        "SIMULATED"
    };
    let mut out = vec![format!(
        "counterfactual blast-radius simulation: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-618 [AI] Specification-Mining Oracle Independence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecMining {
    pub spec: String,
    pub spec_from_code_and_tests: bool,
    pub property_tests_generated: bool,
    pub fuzz_targets: u64,
    pub mutants_survived: u64,
    pub oracle_independent: bool,
    pub contracts_enforced: bool,
}
pub fn spec_mining_lines(records: &[SpecMining]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "specification-mining oracle independence: no records recovered yet".into(),
            "  mined spec enforced by tests that can actually fail".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.spec) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.spec) && !seen.insert(r.spec.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.spec
            ));
        }
        if !r.spec_from_code_and_tests {
            violations += 1;
            record_violations += 1;
            *classes.entry("SPEC FROM ONE SOURCE").or_insert(0) += 1;
            lines.push(format!(
                "  SPEC FROM ONE SOURCE: {name} — spec mined from code alone; bugs become spec",
                r.spec
            ));
        }
        if !r.property_tests_generated {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO PROPERTY TESTS").or_insert(0) += 1;
            lines.push(format!(
                "  NO PROPERTY TESTS: {name} — no property tests generated from mined spec",
                r.spec
            ));
        }
        if r.fuzz_targets == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO FUZZ TARGETS").or_insert(0) += 1;
            lines.push(format!(
                "  NO FUZZ TARGETS: {name} — no fuzz targets for parser/state surface",
                r.spec
            ));
        }
        if r.mutants_survived > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("MUTANTS SURVIVED").or_insert(0) += 1;
            lines.push(format!("  MUTANTS SURVIVED: {name} — {mutants_survived} mutant(s) survived; oracle cannot fail", r.spec, r.mutants_survived));
        }
        if !r.oracle_independent {
            violations += 1;
            record_violations += 1;
            *classes.entry("ORACLE CAPTURED").or_insert(0) += 1;
            lines.push(format!(
                "  ORACLE CAPTURED: {name} — oracle derived from the implementation it judges",
                r.spec
            ));
        }
        if !r.contracts_enforced {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONTRACTS UNENFORCED").or_insert(0) += 1;
            lines.push(format!(
                "  CONTRACTS UNENFORCED: {name} — mined contracts not enforced in build/CI",
                r.spec
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — spec mined, oracle independent, mutants killed",
                r.spec
            ));
        }
    }
    let verdict = if violations > 0 {
        "ORACLE CAPTURED"
    } else {
        "ORACLE INDEPENDENT"
    };
    let mut out = vec![format!(
        "specification-mining oracle independence: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-619 [standing mandate] AI-Path Warning Burn-Down Ratchet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningBurndown {
    pub path: String,
    pub warnings_now: u64,
    pub warnings_baseline: u64,
    pub dead_modules: u64,
    pub noop_settings: u64,
    pub suppressed_without_reason: u64,
}
pub fn warning_burndown_lines(records: &[WarningBurndown]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "AI-path warning burn-down ratchet: no records recovered yet".into(),
            "  warnings in agent/MCP/A2A/settings paths only ever decrease".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.path) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.path) && !seen.insert(r.path.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.path
            ));
        }
        if r.warnings_now > r.warnings_baseline {
            violations += 1;
            record_violations += 1;
            *classes.entry("WARNINGS GREW").or_insert(0) += 1;
            lines.push(format!("  WARNINGS GREW: {name} — {warnings_now} warning(s) over baseline {warnings_baseline}", r.path, r.warnings_now, r.warnings_baseline));
        }
        if r.dead_modules > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DEAD MODULES").or_insert(0) += 1;
            lines.push(format!(
                "  DEAD MODULES: {name} — {dead_modules} dead module(s) neither wired nor deleted",
                r.path, r.dead_modules
            ));
        }
        if r.noop_settings > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO-OP SETTINGS").or_insert(0) += 1;
            lines.push(format!(
                "  NO-OP SETTINGS: {name} — {noop_settings} setting(s) change no behavior",
                r.path, r.noop_settings
            ));
        }
        if r.suppressed_without_reason > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SILENT SUPPRESSION").or_insert(0) += 1;
            lines.push(format!("  SILENT SUPPRESSION: {name} — {suppressed_without_reason} suppression(s) without a stated reason", r.path, r.suppressed_without_reason));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — ratchet holding; dead code wired or deleted",
                r.path
            ));
        }
    }
    let verdict = if violations > 0 {
        "RATCHET SLIPPING"
    } else {
        "RATCHET HOLDING"
    };
    let mut out = vec![format!(
        "AI-path warning burn-down ratchet: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

// UE-620 [standing mandate] Settings Preset Conflict Resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetConflicts {
    pub preset: String,
    pub conflicting_keys: u64,
    pub old_config_parses: bool,
    pub every_setting_real: bool,
    pub preset_overrides_user: bool,
    pub revert_available: bool,
}
pub fn preset_conflict_lines(records: &[PresetConflicts]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "settings preset conflict resolution: no records recovered yet".into(),
            "  presets over knobs; conflicts named, old configs still parse".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.preset) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.preset) && !seen.insert(r.preset.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.preset
            ));
        }
        if r.conflicting_keys > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONFLICTING KEYS").or_insert(0) += 1;
            lines.push(format!("  CONFLICTING KEYS: {name} — {conflicting_keys} key(s) set differently by composed presets, winner unstated", r.preset, r.conflicting_keys));
        }
        if !r.old_config_parses {
            violations += 1;
            record_violations += 1;
            *classes.entry("OLD CONFIG BREAKS").or_insert(0) += 1;
            lines.push(format!(
                "  OLD CONFIG BREAKS: {name} — previous config no longer parses",
                r.preset
            ));
        }
        if !r.every_setting_real {
            violations += 1;
            record_violations += 1;
            *classes.entry("DEAD SETTING").or_insert(0) += 1;
            lines.push(format!(
                "  DEAD SETTING: {name} — a preset sets a knob that changes no behavior",
                r.preset
            ));
        }
        if r.preset_overrides_user {
            violations += 1;
            record_violations += 1;
            *classes.entry("USER OVERRIDDEN").or_insert(0) += 1;
            lines.push(format!(
                "  USER OVERRIDDEN: {name} — preset silently overrides an explicit user setting",
                r.preset
            ));
        }
        if !r.revert_available {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO REVERT").or_insert(0) += 1;
            lines.push(format!(
                "  NO REVERT: {name} — applying this preset cannot be reverted",
                r.preset
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — presets conflict-free; every setting real",
                r.preset
            ));
        }
    }
    let verdict = if violations > 0 {
        "PRESET CONFLICTS"
    } else {
        "PRESETS CLEAN"
    };
    let mut out = vec![format!(
        "settings preset conflict resolution: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    if !classes.is_empty() {
        let summary: Vec<String> = classes.iter().map(|(c, n)| format!("{c} x{n}")).collect();
        out.push(format!("  classes: {}", summary.join(", ")));
    }
    out.extend(lines);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_empty_and_live() {
        assert!(decipher_spectrum_lines("")[0].contains("no buffer"));
        let text = "fn a() { x(); }\n".repeat(60);
        assert!(decipher_spectrum_lines(&text)[0].contains("spectrum"));
    }
    #[test]
    fn boundaries_empty_and_live() {
        assert!(decipher_boundary_lines("")[0].contains("no buffer"));
        let text = "alpha beta gamma delta\n".repeat(60);
        assert!(decipher_boundary_lines(&text)[0].contains("boundaries"));
    }

    #[test]
    fn ue603_empty_and_record() {
        assert!(stall_clock_lines(&[])[0].contains("no records"));
        let r = StallClock {
            agent: "x".into(),
            heartbeat_resets_stall: false,
            tool_only_stream_counts_progress: false,
            cold_start_false_stall: false,
            stall_threshold_ms: 0,
            task_deadline_ms: 0,
            paused_for_approval_ms: 0,
            approval_pause_excluded: false,
        };
        assert!(stall_clock_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue604_empty_and_record() {
        assert!(context_staleness_lines(&[])[0].contains("no records"));
        let r = ContextStaleness {
            pack: "x".into(),
            claims_linked_to_rev: false,
            edit_invalidates: false,
            stale_claims_in_prompt: 0,
            compression_provenance_kept: false,
            branch_context_isolated: false,
        };
        assert!(context_staleness_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue605_empty_and_record() {
        assert!(proof_bundle_lines(&[])[0].contains("no records"));
        let r = ProofBundle {
            patch: "x".into(),
            requirement_trace: false,
            regression_results: false,
            property_tests: false,
            mutation_results: false,
            independent_reviewer: false,
            self_review_only: false,
            unresolved_assumptions: 0,
            assumptions_disclosed: false,
        };
        assert!(proof_bundle_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue606_empty_and_record() {
        assert!(escalation_regret_lines(&[])[0].contains("no records"));
        let r = EscalationRegret {
            route: "x".into(),
            agentless_baseline_run: false,
            escalations: 0,
            escalations_justified: 0,
            cost_per_accepted_cents: 0,
            equal_budgets: false,
            regret_logged: false,
        };
        assert!(escalation_regret_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue607_empty_and_record() {
        assert!(authority_attenuation_lines(&[])[0].contains("no records"));
        let r = AuthorityAttenuation {
            delegation: "x".into(),
            child_exceeds_parent: false,
            payment_authority_delegated: false,
            retrieved_text_trusted: false,
            approval_survives_delegation: false,
            decision_log_complete: false,
            scoped_secrets: false,
        };
        assert!(authority_attenuation_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue608_empty_and_record() {
        assert!(contract_burn_lines(&[])[0].contains("no records"));
        let r = ContractBurn {
            contract: "x".into(),
            budget_cents: 0,
            spent_cents: 0,
            scope_files_touched: 0,
            scope_files_allowed: 0,
            subdelegation_depth: 0,
            subdelegation_limit: 0,
            rollback_ready: false,
            evidence_before_accept: false,
        };
        assert!(contract_burn_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue609_empty_and_record() {
        assert!(stale_plan_lines(&[])[0].contains("no records"));
        let r = StalePlan {
            plan: "x".into(),
            base_rev_current: false,
            human_edits_since_plan: 0,
            replanned: false,
            approval_diff_scoped: false,
            ownership_conflicts: 0,
            optimistic_concurrency: false,
        };
        assert!(stale_plan_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue610_empty_and_record() {
        assert!(mcp_idempotency_lines(&[])[0].contains("no records"));
        let r = McpIdempotency {
            tool: "x".into(),
            idempotency_key_sent: false,
            retries: 0,
            duplicate_effects: 0,
            cache_key_includes_authority: false,
            write_cached: false,
            cancellation_propagated: false,
        };
        assert!(mcp_idempotency_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue611_empty_and_record() {
        assert!(mcp_elicitation_lines(&[])[0].contains("no records"));
        let r = McpElicitation {
            server: "x".into(),
            rendered_native: false,
            schema_validated: false,
            secrets_requested: false,
            decline_honored: false,
            timeout_default_safe: false,
        };
        assert!(mcp_elicitation_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue612_empty_and_record() {
        assert!(mcp_server_auth_lines(&[])[0].contains("no records"));
        let r = McpServerAuth {
            endpoint: "x".into(),
            loopback_only: false,
            token_required: false,
            token_scoped: false,
            write_tools_exposed: false,
            write_requires_approval: false,
            token_logged: false,
        };
        assert!(mcp_server_auth_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue613_empty_and_record() {
        assert!(a2a_lifecycle_lines(&[])[0].contains("no records"));
        let r = A2aLifecycle {
            task: "x".into(),
            illegal_transitions: 0,
            terminal_resurrected: false,
            input_required_answered: false,
            cancel_acknowledged: false,
            streaming_updates_ordered: false,
        };
        assert!(a2a_lifecycle_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue614_empty_and_record() {
        assert!(a2a_artifact_lines(&[])[0].contains("no records"));
        let r = A2aArtifact {
            artifact: "x".into(),
            agent_named: false,
            task_linked: false,
            contract_linked: false,
            verification_recorded: false,
            hash_pinned: false,
            merged_without_review: false,
        };
        assert!(a2a_artifact_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue615_empty_and_record() {
        assert!(edit_lease_lines(&[])[0].contains("no records"));
        let r = EditLease {
            region: "x".into(),
            overlapping_leases: 0,
            lease_expired_held: false,
            human_region_leased: false,
            transaction_undoable: false,
            provenance_recorded: false,
            conflict_surfaced: false,
        };
        assert!(edit_lease_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue616_empty_and_record() {
        assert!(memory_governance_lines(&[])[0].contains("no records"));
        let r = MemoryGovernance {
            memory: "x".into(),
            writes_reviewable: false,
            secrets_stored: false,
            hypotheses_labeled: false,
            stale_entries: 0,
            user_editable: false,
            cross_workspace_bleed: false,
        };
        assert!(memory_governance_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue617_empty_and_record() {
        assert!(counterfactual_lines(&[])[0].contains("no records"));
        let r = Counterfactual {
            change: "x".into(),
            callers_analyzed: false,
            tests_predicted: false,
            predicted_failures: 0,
            failures_disclosed: false,
            type_impact_checked: false,
            simulation_before_apply: false,
        };
        assert!(counterfactual_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue618_empty_and_record() {
        assert!(spec_mining_lines(&[])[0].contains("no records"));
        let r = SpecMining {
            spec: "x".into(),
            spec_from_code_and_tests: false,
            property_tests_generated: false,
            fuzz_targets: 0,
            mutants_survived: 0,
            oracle_independent: false,
            contracts_enforced: false,
        };
        assert!(spec_mining_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue619_empty_and_record() {
        assert!(warning_burndown_lines(&[])[0].contains("no records"));
        let r = WarningBurndown {
            path: "x".into(),
            warnings_now: 0,
            warnings_baseline: 0,
            dead_modules: 0,
            noop_settings: 0,
            suppressed_without_reason: 0,
        };
        assert!(warning_burndown_lines(&[r])[0].contains("1 record"));
    }

    #[test]
    fn ue620_empty_and_record() {
        assert!(preset_conflict_lines(&[])[0].contains("no records"));
        let r = PresetConflicts {
            preset: "x".into(),
            conflicting_keys: 0,
            old_config_parses: false,
            every_setting_real: false,
            preset_overrides_user: false,
            revert_available: false,
        };
        assert!(preset_conflict_lines(&[r])[0].contains("1 record"));
    }
}
