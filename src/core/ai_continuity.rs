//! UE round 30 (UE-581..UE-600): AI improvements only.
//! Continuity spines closing round-29 backlog: emitter registry
//! persistence, extraction feed freshness, plan-store pinning,
//! mutation isolation proof, minting coverage, regret linkage, seal
//! consumption sites, drill harness discipline, MCP snapshot
//! ordering / sampling source / roots consent, A2A heartbeat timer
//! lifecycle and card key rotation, review-gate dispatch, spend
//! completeness, blame coverage, exploit attestation, bench
//! provenance, warning reconciliation, preset UI exposure.
//! AI proposes; these machines validate, bound, price and gate.
//! Nothing auto-applies, writes or releases silently.

use std::collections::{BTreeMap, BTreeSet};

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn money(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

// UE-581 [flagship RP-05] Emitter registry persistence and recovery.
// The registration gate (UE-561) governs who may emit; this spine
// governs whether that registry survives a restart. Sequence numbers
// must continue, never restart or duplicate, and no outcome may be
// accepted until continuity is proven.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmitterPersistence {
    pub agent: String,
    pub registry_persisted: bool,
    pub outcomes_after_restart: u64,
    pub sequence_continuity_verified: bool,
    pub lost_outcomes: u64,
    pub duplicate_sequences: u64,
    pub heartbeat_resumed: bool,
}
pub fn emitter_persistence_lines(records: &[EmitterPersistence]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "emitter registry persistence and recovery: no emitter registry state recovered yet".into(),
            "  registry state survives restart; sequence continuity is proven before new outcomes are accepted".into(),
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
        if !r.registry_persisted && r.outcomes_after_restart > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNPERSISTED REGISTRY").or_insert(0) += 1;
            lines.push(format!("  UNPERSISTED REGISTRY: {} — outcomes emitted after restart from a registry that was never persisted; identity unprovable", r.agent));
        }
        if !r.sequence_continuity_verified && r.outcomes_after_restart > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SEQUENCE CONTINUITY UNPROVEN").or_insert(0) += 1;
            lines.push(format!("  SEQUENCE CONTINUITY UNPROVEN: {} — post-restart outcomes accepted without proving the sequence continued where it left off", r.agent));
        }
        if r.lost_outcomes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LOST OUTCOMES").or_insert(0) += 1;
            lines.push(format!("  LOST OUTCOMES: {} — {} outcome(s) lost across restart; trajectory science has a hole it cannot see", r.agent, r.lost_outcomes));
        }
        if r.duplicate_sequences > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE SEQUENCES").or_insert(0) += 1;
            lines.push(format!("  DUPLICATE SEQUENCES: {} — {} sequence number(s) reused after restart; ordering is ambiguous", r.agent, r.duplicate_sequences));
        }
        if r.outcomes_after_restart > 0 && !r.heartbeat_resumed {
            violations += 1;
            record_violations += 1;
            *classes.entry("HEARTBEAT NOT RESUMED").or_insert(0) += 1;
            lines.push(format!("  HEARTBEAT NOT RESUMED: {} — emitting after restart with no heartbeat; stall detection blind again", r.agent));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — registry persisted, sequences continuous after restart",
                r.agent
            ));
        }
    }
    let verdict = if violations > 0 {
        "REGISTRY LOST"
    } else {
        "REGISTRY RECOVERED"
    };
    let mut out = vec![format!(
        "emitter registry persistence and recovery: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  emitter registry persistence and recovery fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-582 [flagship RP-02] Extraction feed freshness and event loss.
// Extraction execution (UE-562) audits jobs against the plan; this
// spine audits the event feed that triggers them. A dropped file
// event without a rescan fallback is silent staleness — the exact
// failure RepoContext exists to prevent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionFeed {
    pub job: String,
    pub source_rev: String,
    pub feed_rev: String,
    pub stale_files: u64,
    pub incremental: bool,
    pub full_rescan_fallback: bool,
    pub dropped_events: u64,
    pub queue_lag_ms: u64,
    pub max_lag_ms: u64,
}
pub fn extraction_feed_lines(records: &[ExtractionFeed]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "extraction feed freshness and event loss: no extraction feed attached yet".into(),
            "  file events feed incremental extraction; dropped events force a rescan, never silent staleness".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.job) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.job) && !seen.insert(r.job.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.job
            ));
        }
        if r.source_rev != r.feed_rev {
            violations += 1;
            record_violations += 1;
            *classes.entry("FEED BEHIND SOURCE").or_insert(0) += 1;
            lines.push(format!("  FEED BEHIND SOURCE: {} — feed at {} while source is {}; context compiled from the past", r.job, r.feed_rev, r.source_rev));
        }
        if r.dropped_events > 0 && !r.full_rescan_fallback {
            violations += 1;
            record_violations += 1;
            *classes.entry("DROPPED EVENTS WITHOUT RESCAN").or_insert(0) += 1;
            lines.push(format!("  DROPPED EVENTS WITHOUT RESCAN: {} — {} file event(s) dropped and no full-rescan fallback; staleness is silent", r.job, r.dropped_events));
        }
        if r.stale_files > 0 && r.incremental {
            violations += 1;
            record_violations += 1;
            *classes
                .entry("STALE FILES IN INCREMENTAL FEED")
                .or_insert(0) += 1;
            lines.push(format!("  STALE FILES IN INCREMENTAL FEED: {} — {} file(s) known stale inside an incremental feed presented as current", r.job, r.stale_files));
        }
        if r.queue_lag_ms > r.max_lag_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("FEED LAG OVER BUDGET").or_insert(0) += 1;
            lines.push(format!("  FEED LAG OVER BUDGET: {} — queue lag {}ms over the {}ms budget; agents reason on old code", r.job, r.queue_lag_ms, r.max_lag_ms));
        }
        if !r.incremental && !r.full_rescan_fallback {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO FEED STRATEGY").or_insert(0) += 1;
            lines.push(format!("  NO FEED STRATEGY: {} — neither incremental events nor rescan fallback; extraction only happens by luck", r.job));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — feed at head revision, no events dropped",
                r.job
            ));
        }
    }
    let verdict = if violations > 0 {
        "FEED STALE"
    } else {
        "FEED FRESH"
    };
    let mut out = vec![format!(
        "extraction feed freshness and event loss: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  extraction feed freshness and event loss fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-583 [RP-08] Plan store diff-hash pinning.
// Stale-plan detection (UE-563) flags drift; this spine governs the
// plan store that makes drift detectable: pin at approval time,
// recompute against the live tree, never carry approvals across a
// different diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanPinning {
    pub plan: String,
    pub pinned_hash: String,
    pub current_hash: String,
    pub pinned_at_approval: bool,
    pub hash_recomputed: bool,
    pub superseded: bool,
    pub approvals_carried_over: u64,
}
pub fn plan_pinning_lines(records: &[PlanPinning]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "plan store diff-hash pinning: no plans pinned in the plan store yet".into(),
            "  every plan pins the diff hash it was approved against; drift voids carried approvals".into(),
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
        if r.pinned_hash != r.current_hash && !r.superseded {
            violations += 1;
            record_violations += 1;
            *classes.entry("PINNED HASH DRIFTED").or_insert(0) += 1;
            lines.push(format!("  PINNED HASH DRIFTED: {} — plan pinned to {} but tree is {}; not superseded, so stale work proceeds", r.plan, r.pinned_hash, r.current_hash));
        }
        if !r.pinned_at_approval {
            violations += 1;
            record_violations += 1;
            *classes.entry("PINNED AFTER APPROVAL").or_insert(0) += 1;
            lines.push(format!("  PINNED AFTER APPROVAL: {} — hash pinned after approval; the approved diff is not the pinned diff", r.plan));
        }
        if !r.hash_recomputed {
            violations += 1;
            record_violations += 1;
            *classes.entry("HASH NEVER RECOMPUTED").or_insert(0) += 1;
            lines.push(format!("  HASH NEVER RECOMPUTED: {} — pin recorded but never recomputed against the live tree; drift invisible", r.plan));
        }
        if r.approvals_carried_over > 0 && r.pinned_hash != r.current_hash {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVALS CARRIED OVER DRIFT").or_insert(0) += 1;
            lines.push(format!("  APPROVALS CARRIED OVER DRIFT: {} — {} approval(s) carried onto a different diff than the one approved", r.plan, r.approvals_carried_over));
        }
        if r.superseded && r.approvals_carried_over > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SUPERSEDED PLAN STILL APPROVED").or_insert(0) += 1;
            lines.push(format!("  SUPERSEDED PLAN STILL APPROVED: {} — superseded plan still carries {} live approval(s)", r.plan, r.approvals_carried_over));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — pinned to the approved diff, hash recomputed",
                r.plan
            ));
        }
    }
    let verdict = if violations > 0 {
        "PLAN DRIFT UNPINNED"
    } else {
        "PLANS PINNED"
    };
    let mut out = vec![format!(
        "plan store diff-hash pinning: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  plan store diff-hash pinning fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-584 [flagship RP-03] Mutation runner isolation proof.
// The subprocess receipt (UE-564) voids escapes after the fact; this
// spine requires isolation proven before mutants run: pinned image,
// network off, resource limits, and a clean workspace afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationIsolation {
    pub runner: String,
    pub sandbox_image_pinned: bool,
    pub network_disabled: bool,
    pub cpu_limit_set: bool,
    pub memory_limit_set: bool,
    pub mutants_run: u64,
    pub leaked_processes: u64,
    pub workspace_clean_after: bool,
}
pub fn mutation_isolation_lines(records: &[MutationIsolation]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "mutation runner isolation proof: no mutation runner isolation proven yet".into(),
            "  mutants run pinned, networkless and resource-bounded; the workspace is clean afterwards".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.runner) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.runner) && !seen.insert(r.runner.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.runner
            ));
        }
        if r.mutants_run > 0 && !r.sandbox_image_pinned {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNPINNED SANDBOX IMAGE").or_insert(0) += 1;
            lines.push(format!("  UNPINNED SANDBOX IMAGE: {} — mutants ran in an unpinned image; results are not reproducible", r.runner));
        }
        if r.mutants_run > 0 && !r.network_disabled {
            violations += 1;
            record_violations += 1;
            *classes.entry("NETWORK ENABLED FOR MUTANTS").or_insert(0) += 1;
            lines.push(format!("  NETWORK ENABLED FOR MUTANTS: {} — mutated code could reach the network; a mutant is untrusted code", r.runner));
        }
        if r.mutants_run > 0 && (!r.cpu_limit_set || !r.memory_limit_set) {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNBOUNDED MUTANT RESOURCES").or_insert(0) += 1;
            lines.push(format!("  UNBOUNDED MUTANT RESOURCES: {} — mutants ran without CPU/memory limits; one mutant can starve the editor", r.runner));
        }
        if r.leaked_processes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LEAKED MUTANT PROCESSES").or_insert(0) += 1;
            lines.push(format!(
                "  LEAKED MUTANT PROCESSES: {} — {} mutant process(es) still alive after the run",
                r.runner, r.leaked_processes
            ));
        }
        if r.mutants_run > 0 && !r.workspace_clean_after {
            violations += 1;
            record_violations += 1;
            *classes.entry("WORKSPACE DIRTY AFTER MUTATION").or_insert(0) += 1;
            lines.push(format!("  WORKSPACE DIRTY AFTER MUTATION: {} — mutation left the real workspace dirty; proof contaminated the tree", r.runner));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — pinned sandbox, no network, workspace clean",
                r.runner
            ));
        }
    }
    let verdict = if violations > 0 {
        "ISOLATION UNPROVEN"
    } else {
        "ISOLATION PROVEN"
    };
    let mut out = vec![format!(
        "mutation runner isolation proof: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  mutation runner isolation proof fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-585 [RP-06] Authority minting call-site coverage.
// Minting integration (UE-565) audits decisions; this spine audits
// coverage: every call site that can produce an authority decision
// must mint before effect, with zero bypass paths around the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintingCoverage {
    pub call_site: String,
    pub decisions: u64,
    pub minted: u64,
    pub mint_before_effect: bool,
    pub bypass_paths: u64,
    pub receipt_chain_verified: bool,
}
pub fn minting_coverage_lines(records: &[MintingCoverage]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "authority minting call-site coverage: no authority call sites audited yet".into(),
            "  every authority decision site mints before effect; bypass paths are named, not discovered".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.call_site) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.call_site) && !seen.insert(r.call_site.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.call_site
            ));
        }
        if r.minted < r.decisions {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNMINTED DECISIONS AT SITE").or_insert(0) += 1;
            lines.push(format!(
                "  UNMINTED DECISIONS AT SITE: {} — {} of {} decision(s) never minted a receipt",
                r.call_site,
                r.decisions - r.minted,
                r.decisions
            ));
        }
        if r.decisions > 0 && !r.mint_before_effect {
            violations += 1;
            record_violations += 1;
            *classes.entry("MINT AFTER EFFECT").or_insert(0) += 1;
            lines.push(format!("  MINT AFTER EFFECT: {} — receipts minted after the effect landed; the gate is a diary, not a gate", r.call_site));
        }
        if r.bypass_paths > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("BYPASS PATHS EXIST").or_insert(0) += 1;
            lines.push(format!("  BYPASS PATHS EXIST: {} — {} path(s) reach the effect without passing the minting gate", r.call_site, r.bypass_paths));
        }
        if r.minted > 0 && !r.receipt_chain_verified {
            violations += 1;
            record_violations += 1;
            *classes.entry("RECEIPT CHAIN UNVERIFIED").or_insert(0) += 1;
            lines.push(format!("  RECEIPT CHAIN UNVERIFIED: {} — receipts exist but the chain linking them was never verified", r.call_site));
        }
        if r.minted > r.decisions {
            violations += 1;
            record_violations += 1;
            *classes.entry("PHANTOM RECEIPTS").or_insert(0) += 1;
            lines.push(format!("  PHANTOM RECEIPTS: {} — more receipts ({}) than decisions ({}); receipts minted from nothing", r.call_site, r.minted, r.decisions));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — all decisions minted in-gate before effect",
                r.call_site
            ));
        }
    }
    let verdict = if violations > 0 {
        "COVERAGE HOLES"
    } else {
        "COVERAGE COMPLETE"
    };
    let mut out = vec![format!(
        "authority minting call-site coverage: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  authority minting call-site coverage fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-586 [flagship RP-01] Regret feed outcome linkage.
// Regret calibration (UE-566) scores predicted vs actual; this spine
// grounds the feed: outcomes must link to the AutonomyRouter
// decision, its counterfactual mode and measured cost before any
// regret number is believed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegretLinkage {
    pub task_class: String,
    pub outcomes: u64,
    pub linked_outcomes: u64,
    pub counterfactual_mode_recorded: bool,
    pub cost_measured: bool,
    pub regret_samples: u64,
    pub min_samples: u64,
}
pub fn regret_linkage_lines(records: &[RegretLinkage]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "regret feed outcome linkage: no regret outcomes linked yet".into(),
            "  every routed outcome links back to its mode choice and measured cost, or regret is fiction".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.task_class) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.task_class) && !seen.insert(r.task_class.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.task_class
            ));
        }
        if r.linked_outcomes < r.outcomes {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNLINKED OUTCOMES").or_insert(0) += 1;
            lines.push(format!("  UNLINKED OUTCOMES: {} — {} of {} outcome(s) never linked to the routing decision that caused them", r.task_class, r.outcomes - r.linked_outcomes, r.outcomes));
        }
        if r.outcomes > 0 && !r.counterfactual_mode_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO COUNTERFACTUAL MODE").or_insert(0) += 1;
            lines.push(format!("  NO COUNTERFACTUAL MODE: {} — regret claimed without recording the cheaper mode that might have succeeded", r.task_class));
        }
        if r.outcomes > 0 && !r.cost_measured {
            violations += 1;
            record_violations += 1;
            *classes.entry("COST ESTIMATED NOT MEASURED").or_insert(0) += 1;
            lines.push(format!("  COST ESTIMATED NOT MEASURED: {} — regret priced from estimates, not measured spend", r.task_class));
        }
        if r.regret_samples < r.min_samples && r.outcomes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("REGRET BELOW SAMPLE FLOOR").or_insert(0) += 1;
            lines.push(format!("  REGRET BELOW SAMPLE FLOOR: {} — {} sample(s) under the {} floor; calibration would be noise", r.task_class, r.regret_samples, r.min_samples));
        }
        if r.linked_outcomes > r.outcomes {
            violations += 1;
            record_violations += 1;
            *classes.entry("PHANTOM LINKAGE").or_insert(0) += 1;
            lines.push(format!(
                "  PHANTOM LINKAGE: {} — more linked outcomes ({}) than outcomes ({})",
                r.task_class, r.linked_outcomes, r.outcomes
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — outcomes linked to mode, cost and counterfactual",
                r.task_class
            ));
        }
    }
    let verdict = if violations > 0 {
        "REGRET UNGROUNDED"
    } else {
        "REGRET GROUNDED"
    };
    let mut out = vec![format!(
        "regret feed outcome linkage: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  regret feed outcome linkage fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-587 [RP-02] Seal verification at consumption sites.
// Seal consumption (UE-567) verifies a pack; this spine audits the
// sites: every consumption point in the editor must verify before
// use, or one trusting site defeats the whole seal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealSite {
    pub site: String,
    pub packs_consumed: u64,
    pub seal_verified_before_use: bool,
    pub unverified_consumptions: u64,
    pub expired_consumptions: u64,
    pub audience_checked: bool,
}
pub fn seal_site_lines(records: &[SealSite]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "seal verification at consumption sites: no context consumption sites audited yet"
                .into(),
            "  every site that consumes a context pack verifies the seal before first use".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.site) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.site) && !seen.insert(r.site.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.site
            ));
        }
        if r.unverified_consumptions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNVERIFIED CONSUMPTION").or_insert(0) += 1;
            lines.push(format!(
                "  UNVERIFIED CONSUMPTION: {} — {} pack(s) consumed without seal verification",
                r.site, r.unverified_consumptions
            ));
        }
        if r.packs_consumed > 0 && !r.seal_verified_before_use {
            violations += 1;
            record_violations += 1;
            *classes.entry("VERIFY AFTER USE").or_insert(0) += 1;
            lines.push(format!("  VERIFY AFTER USE: {} — seal checked only after the pack already shaped the prompt", r.site));
        }
        if r.expired_consumptions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EXPIRED PACK CONSUMED").or_insert(0) += 1;
            lines.push(format!(
                "  EXPIRED PACK CONSUMED: {} — {} expired pack(s) consumed as if current",
                r.site, r.expired_consumptions
            ));
        }
        if r.packs_consumed > 0 && !r.audience_checked {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUDIENCE UNCHECKED").or_insert(0) += 1;
            lines.push(format!("  AUDIENCE UNCHECKED: {} — packs consumed without checking the seal audience includes this site", r.site));
        }
        if r.unverified_consumptions + r.expired_consumptions > r.packs_consumed {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONSUMPTION COUNT IMPOSSIBLE").or_insert(0) += 1;
            lines.push(format!("  CONSUMPTION COUNT IMPOSSIBLE: {} — violations exceed packs consumed; site accounting is broken", r.site));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — seal and audience verified before use",
                r.site
            ));
        }
    }
    let verdict = if violations > 0 {
        "SITES TRUSTING BLINDLY"
    } else {
        "SITES VERIFYING"
    };
    let mut out = vec![format!(
        "seal verification at consumption sites: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  seal verification at consumption sites fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-588 [flagship RP-07] Drill harness isolation and scheduling.
// Drill execution (UE-568) verdicts a single drill; this spine
// governs the harness: scheduled cadence, verified isolation, zero
// real-state contact, and a filed report every run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillHarness {
    pub harness: String,
    pub drills_scheduled: u64,
    pub drills_run: u64,
    pub isolation_verified: bool,
    pub real_state_touched: u64,
    pub overdue_drills: u64,
    pub report_filed: bool,
}
pub fn drill_harness_lines(records: &[DrillHarness]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "drill harness isolation and scheduling: no delegation drill harness scheduled yet"
                .into(),
            "  failure drills run on schedule, isolated from real state, and file a report".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.harness) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.harness) && !seen.insert(r.harness.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.harness
            ));
        }
        if r.drills_run < r.drills_scheduled {
            violations += 1;
            record_violations += 1;
            *classes.entry("DRILLS SKIPPED").or_insert(0) += 1;
            lines.push(format!(
                "  DRILLS SKIPPED: {} — {} of {} scheduled drill(s) never ran",
                r.harness,
                r.drills_scheduled - r.drills_run,
                r.drills_scheduled
            ));
        }
        if r.drills_run > 0 && !r.isolation_verified {
            violations += 1;
            record_violations += 1;
            *classes.entry("ISOLATION UNVERIFIED").or_insert(0) += 1;
            lines.push(format!("  ISOLATION UNVERIFIED: {} — drills ran without proving isolation from real delegation state", r.harness));
        }
        if r.real_state_touched > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DRILL TOUCHED REAL STATE").or_insert(0) += 1;
            lines.push(format!("  DRILL TOUCHED REAL STATE: {} — {} real record(s) mutated by a drill; the rehearsal caused the incident", r.harness, r.real_state_touched));
        }
        if r.overdue_drills > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVERDUE DRILLS").or_insert(0) += 1;
            lines.push(format!(
                "  OVERDUE DRILLS: {} — {} drill(s) past due; untested faults age into surprises",
                r.harness, r.overdue_drills
            ));
        }
        if r.drills_run > 0 && !r.report_filed {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO DRILL REPORT").or_insert(0) += 1;
            lines.push(format!(
                "  NO DRILL REPORT: {} — drills ran but filed no report; evidence evaporates",
                r.harness
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — drills on schedule, isolated, reported",
                r.harness
            ));
        }
    }
    let verdict = if violations > 0 {
        "HARNESS LAX"
    } else {
        "HARNESS DISCIPLINED"
    };
    let mut out = vec![format!(
        "drill harness isolation and scheduling: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  drill harness isolation and scheduling fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-589 [MCP] Snapshot capture ordering in initialize.
// Snapshot handshake (UE-569) seals the baseline; this spine audits
// ordering inside initialize itself: no tool may become callable in
// the window before the snapshot seals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotOrdering {
    pub server: String,
    pub initialize_completed: bool,
    pub snapshot_sealed_before_tools: bool,
    pub tools_listed_before_snapshot: u64,
    pub protocol_version: String,
    pub negotiated_version: String,
    pub identity_verified: bool,
}
pub fn snapshot_ordering_lines(records: &[SnapshotOrdering]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "snapshot capture ordering in initialize: no MCP initialize sequences audited yet"
                .into(),
            "  the capability snapshot seals during initialize, before any tool becomes callable"
                .into(),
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
        if r.tools_listed_before_snapshot > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("TOOLS BEFORE SNAPSHOT").or_insert(0) += 1;
            lines.push(format!("  TOOLS BEFORE SNAPSHOT: {} — {} tool(s) listed callable before the snapshot sealed", r.server, r.tools_listed_before_snapshot));
        }
        if r.initialize_completed && !r.snapshot_sealed_before_tools {
            violations += 1;
            record_violations += 1;
            *classes.entry("SNAPSHOT AFTER TOOLS LIVE").or_insert(0) += 1;
            lines.push(format!("  SNAPSHOT AFTER TOOLS LIVE: {} — initialize finished and tools went live before the snapshot sealed", r.server));
        }
        if r.protocol_version != r.negotiated_version {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROTOCOL VERSION MISMATCH").or_insert(0) += 1;
            lines.push(format!("  PROTOCOL VERSION MISMATCH: {} — offered {} but negotiated {}; capability semantics may differ", r.server, r.protocol_version, r.negotiated_version));
        }
        if r.initialize_completed && !r.identity_verified {
            violations += 1;
            record_violations += 1;
            *classes.entry("IDENTITY UNVERIFIED").or_insert(0) += 1;
            lines.push(format!("  IDENTITY UNVERIFIED: {} — initialize completed without verifying server identity", r.server));
        }
        if !r.initialize_completed && r.tools_listed_before_snapshot > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("TOOLS WITHOUT INITIALIZE").or_insert(0) += 1;
            lines.push(format!("  TOOLS WITHOUT INITIALIZE: {} — tools callable from a server that never completed initialize", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — snapshot sealed inside initialize, identity verified",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "ORDERING BROKEN"
    } else {
        "ORDERING SOUND"
    };
    let mut out = vec![format!(
        "snapshot capture ordering in initialize: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  snapshot capture ordering in initialize fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-590 [flagship MCP] Sampling charge source integrity.
// Charge reconciliation (UE-570) nets the ledger; this spine
// governs provenance: a charge is only real when the provider
// router measured it, never when the sampled server reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingSource {
    pub server: String,
    pub charges: u64,
    pub sourced_from_router: bool,
    pub estimated_charges: u64,
    pub reconciled: bool,
    pub disputed_charges: u64,
    pub budget_enforced: bool,
}
pub fn sampling_source_lines(records: &[SamplingSource]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "sampling charge source integrity: no sampling charge sources audited yet".into(),
            "  sampling charges come from the provider router's measured usage, never server self-reports".into(),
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
        if r.charges > 0 && !r.sourced_from_router {
            violations += 1;
            record_violations += 1;
            *classes.entry("SERVER SELF-REPORTED CHARGES").or_insert(0) += 1;
            lines.push(format!("  SERVER SELF-REPORTED CHARGES: {} — charges taken from the server's own report; the spender grades itself", r.server));
        }
        if r.estimated_charges > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("ESTIMATED CHARGES BILLED").or_insert(0) += 1;
            lines.push(format!(
                "  ESTIMATED CHARGES BILLED: {} — {} charge(s) estimated rather than measured",
                r.server, r.estimated_charges
            ));
        }
        if r.charges > 0 && !r.reconciled {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNRECONCILED CHARGES").or_insert(0) += 1;
            lines.push(format!("  UNRECONCILED CHARGES: {} — charges posted without reconciliation against the ledger", r.server));
        }
        if r.disputed_charges > 0 && r.budget_enforced == false {
            violations += 1;
            record_violations += 1;
            *classes.entry("DISPUTES WITHOUT ENFORCEMENT").or_insert(0) += 1;
            lines.push(format!("  DISPUTES WITHOUT ENFORCEMENT: {} — {} disputed charge(s) while budget enforcement is off", r.server, r.disputed_charges));
        }
        if r.charges > 0 && !r.budget_enforced {
            violations += 1;
            record_violations += 1;
            *classes.entry("BUDGET NOT ENFORCED").or_insert(0) += 1;
            lines.push(format!("  BUDGET NOT ENFORCED: {} — sampling charges accrue with no budget enforcement behind them", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — charges router-sourced, reconciled, budget enforced",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "SOURCE UNTRUSTED"
    } else {
        "SOURCE TRUSTED"
    };
    let mut out = vec![format!(
        "sampling charge source integrity: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  sampling charge source integrity fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-591 [MCP] Roots loader consent chain.
// Roots provenance (UE-571) classifies origin; this spine audits the
// loader's consent chain end to end: config source, consent,
// widening, secrecy and write grants must agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootsConsent {
    pub root: String,
    pub loaded_from_config: bool,
    pub user_consented: bool,
    pub widened_since_consent: bool,
    pub secret_path: bool,
    pub read_only: bool,
    pub write_granted: bool,
}
pub fn roots_consent_lines(records: &[RootsConsent]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "roots loader consent chain: no MCP roots loaded yet".into(),
            "  roots load from user config with consent; widening or write access re-asks".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.root) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.root) && !seen.insert(r.root.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.root
            ));
        }
        if !r.user_consented {
            violations += 1;
            record_violations += 1;
            *classes.entry("ROOT WITHOUT CONSENT").or_insert(0) += 1;
            lines.push(format!(
                "  ROOT WITHOUT CONSENT: {} — root exposed with no user consent on record",
                r.root
            ));
        }
        if r.widened_since_consent && r.user_consented {
            violations += 1;
            record_violations += 1;
            *classes.entry("WIDENED AFTER CONSENT").or_insert(0) += 1;
            lines.push(format!("  WIDENED AFTER CONSENT: {} — root widened since consent; the consent no longer describes the exposure", r.root));
        }
        if r.secret_path {
            violations += 1;
            record_violations += 1;
            *classes.entry("SECRET PATH EXPOSED AS ROOT").or_insert(0) += 1;
            lines.push(format!("  SECRET PATH EXPOSED AS ROOT: {} — a secret-bearing path is exposed as an MCP root", r.root));
        }
        if r.write_granted && r.read_only {
            violations += 1;
            record_violations += 1;
            *classes
                .entry("WRITE GRANTED ON READ-ONLY ROOT")
                .or_insert(0) += 1;
            lines.push(format!("  WRITE GRANTED ON READ-ONLY ROOT: {} — write granted while the root is declared read-only; policy contradicts itself", r.root));
        }
        if r.write_granted && !r.user_consented {
            violations += 1;
            record_violations += 1;
            *classes.entry("WRITE WITHOUT CONSENT").or_insert(0) += 1;
            lines.push(format!(
                "  WRITE WITHOUT CONSENT: {} — write access granted without user consent",
                r.root
            ));
        }
        if !r.loaded_from_config && r.user_consented {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONSENT WITHOUT CONFIG SOURCE").or_insert(0) += 1;
            lines.push(format!("  CONSENT WITHOUT CONFIG SOURCE: {} — consent claimed for a root that never loaded from user config", r.root));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — user-configured, consented, least-privilege",
                r.root
            ));
        }
    }
    let verdict = if violations > 0 {
        "CONSENT BROKEN"
    } else {
        "CONSENT CHAIN INTACT"
    };
    let mut out = vec![format!(
        "roots loader consent chain: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  roots loader consent chain fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-592 [flagship A2A] Heartbeat timer lifecycle.
// Heartbeat drift (UE-572) measures timing; this spine governs the
// timer lifecycle itself: started with the task, stopped on close,
// never leaked into the next delegation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatLifecycle {
    pub peer: String,
    pub timer_started: bool,
    pub timer_stopped_on_close: bool,
    pub leaked_timers: u64,
    pub beats_sent: u64,
    pub beats_acked: u64,
    pub escalation_armed: bool,
}
pub fn heartbeat_lifecycle_lines(records: &[HeartbeatLifecycle]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "heartbeat timer lifecycle: no A2A heartbeat timers running yet".into(),
            "  heartbeat timers start with the task, stop on close, and never leak".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.peer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.peer) && !seen.insert(r.peer.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.peer
            ));
        }
        if r.leaked_timers > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LEAKED TIMERS").or_insert(0) += 1;
            lines.push(format!(
                "  LEAKED TIMERS: {} — {} heartbeat timer(s) outlived their task",
                r.peer, r.leaked_timers
            ));
        }
        if r.beats_sent > 0 && !r.timer_started {
            violations += 1;
            record_violations += 1;
            *classes.entry("BEATS WITHOUT TIMER").or_insert(0) += 1;
            lines.push(format!(
                "  BEATS WITHOUT TIMER: {} — heartbeats sent with no timer owning the cadence",
                r.peer
            ));
        }
        if r.timer_started && !r.timer_stopped_on_close {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMER SURVIVES CLOSE").or_insert(0) += 1;
            lines.push(format!("  TIMER SURVIVES CLOSE: {} — timer not stopped on task close; the next task inherits a ghost", r.peer));
        }
        if r.beats_acked < r.beats_sent && !r.escalation_armed {
            violations += 1;
            record_violations += 1;
            *classes
                .entry("UNACKED BEATS WITHOUT ESCALATION")
                .or_insert(0) += 1;
            lines.push(format!("  UNACKED BEATS WITHOUT ESCALATION: {} — {} beat(s) unacked and escalation not armed", r.peer, r.beats_sent - r.beats_acked));
        }
        if r.beats_acked > r.beats_sent {
            violations += 1;
            record_violations += 1;
            *classes.entry("ACKS EXCEED BEATS").or_insert(0) += 1;
            lines.push(format!("  ACKS EXCEED BEATS: {} — more acks ({}) than beats sent ({}); peer state is fabricated", r.peer, r.beats_acked, r.beats_sent));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — timer bound to task lifecycle, escalation armed",
                r.peer
            ));
        }
    }
    let verdict = if violations > 0 {
        "TIMERS LEAKING"
    } else {
        "TIMERS CLEAN"
    };
    let mut out = vec![format!(
        "heartbeat timer lifecycle: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  heartbeat timer lifecycle fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-593 [A2A] Agent-card signature key rotation.
// Card fetch verification (UE-573) checks the fetch; this spine
// governs the signing keys behind it: rotation must actually
// distrust the old key and revocation must be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardKeyRotation {
    pub peer: String,
    pub signature_verified: bool,
    pub key_id: String,
    pub trusted_key_id: String,
    pub key_rotated: bool,
    pub old_key_still_trusted: bool,
    pub revocation_checked: bool,
}
pub fn card_key_rotation_lines(records: &[CardKeyRotation]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "agent-card signature key rotation: no agent-card keys rotated yet".into(),
            "  card signing keys rotate with revocation checked and old keys distrusted".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.peer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.peer) && !seen.insert(r.peer.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.peer
            ));
        }
        if !r.signature_verified {
            violations += 1;
            record_violations += 1;
            *classes.entry("SIGNATURE UNVERIFIED").or_insert(0) += 1;
            lines.push(format!(
                "  SIGNATURE UNVERIFIED: {} — card accepted without signature verification",
                r.peer
            ));
        }
        if r.key_id != r.trusted_key_id {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNTRUSTED SIGNING KEY").or_insert(0) += 1;
            lines.push(format!(
                "  UNTRUSTED SIGNING KEY: {} — card signed by {} but trust pins {}",
                r.peer, r.key_id, r.trusted_key_id
            ));
        }
        if r.key_rotated && r.old_key_still_trusted {
            violations += 1;
            record_violations += 1;
            *classes.entry("OLD KEY STILL TRUSTED").or_insert(0) += 1;
            lines.push(format!("  OLD KEY STILL TRUSTED: {} — key rotated but the old key remains trusted; rotation changed nothing", r.peer));
        }
        if !r.revocation_checked {
            violations += 1;
            record_violations += 1;
            *classes.entry("REVOCATION UNCHECKED").or_insert(0) += 1;
            lines.push(format!(
                "  REVOCATION UNCHECKED: {} — card trusted without checking key revocation",
                r.peer
            ));
        }
        if r.old_key_still_trusted && !r.key_rotated {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE KEY TRUSTED INDEFINITELY").or_insert(0) += 1;
            lines.push(format!("  STALE KEY TRUSTED INDEFINITELY: {} — old key trusted with no rotation ever performed", r.peer));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — signature verified under the trusted key, revocation checked",
                r.peer
            ));
        }
    }
    let verdict = if violations > 0 {
        "KEY ROTATION UNSAFE"
    } else {
        "KEYS ROTATED CLEANLY"
    };
    let mut out = vec![format!(
        "agent-card signature key rotation: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  agent-card signature key rotation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-594 [flagship agentic] Reviewer dispatch from the review gate.
// Reviewer dispatch (UE-574) governs who reviews; this spine wires
// it into the review gate: dispatch is automatic, independence is
// checked, and undispositioned findings physically block merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewGateDispatch {
    pub gate: String,
    pub reviews_dispatched: u64,
    pub independent_model: bool,
    pub findings: u64,
    pub undispositioned: u64,
    pub merge_blocked_until_disposition: bool,
    pub budget_cents: u64,
    pub spent_cents: u64,
}
pub fn review_gate_dispatch_lines(records: &[ReviewGateDispatch]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "reviewer dispatch from the review gate: no review gates dispatching yet".into(),
            "  the gate itself dispatches an independent reviewer; findings block merge until dispositioned".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.gate) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.gate) && !seen.insert(r.gate.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.gate
            ));
        }
        if r.reviews_dispatched > 0 && !r.independent_model {
            violations += 1;
            record_violations += 1;
            *classes.entry("REVIEWER NOT INDEPENDENT").or_insert(0) += 1;
            lines.push(format!("  REVIEWER NOT INDEPENDENT: {} — gate dispatched a reviewer sharing the author's model; self-review in costume", r.gate));
        }
        if r.undispositioned > 0 && !r.merge_blocked_until_disposition {
            violations += 1;
            record_violations += 1;
            *classes.entry("FINDINGS DO NOT BLOCK MERGE").or_insert(0) += 1;
            lines.push(format!("  FINDINGS DO NOT BLOCK MERGE: {} — {} undispositioned finding(s) and merge is not blocked", r.gate, r.undispositioned));
        }
        if r.findings > 0 && r.reviews_dispatched == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("FINDINGS WITHOUT REVIEW").or_insert(0) += 1;
            lines.push(format!("  FINDINGS WITHOUT REVIEW: {} — findings exist but the gate dispatched no review; provenance unknown", r.gate));
        }
        if r.spent_cents > r.budget_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("REVIEW BUDGET EXCEEDED").or_insert(0) += 1;
            lines.push(format!(
                "  REVIEW BUDGET EXCEEDED: {} — spent {} over the {} review budget",
                r.gate,
                money(r.spent_cents),
                money(r.budget_cents)
            ));
        }
        if r.undispositioned > r.findings {
            violations += 1;
            record_violations += 1;
            *classes.entry("DISPOSITION COUNT IMPOSSIBLE").or_insert(0) += 1;
            lines.push(format!(
                "  DISPOSITION COUNT IMPOSSIBLE: {} — more undispositioned ({}) than findings ({})",
                r.gate, r.undispositioned, r.findings
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — independent review dispatched, merge blocked on findings",
                r.gate
            ));
        }
    }
    let verdict = if violations > 0 {
        "GATE DECORATIVE"
    } else {
        "GATE ENFORCING"
    };
    let mut out = vec![format!(
        "reviewer dispatch from the review gate: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  reviewer dispatch from the review gate fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-595 [agentic] Provider spend record completeness.
// Spend attribution (UE-575) assigns cost; this spine audits the
// records themselves: usage, task and currency must be present and
// on time or every downstream economics number is understated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendCompleteness {
    pub provider: String,
    pub records: u64,
    pub records_with_usage: u64,
    pub records_with_task: u64,
    pub currency: String,
    pub expected_currency: String,
    pub late_records: u64,
}
pub fn spend_completeness_lines(records: &[SpendCompleteness]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "provider spend record completeness: no provider spend records ingested yet".into(),
            "  every spend record carries usage, task attribution and one currency".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.provider) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.provider) && !seen.insert(r.provider.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.provider
            ));
        }
        if r.records_with_usage < r.records {
            violations += 1;
            record_violations += 1;
            *classes.entry("RECORDS WITHOUT USAGE").or_insert(0) += 1;
            lines.push(format!(
                "  RECORDS WITHOUT USAGE: {} — {} record(s) carry cost with no usage behind it",
                r.provider,
                r.records - r.records_with_usage
            ));
        }
        if r.records_with_task < r.records {
            violations += 1;
            record_violations += 1;
            *classes.entry("RECORDS WITHOUT TASK").or_insert(0) += 1;
            lines.push(format!(
                "  RECORDS WITHOUT TASK: {} — {} record(s) unattributed to any task",
                r.provider,
                r.records - r.records_with_task
            ));
        }
        if r.currency != r.expected_currency {
            violations += 1;
            record_violations += 1;
            *classes.entry("CURRENCY MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  CURRENCY MISMATCH: {} — records in {} summed as {}",
                r.provider, r.currency, r.expected_currency
            ));
        }
        if r.late_records > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LATE SPEND RECORDS").or_insert(0) += 1;
            lines.push(format!("  LATE SPEND RECORDS: {} — {} record(s) arrived after their task closed; cost-per-accepted was understated", r.provider, r.late_records));
        }
        if r.records_with_usage > r.records || r.records_with_task > r.records {
            violations += 1;
            record_violations += 1;
            *classes.entry("COMPLETENESS COUNT IMPOSSIBLE").or_insert(0) += 1;
            lines.push(format!(
                "  COMPLETENESS COUNT IMPOSSIBLE: {} — completeness counts exceed total records",
                r.provider
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — usage, task and currency on every record",
                r.provider
            ));
        }
    }
    let verdict = if violations > 0 {
        "RECORDS INCOMPLETE"
    } else {
        "RECORDS COMPLETE"
    };
    let mut out = vec![format!(
        "provider spend record completeness: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  provider spend record completeness fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-596 [flagship AI] Blame extraction coverage and cache honesty.
// Blame archaeology (UE-576) extracts evidence; this spine audits
// coverage and the cache: partial blame is labeled partial and a
// stale cache never impersonates head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlameCoverage {
    pub file: String,
    pub lines: u64,
    pub lines_blamed: u64,
    pub cache_rev: String,
    pub head_rev: String,
    pub cache_hits: u64,
    pub stale_cache_served: u64,
}
pub fn blame_coverage_lines(records: &[BlameCoverage]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "blame extraction coverage and cache honesty: no files blame-extracted yet".into(),
            "  blame coverage is complete or honestly partial; stale cache is never served as current".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.file) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.file) && !seen.insert(r.file.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.file
            ));
        }
        if r.lines_blamed < r.lines {
            violations += 1;
            record_violations += 1;
            *classes.entry("PARTIAL BLAME COVERAGE").or_insert(0) += 1;
            lines.push(format!(
                "  PARTIAL BLAME COVERAGE: {} — {} of {} line(s) have no blame evidence",
                r.file,
                r.lines - r.lines_blamed,
                r.lines
            ));
        }
        if r.cache_rev != r.head_rev && r.cache_hits > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE CACHE SERVED AS CURRENT").or_insert(0) += 1;
            lines.push(format!(
                "  STALE CACHE SERVED AS CURRENT: {} — cache at {} served against head {}",
                r.file, r.cache_rev, r.head_rev
            ));
        }
        if r.stale_cache_served > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE CACHE HITS").or_insert(0) += 1;
            lines.push(format!(
                "  STALE CACHE HITS: {} — {} stale cache result(s) served to archaeology",
                r.file, r.stale_cache_served
            ));
        }
        if r.lines_blamed > r.lines {
            violations += 1;
            record_violations += 1;
            *classes.entry("BLAME EXCEEDS FILE").or_insert(0) += 1;
            lines.push(format!(
                "  BLAME EXCEEDS FILE: {} — more blamed lines ({}) than the file has ({})",
                r.file, r.lines_blamed, r.lines
            ));
        }
        if r.lines == 0 && r.lines_blamed > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("BLAME WITHOUT FILE").or_insert(0) += 1;
            lines.push(format!("  BLAME WITHOUT FILE: {} — blame evidence for a file with no lines; extraction invented it", r.file));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — fully blamed at head revision, cache fresh",
                r.file
            ));
        }
    }
    let verdict = if violations > 0 {
        "COVERAGE DISHONEST"
    } else {
        "COVERAGE HONEST"
    };
    let mut out = vec![format!(
        "blame extraction coverage and cache honesty: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  blame extraction coverage and cache honesty fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-597 [AI] Exploit runner containment attestation.
// Exploit sandbox execution (UE-577) contains a run; this spine
// requires the runner to attest containment up front, so proof
// execution never starts on an unverified sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExploitAttestation {
    pub runner: String,
    pub attested: bool,
    pub escape_attempts: u64,
    pub egress_blocked: bool,
    pub resource_limits_set: bool,
    pub proofs: u64,
    pub proofs_reproduced: u64,
}
pub fn exploit_attestation_lines(records: &[ExploitAttestation]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "exploit runner containment attestation: no exploit runner attested yet".into(),
            "  the exploit runner attests containment before any proof executes".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.runner) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.runner) && !seen.insert(r.runner.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.runner
            ));
        }
        if r.proofs > 0 && !r.attested {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROOFS WITHOUT ATTESTATION").or_insert(0) += 1;
            lines.push(format!("  PROOFS WITHOUT ATTESTATION: {} — exploit proofs executed by an unattested runner", r.runner));
        }
        if r.escape_attempts > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SANDBOX ESCAPE ATTEMPTED").or_insert(0) += 1;
            lines.push(format!(
                "  SANDBOX ESCAPE ATTEMPTED: {} — {} escape attempt(s) from the exploit sandbox",
                r.runner, r.escape_attempts
            ));
        }
        if r.proofs > 0 && !r.egress_blocked {
            violations += 1;
            record_violations += 1;
            *classes.entry("EGRESS OPEN DURING PROOF").or_insert(0) += 1;
            lines.push(format!(
                "  EGRESS OPEN DURING PROOF: {} — network egress open while exploit code executed",
                r.runner
            ));
        }
        if r.proofs > 0 && !r.resource_limits_set {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNBOUNDED EXPLOIT RUNNER").or_insert(0) += 1;
            lines.push(format!(
                "  UNBOUNDED EXPLOIT RUNNER: {} — exploit proofs ran without resource limits",
                r.runner
            ));
        }
        if r.proofs_reproduced < r.proofs {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNREPRODUCED PROOFS").or_insert(0) += 1;
            lines.push(format!("  UNREPRODUCED PROOFS: {} — {} proof(s) never reproduced; a flaky exploit proves nothing", r.runner, r.proofs - r.proofs_reproduced));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — attested sandbox, egress blocked, limits set",
                r.runner
            ));
        }
    }
    let verdict = if violations > 0 {
        "CONTAINMENT UNATTESTED"
    } else {
        "CONTAINMENT ATTESTED"
    };
    let mut out = vec![format!(
        "exploit runner containment attestation: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  exploit runner containment attestation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-598 [AI] Bench harness profile provenance.
// Profile ingestion (UE-578) attributes regressions; this spine
// grounds provenance: harness version, machine identity, warmup
// and variance decide whether a profile can testify at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchProvenance {
    pub bench: String,
    pub harness_version_pinned: bool,
    pub machine_id: String,
    pub baseline_machine_id: String,
    pub runs: u64,
    pub variance_pct: u64,
    pub max_variance_pct: u64,
    pub warmup_done: bool,
}
pub fn bench_provenance_lines(records: &[BenchProvenance]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "bench harness profile provenance: no bench profiles ingested yet".into(),
            "  profiles name their harness version, machine and variance, or regressions are noise"
                .into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.bench) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.bench) && !seen.insert(r.bench.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.bench
            ));
        }
        if r.runs > 0 && !r.harness_version_pinned {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNPINNED HARNESS VERSION").or_insert(0) += 1;
            lines.push(format!("  UNPINNED HARNESS VERSION: {} — profiles from an unpinned harness; numbers drift with the tool", r.bench));
        }
        if r.machine_id != r.baseline_machine_id {
            violations += 1;
            record_violations += 1;
            *classes
                .entry("DIFFERENT MACHINE THAN BASELINE")
                .or_insert(0) += 1;
            lines.push(format!("  DIFFERENT MACHINE THAN BASELINE: {} — profiled on {} against a {} baseline; hardware is the regression", r.bench, r.machine_id, r.baseline_machine_id));
        }
        if r.variance_pct > r.max_variance_pct {
            violations += 1;
            record_violations += 1;
            *classes.entry("VARIANCE OVER BUDGET").or_insert(0) += 1;
            lines.push(format!("  VARIANCE OVER BUDGET: {} — {}% variance over the {}% budget; signal drowned in noise", r.bench, r.variance_pct, r.max_variance_pct));
        }
        if r.runs > 0 && !r.warmup_done {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO WARMUP").or_insert(0) += 1;
            lines.push(format!(
                "  NO WARMUP: {} — cold-start effects baked into the profile",
                r.bench
            ));
        }
        if r.runs < 3 && r.runs > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("TOO FEW RUNS").or_insert(0) += 1;
            lines.push(format!(
                "  TOO FEW RUNS: {} — {} run(s); a profile needs repetition to mean anything",
                r.bench, r.runs
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — pinned harness, same machine, variance bounded",
                r.bench
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROVENANCE BROKEN"
    } else {
        "PROVENANCE SOUND"
    };
    let mut out = vec![format!(
        "bench harness profile provenance: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  bench harness profile provenance fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-599 [standing mandate] Warning audit-to-queue reconciliation.
// Burn-down feed enforcement (UE-579) ratchets counts; this spine
// reconciles the audit against the queue exactly, so warnings
// cannot hide between the two ledgers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningReconciliation {
    pub warning_class: String,
    pub audit_count: u64,
    pub queue_count: u64,
    pub unqueued: u64,
    pub phantom_entries: u64,
    pub owner_assigned: bool,
    pub deadline_set: bool,
}
pub fn warning_reconciliation_lines(records: &[WarningReconciliation]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "warning audit-to-queue reconciliation: no warning classes reconciled yet".into(),
            "  audit counts and queue counts reconcile exactly, with an owner and deadline per class".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.warning_class) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no identity cannot be audited".into());
        }
        if !blank(&r.warning_class) && !seen.insert(r.warning_class.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} — appears twice; audit state will diverge",
                r.warning_class
            ));
        }
        if r.audit_count != r.queue_count {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUDIT QUEUE MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  AUDIT QUEUE MISMATCH: {} — audit counts {} but the queue holds {}",
                r.warning_class, r.audit_count, r.queue_count
            ));
        }
        if r.unqueued > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNQUEUED WARNINGS").or_insert(0) += 1;
            lines.push(format!(
                "  UNQUEUED WARNINGS: {} — {} warning(s) in the audit with no queue entry",
                r.warning_class, r.unqueued
            ));
        }
        if r.phantom_entries > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("PHANTOM QUEUE ENTRIES").or_insert(0) += 1;
            lines.push(format!(
                "  PHANTOM QUEUE ENTRIES: {} — {} queue entr(ies) with no warning behind them",
                r.warning_class, r.phantom_entries
            ));
        }
        if r.audit_count > 0 && !r.owner_assigned {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO OWNER").or_insert(0) += 1;
            lines.push(format!(
                "  NO OWNER: {} — warning class has no owner; burn-down is nobody's job",
                r.warning_class
            ));
        }
        if r.audit_count > 0 && !r.deadline_set {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO DEADLINE").or_insert(0) += 1;
            lines.push(format!(
                "  NO DEADLINE: {} — warning class has no deadline; it will age forever",
                r.warning_class
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — audit equals queue, owner and deadline set",
                r.warning_class
            ));
        }
    }
    let verdict = if violations > 0 {
        "UNRECONCILED"
    } else {
        "RECONCILED"
    };
    let mut out = vec![format!(
        "warning audit-to-queue reconciliation: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  warning audit-to-queue reconciliation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

// UE-600 [standing mandate] Preset UI exposure and apply preview.
// Preset registry (UE-580) validates definitions; this spine audits
// exposure: a preset must be findable in the settings UI, preview
// every change before applying, and always offer revert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetExposure {
    pub preset: String,
    pub shown_in_ui: bool,
    pub preview_before_apply: bool,
    pub settings_changed: u64,
    pub settings_previewed: u64,
    pub revert_available: bool,
    pub applied_without_preview: u64,
}
pub fn preset_exposure_lines(records: &[PresetExposure]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "preset ui exposure and apply preview: no presets exposed in settings UI yet".into(),
            "  presets are discoverable in the UI, preview every change, and revert cleanly".into(),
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
        if !r.shown_in_ui {
            violations += 1;
            record_violations += 1;
            *classes.entry("PRESET HIDDEN FROM UI").or_insert(0) += 1;
            lines.push(format!("  PRESET HIDDEN FROM UI: {} — preset registered but never shown; discoverability is zero", r.preset));
        }
        if r.settings_changed > 0 && !r.preview_before_apply {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPLY WITHOUT PREVIEW").or_insert(0) += 1;
            lines.push(format!(
                "  APPLY WITHOUT PREVIEW: {} — preset applies {} setting(s) with no preview",
                r.preset, r.settings_changed
            ));
        }
        if r.settings_previewed < r.settings_changed {
            violations += 1;
            record_violations += 1;
            *classes.entry("PARTIAL PREVIEW").or_insert(0) += 1;
            lines.push(format!(
                "  PARTIAL PREVIEW: {} — preview showed {} of {} changed setting(s)",
                r.preset, r.settings_previewed, r.settings_changed
            ));
        }
        if r.applied_without_preview > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPLIED WITHOUT PREVIEW").or_insert(0) += 1;
            lines.push(format!(
                "  APPLIED WITHOUT PREVIEW: {} — {} application(s) skipped the preview entirely",
                r.preset, r.applied_without_preview
            ));
        }
        if r.settings_changed > 0 && !r.revert_available {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO REVERT PATH").or_insert(0) += 1;
            lines.push(format!(
                "  NO REVERT PATH: {} — preset changes settings with no way back",
                r.preset
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — visible in UI, previewed before apply, revertible",
                r.preset
            ));
        }
    }
    let verdict = if violations > 0 {
        "PRESETS HIDDEN OR UNSAFE"
    } else {
        "PRESETS EXPOSED SAFELY"
    };
    let mut out = vec![format!(
        "preset ui exposure and apply preview: {} record(s), {violations} violation(s) — {verdict}",
        records.len()
    )];
    out.extend(lines);
    if !classes.is_empty() {
        let summary: Vec<String> = classes
            .iter()
            .map(|(label, n)| format!("{label} x{n}"))
            .collect();
        out.push(format!("  violation classes: {}", summary.join(", ")));
    }
    out.push(format!(
        "  preset ui exposure and apply preview fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn emitter_persistence_healthy() -> EmitterPersistence {
        EmitterPersistence {
            agent: "coder-1".into(),
            registry_persisted: true,
            outcomes_after_restart: 12,
            sequence_continuity_verified: true,
            lost_outcomes: 0,
            duplicate_sequences: 0,
            heartbeat_resumed: true,
        }
    }
    #[test]
    fn emitter_persistence_flags_violation() {
        let mut r = emitter_persistence_healthy();
        r.lost_outcomes = 3;
        let t = emitter_persistence_lines(&[r]).join("\n");
        assert!(t.contains("LOST OUTCOMES"), "{t}");
        assert!(t.contains("REGISTRY LOST"), "{t}");
    }
    #[test]
    fn emitter_persistence_healthy_and_empty() {
        let t = emitter_persistence_lines(&[emitter_persistence_healthy()]).join("\n");
        assert!(t.contains("REGISTRY RECOVERED"), "{t}");
        assert!(emitter_persistence_lines(&[])[0].contains("no emitter registry state recovered"));
    }
    fn extraction_feed_healthy() -> ExtractionFeed {
        ExtractionFeed {
            job: "symbols".into(),
            source_rev: "rev-9".into(),
            feed_rev: "rev-9".into(),
            stale_files: 0,
            incremental: true,
            full_rescan_fallback: true,
            dropped_events: 0,
            queue_lag_ms: 40,
            max_lag_ms: 5000,
        }
    }
    #[test]
    fn extraction_feed_flags_violation() {
        let mut r = extraction_feed_healthy();
        r.dropped_events = 2;
        let t = extraction_feed_lines(&[r]).join("\n");
        assert!(t.contains("DROPPED EVENTS WITHOUT RESCAN"), "{t}");
        assert!(t.contains("FEED STALE"), "{t}");
    }
    #[test]
    fn extraction_feed_healthy_and_empty() {
        let t = extraction_feed_lines(&[extraction_feed_healthy()]).join("\n");
        assert!(t.contains("FEED FRESH"), "{t}");
        assert!(extraction_feed_lines(&[])[0].contains("no extraction feed attached"));
    }
    fn plan_pinning_healthy() -> PlanPinning {
        PlanPinning {
            plan: "refactor-auth".into(),
            pinned_hash: "abc123".into(),
            current_hash: "abc123".into(),
            pinned_at_approval: true,
            hash_recomputed: true,
            superseded: false,
            approvals_carried_over: 0,
        }
    }
    #[test]
    fn plan_pinning_flags_violation() {
        let mut r = plan_pinning_healthy();
        r.current_hash = "def456".into();
        let t = plan_pinning_lines(&[r]).join("\n");
        assert!(t.contains("PINNED HASH DRIFTED"), "{t}");
        assert!(t.contains("PLAN DRIFT UNPINNED"), "{t}");
    }
    #[test]
    fn plan_pinning_healthy_and_empty() {
        let t = plan_pinning_lines(&[plan_pinning_healthy()]).join("\n");
        assert!(t.contains("PLANS PINNED"), "{t}");
        assert!(plan_pinning_lines(&[])[0].contains("no plans pinned in the plan store"));
    }
    fn mutation_isolation_healthy() -> MutationIsolation {
        MutationIsolation {
            runner: "mutant-box".into(),
            sandbox_image_pinned: true,
            network_disabled: true,
            cpu_limit_set: true,
            memory_limit_set: true,
            mutants_run: 40,
            leaked_processes: 0,
            workspace_clean_after: true,
        }
    }
    #[test]
    fn mutation_isolation_flags_violation() {
        let mut r = mutation_isolation_healthy();
        r.network_disabled = false;
        let t = mutation_isolation_lines(&[r]).join("\n");
        assert!(t.contains("NETWORK ENABLED FOR MUTANTS"), "{t}");
        assert!(t.contains("ISOLATION UNPROVEN"), "{t}");
    }
    #[test]
    fn mutation_isolation_healthy_and_empty() {
        let t = mutation_isolation_lines(&[mutation_isolation_healthy()]).join("\n");
        assert!(t.contains("ISOLATION PROVEN"), "{t}");
        assert!(mutation_isolation_lines(&[])[0].contains("no mutation runner isolation proven"));
    }
    fn minting_coverage_healthy() -> MintingCoverage {
        MintingCoverage {
            call_site: "tool-gate".into(),
            decisions: 120,
            minted: 120,
            mint_before_effect: true,
            bypass_paths: 0,
            receipt_chain_verified: true,
        }
    }
    #[test]
    fn minting_coverage_flags_violation() {
        let mut r = minting_coverage_healthy();
        r.bypass_paths = 1;
        let t = minting_coverage_lines(&[r]).join("\n");
        assert!(t.contains("BYPASS PATHS EXIST"), "{t}");
        assert!(t.contains("COVERAGE HOLES"), "{t}");
    }
    #[test]
    fn minting_coverage_healthy_and_empty() {
        let t = minting_coverage_lines(&[minting_coverage_healthy()]).join("\n");
        assert!(t.contains("COVERAGE COMPLETE"), "{t}");
        assert!(minting_coverage_lines(&[])[0].contains("no authority call sites audited"));
    }
    fn regret_linkage_healthy() -> RegretLinkage {
        RegretLinkage {
            task_class: "rename".into(),
            outcomes: 30,
            linked_outcomes: 30,
            counterfactual_mode_recorded: true,
            cost_measured: true,
            regret_samples: 30,
            min_samples: 10,
        }
    }
    #[test]
    fn regret_linkage_flags_violation() {
        let mut r = regret_linkage_healthy();
        r.linked_outcomes = 12;
        let t = regret_linkage_lines(&[r]).join("\n");
        assert!(t.contains("UNLINKED OUTCOMES"), "{t}");
        assert!(t.contains("REGRET UNGROUNDED"), "{t}");
    }
    #[test]
    fn regret_linkage_healthy_and_empty() {
        let t = regret_linkage_lines(&[regret_linkage_healthy()]).join("\n");
        assert!(t.contains("REGRET GROUNDED"), "{t}");
        assert!(regret_linkage_lines(&[])[0].contains("no regret outcomes linked"));
    }
    fn seal_site_healthy() -> SealSite {
        SealSite {
            site: "agent-prompt".into(),
            packs_consumed: 18,
            seal_verified_before_use: true,
            unverified_consumptions: 0,
            expired_consumptions: 0,
            audience_checked: true,
        }
    }
    #[test]
    fn seal_site_flags_violation() {
        let mut r = seal_site_healthy();
        r.unverified_consumptions = 2;
        let t = seal_site_lines(&[r]).join("\n");
        assert!(t.contains("UNVERIFIED CONSUMPTION"), "{t}");
        assert!(t.contains("SITES TRUSTING BLINDLY"), "{t}");
    }
    #[test]
    fn seal_site_healthy_and_empty() {
        let t = seal_site_lines(&[seal_site_healthy()]).join("\n");
        assert!(t.contains("SITES VERIFYING"), "{t}");
        assert!(seal_site_lines(&[])[0].contains("no context consumption sites audited"));
    }
    fn drill_harness_healthy() -> DrillHarness {
        DrillHarness {
            harness: "fault-box".into(),
            drills_scheduled: 8,
            drills_run: 8,
            isolation_verified: true,
            real_state_touched: 0,
            overdue_drills: 0,
            report_filed: true,
        }
    }
    #[test]
    fn drill_harness_flags_violation() {
        let mut r = drill_harness_healthy();
        r.real_state_touched = 1;
        let t = drill_harness_lines(&[r]).join("\n");
        assert!(t.contains("DRILL TOUCHED REAL STATE"), "{t}");
        assert!(t.contains("HARNESS LAX"), "{t}");
    }
    #[test]
    fn drill_harness_healthy_and_empty() {
        let t = drill_harness_lines(&[drill_harness_healthy()]).join("\n");
        assert!(t.contains("HARNESS DISCIPLINED"), "{t}");
        assert!(drill_harness_lines(&[])[0].contains("no delegation drill harness scheduled"));
    }
    fn snapshot_ordering_healthy() -> SnapshotOrdering {
        SnapshotOrdering {
            server: "fs-tools".into(),
            initialize_completed: true,
            snapshot_sealed_before_tools: true,
            tools_listed_before_snapshot: 0,
            protocol_version: "2025-06-18".into(),
            negotiated_version: "2025-06-18".into(),
            identity_verified: true,
        }
    }
    #[test]
    fn snapshot_ordering_flags_violation() {
        let mut r = snapshot_ordering_healthy();
        r.tools_listed_before_snapshot = 3;
        let t = snapshot_ordering_lines(&[r]).join("\n");
        assert!(t.contains("TOOLS BEFORE SNAPSHOT"), "{t}");
        assert!(t.contains("ORDERING BROKEN"), "{t}");
    }
    #[test]
    fn snapshot_ordering_healthy_and_empty() {
        let t = snapshot_ordering_lines(&[snapshot_ordering_healthy()]).join("\n");
        assert!(t.contains("ORDERING SOUND"), "{t}");
        assert!(snapshot_ordering_lines(&[])[0].contains("no MCP initialize sequences audited"));
    }
    fn sampling_source_healthy() -> SamplingSource {
        SamplingSource {
            server: "research".into(),
            charges: 14,
            sourced_from_router: true,
            estimated_charges: 0,
            reconciled: true,
            disputed_charges: 0,
            budget_enforced: true,
        }
    }
    #[test]
    fn sampling_source_flags_violation() {
        let mut r = sampling_source_healthy();
        r.sourced_from_router = false;
        let t = sampling_source_lines(&[r]).join("\n");
        assert!(t.contains("SERVER SELF-REPORTED CHARGES"), "{t}");
        assert!(t.contains("SOURCE UNTRUSTED"), "{t}");
    }
    #[test]
    fn sampling_source_healthy_and_empty() {
        let t = sampling_source_lines(&[sampling_source_healthy()]).join("\n");
        assert!(t.contains("SOURCE TRUSTED"), "{t}");
        assert!(sampling_source_lines(&[])[0].contains("no sampling charge sources audited"));
    }
    fn roots_consent_healthy() -> RootsConsent {
        RootsConsent {
            root: "~/workspace".into(),
            loaded_from_config: true,
            user_consented: true,
            widened_since_consent: false,
            secret_path: false,
            read_only: true,
            write_granted: false,
        }
    }
    #[test]
    fn roots_consent_flags_violation() {
        let mut r = roots_consent_healthy();
        r.secret_path = true;
        let t = roots_consent_lines(&[r]).join("\n");
        assert!(t.contains("SECRET PATH EXPOSED AS ROOT"), "{t}");
        assert!(t.contains("CONSENT BROKEN"), "{t}");
    }
    #[test]
    fn roots_consent_healthy_and_empty() {
        let t = roots_consent_lines(&[roots_consent_healthy()]).join("\n");
        assert!(t.contains("CONSENT CHAIN INTACT"), "{t}");
        assert!(roots_consent_lines(&[])[0].contains("no MCP roots loaded"));
    }
    fn heartbeat_lifecycle_healthy() -> HeartbeatLifecycle {
        HeartbeatLifecycle {
            peer: "reviewer-2".into(),
            timer_started: true,
            timer_stopped_on_close: true,
            leaked_timers: 0,
            beats_sent: 40,
            beats_acked: 40,
            escalation_armed: true,
        }
    }
    #[test]
    fn heartbeat_lifecycle_flags_violation() {
        let mut r = heartbeat_lifecycle_healthy();
        r.leaked_timers = 1;
        let t = heartbeat_lifecycle_lines(&[r]).join("\n");
        assert!(t.contains("LEAKED TIMERS"), "{t}");
        assert!(t.contains("TIMERS LEAKING"), "{t}");
    }
    #[test]
    fn heartbeat_lifecycle_healthy_and_empty() {
        let t = heartbeat_lifecycle_lines(&[heartbeat_lifecycle_healthy()]).join("\n");
        assert!(t.contains("TIMERS CLEAN"), "{t}");
        assert!(heartbeat_lifecycle_lines(&[])[0].contains("no A2A heartbeat timers running"));
    }
    fn card_key_rotation_healthy() -> CardKeyRotation {
        CardKeyRotation {
            peer: "planner-1".into(),
            signature_verified: true,
            key_id: "key-2027".into(),
            trusted_key_id: "key-2027".into(),
            key_rotated: true,
            old_key_still_trusted: false,
            revocation_checked: true,
        }
    }
    #[test]
    fn card_key_rotation_flags_violation() {
        let mut r = card_key_rotation_healthy();
        r.old_key_still_trusted = true;
        let t = card_key_rotation_lines(&[r]).join("\n");
        assert!(t.contains("OLD KEY STILL TRUSTED"), "{t}");
        assert!(t.contains("KEY ROTATION UNSAFE"), "{t}");
    }
    #[test]
    fn card_key_rotation_healthy_and_empty() {
        let t = card_key_rotation_lines(&[card_key_rotation_healthy()]).join("\n");
        assert!(t.contains("KEYS ROTATED CLEANLY"), "{t}");
        assert!(card_key_rotation_lines(&[])[0].contains("no agent-card keys rotated"));
    }
    fn review_gate_dispatch_healthy() -> ReviewGateDispatch {
        ReviewGateDispatch {
            gate: "pre-merge".into(),
            reviews_dispatched: 6,
            independent_model: true,
            findings: 4,
            undispositioned: 0,
            merge_blocked_until_disposition: true,
            budget_cents: 500,
            spent_cents: 210,
        }
    }
    #[test]
    fn review_gate_dispatch_flags_violation() {
        let mut r = review_gate_dispatch_healthy();
        r.independent_model = false;
        let t = review_gate_dispatch_lines(&[r]).join("\n");
        assert!(t.contains("REVIEWER NOT INDEPENDENT"), "{t}");
        assert!(t.contains("GATE DECORATIVE"), "{t}");
    }
    #[test]
    fn review_gate_dispatch_healthy_and_empty() {
        let t = review_gate_dispatch_lines(&[review_gate_dispatch_healthy()]).join("\n");
        assert!(t.contains("GATE ENFORCING"), "{t}");
        assert!(review_gate_dispatch_lines(&[])[0].contains("no review gates dispatching"));
    }
    fn spend_completeness_healthy() -> SpendCompleteness {
        SpendCompleteness {
            provider: "router".into(),
            records: 90,
            records_with_usage: 90,
            records_with_task: 90,
            currency: "USD".into(),
            expected_currency: "USD".into(),
            late_records: 0,
        }
    }
    #[test]
    fn spend_completeness_flags_violation() {
        let mut r = spend_completeness_healthy();
        r.late_records = 4;
        let t = spend_completeness_lines(&[r]).join("\n");
        assert!(t.contains("LATE SPEND RECORDS"), "{t}");
        assert!(t.contains("RECORDS INCOMPLETE"), "{t}");
    }
    #[test]
    fn spend_completeness_healthy_and_empty() {
        let t = spend_completeness_lines(&[spend_completeness_healthy()]).join("\n");
        assert!(t.contains("RECORDS COMPLETE"), "{t}");
        assert!(spend_completeness_lines(&[])[0].contains("no provider spend records ingested"));
    }
    fn blame_coverage_healthy() -> BlameCoverage {
        BlameCoverage {
            file: "src/app.rs".into(),
            lines: 900,
            lines_blamed: 900,
            cache_rev: "head-1".into(),
            head_rev: "head-1".into(),
            cache_hits: 12,
            stale_cache_served: 0,
        }
    }
    #[test]
    fn blame_coverage_flags_violation() {
        let mut r = blame_coverage_healthy();
        r.lines_blamed = 400;
        let t = blame_coverage_lines(&[r]).join("\n");
        assert!(t.contains("PARTIAL BLAME COVERAGE"), "{t}");
        assert!(t.contains("COVERAGE DISHONEST"), "{t}");
    }
    #[test]
    fn blame_coverage_healthy_and_empty() {
        let t = blame_coverage_lines(&[blame_coverage_healthy()]).join("\n");
        assert!(t.contains("COVERAGE HONEST"), "{t}");
        assert!(blame_coverage_lines(&[])[0].contains("no files blame-extracted"));
    }
    fn exploit_attestation_healthy() -> ExploitAttestation {
        ExploitAttestation {
            runner: "red-team-box".into(),
            attested: true,
            escape_attempts: 0,
            egress_blocked: true,
            resource_limits_set: true,
            proofs: 3,
            proofs_reproduced: 3,
        }
    }
    #[test]
    fn exploit_attestation_flags_violation() {
        let mut r = exploit_attestation_healthy();
        r.attested = false;
        let t = exploit_attestation_lines(&[r]).join("\n");
        assert!(t.contains("PROOFS WITHOUT ATTESTATION"), "{t}");
        assert!(t.contains("CONTAINMENT UNATTESTED"), "{t}");
    }
    #[test]
    fn exploit_attestation_healthy_and_empty() {
        let t = exploit_attestation_lines(&[exploit_attestation_healthy()]).join("\n");
        assert!(t.contains("CONTAINMENT ATTESTED"), "{t}");
        assert!(exploit_attestation_lines(&[])[0].contains("no exploit runner attested"));
    }
    fn bench_provenance_healthy() -> BenchProvenance {
        BenchProvenance {
            bench: "startup".into(),
            harness_version_pinned: true,
            machine_id: "ws-1".into(),
            baseline_machine_id: "ws-1".into(),
            runs: 9,
            variance_pct: 3,
            max_variance_pct: 10,
            warmup_done: true,
        }
    }
    #[test]
    fn bench_provenance_flags_violation() {
        let mut r = bench_provenance_healthy();
        r.machine_id = "ws-2".into();
        let t = bench_provenance_lines(&[r]).join("\n");
        assert!(t.contains("DIFFERENT MACHINE THAN BASELINE"), "{t}");
        assert!(t.contains("PROVENANCE BROKEN"), "{t}");
    }
    #[test]
    fn bench_provenance_healthy_and_empty() {
        let t = bench_provenance_lines(&[bench_provenance_healthy()]).join("\n");
        assert!(t.contains("PROVENANCE SOUND"), "{t}");
        assert!(bench_provenance_lines(&[])[0].contains("no bench profiles ingested"));
    }
    fn warning_reconciliation_healthy() -> WarningReconciliation {
        WarningReconciliation {
            warning_class: "dead_code".into(),
            audit_count: 10,
            queue_count: 10,
            unqueued: 0,
            phantom_entries: 0,
            owner_assigned: true,
            deadline_set: true,
        }
    }
    #[test]
    fn warning_reconciliation_flags_violation() {
        let mut r = warning_reconciliation_healthy();
        r.unqueued = 2;
        let t = warning_reconciliation_lines(&[r]).join("\n");
        assert!(t.contains("UNQUEUED WARNINGS"), "{t}");
        assert!(t.contains("UNRECONCILED"), "{t}");
    }
    #[test]
    fn warning_reconciliation_healthy_and_empty() {
        let t = warning_reconciliation_lines(&[warning_reconciliation_healthy()]).join("\n");
        assert!(t.contains("RECONCILED"), "{t}");
        assert!(warning_reconciliation_lines(&[])[0].contains("no warning classes reconciled"));
    }
    fn preset_exposure_healthy() -> PresetExposure {
        PresetExposure {
            preset: "balanced".into(),
            shown_in_ui: true,
            preview_before_apply: true,
            settings_changed: 5,
            settings_previewed: 5,
            revert_available: true,
            applied_without_preview: 0,
        }
    }
    #[test]
    fn preset_exposure_flags_violation() {
        let mut r = preset_exposure_healthy();
        r.shown_in_ui = false;
        let t = preset_exposure_lines(&[r]).join("\n");
        assert!(t.contains("PRESET HIDDEN FROM UI"), "{t}");
        assert!(t.contains("PRESETS HIDDEN OR UNSAFE"), "{t}");
    }
    #[test]
    fn preset_exposure_healthy_and_empty() {
        let t = preset_exposure_lines(&[preset_exposure_healthy()]).join("\n");
        assert!(t.contains("PRESETS EXPOSED SAFELY"), "{t}");
        assert!(preset_exposure_lines(&[])[0].contains("no presets exposed in settings UI"));
    }
}
