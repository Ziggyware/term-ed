//! Delegation drills and MCP/A2A peer verification (UE-568..UE-573).
#[allow(unused_imports)]
use super::*;

// UE-568 [flagship RP-07] Delegation drill execution verdict. Failure
// drills (UE-548) planned are not drills survived. This
// verdict audits execution: the fault was actually injected,
// detection actually fired, recovery beat its budget, and no
// drill side effects leaked into real state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillExecution {
    pub drill: String,
    pub fault: String,
    pub injected: bool,
    pub detected: bool,
    pub recovered: bool,
    pub recovery_ms: u64,
    pub recovery_budget_ms: u64,
    pub side_effects_leaked: u64,
    pub ran_in_sandbox: bool,
}
pub fn drill_execution_lines(records: &[DrillExecution]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "drill execution: no delegation drills executed yet".into(),
            "  drills must actually inject, detect and recover inside a sandbox; leaked side effects void the verdict".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_side_effects_leaked = 0u64;
    let mut total_recovery_ms = 0u64;
    for r in records {
        total_side_effects_leaked += r.side_effects_leaked;
        total_recovery_ms += r.recovery_ms;
        let mut record_violations = 0u64;
        if blank(&r.drill) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no drill cannot be audited".into());
        }
        if !blank(&r.drill) && !seen.insert(r.drill.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.drill
            ));
        }
        if !r.injected {
            violations += 1;
            record_violations += 1;
            *classes.entry("DRILL NOT EXECUTED").or_insert(0) += 1;
            lines.push(format!(
                "  DRILL NOT EXECUTED: {} — fault {} was planned but never injected",
                r.drill, r.fault
            ));
        }
        if r.injected && !r.detected {
            violations += 1;
            record_violations += 1;
            *classes.entry("FAULT UNDETECTED").or_insert(0) += 1;
            lines.push(format!(
                "  FAULT UNDETECTED: {} — injected {} fault produced no detection",
                r.drill, r.fault
            ));
        }
        if r.detected && !r.recovered {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO RECOVERY").or_insert(0) += 1;
            lines.push(format!(
                "  NO RECOVERY: {} — fault detected but the delegation never recovered",
                r.drill
            ));
        }
        if r.recovery_budget_ms > 0 && r.recovery_ms > r.recovery_budget_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("RECOVERY OVERRUN").or_insert(0) += 1;
            lines.push(format!(
                "  RECOVERY OVERRUN: {} — recovered in {} ms over a {} ms budget",
                r.drill, r.recovery_ms, r.recovery_budget_ms
            ));
        }
        if r.side_effects_leaked > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SIDE EFFECTS LEAKED").or_insert(0) += 1;
            lines.push(format!(
                "  SIDE EFFECTS LEAKED: {} — {} drill side effect(s) reached real state",
                r.drill, r.side_effects_leaked
            ));
        }
        if !r.ran_in_sandbox {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSANDBOXED DRILL").or_insert(0) += 1;
            lines.push(format!(
                "  UNSANDBOXED DRILL: {} — drill ran against live state, not a sandbox",
                r.drill
            ));
        }
        if blank(&r.fault) {
            violations += 1;
            record_violations += 1;
            *classes.entry("FAULT-LESS DRILL").or_insert(0) += 1;
            lines.push(format!(
                "  FAULT-LESS DRILL: {} — drill names no injected fault",
                r.drill
            ));
        }
        if r.recovery_budget_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO RECOVERY BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO RECOVERY BUDGET: {} — recovery has no budget to verdict against",
                r.drill
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — fault injected, detected, recovered in budget, nothing leaked",
                r.drill
            ));
        }
    }
    let verdict = if violations > 0 {
        "DRILL FAILED"
    } else {
        "DRILL SURVIVED"
    };
    let mut out = vec![format!(
        "delegation drill execution verdict: {} record(s), {} side effects leaked, {} recovery ms, {violations} violation(s) — {verdict}",
        records.len(),
        total_side_effects_leaked,
        total_recovery_ms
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
        "  delegation drill execution verdict fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-569 [MCP] Snapshot capture in connect handshake. The capability
// snapshot (UE-549) must be captured during the
// initialize handshake, before any tool becomes callable. This
// gate names tools callable before the seal, handshake version
// mismatch, and snapshots missing server identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotHandshake {
    pub server: String,
    pub protocol_version: String,
    pub expected_version: String,
    pub snapshot_sealed: bool,
    pub tools_callable_before_seal: u64,
    pub server_identity: String,
    pub tools_in_snapshot: u64,
    pub handshake_complete: bool,
}
pub fn snapshot_handshake_lines(records: &[SnapshotHandshake]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "snapshot handshake: no MCP servers handshaked yet".into(),
            "  the capability snapshot seals during initialize, before tools go callable, with server identity attached".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_tools_in_snapshot = 0u64;
    let mut total_tools_callable_before_seal = 0u64;
    for r in records {
        total_tools_in_snapshot += r.tools_in_snapshot;
        total_tools_callable_before_seal += r.tools_callable_before_seal;
        let mut record_violations = 0u64;
        if blank(&r.server) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no server cannot be audited".into());
        }
        if !blank(&r.server) && !seen.insert(r.server.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.server
            ));
        }
        if !blank(&r.protocol_version)
            && !blank(&r.expected_version)
            && r.protocol_version != r.expected_version
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("HANDSHAKE VERSION MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  HANDSHAKE VERSION MISMATCH: {} — server speaks {} but client expected {}",
                r.server, r.protocol_version, r.expected_version
            ));
        }
        if blank(&r.protocol_version) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO PROTOCOL VERSION").or_insert(0) += 1;
            lines.push(format!(
                "  NO PROTOCOL VERSION: {} — handshake completed without a protocol version",
                r.server
            ));
        }
        if r.tools_callable_before_seal > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CALLABLE BEFORE SEAL").or_insert(0) += 1;
            lines.push(format!(
                "  CALLABLE BEFORE SEAL: {} — {} tool(s) callable before the snapshot sealed",
                r.server, r.tools_callable_before_seal
            ));
        }
        if blank(&r.server_identity) {
            violations += 1;
            record_violations += 1;
            *classes.entry("MISSING SERVER IDENTITY").or_insert(0) += 1;
            lines.push(format!(
                "  MISSING SERVER IDENTITY: {} — snapshot does not name which server it describes",
                r.server
            ));
        }
        if r.handshake_complete && !r.snapshot_sealed {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNSEALED SNAPSHOT").or_insert(0) += 1;
            lines.push(format!("  UNSEALED SNAPSHOT: {} — handshake complete but snapshot never sealed; read-only hold", r.server));
        }
        if r.snapshot_sealed && r.tools_in_snapshot == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EMPTY SNAPSHOT SEALED").or_insert(0) += 1;
            lines.push(format!("  EMPTY SNAPSHOT SEALED: {} — sealed snapshot contains zero tools; capture failed silently", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — snapshot sealed in-handshake with identity, nothing callable early",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "HANDSHAKE UNSEALED"
    } else {
        "SNAPSHOT SEALED"
    };
    let mut out = vec![format!(
        "snapshot capture in connect handshake: {} record(s), {} tools snapshotted, {} callable before seal, {violations} violation(s) — {verdict}",
        records.len(),
        total_tools_in_snapshot,
        total_tools_callable_before_seal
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
        "  snapshot capture in connect handshake fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-570 [flagship MCP] Sampling charge reconciliation. The sampling budget
// ledger (UE-550) authorizes spend; this
// reconciliation proves the provider router charged what the
// ledger thinks it did: unattributed and double charges named,
// ceiling enforced on net charges, refunds and credits netted
// honestly instead of double-counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamplingCharges {
    pub server: String,
    pub charged_cents: u64,
    pub ledger_cents: u64,
    pub ceiling_cents: u64,
    pub unattributed_cents: u64,
    pub duplicate_charges: u64,
    pub refunds_cents: u64,
    pub credits_applied_cents: u64,
}
pub fn sampling_charges_lines(records: &[SamplingCharges]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "sampling charges: no sampling charges to reconcile yet".into(),
            "  provider-router charges reconcile against the per-server ledger: unattributed, double and over-ceiling charges named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_charged_cents = 0u64;
    let mut total_unattributed_cents = 0u64;
    for r in records {
        total_charged_cents += r.charged_cents;
        total_unattributed_cents += r.unattributed_cents;
        let mut record_violations = 0u64;
        let net = r
            .charged_cents
            .saturating_sub(r.refunds_cents.saturating_add(r.credits_applied_cents));
        if blank(&r.server) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no server cannot be audited".into());
        }
        if !blank(&r.server) && !seen.insert(r.server.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.server
            ));
        }
        if net != r.ledger_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNRECONCILED CHARGES").or_insert(0) += 1;
            lines.push(format!(
                "  UNRECONCILED CHARGES: {} — net charged {} but ledger says {}",
                r.server,
                money(net),
                money(r.ledger_cents)
            ));
        }
        if r.unattributed_cents > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNATTRIBUTED CHARGES").or_insert(0) += 1;
            lines.push(format!(
                "  UNATTRIBUTED CHARGES: {} — {} charged with no server/task attribution",
                r.server,
                money(r.unattributed_cents)
            ));
        }
        if r.duplicate_charges > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DOUBLE CHARGES").or_insert(0) += 1;
            lines.push(format!(
                "  DOUBLE CHARGES: {} — {} duplicate charge(s) for the same sampling call",
                r.server, r.duplicate_charges
            ));
        }
        if r.ceiling_cents > 0 && net > r.ceiling_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER CEILING").or_insert(0) += 1;
            lines.push(format!(
                "  OVER CEILING: {} — net {} over the {} ceiling",
                r.server,
                money(net),
                money(r.ceiling_cents)
            ));
        }
        if r.ceiling_cents == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CEILING").or_insert(0) += 1;
            lines.push(format!(
                "  NO CEILING: {} — sampling charges have no ceiling to reconcile against",
                r.server
            ));
        }
        if r.refunds_cents.saturating_add(r.credits_applied_cents) > r.charged_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("REFUND EXCEEDS CHARGES").or_insert(0) += 1;
            lines.push(format!("  REFUND EXCEEDS CHARGES: {} — refunds/credits exceed gross charges; netting is inventing money", r.server));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — net charges equal the ledger, under ceiling",
                r.server
            ));
        }
    }
    let verdict = if violations > 0 {
        "CHARGES UNRECONCILED"
    } else {
        "RECONCILED"
    };
    let mut out = vec![format!(
        "sampling charge reconciliation: {} record(s), {} charged cents, {} unattributed cents, {violations} violation(s) — {verdict}",
        records.len(),
        total_charged_cents,
        total_unattributed_cents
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
        "  sampling charge reconciliation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-571 [MCP] Roots configuration provenance. Roots exposure (UE-551) is
// contained; this audit traces where
// each root came from. A root suggested by a server is not user
// consent, provenance-less roots are refused, and a root widened
// since approval needs fresh approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootsProvenance {
    pub root: String,
    pub source: String,
    pub provenance_recorded: bool,
    pub approved: bool,
    pub widened_since_approval: bool,
    pub exposed: bool,
}
pub fn roots_provenance_lines(records: &[RootsProvenance]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "roots provenance: no MCP roots configured yet".into(),
            "  every root traces to a config source; server suggestions are not consent and widened roots re-approve".into(),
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
            lines.push("  ANONYMOUS RECORD: a record with no root cannot be audited".into());
        }
        if !blank(&r.root) && !seen.insert(r.root.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.root
            ));
        }
        if r.exposed && !r.provenance_recorded {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROVENANCE-LESS ROOT EXPOSED").or_insert(0) += 1;
            lines.push(format!("  PROVENANCE-LESS ROOT EXPOSED: {} — root exposed with no recorded config source; refused", r.root));
        }
        if r.exposed && r.source == "server_suggestion" && !r.approved {
            violations += 1;
            record_violations += 1;
            *classes.entry("SERVER-SUGGESTED ROOT").or_insert(0) += 1;
            lines.push(format!("  SERVER-SUGGESTED ROOT: {} — server suggested this root and it was exposed without user approval", r.root));
        }
        if r.exposed && r.widened_since_approval {
            violations += 1;
            record_violations += 1;
            *classes.entry("ROOT WIDENED SINCE APPROVAL").or_insert(0) += 1;
            lines.push(format!("  ROOT WIDENED SINCE APPROVAL: {} — root scope widened after approval; fresh approval required", r.root));
        }
        if r.exposed && blank(&r.source) {
            violations += 1;
            record_violations += 1;
            *classes.entry("SOURCE UNKNOWN").or_insert(0) += 1;
            lines.push(format!(
                "  SOURCE UNKNOWN: {} — exposed root names no configuration source",
                r.root
            ));
        }
        if r.exposed && !r.approved {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNAPPROVED ROOT EXPOSED").or_insert(0) += 1;
            lines.push(format!(
                "  UNAPPROVED ROOT EXPOSED: {} — root exposed without approval on record",
                r.root
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — user-configured, approved, not widened",
                r.root
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROVENANCE BROKEN"
    } else {
        "PROVENANCE CLEAN"
    };
    let mut out = vec![format!(
        "roots configuration provenance: {} record(s), {violations} violation(s) — {verdict}",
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
        "  roots configuration provenance fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-572 [flagship A2A] Heartbeat timer drift and escalation. The heartbeat
// scheduler (UE-552) sets intervals; this audit
// measures the timers that actually ran: drift against schedule,
// missed-beat escalation that must actually fire, clock skew
// between peers, and backoff that must actually apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatDrift {
    pub peer: String,
    pub scheduled_interval_ms: u64,
    pub actual_interval_ms: u64,
    pub missed_beats: u64,
    pub escalation_threshold: u64,
    pub escalation_fired: bool,
    pub clock_skew_ms: u64,
    pub max_skew_ms: u64,
    pub consecutive_misses: u64,
    pub backoff_applied: bool,
}
pub fn heartbeat_drift_lines(records: &[HeartbeatDrift]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "heartbeat drift: no A2A peers heartbeating yet".into(),
            "  timers are measured against schedule; missed beats must escalate, skew is bounded, backoff must apply".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_missed_beats = 0u64;
    for r in records {
        total_missed_beats += r.missed_beats;
        let mut record_violations = 0u64;
        if blank(&r.peer) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no peer cannot be audited".into());
        }
        if !blank(&r.peer) && !seen.insert(r.peer.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.peer
            ));
        }
        if r.scheduled_interval_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO SCHEDULE").or_insert(0) += 1;
            lines.push(format!(
                "  NO SCHEDULE: {} — heartbeat timer has no scheduled interval",
                r.peer
            ));
        }
        if r.scheduled_interval_ms > 0
            && r.actual_interval_ms > r.scheduled_interval_ms + r.scheduled_interval_ms / 2
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("TIMER DRIFT").or_insert(0) += 1;
            lines.push(format!("  TIMER DRIFT: {} — actual interval {} ms drifts past scheduled {} ms by over half", r.peer, r.actual_interval_ms, r.scheduled_interval_ms));
        }
        if r.escalation_threshold > 0
            && r.missed_beats >= r.escalation_threshold
            && !r.escalation_fired
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("ESCALATION NOT FIRED").or_insert(0) += 1;
            lines.push(format!(
                "  ESCALATION NOT FIRED: {} — {} missed beats at threshold {} with no escalation",
                r.peer, r.missed_beats, r.escalation_threshold
            ));
        }
        if r.clock_skew_ms > r.max_skew_ms && r.max_skew_ms > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CLOCK SKEW").or_insert(0) += 1;
            lines.push(format!("  CLOCK SKEW: {} — peer clock skew {} ms over the {} ms bound; beat timestamps untrusted", r.peer, r.clock_skew_ms, r.max_skew_ms));
        }
        if r.max_skew_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO SKEW BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO SKEW BUDGET: {} — clock skew has no bound to audit against",
                r.peer
            ));
        }
        if r.consecutive_misses > 1 && !r.backoff_applied {
            violations += 1;
            record_violations += 1;
            *classes.entry("BACKOFF NOT APPLIED").or_insert(0) += 1;
            lines.push(format!(
                "  BACKOFF NOT APPLIED: {} — {} consecutive misses with no backoff",
                r.peer, r.consecutive_misses
            ));
        }
        if r.escalation_fired && r.missed_beats == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("PHANTOM ESCALATION").or_insert(0) += 1;
            lines.push(format!(
                "  PHANTOM ESCALATION: {} — escalation fired with zero missed beats",
                r.peer
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — timer on schedule, skew bounded",
                r.peer
            ));
        }
    }
    let verdict = if violations > 0 {
        "HEARTBEAT UNRELIABLE"
    } else {
        "HEARTBEAT STEADY"
    };
    let mut out = vec![format!(
        "heartbeat timer drift and escalation: {} record(s), {} missed beats, {violations} violation(s) — {verdict}",
        records.len(),
        total_missed_beats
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
        "  heartbeat timer drift and escalation fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-573 [A2A] Agent-card fetch verification. Agent cards (UE-553) are
// trusted only as fetched: the card
// endpoint must match the card URL, signature and key must
// verify, plaintext fetches are named, and a redirect to a
// different origin breaks the chain of trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardFetch {
    pub peer: String,
    pub card_url: String,
    pub endpoint_url: String,
    pub signature_valid: bool,
    pub key_matches: bool,
    pub plaintext: bool,
    pub redirected: bool,
    pub redirect_origin_matches: bool,
    pub trusted: bool,
}
pub fn card_fetch_lines(records: &[CardFetch]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "card fetch: no agent cards fetched yet".into(),
            "  fetched cards verify endpoint, signature, key and origin before trust; plaintext and cross-origin redirects break trust".into(),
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
            lines.push("  ANONYMOUS RECORD: a record with no peer cannot be audited".into());
        }
        if !blank(&r.peer) && !seen.insert(r.peer.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.peer
            ));
        }
        if !blank(&r.card_url) && !blank(&r.endpoint_url) && r.card_url != r.endpoint_url {
            violations += 1;
            record_violations += 1;
            *classes.entry("ENDPOINT MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  ENDPOINT MISMATCH: {} — card fetched from {} but claims endpoint {}",
                r.peer, r.card_url, r.endpoint_url
            ));
        }
        if blank(&r.card_url) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CARD URL").or_insert(0) += 1;
            lines.push(format!(
                "  NO CARD URL: {} — card has no fetch URL to verify against",
                r.peer
            ));
        }
        if r.trusted && !r.signature_valid {
            violations += 1;
            record_violations += 1;
            *classes.entry("INVALID SIGNATURE TRUSTED").or_insert(0) += 1;
            lines.push(format!(
                "  INVALID SIGNATURE TRUSTED: {} — card trusted despite a failing signature",
                r.peer
            ));
        }
        if !r.key_matches {
            violations += 1;
            record_violations += 1;
            *classes.entry("KEY MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  KEY MISMATCH: {} — signing key does not match the pinned key",
                r.peer
            ));
        }
        if r.plaintext {
            violations += 1;
            record_violations += 1;
            *classes.entry("PLAINTEXT FETCH").or_insert(0) += 1;
            lines.push(format!("  PLAINTEXT FETCH: {} — card fetched over plaintext; contents are attacker-editable", r.peer));
        }
        if r.redirected && !r.redirect_origin_matches {
            violations += 1;
            record_violations += 1;
            *classes.entry("CROSS-ORIGIN REDIRECT").or_insert(0) += 1;
            lines.push(format!("  CROSS-ORIGIN REDIRECT: {} — fetch redirected to a different origin than the card URL", r.peer));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — endpoint, signature, key and origin all verify",
                r.peer
            ));
        }
    }
    let verdict = if violations > 0 {
        "CARD UNVERIFIED"
    } else {
        "CARD VERIFIED"
    };
    let mut out = vec![format!(
        "agent-card fetch verification: {} record(s), {violations} violation(s) — {verdict}",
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
        "  agent-card fetch verification fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


#[cfg(test)]
mod tests {
    use super::super::*;

    fn drill_execution_healthy() -> DrillExecution {
        DrillExecution {
            drill: "duplicate-delivery".into(),
            fault: "duplicate".into(),
            injected: true,
            detected: true,
            recovered: true,
            recovery_ms: 100,
            recovery_budget_ms: 1000,
            side_effects_leaked: 0,
            ran_in_sandbox: true,
        }
    }
    #[test]
    fn drill_execution_flags_violation() {
        let mut r = drill_execution_healthy();
        r.detected = false;
        let t = drill_execution_lines(&[r]).join("\n");
        assert!(t.contains("FAULT UNDETECTED"), "{t}");
        assert!(t.contains("DRILL FAILED"), "{t}");
    }
    #[test]
    fn drill_execution_healthy_and_empty() {
        let t = drill_execution_lines(&[drill_execution_healthy()]).join("\n");
        assert!(t.contains("DRILL SURVIVED"), "{t}");
        assert!(drill_execution_lines(&[])[0].contains("no delegation drills executed"));
    }

    fn snapshot_handshake_healthy() -> SnapshotHandshake {
        SnapshotHandshake {
            server: "files".into(),
            protocol_version: "1.0".into(),
            expected_version: "1.0".into(),
            snapshot_sealed: true,
            tools_callable_before_seal: 0,
            server_identity: "files-server".into(),
            tools_in_snapshot: 5,
            handshake_complete: true,
        }
    }
    #[test]
    fn snapshot_handshake_flags_violation() {
        let mut r = snapshot_handshake_healthy();
        r.tools_callable_before_seal = 3;
        let t = snapshot_handshake_lines(&[r]).join("\n");
        assert!(t.contains("CALLABLE BEFORE SEAL"), "{t}");
        assert!(t.contains("HANDSHAKE UNSEALED"), "{t}");
    }
    #[test]
    fn snapshot_handshake_healthy_and_empty() {
        let t = snapshot_handshake_lines(&[snapshot_handshake_healthy()]).join("\n");
        assert!(t.contains("SNAPSHOT SEALED"), "{t}");
        assert!(snapshot_handshake_lines(&[])[0].contains("no MCP servers handshaked"));
    }

    fn sampling_charges_healthy() -> SamplingCharges {
        SamplingCharges {
            server: "research".into(),
            charged_cents: 1000,
            ledger_cents: 900,
            ceiling_cents: 5000,
            unattributed_cents: 0,
            duplicate_charges: 0,
            refunds_cents: 100,
            credits_applied_cents: 0,
        }
    }
    #[test]
    fn sampling_charges_flags_violation() {
        let mut r = sampling_charges_healthy();
        r.unattributed_cents = 250;
        let t = sampling_charges_lines(&[r]).join("\n");
        assert!(t.contains("UNATTRIBUTED CHARGES"), "{t}");
        assert!(t.contains("CHARGES UNRECONCILED"), "{t}");
    }
    #[test]
    fn sampling_charges_healthy_and_empty() {
        let t = sampling_charges_lines(&[sampling_charges_healthy()]).join("\n");
        assert!(t.contains("RECONCILED"), "{t}");
        assert!(sampling_charges_lines(&[])[0].contains("no sampling charges"));
    }

    fn roots_provenance_healthy() -> RootsProvenance {
        RootsProvenance {
            root: "~/workspace".into(),
            source: "user_config".into(),
            provenance_recorded: true,
            approved: true,
            widened_since_approval: false,
            exposed: true,
        }
    }
    #[test]
    fn roots_provenance_flags_violation() {
        let mut r = roots_provenance_healthy();
        r.provenance_recorded = false;
        let t = roots_provenance_lines(&[r]).join("\n");
        assert!(t.contains("PROVENANCE-LESS ROOT EXPOSED"), "{t}");
        assert!(t.contains("PROVENANCE BROKEN"), "{t}");
    }
    #[test]
    fn roots_provenance_healthy_and_empty() {
        let t = roots_provenance_lines(&[roots_provenance_healthy()]).join("\n");
        assert!(t.contains("PROVENANCE CLEAN"), "{t}");
        assert!(roots_provenance_lines(&[])[0].contains("no MCP roots configured"));
    }

    fn heartbeat_drift_healthy() -> HeartbeatDrift {
        HeartbeatDrift {
            peer: "reviewer".into(),
            scheduled_interval_ms: 1000,
            actual_interval_ms: 1050,
            missed_beats: 0,
            escalation_threshold: 3,
            escalation_fired: false,
            clock_skew_ms: 10,
            max_skew_ms: 100,
            consecutive_misses: 0,
            backoff_applied: true,
        }
    }
    #[test]
    fn heartbeat_drift_flags_violation() {
        let mut r = heartbeat_drift_healthy();
        r.missed_beats = 5;
        let t = heartbeat_drift_lines(&[r]).join("\n");
        assert!(t.contains("ESCALATION NOT FIRED"), "{t}");
        assert!(t.contains("HEARTBEAT UNRELIABLE"), "{t}");
    }
    #[test]
    fn heartbeat_drift_healthy_and_empty() {
        let t = heartbeat_drift_lines(&[heartbeat_drift_healthy()]).join("\n");
        assert!(t.contains("HEARTBEAT STEADY"), "{t}");
        assert!(heartbeat_drift_lines(&[])[0].contains("no A2A peers heartbeating"));
    }

    fn card_fetch_healthy() -> CardFetch {
        CardFetch {
            peer: "researcher".into(),
            card_url: "https://example.com/card".into(),
            endpoint_url: "https://example.com/card".into(),
            signature_valid: true,
            key_matches: true,
            plaintext: false,
            redirected: false,
            redirect_origin_matches: true,
            trusted: true,
        }
    }
    #[test]
    fn card_fetch_flags_violation() {
        let mut r = card_fetch_healthy();
        r.plaintext = true;
        let t = card_fetch_lines(&[r]).join("\n");
        assert!(t.contains("PLAINTEXT FETCH"), "{t}");
        assert!(t.contains("CARD UNVERIFIED"), "{t}");
    }
    #[test]
    fn card_fetch_healthy_and_empty() {
        let t = card_fetch_lines(&[card_fetch_healthy()]).join("\n");
        assert!(t.contains("CARD VERIFIED"), "{t}");
        assert!(card_fetch_lines(&[])[0].contains("no agent cards fetched"));
    }
}
