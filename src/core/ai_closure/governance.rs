//! Emitter registration, stale-plan detection, authority minting, regret calibration (UE-561/563/565/566).
#[allow(unused_imports)]
use super::*;

// UE-561 [flagship RP-05] Turn-outcome emitter registration. The emission
// contract (UE-541) governs sequenced outcomes; this
// gate governs who may emit at all. Outcomes from unregistered
// agents are rejected, registration after the first outcome is too
// late to sequence honestly, deregistration with pending outcomes
// orphans turns, and a registered emitter without a heartbeat is
// indistinguishable from a stalled agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmitterRegistration {
    pub agent: String,
    pub registered: bool,
    pub outcomes_emitted: u64,
    pub outcomes_before_registration: u64,
    pub pending_outcomes: u64,
    pub deregistered: bool,
    pub heartbeat_interval_ms: u64,
    pub heartbeats_seen: u64,
}
pub fn emitter_registration_lines(records: &[EmitterRegistration]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "emitter registration: no agent emitters registered yet".into(),
            "  each agent registers before its first outcome; unregistered, late, orphaned and heartbeat-less emitters are rejected here".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_outcomes_emitted = 0u64;
    let mut total_pending_outcomes = 0u64;
    for r in records {
        total_outcomes_emitted += r.outcomes_emitted;
        total_pending_outcomes += r.pending_outcomes;
        let mut record_violations = 0u64;
        if blank(&r.agent) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no agent cannot be audited".into());
        }
        if !blank(&r.agent) && !seen.insert(r.agent.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.agent
            ));
        }
        if !r.registered && r.outcomes_emitted > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNREGISTERED EMITTER").or_insert(0) += 1;
            lines.push(format!("  UNREGISTERED EMITTER: {} — {} outcome(s) from an agent that never registered; rejected", r.agent, r.outcomes_emitted));
        }
        if r.outcomes_before_registration > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("LATE REGISTRATION").or_insert(0) += 1;
            lines.push(format!("  LATE REGISTRATION: {} — {} outcome(s) preceded registration; sequence origin unprovable", r.agent, r.outcomes_before_registration));
        }
        if r.deregistered && r.pending_outcomes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("DEREGISTERED WITH PENDING").or_insert(0) += 1;
            lines.push(format!("  DEREGISTERED WITH PENDING: {} — {} pending outcome(s) orphaned by deregistration", r.agent, r.pending_outcomes));
        }
        if r.registered && r.heartbeat_interval_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO HEARTBEAT INTERVAL").or_insert(0) += 1;
            lines.push(format!("  NO HEARTBEAT INTERVAL: {} — registered with no heartbeat cadence; stall detection blind", r.agent));
        }
        if r.registered && r.heartbeats_seen == 0 && r.outcomes_emitted > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("HEARTBEAT-LESS EMITTER").or_insert(0) += 1;
            lines.push(format!(
                "  HEARTBEAT-LESS EMITTER: {} — {} outcome(s) but zero heartbeats seen",
                r.agent, r.outcomes_emitted
            ));
        }
        if !r.registered && r.pending_outcomes > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("PENDING WITHOUT REGISTRATION").or_insert(0) += 1;
            lines.push(format!("  PENDING WITHOUT REGISTRATION: {} — {} pending outcome(s) have no registered owner", r.agent, r.pending_outcomes));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — registered before emitting, heartbeat live",
                r.agent
            ));
        }
    }
    let verdict = if violations > 0 {
        "REGISTRATION BROKEN"
    } else {
        "REGISTERED"
    };
    let mut out = vec![format!(
        "turn-outcome emitter registration: {} record(s), {} outcomes, {} pending, {violations} violation(s) — {verdict}",
        records.len(),
        total_outcomes_emitted,
        total_pending_outcomes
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
        "  turn-outcome emitter registration fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-563 [RP-08] Stale-plan detection. Dual-control (RP-08): an approved
// plan is scoped to the tree it
// was made against. Files changed since planning, moved symbols,
// and approvals pinned to an old diff hash make the plan stale;
// the verdict is replan, never execute-and-hope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StalePlan {
    pub plan: String,
    pub file: String,
    pub planned_diff_hash: String,
    pub current_diff_hash: String,
    pub files_changed_since_plan: u64,
    pub symbol_moved: bool,
    pub approval_diff_hash: String,
    pub replan_done: bool,
}
pub fn stale_plan_lines(records: &[StalePlan]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "stale-plan detection: no plans tracked yet".into(),
            "  plans are pinned to a diff hash; tree drift, moved symbols and old-diff approvals force a replan verdict".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut total_files_changed_since_plan = 0u64;
    for r in records {
        total_files_changed_since_plan += r.files_changed_since_plan;
        let mut record_violations = 0u64;
        if blank(&r.file) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no file cannot be audited".into());
        }
        if blank(&r.planned_diff_hash) {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNPINNED PLAN").or_insert(0) += 1;
            lines.push(format!("  UNPINNED PLAN: {} — plan {} carries no diff hash; staleness is unprovable either way", r.file, r.plan));
        }
        if !blank(&r.planned_diff_hash)
            && !blank(&r.current_diff_hash)
            && r.planned_diff_hash != r.current_diff_hash
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE DIFF").or_insert(0) += 1;
            lines.push(format!(
                "  STALE DIFF: {} — planned against {} but tree is now {}",
                r.file, r.planned_diff_hash, r.current_diff_hash
            ));
        }
        if r.files_changed_since_plan > 0 && !r.replan_done {
            violations += 1;
            record_violations += 1;
            *classes.entry("CHANGED SINCE PLAN").or_insert(0) += 1;
            lines.push(format!(
                "  CHANGED SINCE PLAN: {} — {} file(s) changed since planning with no replan",
                r.file, r.files_changed_since_plan
            ));
        }
        if r.symbol_moved && !r.replan_done {
            violations += 1;
            record_violations += 1;
            *classes.entry("SYMBOL MOVED").or_insert(0) += 1;
            lines.push(format!(
                "  SYMBOL MOVED: {} — a planned symbol moved; edit targets are stale",
                r.file
            ));
        }
        if !blank(&r.approval_diff_hash)
            && !blank(&r.current_diff_hash)
            && r.approval_diff_hash != r.current_diff_hash
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL ON OLD DIFF").or_insert(0) += 1;
            lines.push(format!(
                "  APPROVAL ON OLD DIFF: {} — approval scoped to {} does not cover current diff {}",
                r.file, r.approval_diff_hash, r.current_diff_hash
            ));
        }
        if !blank(&r.approval_diff_hash) && blank(&r.current_diff_hash) {
            violations += 1;
            record_violations += 1;
            *classes.entry("APPROVAL UNVERIFIABLE").or_insert(0) += 1;
            lines.push(format!(
                "  APPROVAL UNVERIFIABLE: {} — approval exists but current diff hash is unknown",
                r.file
            ));
        }
        if record_violations == 0 {
            lines.push(format!("  OK: {} — tree matches the planned diff", r.file));
        }
    }
    let verdict = if violations > 0 {
        "REPLAN REQUIRED"
    } else {
        "PLAN CURRENT"
    };
    let mut out = vec![format!(
        "stale-plan detection: {} record(s), {} changed since plan, {violations} violation(s) — {verdict}",
        records.len(),
        total_files_changed_since_plan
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
        "  stale-plan detection fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-565 [RP-06] Authority minting integration audit. Receipts (UE-545)
// only bind if every authority decision is
// minted inside the gate at decision time. This audit voids
// unminted decisions, measures mint latency after the decision,
// and names decisions minted by non-gate code paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MintingIntegration {
    pub decision: String,
    pub authority: String,
    pub minted: bool,
    pub minted_by_gate: bool,
    pub decision_at_ms: u64,
    pub minted_at_ms: u64,
    pub max_mint_latency_ms: u64,
}
pub fn minting_integration_lines(records: &[MintingIntegration]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "minting integration: no authority decisions audited yet".into(),
            "  every decision must mint its receipt inside the gate, at decision time; unminted decisions are void".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for r in records {
        let mut record_violations = 0u64;
        if blank(&r.decision) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no decision cannot be audited".into());
        }
        if !blank(&r.decision) && !seen.insert(r.decision.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.decision
            ));
        }
        if !r.minted {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNMINTED DECISION VOID").or_insert(0) += 1;
            lines.push(format!("  UNMINTED DECISION VOID: {} — {} authority exercised with no receipt minted in-gate", r.decision, r.authority));
        }
        if r.minted && !r.minted_by_gate {
            violations += 1;
            record_violations += 1;
            *classes.entry("NON-GATE MINT").or_insert(0) += 1;
            lines.push(format!("  NON-GATE MINT: {} — receipt minted outside the authority gate; provenance untrusted", r.decision));
        }
        if r.minted && r.minted_at_ms > 0 && r.minted_at_ms < r.decision_at_ms {
            violations += 1;
            record_violations += 1;
            *classes.entry("MINT BEFORE DECISION").or_insert(0) += 1;
            lines.push(format!("  MINT BEFORE DECISION: {} — minted at {} ms, before the {} ms decision; clock or forgery", r.decision, r.minted_at_ms, r.decision_at_ms));
        }
        if r.minted
            && r.max_mint_latency_ms > 0
            && r.minted_at_ms > r.decision_at_ms + r.max_mint_latency_ms
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("MINT LATENCY").or_insert(0) += 1;
            lines.push(format!(
                "  MINT LATENCY: {} — minted {} ms after decision, over the {} ms bound",
                r.decision,
                r.minted_at_ms - r.decision_at_ms,
                r.max_mint_latency_ms
            ));
        }
        if r.minted && r.max_mint_latency_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO LATENCY BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO LATENCY BUDGET: {} — minting has no latency bound to audit against",
                r.decision
            ));
        }
        if blank(&r.authority) {
            violations += 1;
            record_violations += 1;
            *classes.entry("AUTHORITY-LESS DECISION").or_insert(0) += 1;
            lines.push(format!(
                "  AUTHORITY-LESS DECISION: {} — decision names no authority class",
                r.decision
            ));
        }
        if r.minted && r.minted_at_ms == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO MINT TIMESTAMP").or_insert(0) += 1;
            lines.push(format!(
                "  NO MINT TIMESTAMP: {} — minted receipt carries no timestamp",
                r.decision
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — receipt minted by the gate at decision time",
                r.decision
            ));
        }
    }
    let verdict = if violations > 0 {
        "MINTING BYPASSED"
    } else {
        "MINTED IN-GATE"
    };
    let mut out = vec![format!(
        "authority minting integration audit: {} record(s), {violations} violation(s) — {verdict}",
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
        "  authority minting integration audit fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-566 [flagship RP-01] Autonomy regret calibration. Regret pricing
// (UE-546) says what overbuying cost; calibration
// asks whether the router's predictions deserved trust: predicted
// versus actual mode cost per task class, systematic overbuying,
// and router confidence against realized success rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegretCalibration {
    pub task_class: String,
    pub predicted_mode: String,
    pub actual_mode: String,
    pub predicted_cost_cents: u64,
    pub actual_cost_cents: u64,
    pub predicted_success_pct: u64,
    pub tasks: u64,
    pub successes: u64,
    pub overbought: u64,
}
pub fn regret_calibration_lines(records: &[RegretCalibration]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "regret calibration: no task classes calibrated yet".into(),
            "  predicted mode, cost and confidence are scored against actuals per task class; was an agent necessary, and did the router know".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_tasks = 0u64;
    let mut total_overbought = 0u64;
    for r in records {
        total_tasks += r.tasks;
        total_overbought += r.overbought;
        let mut record_violations = 0u64;
        let actual_pct = pct(r.successes, r.tasks);
        let calib_err = (actual_pct - r.predicted_success_pct as f64).abs();
        if blank(&r.task_class) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no task_class cannot be audited".into());
        }
        if !blank(&r.task_class) && !seen.insert(r.task_class.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.task_class
            ));
        }
        if r.predicted_success_pct > 100 {
            violations += 1;
            record_violations += 1;
            *classes.entry("INVALID CONFIDENCE").or_insert(0) += 1;
            lines.push(format!(
                "  INVALID CONFIDENCE: {} — predicted success {}% is not a probability",
                r.task_class, r.predicted_success_pct
            ));
        }
        if r.successes > r.tasks {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE SUCCESS COUNT").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE SUCCESS COUNT: {} — {} successes over {} tasks",
                r.task_class, r.successes, r.tasks
            ));
        }
        if r.tasks >= 5 && calib_err > 20.0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("CALIBRATION ERROR").or_insert(0) += 1;
            lines.push(format!("  CALIBRATION ERROR: {} — predicted {}% success, realized {:.1}% (error {:.1} pts)", r.task_class, r.predicted_success_pct, actual_pct, calib_err));
        }
        if r.tasks > 0 && r.overbought * 2 > r.tasks {
            violations += 1;
            record_violations += 1;
            *classes.entry("SYSTEMATIC OVERBUYING").or_insert(0) += 1;
            lines.push(format!(
                "  SYSTEMATIC OVERBUYING: {} — {}/{} tasks bought more autonomy than needed",
                r.task_class, r.overbought, r.tasks
            ));
        }
        if r.predicted_cost_cents > 0 && r.actual_cost_cents > r.predicted_cost_cents * 2 {
            violations += 1;
            record_violations += 1;
            *classes.entry("COST UNDERESTIMATE").or_insert(0) += 1;
            lines.push(format!(
                "  COST UNDERESTIMATE: {} — predicted {} but spent {}",
                r.task_class,
                money(r.predicted_cost_cents),
                money(r.actual_cost_cents)
            ));
        }
        if r.actual_cost_cents > 0 && r.predicted_cost_cents > r.actual_cost_cents * 2 {
            violations += 1;
            record_violations += 1;
            *classes.entry("COST OVERESTIMATE").or_insert(0) += 1;
            lines.push(format!("  COST OVERESTIMATE: {} — predicted {} but spent {}; router is scaring itself out of cheap modes", r.task_class, money(r.predicted_cost_cents), money(r.actual_cost_cents)));
        }
        if !blank(&r.predicted_mode) && !blank(&r.actual_mode) && r.predicted_mode != r.actual_mode
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("MODE DRIFT").or_insert(0) += 1;
            lines.push(format!(
                "  MODE DRIFT: {} — router predicted {} but {} actually ran",
                r.task_class, r.predicted_mode, r.actual_mode
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — predictions track actual mode, cost and success",
                r.task_class
            ));
        }
    }
    let verdict = if violations > 0 {
        "MISCALIBRATED"
    } else {
        "CALIBRATED"
    };
    let mut out = vec![format!(
        "autonomy regret calibration: {} record(s), {} tasks, {} overbought, {violations} violation(s) — {verdict}",
        records.len(),
        total_tasks,
        total_overbought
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
        "  autonomy regret calibration fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


#[cfg(test)]
mod tests {
    use super::super::*;

    fn emitter_registration_healthy() -> EmitterRegistration {
        EmitterRegistration {
            agent: "planner".into(),
            registered: true,
            outcomes_emitted: 10,
            outcomes_before_registration: 0,
            pending_outcomes: 0,
            deregistered: false,
            heartbeat_interval_ms: 1000,
            heartbeats_seen: 5,
        }
    }
    #[test]
    fn emitter_registration_flags_violation() {
        let mut r = emitter_registration_healthy();
        r.registered = false;
        let t = emitter_registration_lines(&[r]).join("\n");
        assert!(t.contains("UNREGISTERED EMITTER"), "{t}");
        assert!(t.contains("REGISTRATION BROKEN"), "{t}");
    }
    #[test]
    fn emitter_registration_healthy_and_empty() {
        let t = emitter_registration_lines(&[emitter_registration_healthy()]).join("\n");
        assert!(t.contains("REGISTERED"), "{t}");
        assert!(emitter_registration_lines(&[])[0].contains("no agent emitters"));
    }

    fn stale_plan_healthy() -> StalePlan {
        StalePlan {
            plan: "working tree".into(),
            file: "src/app.rs".into(),
            planned_diff_hash: "abc123".into(),
            current_diff_hash: "abc123".into(),
            files_changed_since_plan: 0,
            symbol_moved: false,
            approval_diff_hash: "abc123".into(),
            replan_done: false,
        }
    }
    #[test]
    fn stale_plan_flags_violation() {
        let mut r = stale_plan_healthy();
        r.files_changed_since_plan = 3;
        let t = stale_plan_lines(&[r]).join("\n");
        assert!(t.contains("CHANGED SINCE PLAN"), "{t}");
        assert!(t.contains("REPLAN REQUIRED"), "{t}");
    }
    #[test]
    fn stale_plan_healthy_and_empty() {
        let t = stale_plan_lines(&[stale_plan_healthy()]).join("\n");
        assert!(t.contains("PLAN CURRENT"), "{t}");
        assert!(stale_plan_lines(&[])[0].contains("no plans tracked"));
    }

    fn minting_integration_healthy() -> MintingIntegration {
        MintingIntegration {
            decision: "write src/app.rs".into(),
            authority: "write".into(),
            minted: true,
            minted_by_gate: true,
            decision_at_ms: 100,
            minted_at_ms: 110,
            max_mint_latency_ms: 50,
        }
    }
    #[test]
    fn minting_integration_flags_violation() {
        let mut r = minting_integration_healthy();
        r.minted = false;
        let t = minting_integration_lines(&[r]).join("\n");
        assert!(t.contains("UNMINTED DECISION VOID"), "{t}");
        assert!(t.contains("MINTING BYPASSED"), "{t}");
    }
    #[test]
    fn minting_integration_healthy_and_empty() {
        let t = minting_integration_lines(&[minting_integration_healthy()]).join("\n");
        assert!(t.contains("MINTED IN-GATE"), "{t}");
        assert!(minting_integration_lines(&[])[0].contains("no authority decisions audited"));
    }

    fn regret_calibration_healthy() -> RegretCalibration {
        RegretCalibration {
            task_class: "refactor".into(),
            predicted_mode: "agent".into(),
            actual_mode: "agent".into(),
            predicted_cost_cents: 100,
            actual_cost_cents: 110,
            predicted_success_pct: 80,
            tasks: 10,
            successes: 8,
            overbought: 1,
        }
    }
    #[test]
    fn regret_calibration_flags_violation() {
        let mut r = regret_calibration_healthy();
        r.successes = 2;
        let t = regret_calibration_lines(&[r]).join("\n");
        assert!(t.contains("CALIBRATION ERROR"), "{t}");
        assert!(t.contains("MISCALIBRATED"), "{t}");
    }
    #[test]
    fn regret_calibration_healthy_and_empty() {
        let t = regret_calibration_lines(&[regret_calibration_healthy()]).join("\n");
        assert!(t.contains("CALIBRATED"), "{t}");
        assert!(regret_calibration_lines(&[])[0].contains("no task classes calibrated"));
    }
}
