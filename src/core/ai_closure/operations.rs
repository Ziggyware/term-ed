//! Reviewer dispatch, provider spend, profile ingestion, warning burn-down, preset registry (UE-574/575/578/579/580).
#[allow(unused_imports)]
use super::*;

// UE-574 [flagship agentic] Adversarial reviewer dispatch. The review
// verdict gate (UE-554) judges outcomes; dispatch
// governs who reviews: the same model as the author is refused,
// reviewer context stays limited (no author reasoning), dispatch
// is budget-bound, and undispositioned findings block merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewerDispatch {
    pub diff: String,
    pub author_model: String,
    pub reviewer_model: String,
    pub reviewer_saw_author_reasoning: bool,
    pub dispatch_budget_cents: u64,
    pub dispatch_spent_cents: u64,
    pub findings: u64,
    pub undispositioned_findings: u64,
    pub dispatched: bool,
    pub merge_attempted: bool,
}
pub fn reviewer_dispatch_lines(records: &[ReviewerDispatch]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "reviewer dispatch: no reviews dispatched yet".into(),
            "  a different model reviews with limited context, under budget; undispositioned findings block merge".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_findings = 0u64;
    let mut total_undispositioned_findings = 0u64;
    for r in records {
        total_findings += r.findings;
        total_undispositioned_findings += r.undispositioned_findings;
        let mut record_violations = 0u64;
        if blank(&r.diff) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no diff cannot be audited".into());
        }
        if !blank(&r.diff) && !seen.insert(r.diff.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.diff
            ));
        }
        if !blank(&r.author_model) && r.author_model == r.reviewer_model {
            violations += 1;
            record_violations += 1;
            *classes.entry("SAME MODEL AS AUTHOR").or_insert(0) += 1;
            lines.push(format!(
                "  SAME MODEL AS AUTHOR: {} — {} cannot adversarially review its own diff",
                r.diff, r.reviewer_model
            ));
        }
        if r.dispatched && blank(&r.reviewer_model) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS REVIEWER").or_insert(0) += 1;
            lines.push(format!(
                "  ANONYMOUS REVIEWER: {} — review dispatched to an unnamed model",
                r.diff
            ));
        }
        if r.reviewer_saw_author_reasoning {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONTEXT NOT LIMITED").or_insert(0) += 1;
            lines.push(format!("  CONTEXT NOT LIMITED: {} — reviewer saw author reasoning; independence compromised", r.diff));
        }
        if r.dispatch_budget_cents > 0 && r.dispatch_spent_cents > r.dispatch_budget_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("DISPATCH BUDGET OVERRUN").or_insert(0) += 1;
            lines.push(format!(
                "  DISPATCH BUDGET OVERRUN: {} — spent {} over a {} dispatch budget",
                r.diff,
                money(r.dispatch_spent_cents),
                money(r.dispatch_budget_cents)
            ));
        }
        if r.dispatched && r.dispatch_budget_cents == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO DISPATCH BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO DISPATCH BUDGET: {} — review dispatched with no budget bound",
                r.diff
            ));
        }
        if r.merge_attempted && r.undispositioned_findings > 0 {
            violations += 1;
            record_violations += 1;
            *classes
                .entry("MERGE WITH UNDISPOSITIONED FINDINGS")
                .or_insert(0) += 1;
            lines.push(format!("  MERGE WITH UNDISPOSITIONED FINDINGS: {} — {} finding(s) undispositioned at merge attempt", r.diff, r.undispositioned_findings));
        }
        if r.undispositioned_findings > r.findings {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE FINDINGS").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE FINDINGS: {} — {} undispositioned over {} findings",
                r.diff, r.undispositioned_findings, r.findings
            ));
        }
        if r.merge_attempted && !r.dispatched {
            violations += 1;
            record_violations += 1;
            *classes.entry("MERGE WITHOUT REVIEW").or_insert(0) += 1;
            lines.push(format!(
                "  MERGE WITHOUT REVIEW: {} — merge attempted with no reviewer dispatched",
                r.diff
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — independent reviewer, limited context, findings dispositioned",
                r.diff
            ));
        }
    }
    let verdict = if violations > 0 {
        "DISPATCH INVALID"
    } else {
        "DISPATCH VALID"
    };
    let mut out = vec![format!(
        "adversarial reviewer dispatch: {} record(s), {} findings, {} undispositioned, {violations} violation(s) — {verdict}",
        records.len(),
        total_findings,
        total_undispositioned_findings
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
        "  adversarial reviewer dispatch fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-575 [agentic] Provider spend feed attribution. Cost per accepted
// artifact (UE-555) divides true spend; this
// feed proves the spend is attributable: every cent to an agent
// and task, nothing after task completion, one currency, and
// usage records behind every charge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendFeed {
    pub agent: String,
    pub task: String,
    pub spend_cents: u64,
    pub attributed_cents: u64,
    pub spend_after_completion_cents: u64,
    pub currency: String,
    pub expected_currency: String,
    pub usage_records: u64,
    pub task_complete: bool,
}
pub fn spend_feed_lines(records: &[SpendFeed]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "spend feed: no provider spend attributed yet".into(),
            "  provider usage attributes to agents and tasks; unattributed, post-completion and record-less spend named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut total_spend_cents = 0u64;
    let mut total_attributed_cents = 0u64;
    for r in records {
        total_spend_cents += r.spend_cents;
        total_attributed_cents += r.attributed_cents;
        let mut record_violations = 0u64;
        if blank(&r.agent) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no agent cannot be audited".into());
        }
        if r.attributed_cents < r.spend_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNATTRIBUTED SPEND").or_insert(0) += 1;
            lines.push(format!(
                "  UNATTRIBUTED SPEND: {} — {} of {} spend attributed to no agent/task",
                r.agent,
                money(r.spend_cents - r.attributed_cents),
                money(r.spend_cents)
            ));
        }
        if r.attributed_cents > r.spend_cents {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER-ATTRIBUTED SPEND").or_insert(0) += 1;
            lines.push(format!(
                "  OVER-ATTRIBUTED SPEND: {} — attributed {} exceeds spend {}",
                r.agent,
                money(r.attributed_cents),
                money(r.spend_cents)
            ));
        }
        if r.spend_after_completion_cents > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("SPEND AFTER COMPLETION").or_insert(0) += 1;
            lines.push(format!(
                "  SPEND AFTER COMPLETION: {} — {} spent after task {} completed",
                r.agent,
                money(r.spend_after_completion_cents),
                r.task
            ));
        }
        if !blank(&r.currency) && !blank(&r.expected_currency) && r.currency != r.expected_currency
        {
            violations += 1;
            record_violations += 1;
            *classes.entry("CURRENCY MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  CURRENCY MISMATCH: {} — spend reported in {} but ledger expects {}",
                r.agent, r.currency, r.expected_currency
            ));
        }
        if blank(&r.currency) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO CURRENCY").or_insert(0) += 1;
            lines.push(format!(
                "  NO CURRENCY: {} — spend carries no currency/unit",
                r.agent
            ));
        }
        if r.spend_cents > 0 && r.usage_records == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("MISSING USAGE RECORDS").or_insert(0) += 1;
            lines.push(format!(
                "  MISSING USAGE RECORDS: {} — {} spend with zero usage records behind it",
                r.agent,
                money(r.spend_cents)
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — every cent attributed with usage records",
                r.agent
            ));
        }
    }
    let verdict = if violations > 0 {
        "SPEND UNATTRIBUTED"
    } else {
        "SPEND ATTRIBUTED"
    };
    let mut out = vec![format!(
        "provider spend feed attribution: {} record(s), {} spend cents, {} attributed cents, {violations} violation(s) — {verdict}",
        records.len(),
        total_spend_cents,
        total_attributed_cents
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
        "  provider spend feed attribution fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-578 [AI] Profile ingestion and regression attribution. Performance
// prophecy (UE-558) is scored against measured
// profiles; ingestion guards the measurements: stale profiles,
// profiles from a different build or config, and regressions
// attributed to the wrong change all poison the score.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileIngestion {
    pub profile: String,
    pub build_id: String,
    pub current_build_id: String,
    pub age_days: u64,
    pub max_age_days: u64,
    pub config_matches: bool,
    pub regressions: u64,
    pub misattributed_regressions: u64,
    pub ingested: bool,
}
pub fn profile_ingestion_lines(records: &[ProfileIngestion]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "profile ingestion: no measured profiles ingested yet".into(),
            "  profiles ingest with build/config identity and freshness; misattributed regressions named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_regressions = 0u64;
    let mut total_misattributed_regressions = 0u64;
    for r in records {
        total_regressions += r.regressions;
        total_misattributed_regressions += r.misattributed_regressions;
        let mut record_violations = 0u64;
        if blank(&r.profile) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no profile cannot be audited".into());
        }
        if !blank(&r.profile) && !seen.insert(r.profile.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.profile
            ));
        }
        if !r.ingested {
            violations += 1;
            record_violations += 1;
            *classes.entry("PROFILE NOT INGESTED").or_insert(0) += 1;
            lines.push(format!(
                "  PROFILE NOT INGESTED: {} — measured profile never entered prophecy scoring",
                r.profile
            ));
        }
        if !blank(&r.build_id) && !blank(&r.current_build_id) && r.build_id != r.current_build_id {
            violations += 1;
            record_violations += 1;
            *classes.entry("BUILD MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  BUILD MISMATCH: {} — profile from {} scored against current build {}",
                r.profile, r.build_id, r.current_build_id
            ));
        }
        if blank(&r.build_id) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO BUILD IDENTITY").or_insert(0) += 1;
            lines.push(format!(
                "  NO BUILD IDENTITY: {} — profile names no build; attribution unprovable",
                r.profile
            ));
        }
        if r.max_age_days > 0 && r.age_days > r.max_age_days {
            violations += 1;
            record_violations += 1;
            *classes.entry("STALE PROFILE").or_insert(0) += 1;
            lines.push(format!(
                "  STALE PROFILE: {} — profile {} days old, over the {} day freshness bound",
                r.profile, r.age_days, r.max_age_days
            ));
        }
        if r.max_age_days == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO FRESHNESS BUDGET").or_insert(0) += 1;
            lines.push(format!(
                "  NO FRESHNESS BUDGET: {} — profile age has no bound to audit against",
                r.profile
            ));
        }
        if !r.config_matches {
            violations += 1;
            record_violations += 1;
            *classes.entry("CONFIG MISMATCH").or_insert(0) += 1;
            lines.push(format!(
                "  CONFIG MISMATCH: {} — profile measured under a different config than scored",
                r.profile
            ));
        }
        if r.misattributed_regressions > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("REGRESSION MISATTRIBUTED").or_insert(0) += 1;
            lines.push(format!(
                "  REGRESSION MISATTRIBUTED: {} — {} regression(s) blamed on the wrong change",
                r.profile, r.misattributed_regressions
            ));
        }
        if r.misattributed_regressions > r.regressions {
            violations += 1;
            record_violations += 1;
            *classes.entry("IMPOSSIBLE ATTRIBUTION").or_insert(0) += 1;
            lines.push(format!(
                "  IMPOSSIBLE ATTRIBUTION: {} — {} misattributed over {} regressions",
                r.profile, r.misattributed_regressions, r.regressions
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — current build/config, fresh, attribution sound",
                r.profile
            ));
        }
    }
    let verdict = if violations > 0 {
        "PROFILE POISONED"
    } else {
        "PROFILE TRUSTED"
    };
    let mut out = vec![format!(
        "profile ingestion and regression attribution: {} record(s), {} regressions, {} misattributed, {violations} violation(s) — {verdict}",
        records.len(),
        total_regressions,
        total_misattributed_regressions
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
        "  profile ingestion and regression attribution fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-579 [standing mandate] Warning burn-down feed enforcement. The burn-
// down queue (UE-559) holds dispositions; this feed
// enforces that the warning audit actually feeds it: warnings
// with no queue entry, ratchet regressions where the count went
// up, and resolved warnings still queued are all named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurndownFeed {
    pub warning_class: String,
    pub warnings: u64,
    pub queued: u64,
    pub previous_count: u64,
    pub current_count: u64,
    pub resolved_still_queued: u64,
    pub ratchet_limit: u64,
}
pub fn burndown_feed_lines(records: &[BurndownFeed]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "burn-down feed: no warning classes feeding the queue yet".into(),
            "  the warning audit feeds the burn-down queue; unqueued warnings and ratchet regressions named".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_warnings = 0u64;
    let mut total_queued = 0u64;
    for r in records {
        total_warnings += r.warnings;
        total_queued += r.queued;
        let mut record_violations = 0u64;
        if blank(&r.warning_class) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push(
                "  ANONYMOUS RECORD: a record with no warning_class cannot be audited".into(),
            );
        }
        if !blank(&r.warning_class) && !seen.insert(r.warning_class.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.warning_class
            ));
        }
        if r.queued < r.warnings {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNQUEUED WARNINGS").or_insert(0) += 1;
            lines.push(format!(
                "  UNQUEUED WARNINGS: {} — {} warning(s) have no burn-down queue entry",
                r.warning_class,
                r.warnings - r.queued
            ));
        }
        if r.current_count > r.previous_count {
            violations += 1;
            record_violations += 1;
            *classes.entry("RATCHET REGRESSION").or_insert(0) += 1;
            lines.push(format!(
                "  RATCHET REGRESSION: {} — count rose {} -> {}; the ratchet only turns one way",
                r.warning_class, r.previous_count, r.current_count
            ));
        }
        if r.ratchet_limit > 0 && r.current_count > r.ratchet_limit {
            violations += 1;
            record_violations += 1;
            *classes.entry("OVER RATCHET LIMIT").or_insert(0) += 1;
            lines.push(format!(
                "  OVER RATCHET LIMIT: {} — {} warnings over the {} ratchet limit",
                r.warning_class, r.current_count, r.ratchet_limit
            ));
        }
        if r.resolved_still_queued > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("RESOLVED STILL QUEUED").or_insert(0) += 1;
            lines.push(format!(
                "  RESOLVED STILL QUEUED: {} — {} resolved warning(s) still occupy the queue",
                r.warning_class, r.resolved_still_queued
            ));
        }
        if r.queued > r.warnings + r.resolved_still_queued {
            violations += 1;
            record_violations += 1;
            *classes.entry("QUEUE INFLATED").or_insert(0) += 1;
            lines.push(format!(
                "  QUEUE INFLATED: {} — queue holds {} entries against {} warnings",
                r.warning_class, r.queued, r.warnings
            ));
        }
        if r.ratchet_limit == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO RATCHET").or_insert(0) += 1;
            lines.push(format!(
                "  NO RATCHET: {} — warning class has no ratchet limit to enforce",
                r.warning_class
            ));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — every warning queued, ratchet holding",
                r.warning_class
            ));
        }
    }
    let verdict = if violations > 0 {
        "FEED BROKEN"
    } else {
        "FEED ENFORCED"
    };
    let mut out = vec![format!(
        "warning burn-down feed enforcement: {} record(s), {} warnings, {} queued, {violations} violation(s) — {verdict}",
        records.len(),
        total_warnings,
        total_queued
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
        "  warning burn-down feed enforcement fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


// UE-580 [standing mandate] Settings preset definition registry. The preset
// compiler (UE-560) expands presets; the registry
// governs their definitions for the settings UI: duplicate names
// refused, unknown settings named, every preset described for an
// audience, and built-ins never silently shadowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetRegistry {
    pub preset: String,
    pub description: String,
    pub audience: String,
    pub settings: u64,
    pub unknown_settings: u64,
    pub shadows_builtin: bool,
    pub registered: bool,
}
pub fn preset_registry_lines(records: &[PresetRegistry]) -> Vec<String> {
    if records.is_empty() {
        return vec![
            "preset registry: no preset definitions registered yet".into(),
            "  presets register with description and audience; duplicates, unknown settings and built-in shadowing refused".into(),
        ];
    }
    let mut lines = Vec::new();
    let mut violations = 0u64;
    let mut classes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut total_settings = 0u64;
    let mut total_unknown_settings = 0u64;
    for r in records {
        total_settings += r.settings;
        total_unknown_settings += r.unknown_settings;
        let mut record_violations = 0u64;
        if blank(&r.preset) {
            violations += 1;
            record_violations += 1;
            *classes.entry("ANONYMOUS RECORD").or_insert(0) += 1;
            lines.push("  ANONYMOUS RECORD: a record with no preset cannot be audited".into());
        }
        if !blank(&r.preset) && !seen.insert(r.preset.as_str()) {
            violations += 1;
            record_violations += 1;
            *classes.entry("DUPLICATE RECORD").or_insert(0) += 1;
            lines.push(format!(
                "  DUPLICATE RECORD: {} appears twice; audit state will diverge",
                r.preset
            ));
        }
        if r.unknown_settings > 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNKNOWN SETTING REFERENCED").or_insert(0) += 1;
            lines.push(format!(
                "  UNKNOWN SETTING REFERENCED: {} — {} setting(s) in this preset do not exist",
                r.preset, r.unknown_settings
            ));
        }
        if blank(&r.description) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO DESCRIPTION").or_insert(0) += 1;
            lines.push(format!(
                "  NO DESCRIPTION: {} — preset has no description for the settings UI",
                r.preset
            ));
        }
        if blank(&r.audience) {
            violations += 1;
            record_violations += 1;
            *classes.entry("NO AUDIENCE").or_insert(0) += 1;
            lines.push(format!(
                "  NO AUDIENCE: {} — preset names no audience it is for",
                r.preset
            ));
        }
        if r.shadows_builtin {
            violations += 1;
            record_violations += 1;
            *classes.entry("SHADOWS BUILT-IN").or_insert(0) += 1;
            lines.push(format!(
                "  SHADOWS BUILT-IN: {} — preset silently shadows a built-in of the same name",
                r.preset
            ));
        }
        if r.settings == 0 {
            violations += 1;
            record_violations += 1;
            *classes.entry("EMPTY PRESET").or_insert(0) += 1;
            lines.push(format!(
                "  EMPTY PRESET: {} — preset defines zero settings",
                r.preset
            ));
        }
        if !r.registered {
            violations += 1;
            record_violations += 1;
            *classes.entry("UNREGISTERED PRESET").or_insert(0) += 1;
            lines.push(format!("  UNREGISTERED PRESET: {} — preset defined but never registered for the settings UI", r.preset));
        }
        if record_violations == 0 {
            lines.push(format!(
                "  OK: {} — described, audience named, settings known",
                r.preset
            ));
        }
    }
    let verdict = if violations > 0 {
        "REGISTRY INVALID"
    } else {
        "REGISTRY VALID"
    };
    let mut out = vec![format!(
        "settings preset definition registry: {} record(s), {} settings defined, {} unknown settings, {violations} violation(s) — {verdict}",
        records.len(),
        total_settings,
        total_unknown_settings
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
        "  settings preset definition registry fingerprint {:016x}; nothing auto-applies from this panel",
        fnv1a(&format!("{records:?}"))
    ));
    out
}


#[cfg(test)]
mod tests {
    use super::super::*;

    fn reviewer_dispatch_healthy() -> ReviewerDispatch {
        ReviewerDispatch {
            diff: "diff-1".into(),
            author_model: "model-a".into(),
            reviewer_model: "model-b".into(),
            reviewer_saw_author_reasoning: false,
            dispatch_budget_cents: 1000,
            dispatch_spent_cents: 500,
            findings: 2,
            undispositioned_findings: 0,
            dispatched: true,
            merge_attempted: false,
        }
    }
    #[test]
    fn reviewer_dispatch_flags_violation() {
        let mut r = reviewer_dispatch_healthy();
        r.reviewer_model = "model-a".into();
        let t = reviewer_dispatch_lines(&[r]).join("\n");
        assert!(t.contains("SAME MODEL AS AUTHOR"), "{t}");
        assert!(t.contains("DISPATCH INVALID"), "{t}");
    }
    #[test]
    fn reviewer_dispatch_healthy_and_empty() {
        let t = reviewer_dispatch_lines(&[reviewer_dispatch_healthy()]).join("\n");
        assert!(t.contains("DISPATCH VALID"), "{t}");
        assert!(reviewer_dispatch_lines(&[])[0].contains("no reviews dispatched"));
    }

    fn spend_feed_healthy() -> SpendFeed {
        SpendFeed {
            agent: "coder".into(),
            task: "refactor".into(),
            spend_cents: 1000,
            attributed_cents: 1000,
            spend_after_completion_cents: 0,
            currency: "USD".into(),
            expected_currency: "USD".into(),
            usage_records: 5,
            task_complete: false,
        }
    }
    #[test]
    fn spend_feed_flags_violation() {
        let mut r = spend_feed_healthy();
        r.attributed_cents = 400;
        let t = spend_feed_lines(&[r]).join("\n");
        assert!(t.contains("UNATTRIBUTED SPEND"), "{t}");
        assert!(t.contains("SPEND UNATTRIBUTED"), "{t}");
    }
    #[test]
    fn spend_feed_healthy_and_empty() {
        let t = spend_feed_lines(&[spend_feed_healthy()]).join("\n");
        assert!(t.contains("SPEND ATTRIBUTED"), "{t}");
        assert!(spend_feed_lines(&[])[0].contains("no provider spend attributed"));
    }

    fn profile_ingestion_healthy() -> ProfileIngestion {
        ProfileIngestion {
            profile: "startup".into(),
            build_id: "build-1".into(),
            current_build_id: "build-1".into(),
            age_days: 1,
            max_age_days: 7,
            config_matches: true,
            regressions: 1,
            misattributed_regressions: 0,
            ingested: true,
        }
    }
    #[test]
    fn profile_ingestion_flags_violation() {
        let mut r = profile_ingestion_healthy();
        r.build_id = "build-0".into();
        let t = profile_ingestion_lines(&[r]).join("\n");
        assert!(t.contains("BUILD MISMATCH"), "{t}");
        assert!(t.contains("PROFILE POISONED"), "{t}");
    }
    #[test]
    fn profile_ingestion_healthy_and_empty() {
        let t = profile_ingestion_lines(&[profile_ingestion_healthy()]).join("\n");
        assert!(t.contains("PROFILE TRUSTED"), "{t}");
        assert!(profile_ingestion_lines(&[])[0].contains("no measured profiles ingested"));
    }

    fn burndown_feed_healthy() -> BurndownFeed {
        BurndownFeed {
            warning_class: "dead_code".into(),
            warnings: 10,
            queued: 10,
            previous_count: 12,
            current_count: 10,
            resolved_still_queued: 0,
            ratchet_limit: 20,
        }
    }
    #[test]
    fn burndown_feed_flags_violation() {
        let mut r = burndown_feed_healthy();
        r.current_count = 15;
        let t = burndown_feed_lines(&[r]).join("\n");
        assert!(t.contains("RATCHET REGRESSION"), "{t}");
        assert!(t.contains("FEED BROKEN"), "{t}");
    }
    #[test]
    fn burndown_feed_healthy_and_empty() {
        let t = burndown_feed_lines(&[burndown_feed_healthy()]).join("\n");
        assert!(t.contains("FEED ENFORCED"), "{t}");
        assert!(burndown_feed_lines(&[])[0].contains("no warning classes feeding"));
    }

    fn preset_registry_healthy() -> PresetRegistry {
        PresetRegistry {
            preset: "balanced".into(),
            description: "everyday defaults".into(),
            audience: "all users".into(),
            settings: 5,
            unknown_settings: 0,
            shadows_builtin: false,
            registered: true,
        }
    }
    #[test]
    fn preset_registry_flags_violation() {
        let mut r = preset_registry_healthy();
        r.unknown_settings = 2;
        let t = preset_registry_lines(&[r]).join("\n");
        assert!(t.contains("UNKNOWN SETTING REFERENCED"), "{t}");
        assert!(t.contains("REGISTRY INVALID"), "{t}");
    }
    #[test]
    fn preset_registry_healthy_and_empty() {
        let t = preset_registry_lines(&[preset_registry_healthy()]).join("\n");
        assert!(t.contains("REGISTRY VALID"), "{t}");
        assert!(preset_registry_lines(&[])[0].contains("no preset definitions registered"));
    }
}
