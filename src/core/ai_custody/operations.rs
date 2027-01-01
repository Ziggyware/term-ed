//! UE-536..UE-540: test selection, dependency migration, provider failover, warning feed, legacy settings.
#[allow(unused_imports)]
use super::*;

// UE-536 [flagship] Counterfactual test selection. AI predicts which
// tests a change can break from changed-symbol coverage; this spine
// checks that prediction deterministically: every changed symbol must
// be covered by a selected test, predicted failures must actually be
// selected (in rank order), risky tests left unselected are named,
// and the selection must fit its budget while still saving real time
// versus the full suite. A selection that saves time by skipping the
// tests most likely to fail is blocked, not celebrated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSelection {
    pub change: String,
    pub changed_symbols: Vec<String>,
    pub selected_tests: Vec<String>,
    pub covered_symbols: Vec<String>,
    pub predicted_failure_tests: Vec<String>,
    pub unselected_risky_tests: Vec<String>,
    pub flaky_tests: Vec<String>,
    pub budget_tests: u64,
    pub full_suite_tests: u64,
    pub selected_seconds: u64,
    pub full_suite_seconds: u64,
}
pub fn test_selection_lines(selections: &[TestSelection]) -> Vec<String> {
    if selections.is_empty() {
        return vec![
            "test selection: no counterfactual selections recorded yet".into(),
            "  record changed symbols, selected tests and predicted failures; \
             coverage, risky omissions and budget savings will be audited here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "test selection: {} selection(s) audited",
        selections.len()
    )];
    let (mut ready, mut risky, mut blocked) = (0usize, 0usize, 0usize);
    let mut seen: BTreeMap<u64, String> = BTreeMap::new();
    for s in selections {
        let name = if blank(&s.change) { "<unnamed>" } else { &s.change };
        let selected: BTreeSet<&str> = s.selected_tests.iter().map(String::as_str).collect();
        let covered: BTreeSet<&str> = s.covered_symbols.iter().map(String::as_str).collect();
        let changed: BTreeSet<&str> = s.changed_symbols.iter().map(String::as_str).collect();
        let mut issues: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        if blank(&s.change) {
            issues.push("change id missing".into());
        }
        if changed.is_empty() {
            issues.push("no changed symbols recorded (selection is ungrounded)".into());
        }
        if selected.is_empty() {
            issues.push("no tests selected".into());
        }
        if selected.len() != s.selected_tests.len() {
            warnings.push(format!(
                "{} duplicate selected test(s) deduplicated",
                s.selected_tests.len() - selected.len()
            ));
        }
        let uncovered: Vec<&str> = changed.difference(&covered).copied().collect();
        if !uncovered.is_empty() {
            issues.push(format!(
                "{} changed symbol(s) covered by no selected test: {}",
                uncovered.len(),
                uncovered.join(", ")
            ));
        }
        let phantom: Vec<&str> = covered.difference(&changed).copied().collect();
        if !phantom.is_empty() {
            warnings.push(format!(
                "coverage claimed for {} unchanged symbol(s): {}",
                phantom.len(),
                phantom.join(", ")
            ));
        }
        // Predicted failures are ranked: the top prediction matters most,
        // and any predicted failure left unselected defeats the purpose.
        let mut missed: Vec<String> = Vec::new();
        for (rank, t) in s.predicted_failure_tests.iter().enumerate() {
            if !selected.contains(t.as_str()) {
                missed.push(format!("#{} {t}", rank + 1));
            }
        }
        if !missed.is_empty() {
            issues.push(format!(
                "{} predicted-failure test(s) not selected: {}",
                missed.len(),
                missed.join(", ")
            ));
        }
        let risky_left: Vec<&str> = s
            .unselected_risky_tests
            .iter()
            .map(String::as_str)
            .filter(|t| !selected.contains(t))
            .collect();
        if !risky_left.is_empty() {
            warnings.push(format!(
                "{} risky test(s) left unselected: {}",
                risky_left.len(),
                risky_left.join(", ")
            ));
        }
        let flaky_selected: Vec<&str> = s
            .flaky_tests
            .iter()
            .map(String::as_str)
            .filter(|t| selected.contains(t))
            .collect();
        if !flaky_selected.is_empty() {
            warnings.push(format!(
                "{} selected test(s) known flaky (failure will be ambiguous): {}",
                flaky_selected.len(),
                flaky_selected.join(", ")
            ));
        }
        if s.budget_tests == 0 {
            issues.push("selection budget is zero/unset".into());
        } else if selected.len() as u64 > s.budget_tests {
            issues.push(format!(
                "selection of {} exceeds budget {}",
                selected.len(),
                s.budget_tests
            ));
        }
        if s.full_suite_tests == 0 || s.full_suite_seconds == 0 {
            issues.push("full-suite size/time unknown (savings unverifiable)".into());
        } else if selected.len() as u64 > s.full_suite_tests {
            issues.push("selection larger than the full suite".into());
        }
        if s.selected_seconds > s.full_suite_seconds && s.full_suite_seconds > 0 {
            warnings.push("selected run slower than full suite (no saving)".into());
        }
        let mut fingerprint_src = s.change.clone();
        for t in &selected {
            fingerprint_src.push('|');
            fingerprint_src.push_str(t);
        }
        let fingerprint = fnv1a(&fingerprint_src);
        if let Some(prev) = seen.insert(fingerprint, name.to_string()) {
            warnings.push(format!("identical selection already recorded as {prev}"));
        }
        let coverage = pct(
            changed.intersection(&covered).count() as u64,
            changed.len() as u64,
        );
        let saved_tests = s.full_suite_tests.saturating_sub(selected.len() as u64);
        let saved_secs = s.full_suite_seconds.saturating_sub(s.selected_seconds);
        let verdict = if !issues.is_empty() {
            blocked += 1;
            "BLOCKED"
        } else if !warnings.is_empty() {
            risky += 1;
            "RISKY"
        } else {
            ready += 1;
            "READY"
        };
        lines.push(format!(
            "  {verdict} {name}: {}/{} test(s) selected ({:.1}% of suite, saves {} test(s)/{}s), \
             symbol coverage {:.1}%, {} predicted failure(s) ranked",
            selected.len(),
            s.full_suite_tests,
            pct(selected.len() as u64, s.full_suite_tests),
            saved_tests,
            saved_secs,
            coverage,
            s.predicted_failure_tests.len()
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
        for w in &warnings {
            lines.push(format!("    WARN: {w}"));
        }
    }
    lines.push(format!(
        "verdict: {ready} ready, {risky} risky, {blocked} blocked — blocked selections \
         must widen coverage or select the predicted failures before running"
    ));
    lines
}

// UE-537 AI dependency-migration verification. An AI-planned upgrade is
// only as good as its call-site accounting: every breaking change must
// map to updated call sites, every updated site must be verified, any
// unverified usage blocks the migration by name, and a rollback pin
// naming the old version must exist before the new one lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyMigration {
    pub dependency: String,
    pub from_version: String,
    pub to_version: String,
    pub breaking_changes: Vec<String>,
    pub call_sites_total: u64,
    pub call_sites_updated: u64,
    pub call_sites_verified: u64,
    pub unverified_usages: Vec<String>,
    pub rollback_pin: String,
    pub tests_passed: u64,
    pub tests_total: u64,
}
pub fn dependency_migration_verification_lines(
    migrations: &[DependencyMigration],
) -> Vec<String> {
    if migrations.is_empty() {
        return vec![
            "dependency migration: no migrations recorded yet".into(),
            "  record breaking changes, call-site updates and a rollback pin; \
             unverified usages will block the migration here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "dependency migration: {} migration(s) audited",
        migrations.len()
    )];
    let (mut ready, mut blocked) = (0usize, 0usize);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for m in migrations {
        let name = if blank(&m.dependency) {
            "<unnamed>"
        } else {
            &m.dependency
        };
        let mut issues: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        if blank(&m.dependency) {
            issues.push("dependency name missing".into());
        }
        if blank(&m.from_version) || blank(&m.to_version) {
            issues.push("from/to version missing".into());
        } else if m.from_version.trim() == m.to_version.trim() {
            issues.push(format!("from == to ({}) — not a migration", m.from_version));
        }
        if !seen.insert(format!("{}->{}", m.dependency, m.to_version)) {
            warnings.push("duplicate migration record for this dependency/version".into());
        }
        if m.call_sites_verified > m.call_sites_updated {
            issues.push(format!(
                "verified ({}) exceeds updated ({}) call sites — counts inconsistent",
                m.call_sites_verified, m.call_sites_updated
            ));
        }
        if m.call_sites_updated > m.call_sites_total {
            issues.push(format!(
                "updated ({}) exceeds total ({}) call sites — counts inconsistent",
                m.call_sites_updated, m.call_sites_total
            ));
        }
        if !m.breaking_changes.is_empty() && m.call_sites_total == 0 {
            issues.push(format!(
                "{} breaking change(s) declared but no call sites inventoried",
                m.breaking_changes.len()
            ));
        }
        let not_updated = m.call_sites_total.saturating_sub(m.call_sites_updated);
        if not_updated > 0 && !m.breaking_changes.is_empty() {
            issues.push(format!(
                "{not_updated} call site(s) not updated for {} breaking change(s): {}",
                m.breaking_changes.len(),
                m.breaking_changes.join("; ")
            ));
        } else if not_updated > 0 {
            warnings.push(format!(
                "{not_updated} call site(s) not updated (no breaking changes declared)"
            ));
        }
        let unverified: BTreeSet<&str> =
            m.unverified_usages.iter().map(String::as_str).collect();
        if !unverified.is_empty() {
            issues.push(format!(
                "{} unverified usage(s) block migration: {}",
                unverified.len(),
                unverified.iter().copied().collect::<Vec<_>>().join(", ")
            ));
        }
        let updated_unverified = m
            .call_sites_updated
            .saturating_sub(m.call_sites_verified);
        if updated_unverified > 0 && unverified.is_empty() {
            warnings.push(format!(
                "{updated_unverified} updated call site(s) not yet verified (unnamed)"
            ));
        }
        if blank(&m.rollback_pin) {
            issues.push("no rollback pin recorded".into());
        } else if !blank(&m.from_version) && !m.rollback_pin.contains(m.from_version.trim()) {
            issues.push(format!(
                "rollback pin '{}' does not name from-version {}",
                m.rollback_pin, m.from_version
            ));
        }
        if m.tests_total == 0 {
            warnings.push("no migration tests recorded".into());
        } else if m.tests_passed > m.tests_total {
            issues.push("tests passed exceeds tests total — counts inconsistent".into());
        } else if m.tests_passed < m.tests_total {
            issues.push(format!(
                "{}/{} migration test(s) failing",
                m.tests_total - m.tests_passed,
                m.tests_total
            ));
        }
        let verdict = if issues.is_empty() {
            ready += 1;
            "READY"
        } else {
            blocked += 1;
            "BLOCKED"
        };
        lines.push(format!(
            "  {verdict} {name} {} -> {}: {} breaking change(s), call sites \
             {}/{} updated, {}/{} verified ({:.1}%), tests {}/{}, rollback pin '{}'",
            m.from_version,
            m.to_version,
            m.breaking_changes.len(),
            m.call_sites_updated,
            m.call_sites_total,
            m.call_sites_verified,
            m.call_sites_total,
            pct(m.call_sites_verified, m.call_sites_total),
            m.tests_passed,
            m.tests_total,
            if blank(&m.rollback_pin) {
                "<none>"
            } else {
                &m.rollback_pin
            }
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
        for w in &warnings {
            lines.push(format!("    WARN: {w}"));
        }
    }
    lines.push(format!(
        "verdict: {ready} ready, {blocked} blocked — blocked migrations keep the \
         rollback pin and do not land until every usage is verified"
    ));
    lines
}

// UE-538 Provider failover audit. Standing rule: try ALL providers
// before surfacing an error. This spine audits each request's failover
// chain in order — causes (429/timeout/other), what the retries cost in
// money and latency against budget, and, hardest, any request that
// errored while a configured provider was never tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFailover {
    pub request: String,
    pub configured_providers: Vec<String>,
    pub attempted_providers: Vec<String>,
    pub failed_providers: Vec<String>,
    pub failure_causes: Vec<String>,
    pub succeeded_provider: String,
    pub cost_cents: u64,
    pub budget_cents: u64,
    pub latency_ms: u64,
    pub latency_budget_ms: u64,
}
pub fn provider_failover_lines(events: &[ProviderFailover]) -> Vec<String> {
    if events.is_empty() {
        return vec![
            "provider failover: no failover events recorded yet".into(),
            "  record each request's attempted chain and causes; erroring \
             before every provider was tried will be flagged here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "provider failover: {} request(s) audited",
        events.len()
    )];
    let (mut clean, mut violated) = (0usize, 0usize);
    let (mut total_cost, mut total_latency, mut total_failovers) = (0u64, 0u64, 0u64);
    let (mut n_429, mut n_timeout, mut n_other) = (0usize, 0usize, 0usize);
    for e in events {
        let name = if blank(&e.request) { "<unnamed>" } else { &e.request };
        let configured: BTreeSet<&str> =
            e.configured_providers.iter().map(String::as_str).collect();
        let attempted: BTreeSet<&str> =
            e.attempted_providers.iter().map(String::as_str).collect();
        let failed: BTreeSet<&str> = e.failed_providers.iter().map(String::as_str).collect();
        let mut issues: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        if blank(&e.request) {
            issues.push("request id missing".into());
        }
        if configured.is_empty() {
            issues.push("no configured providers recorded (try-all unverifiable)".into());
        }
        if attempted.is_empty() {
            issues.push("no provider attempted".into());
        }
        if attempted.len() != e.attempted_providers.len() {
            warnings.push("same provider attempted more than once in chain".into());
        }
        let unconfigured: Vec<&str> = attempted.difference(&configured).copied().collect();
        if !unconfigured.is_empty() && !configured.is_empty() {
            warnings.push(format!(
                "attempted provider(s) not in configured set: {}",
                unconfigured.join(", ")
            ));
        }
        let failed_not_attempted: Vec<&str> =
            failed.difference(&attempted).copied().collect();
        if !failed_not_attempted.is_empty() {
            issues.push(format!(
                "failed provider(s) never attempted: {}",
                failed_not_attempted.join(", ")
            ));
        }
        if e.failure_causes.len() != e.failed_providers.len() {
            warnings.push(format!(
                "{} failure cause(s) for {} failed provider(s) — causes incomplete",
                e.failure_causes.len(),
                e.failed_providers.len()
            ));
        }
        for cause in &e.failure_causes {
            let c = cause.to_ascii_lowercase();
            if c.contains("429") || c.contains("rate") {
                n_429 += 1;
            } else if c.contains("timeout") || c.contains("timed out") {
                n_timeout += 1;
            } else {
                n_other += 1;
            }
        }
        let never_tried: Vec<&str> = configured.difference(&attempted).copied().collect();
        if blank(&e.succeeded_provider) {
            if !never_tried.is_empty() {
                issues.push(format!(
                    "TRY-ALL VIOLATION: errored with {} configured provider(s) never tried: {}",
                    never_tried.len(),
                    never_tried.join(", ")
                ));
            }
        } else {
            if !attempted.contains(e.succeeded_provider.as_str()) {
                issues.push(format!(
                    "succeeded provider '{}' not in attempted chain",
                    e.succeeded_provider
                ));
            }
            if failed.contains(e.succeeded_provider.as_str()) {
                issues.push(format!(
                    "succeeded provider '{}' also recorded failed",
                    e.succeeded_provider
                ));
            }
            // Success should end the chain: attempts after it are waste.
            if let Some(pos) = e
                .attempted_providers
                .iter()
                .position(|p| p == &e.succeeded_provider)
            {
                if pos + 1 < e.attempted_providers.len() {
                    warnings.push(format!(
                        "{} attempt(s) recorded after success at chain position {}",
                        e.attempted_providers.len() - pos - 1,
                        pos + 1
                    ));
                }
            }
        }
        if e.budget_cents > 0 && e.cost_cents > e.budget_cents {
            warnings.push(format!(
                "cost {} exceeds budget {}",
                money(e.cost_cents),
                money(e.budget_cents)
            ));
        }
        if e.latency_budget_ms > 0 && e.latency_ms > e.latency_budget_ms {
            warnings.push(format!(
                "latency {}ms exceeds budget {}ms",
                e.latency_ms, e.latency_budget_ms
            ));
        }
        let failovers = e.attempted_providers.len().saturating_sub(1) as u64;
        total_failovers += failovers;
        total_cost += e.cost_cents;
        total_latency += e.latency_ms;
        let verdict = if issues.is_empty() {
            clean += 1;
            "CLEAN"
        } else {
            violated += 1;
            "VIOLATION"
        };
        lines.push(format!(
            "  {verdict} {name}: chain {} -> {}, {failovers} failover(s), cost {}, \
             latency {}ms",
            if e.attempted_providers.is_empty() {
                "<none>".to_string()
            } else {
                e.attempted_providers.join(" -> ")
            },
            if blank(&e.succeeded_provider) {
                "ERROR".to_string()
            } else {
                format!("ok via {}", e.succeeded_provider)
            },
            money(e.cost_cents),
            e.latency_ms
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
        for w in &warnings {
            lines.push(format!("    WARN: {w}"));
        }
    }
    lines.push(format!(
        "totals: {total_failovers} failover(s), cost {}, latency {}ms; causes: \
         {n_429} rate-limit/429, {n_timeout} timeout, {n_other} other",
        money(total_cost),
        total_latency
    ));
    lines.push(format!(
        "verdict: {clean} clean, {violated} violation(s) — every provider is tried \
         before any error reaches Michael"
    ));
    lines
}

// UE-539 [standing mandate] Build-warning feed ingestion. The jobs
// runner emits warnings per crate/file; this spine ingests the feed,
// separates new warnings from known ones, routes dead-code warnings to
// the wiring audit by name, and refuses to trust a stale feed. A clean
// build claim resting on an old feed is labelled as such.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningFeed {
    pub job: String,
    pub crate_name: String,
    pub file: String,
    pub warnings: Vec<String>,
    pub known_warnings: Vec<String>,
    pub dead_code_warnings: Vec<String>,
    pub age_minutes: u64,
    pub freshness_budget_minutes: u64,
}
pub fn warning_feed_lines(feeds: &[WarningFeed]) -> Vec<String> {
    if feeds.is_empty() {
        return vec![
            "warning feed: no build-warning feeds ingested yet".into(),
            "  ingest the jobs runner's warnings per crate/file; new vs known \
             and dead-code routing will be reported here"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "warning feed: {} feed(s) ingested",
        feeds.len()
    )];
    let (mut fresh, mut stale) = (0usize, 0usize);
    let (mut total, mut total_new, mut total_dead) = (0usize, 0usize, 0usize);
    let mut by_crate: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_file: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dead_routed: Vec<String> = Vec::new();
    for f in feeds {
        let job = if blank(&f.job) { "<unnamed job>" } else { &f.job };
        let warnings: BTreeSet<&str> = f.warnings.iter().map(String::as_str).collect();
        let known: BTreeSet<&str> = f.known_warnings.iter().map(String::as_str).collect();
        let dead: BTreeSet<&str> =
            f.dead_code_warnings.iter().map(String::as_str).collect();
        let new: Vec<&str> = warnings.difference(&known).copied().collect();
        let vanished: Vec<&str> = known.difference(&warnings).copied().collect();
        let mut issues: Vec<String> = Vec::new();
        if blank(&f.crate_name) {
            issues.push("crate name missing (warnings unattributable)".into());
        }
        if blank(&f.file) {
            issues.push("file missing (warnings unlocatable)".into());
        }
        let dead_not_present: Vec<&str> = dead.difference(&warnings).copied().collect();
        if !dead_not_present.is_empty() {
            issues.push(format!(
                "{} dead-code warning(s) not in feed: {}",
                dead_not_present.len(),
                dead_not_present.join("; ")
            ));
        }
        if f.freshness_budget_minutes == 0 {
            issues.push("freshness budget unset (feed age unverifiable)".into());
            stale += 1;
        } else if f.age_minutes > f.freshness_budget_minutes {
            issues.push(format!(
                "STALE feed: {}min old, budget {}min — do not claim warning state from it",
                f.age_minutes, f.freshness_budget_minutes
            ));
            stale += 1;
        } else {
            fresh += 1;
        }
        total += warnings.len();
        total_new += new.len();
        total_dead += dead.len();
        *by_crate.entry(f.crate_name.as_str()).or_insert(0) += warnings.len();
        *by_file.entry(f.file.as_str()).or_insert(0) += warnings.len();
        for d in &dead {
            dead_routed.push(format!("{}:{} {d}", f.crate_name, f.file));
        }
        lines.push(format!(
            "  {} {job} {}:{} — {} warning(s), {} new, {} known, {} dead-code, \
             feed {}min old{}",
            if issues.is_empty() { "FEED" } else { "ATTENTION" },
            if blank(&f.crate_name) { "?" } else { &f.crate_name },
            if blank(&f.file) { "?" } else { &f.file },
            warnings.len(),
            new.len(),
            warnings.intersection(&known).count(),
            dead.len(),
            f.age_minutes,
            if warnings.len() != f.warnings.len() {
                format!(
                    " ({} duplicate(s) deduplicated)",
                    f.warnings.len() - warnings.len()
                )
            } else {
                String::new()
            }
        ));
        for n in &new {
            lines.push(format!("    NEW: {n}"));
        }
        if !vanished.is_empty() {
            lines.push(format!(
                "    RESOLVED: {} known warning(s) gone: {}",
                vanished.len(),
                vanished.join("; ")
            ));
        }
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
    }
    let mut crates: Vec<(&str, usize)> = by_crate.into_iter().collect();
    crates.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let mut files: Vec<(&str, usize)> = by_file.into_iter().collect();
    files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if let Some((c, n)) = crates.first() {
        lines.push(format!(
            "  heaviest crate: {c} with {n} warning(s) ({:.1}% of {total})",
            pct(*n as u64, total as u64)
        ));
    }
    if let Some((file, n)) = files.first() {
        lines.push(format!("  heaviest file: {file} with {n} warning(s)"));
    }
    if !dead_routed.is_empty() {
        lines.push(format!(
            "  routed to wiring audit ({} dead-code): {}",
            dead_routed.len(),
            dead_routed.join("; ")
        ));
    }
    lines.push(format!(
        "verdict: {total} warning(s) total, {total_new} new, {total_dead} dead-code \
         routed; {fresh} fresh feed(s), {stale} stale/unverifiable"
    ));
    lines
}

// UE-540 [standing mandate] Settings legacy-key feed. Config load
// reports every key it no longer understands; this spine classifies
// unknown/renamed/removed keys, checks each was migrated or explicitly
// preserved (never silently dropped), and flags no-op legacy keys for
// deletion so settings stay streamlined and every key does real work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacySetting {
    pub key: String,
    pub status: String,
    pub replacement_key: String,
    pub migration_applied: bool,
    pub value_preserved: bool,
    pub is_noop: bool,
    pub source_file: String,
    pub seen_count: u64,
}
pub fn legacy_key_lines(settings: &[LegacySetting]) -> Vec<String> {
    if settings.is_empty() {
        return vec![
            "legacy keys: no legacy settings reported by config load".into(),
            "  unknown, renamed and removed keys will be classified here; \
             nothing is silently dropped or kept as a no-op"
                .into(),
        ];
    }
    let mut lines = vec![format!(
        "legacy keys: {} legacy key(s) reported",
        settings.len()
    )];
    let (mut migrated, mut preserved, mut delete, mut attention) = (0, 0, 0, 0);
    let (mut n_unknown, mut n_renamed, mut n_removed, mut n_other) = (0, 0, 0, 0);
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for s in settings {
        *seen.entry(s.key.as_str()).or_insert(0) += 1;
    }
    let mut ordered: Vec<&LegacySetting> = settings.iter().collect();
    ordered.sort_by(|a, b| {
        b.is_noop
            .cmp(&a.is_noop)
            .then(b.seen_count.cmp(&a.seen_count))
            .then(a.key.cmp(&b.key))
    });
    for s in ordered {
        let key = if blank(&s.key) { "<unnamed>" } else { &s.key };
        let status = s.status.trim().to_ascii_lowercase();
        let mut issues: Vec<String> = Vec::new();
        match status.as_str() {
            "unknown" => n_unknown += 1,
            "renamed" => n_renamed += 1,
            "removed" => n_removed += 1,
            _ => {
                n_other += 1;
                issues.push(format!("unclassified status '{}'", s.status));
            }
        }
        if blank(&s.key) {
            issues.push("key name missing".into());
        }
        if seen.get(s.key.as_str()).copied().unwrap_or(0) > 1 {
            issues.push("duplicate legacy-key record".into());
        }
        if blank(&s.source_file) {
            issues.push("source file missing (cannot locate key to fix it)".into());
        }
        if status == "renamed" {
            if blank(&s.replacement_key) {
                issues.push("renamed key has no replacement named".into());
            } else if s.replacement_key.trim() == s.key.trim() {
                issues.push("replacement key equals legacy key".into());
            }
            if !s.migration_applied && !s.value_preserved {
                issues.push(
                    "renamed value neither migrated nor preserved (silent loss)".into(),
                );
            }
        }
        if status == "removed" && s.migration_applied {
            issues.push("removed key claims migration applied — contradictory".into());
        }
        if status == "unknown" && s.migration_applied && blank(&s.replacement_key) {
            issues.push("unknown key migrated to nowhere (no replacement)".into());
        }
        if !s.migration_applied && !s.value_preserved && !s.is_noop {
            issues.push("value neither migrated nor preserved (silent drop)".into());
        }
        let verdict = if !issues.is_empty() {
            attention += 1;
            "ATTENTION"
        } else if s.is_noop {
            delete += 1;
            "DELETE (no-op legacy key)"
        } else if s.migration_applied {
            migrated += 1;
            "MIGRATED"
        } else {
            preserved += 1;
            "PRESERVED"
        };
        lines.push(format!(
            "  {verdict} {key} [{status}]{} in {} (seen {}x): migration {}, \
             preserved {}, no-op {}",
            if blank(&s.replacement_key) {
                String::new()
            } else {
                format!(" -> {}", s.replacement_key)
            },
            if blank(&s.source_file) {
                "?"
            } else {
                &s.source_file
            },
            s.seen_count,
            if s.migration_applied { "applied" } else { "not applied" },
            if s.value_preserved { "yes" } else { "no" },
            if s.is_noop { "yes" } else { "no" }
        ));
        for i in &issues {
            lines.push(format!("    BLOCK: {i}"));
        }
    }
    lines.push(format!(
        "classification: {n_unknown} unknown, {n_renamed} renamed, {n_removed} removed, \
         {n_other} unclassified"
    ));
    lines.push(format!(
        "verdict: {migrated} migrated, {preserved} preserved, {delete} flagged for \
         deletion, {attention} needing attention — old configs parse, no key is a no-op"
    ));
    lines
}

#[cfg(test)]
mod tests_part4 {
    use super::super::*;

    fn selection() -> TestSelection {
        TestSelection {
            change: "chg-1".into(),
            changed_symbols: vec!["parse".into(), "render".into()],
            selected_tests: vec!["t_parse".into(), "t_render".into()],
            covered_symbols: vec!["parse".into(), "render".into()],
            predicted_failure_tests: vec!["t_parse".into()],
            unselected_risky_tests: vec![],
            flaky_tests: vec![],
            budget_tests: 10,
            full_suite_tests: 100,
            selected_seconds: 30,
            full_suite_seconds: 600,
        }
    }

    #[test]
    fn test_selection_ready_and_empty() {
        assert!(test_selection_lines(&[])[0].contains("no counterfactual"));
        let lines = test_selection_lines(&[selection()]);
        assert!(lines.iter().any(|l| l.contains("READY chg-1")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("1 ready")));
    }

    #[test]
    fn test_selection_blocks_uncovered_and_missed_prediction() {
        let mut s = selection();
        s.covered_symbols = vec!["parse".into()];
        s.predicted_failure_tests = vec!["t_missing".into()];
        s.unselected_risky_tests = vec!["t_risky".into()];
        let lines = test_selection_lines(&[s]);
        assert!(lines.iter().any(|l| l.contains("BLOCKED")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("render")));
        assert!(lines.iter().any(|l| l.contains("#1 t_missing")));
        assert!(lines.iter().any(|l| l.contains("t_risky")));
    }

    fn migration() -> DependencyMigration {
        DependencyMigration {
            dependency: "serde".into(),
            from_version: "1.0.0".into(),
            to_version: "2.0.0".into(),
            breaking_changes: vec!["derive renamed".into()],
            call_sites_total: 4,
            call_sites_updated: 4,
            call_sites_verified: 4,
            unverified_usages: vec![],
            rollback_pin: "serde = \"=1.0.0\"".into(),
            tests_passed: 3,
            tests_total: 3,
        }
    }

    #[test]
    fn dependency_migration_ready() {
        let lines = dependency_migration_verification_lines(&[migration()]);
        assert!(lines.iter().any(|l| l.contains("READY serde")), "{lines:?}");
        assert!(dependency_migration_verification_lines(&[])[0].contains("no migrations"));
    }

    #[test]
    fn dependency_migration_blocks_unverified_and_bad_pin() {
        let mut m = migration();
        m.unverified_usages = vec!["src/a.rs:10".into()];
        m.rollback_pin = "serde = \"2.0.0\"".into();
        m.call_sites_verified = 3;
        let lines = dependency_migration_verification_lines(&[m]);
        assert!(lines.iter().any(|l| l.contains("BLOCKED")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("src/a.rs:10")));
        assert!(lines.iter().any(|l| l.contains("rollback pin")));
    }

    fn failover() -> ProviderFailover {
        ProviderFailover {
            request: "req-1".into(),
            configured_providers: vec!["a".into(), "b".into(), "c".into()],
            attempted_providers: vec!["a".into(), "b".into()],
            failed_providers: vec!["a".into()],
            failure_causes: vec!["429 rate limited".into()],
            succeeded_provider: "b".into(),
            cost_cents: 12,
            budget_cents: 100,
            latency_ms: 900,
            latency_budget_ms: 5000,
        }
    }

    #[test]
    fn provider_failover_clean_chain() {
        let lines = provider_failover_lines(&[failover()]);
        assert!(lines.iter().any(|l| l.contains("CLEAN req-1")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("1 rate-limit/429")));
        assert!(provider_failover_lines(&[])[0].contains("no failover"));
    }

    #[test]
    fn provider_failover_flags_never_tried() {
        let mut e = failover();
        e.succeeded_provider = String::new();
        e.failed_providers = vec!["a".into(), "b".into()];
        e.failure_causes = vec!["429".into(), "timeout".into()];
        let lines = provider_failover_lines(&[e]);
        assert!(lines.iter().any(|l| l.contains("TRY-ALL VIOLATION")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("never tried: c")));
    }

    fn feed() -> WarningFeed {
        WarningFeed {
            job: "job-7".into(),
            crate_name: "termed".into(),
            file: "src/app.rs".into(),
            warnings: vec!["unused fn foo".into(), "unused var x".into()],
            known_warnings: vec!["unused var x".into()],
            dead_code_warnings: vec!["unused fn foo".into()],
            age_minutes: 5,
            freshness_budget_minutes: 60,
        }
    }

    #[test]
    fn warning_feed_new_and_dead_routed() {
        let lines = warning_feed_lines(&[feed()]);
        assert!(lines.iter().any(|l| l.contains("NEW: unused fn foo")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("routed to wiring audit")));
        assert!(warning_feed_lines(&[])[0].contains("no build-warning"));
    }

    #[test]
    fn warning_feed_stale_flagged() {
        let mut f = feed();
        f.age_minutes = 500;
        let lines = warning_feed_lines(&[f]);
        assert!(lines.iter().any(|l| l.contains("STALE feed")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("1 stale")));
    }

    fn legacy() -> LegacySetting {
        LegacySetting {
            key: "old_theme".into(),
            status: "renamed".into(),
            replacement_key: "theme".into(),
            migration_applied: true,
            value_preserved: true,
            is_noop: false,
            source_file: "config.toml".into(),
            seen_count: 2,
        }
    }

    #[test]
    fn legacy_key_migrated_and_noop_deleted() {
        let mut noop = legacy();
        noop.key = "ludicrous".into();
        noop.status = "removed".into();
        noop.replacement_key = String::new();
        noop.migration_applied = false;
        noop.is_noop = true;
        let lines = legacy_key_lines(&[legacy(), noop]);
        assert!(lines.iter().any(|l| l.contains("MIGRATED old_theme")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("DELETE (no-op")));
        assert!(legacy_key_lines(&[])[0].contains("no legacy"));
    }

    #[test]
    fn legacy_key_blocks_silent_loss() {
        let mut s = legacy();
        s.replacement_key = String::new();
        s.migration_applied = false;
        s.value_preserved = false;
        let lines = legacy_key_lines(&[s]);
        assert!(lines.iter().any(|l| l.contains("ATTENTION")), "{lines:?}");
        assert!(lines.iter().any(|l| l.contains("silent loss")));
    }
}
